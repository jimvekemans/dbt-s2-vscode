//! Where a rename begins and how far it goes downstream: the select items, and the
//! columns of CTEs, subqueries, models and sources, that get the new name.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use s2_graph::ColumnId;
use s2_lineage::SymbolKind;
use s2_project::{NodeId, RenderVariant};
use s2_sql::TextSpan;

use crate::World;
use crate::changes::{ColumnHolder, RenamedColumn};
use crate::column::{display_node, find_written_name};
use crate::names::same_column;
use crate::origin::{Origin, find_star_origin, find_symbol_origin};
use crate::syntax::{Item, ItemShape, Reader};
use crate::view::{ModelView, RenderView, Symbol, find_package};

/// What the report says of a column that a `*` is written out for.
pub(crate) const WRITTEN_OUT: &str = "the * is written out";

/// Where the new name begins: nothing upstream of it changes.
#[derive(Debug, Clone)]
pub(crate) enum Start {
    /// The column of a model or a source.
    Relation(ColumnId),
    /// A column of a CTE or a subquery of one model: the place in the template of the
    /// name that an item gives it, or of the `*` that passes it on.
    Query { model: NodeId, defined: TextSpan },
}

impl Start {
    pub fn node(&self) -> &NodeId {
        match self {
            Start::Relation(column) => &column.node,
            Start::Query { model, .. } => model,
        }
    }
}

/// Every column that gets the new name, and the items of the queries that carry it.
#[derive(Debug, Default)]
pub(crate) struct Cascade {
    /// Where the new name begins first, then in the order it goes on, and how.
    pub columns: Vec<RenamedColumn>,
    /// Those of models and sources.
    pub relations: BTreeSet<ColumnId>,
    /// By model and rendering, in the order they were found: the items that name the
    /// column, or copy or pass on the new name.
    items: BTreeMap<(NodeId, RenderVariant), Vec<TextSpan>>,
}

impl Cascade {
    pub fn find_items(&self, node: &NodeId, variant: RenderVariant) -> &[TextSpan] {
        self.items
            .get(&(node.clone(), variant))
            .map_or(&[], Vec::as_slice)
    }
}

pub(crate) fn gather_cascade(
    world: &World,
    start: &Start,
    old: &str,
    new: &str,
) -> Cascade {
    let mut cascade = Cascade::default();
    let mut visited = vec![start.node().clone()];
    let mut next: BTreeSet<NodeId> = BTreeSet::new();
    if let Start::Relation(column) = start {
        cascade.relations.insert(column.clone());
        next.extend(
            world
                .project
                .lineage
                .children_of(&column.node)
                .iter()
                .cloned(),
        );
    }
    for column in cascade.gather_node(world, start, old, start.node()) {
        if cascade.relations.insert(column.clone()) {
            next.extend(
                world
                    .project
                    .lineage
                    .children_of(&column.node)
                    .iter()
                    .cloned(),
            );
        }
    }
    while !next.is_empty() {
        let level = std::mem::take(&mut next);
        for node in level {
            if !visited.contains(&node) {
                visited.push(node.clone());
            }
            for column in cascade.gather_node(world, start, old, &node) {
                if cascade.relations.insert(column.clone()) {
                    next.extend(
                        world
                            .project
                            .lineage
                            .children_of(&column.node)
                            .iter()
                            .cloned(),
                    );
                }
            }
        }
    }
    cascade.columns = describe_columns(world, &cascade, start, old, new, &visited);
    cascade
}

impl Cascade {
    /// The items of every rendering of the model that carry the new name, and the columns
    /// of the model that they make renamed.
    fn gather_node(
        &mut self,
        world: &World,
        start: &Start,
        old: &str,
        node: &NodeId,
    ) -> Vec<ColumnId> {
        let Some(view) = world.find_view(node) else {
            return Vec::new();
        };
        // A package is not changed: its models read the old name until it is.
        let in_package = world
            .project
            .snapshot
            .nodes
            .get(node)
            .is_some_and(|node| find_package(world, node).is_some());
        if in_package {
            return Vec::new();
        }
        let mut columns = Vec::new();
        for render in &view.renders {
            let items =
                gather_renamed_items(world, start, old, &view, render, &self.relations);
            for output in &render.lineage.outputs {
                let defined = s2_sql::locate_span(&render.compiled, output.defined_at);
                let item = defined.and_then(|defined| {
                    render.syntax.items.iter().find(|item| item.span == defined)
                });
                let Some(item) = item else {
                    continue;
                };
                let named = match item.shape {
                    ItemShape::Wildcard => same_column(&output.name, old),
                    _ => true,
                };
                if named && items.contains(&item.span) {
                    columns.push(ColumnId::new(node, &output.name));
                }
            }
            self.items.insert((node.clone(), render.variant), items);
        }
        columns
    }
}

/// The items of one rendering that carry the new name: those that name the column where
/// it begins, and, again and again, those that copy a column that has it or pass it on
/// with a `*`.
fn gather_renamed_items(
    world: &World,
    start: &Start,
    old: &str,
    view: &ModelView,
    render: &RenderView,
    renamed: &BTreeSet<ColumnId>,
) -> Vec<TextSpan> {
    let mut items: Vec<TextSpan> = find_named_items(start, old, view, render)
        .iter()
        .map(|item| item.span)
        .collect();
    let symbols: HashMap<TextSpan, &Symbol> = render
        .symbols
        .iter()
        .filter(|symbol| symbol.kind == SymbolKind::Column)
        .filter(|symbol| same_column(&symbol.name, old))
        .map(|symbol| (symbol.at, symbol))
        .collect();
    loop {
        let found = items.len();
        for item in &render.syntax.items {
            if items.contains(&item.span) {
                continue;
            }
            let origin = match &item.shape {
                ItemShape::Bare { name } => symbols
                    .get(name)
                    .map(|symbol| find_symbol_origin(world, render, symbol, &items)),
                ItemShape::Wildcard => {
                    Some(find_star_origin(world, render, item.span, old, &items))
                }
                _ => None,
            };
            let carries = match origin {
                Some(Origin::Project(column)) => renamed.contains(&column),
                Some(Origin::Item(span)) => items.contains(&span),
                _ => false,
            };
            if carries {
                items.push(item.span);
            }
        }
        if items.len() == found {
            return items;
        }
    }
}

/// The items of the rendering that name the column where the new name begins.
pub(crate) fn find_named_items<'r>(
    start: &Start,
    old: &str,
    view: &ModelView,
    render: &'r RenderView,
) -> Vec<&'r Item> {
    if *start.node() != view.node.id {
        return Vec::new();
    }
    let mut found = Vec::new();
    match start {
        Start::Relation(_) => {
            for output in &render.lineage.outputs {
                if !same_column(&output.name, old) {
                    continue;
                }
                let Some(defined) =
                    s2_sql::locate_span(&render.compiled, output.defined_at)
                else {
                    continue;
                };
                let item = render.syntax.items.iter().find(|item| item.span == defined);
                found.extend(item);
            }
        }
        Start::Query { defined, .. } => {
            let copies = render.gather_compiled_copies(*defined);
            found.extend(render.syntax.items.iter().filter(|item| match &item.shape {
                ItemShape::Aliased { alias, .. } => copies.contains(alias),
                ItemShape::Bare { name } => copies.contains(name),
                ItemShape::Wildcard => copies.contains(&item.span),
                ItemShape::Computed => false,
            }));
        }
    }
    found
}

/// How the report lists the columns: where the new name begins, then each model, with
/// the CTEs and subqueries of its query that carry the new name before its own column.
fn describe_columns(
    world: &World,
    cascade: &Cascade,
    start: &Start,
    old: &str,
    new: &str,
    visited: &[NodeId],
) -> Vec<RenamedColumn> {
    let mut columns: Vec<RenamedColumn> = Vec::new();
    let mut add = |column: RenamedColumn| {
        let known = columns.iter().any(|known| {
            known.holder == column.holder
                && known.shown.to_lowercase() == column.shown.to_lowercase()
        });
        if !known {
            columns.push(column);
        }
    };
    if let Start::Relation(column) = start {
        let begins_with_star = world.find_view(&column.node).is_some_and(|view| {
            view.renders.iter().any(|render| {
                find_named_items(start, old, &view, render)
                    .iter()
                    .any(|item| item.shape == ItemShape::Wildcard)
            })
        });
        add(RenamedColumn {
            column: column.clone(),
            holder: ColumnHolder::Relation,
            shown: show_relation_column(world, column),
            new_name: new.to_string(),
            why: Some(match begins_with_star {
                true => WRITTEN_OUT.to_string(),
                false => "named here".to_string(),
            }),
        });
    }
    for node in visited {
        let Some(view) = world.find_view(node) else {
            continue;
        };
        for render in &view.renders {
            let seeds: Vec<TextSpan> = find_named_items(start, old, &view, render)
                .iter()
                .map(|item| item.span)
                .collect();
            for span in cascade.find_items(node, render.variant) {
                let Some(item) =
                    render.syntax.items.iter().find(|item| item.span == *span)
                else {
                    continue;
                };
                let why = match (&item.shape, seeds.contains(span)) {
                    (ItemShape::Wildcard, true) => WRITTEN_OUT,
                    (_, true) => "named here",
                    (ItemShape::Wildcard, false) => "reads it with select *",
                    (_, false) => "copies it",
                };
                for column in describe_item(world, &view, render, item, old, new, why) {
                    add(column);
                }
            }
        }
    }
    columns
}

/// The column that an item gives: of the model, or of the CTE or subquery it is in.
fn describe_item(
    world: &World,
    view: &ModelView,
    render: &RenderView,
    item: &Item,
    old: &str,
    new: &str,
    why: &str,
) -> Vec<RenamedColumn> {
    let renamed =
        |column: ColumnId, holder: ColumnHolder, shown: String| RenamedColumn {
            column,
            holder,
            shown,
            new_name: new.to_string(),
            why: Some(why.to_string()),
        };
    match &item.reader {
        Reader::Model => render
            .lineage
            .outputs
            .iter()
            .filter(|output| {
                s2_sql::locate_span(&render.compiled, output.defined_at)
                    == Some(item.span)
                    && (item.shape != ItemShape::Wildcard
                        || same_column(&output.name, old))
            })
            .map(|output| {
                let column = ColumnId::new(&view.node.id, &output.name);
                let shown = show_relation_column(world, &column);
                renamed(column, ColumnHolder::Relation, shown)
            })
            .collect(),
        Reader::Named(holder) => {
            let written = match &item.shape {
                ItemShape::Bare { name } => render.compiled.slice(*name).to_string(),
                ItemShape::Aliased { alias, .. } => {
                    render.compiled.slice(*alias).to_string()
                }
                _ => old.to_string(),
            };
            let holder = match holder.as_str() {
                crate::syntax::UNNAMED_SUBQUERY => "(subquery)",
                named => named,
            };
            let shown = format!("{}.{holder}.{written}", view.node.name);
            let column = ColumnId::new(&view.node.id, &written);
            vec![renamed(column, ColumnHolder::Query, shown)]
        }
        Reader::Position | Reader::Compared | Reader::Nobody => Vec::new(),
    }
}

/// `model.column` or `source.table.column`.
fn show_relation_column(world: &World, column: &ColumnId) -> String {
    let written = find_written_name(world, column).unwrap_or(column.column.clone());
    match world.project.snapshot.nodes.get(&column.node) {
        Some(node) => format!("{}.{written}", display_node(node)),
        None => written,
    }
}
