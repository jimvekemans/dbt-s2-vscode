//! Where a rename begins and how far it goes downstream: the select items, and the
//! columns of CTEs, subqueries, models and sources, that get the new name.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use s2_graph::ColumnId;
use s2_lineage::SymbolKind;
use s2_project::{NodeId, RenderVariant};
use s2_sql::TextSpan;

use crate::World;
use crate::changes::{ColumnHolder, RenamedColumn, WRITTEN_OUT};
use crate::column::{display_node, find_written_name};
use crate::names::same_column;
use crate::origin::{Origin, find_star_origin, find_symbol_origin};
use crate::syntax::{Item, ItemShape, Reader, UNNAMED_SUBQUERY};
use crate::view::{ModelView, RenderView, Symbol, find_package};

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

/// What is renamed, and where the new name begins.
#[derive(Clone, Copy)]
pub(crate) struct Renaming<'a> {
    pub world: &'a World<'a>,
    pub start: &'a Start,
    pub old: &'a str,
    pub new: &'a str,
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

/// The names of one rendering that read the column.
struct ColumnReads<'a, 'w> {
    render: &'a RenderView<'w>,
    symbols: HashMap<TextSpan, &'a Symbol>,
}

impl<'a, 'w> ColumnReads<'a, 'w> {
    fn gather(render: &'a RenderView<'w>, old: &str) -> ColumnReads<'a, 'w> {
        let symbols = render
            .symbols
            .iter()
            .filter(|symbol| symbol.kind == SymbolKind::Column)
            .filter(|symbol| same_column(&symbol.name, old))
            .map(|symbol| (symbol.at, symbol))
            .collect();
        ColumnReads { render, symbols }
    }
}

impl Renaming<'_> {
    pub fn gather_cascade(&self) -> Cascade {
        let mut cascade = Cascade::default();
        let mut visited = vec![self.start.node().clone()];
        let mut next: BTreeSet<NodeId> = BTreeSet::new();
        if let Start::Relation(column) = self.start {
            cascade.relations.insert(column.clone());
            next.extend(self.find_readers(column));
        }
        self.follow(&mut cascade, self.start.node(), &mut next);
        while !next.is_empty() {
            for node in std::mem::take(&mut next) {
                if !visited.contains(&node) {
                    visited.push(node.clone());
                }
                self.follow(&mut cascade, &node, &mut next);
            }
        }
        cascade.columns = self.describe_columns(&cascade, &visited);
        cascade
    }

    fn find_readers(&self, column: &ColumnId) -> Vec<NodeId> {
        let lineage = &self.world.project.lineage;
        lineage.children_of(&column.node).to_vec()
    }

    /// The columns of the model that get the new name, and the models that read them,
    /// which are to be looked at next.
    fn follow(
        &self,
        cascade: &mut Cascade,
        node: &NodeId,
        next: &mut BTreeSet<NodeId>,
    ) {
        for column in self.gather_node(cascade, node) {
            if cascade.relations.insert(column.clone()) {
                next.extend(self.find_readers(&column));
            }
        }
    }

    /// A package is not changed: its models read the old name until it is.
    fn is_in_package(&self, node: &NodeId) -> bool {
        let found = self.world.project.snapshot.nodes.get(node);
        found.is_some_and(|node| find_package(self.world, node).is_some())
    }

    /// The items of every rendering of the model that carry the new name, and the columns
    /// of the model that they make renamed.
    fn gather_node(&self, cascade: &mut Cascade, node: &NodeId) -> Vec<ColumnId> {
        let Some(view) = self.world.find_view(node) else {
            return Vec::new();
        };
        if self.is_in_package(node) {
            return Vec::new();
        }
        let mut columns = Vec::new();
        for render in &view.renders {
            let items = self.gather_renamed_items(&view, render, &cascade.relations);
            columns.extend(self.find_renamed_outputs(&view, render, &items));
            cascade.items.insert((node.clone(), render.variant), items);
        }
        columns
    }

    /// The columns the model returns that an item among `items` gives.
    fn find_renamed_outputs(
        &self,
        view: &ModelView,
        render: &RenderView,
        items: &[TextSpan],
    ) -> Vec<ColumnId> {
        let mut columns = Vec::new();
        for output in &render.lineage.outputs {
            let defined = s2_sql::locate_span(&render.compiled, output.defined_at);
            let item = defined.and_then(|defined| {
                render.syntax.items.iter().find(|item| item.span == defined)
            });
            let Some(item) = item else {
                continue;
            };
            let named = match item.shape {
                ItemShape::Wildcard => same_column(&output.name, self.old),
                _ => true,
            };
            if named && items.contains(&item.span) {
                columns.push(ColumnId::new(&view.node.id, &output.name));
            }
        }
        columns
    }

    /// The items of one rendering that carry the new name: those that name the column
    /// where it begins, and, again and again, those that copy a column that has it or
    /// pass it on with a `*`.
    fn gather_renamed_items(
        &self,
        view: &ModelView,
        render: &RenderView,
        renamed: &BTreeSet<ColumnId>,
    ) -> Vec<TextSpan> {
        let reads = ColumnReads::gather(render, self.old);
        let mut items: Vec<TextSpan> = self
            .find_named_items(view, render)
            .iter()
            .map(|item| item.span)
            .collect();
        loop {
            let found = items.len();
            for item in &render.syntax.items {
                if items.contains(&item.span) {
                    continue;
                }
                let origin = self.find_item_origin(&reads, item, &items);
                if is_renamed(&origin, &items, renamed) {
                    items.push(item.span);
                }
            }
            if items.len() == found {
                return items;
            }
        }
    }

    /// Where the column that an item copies or passes on is written; unknown for an item
    /// that does neither.
    fn find_item_origin(
        &self,
        reads: &ColumnReads,
        item: &Item,
        items: &[TextSpan],
    ) -> Origin {
        match &item.shape {
            ItemShape::Bare { name } => match reads.symbols.get(name) {
                Some(symbol) => {
                    find_symbol_origin(self.world, reads.render, symbol, items)
                }
                None => Origin::Unknown,
            },
            ItemShape::Wildcard => {
                find_star_origin(self.world, reads.render, item.span, self.old, items)
            }
            ItemShape::Aliased { .. } | ItemShape::Computed => Origin::Unknown,
        }
    }

    /// The items of the rendering that name the column where the new name begins.
    pub fn find_named_items<'r>(
        &self,
        view: &ModelView,
        render: &'r RenderView,
    ) -> Vec<&'r Item> {
        if self.start.node() != &view.node.id {
            return Vec::new();
        }
        let mut found = Vec::new();
        match self.start {
            Start::Relation(_) => {
                for output in &render.lineage.outputs {
                    if !same_column(&output.name, self.old) {
                        continue;
                    }
                    let defined =
                        s2_sql::locate_span(&render.compiled, output.defined_at);
                    let item = defined.and_then(|defined| {
                        render.syntax.items.iter().find(|item| item.span == defined)
                    });
                    found.extend(item);
                }
            }
            Start::Query { defined, .. } => {
                let copies = render.gather_compiled_copies(*defined);
                found.extend(render.syntax.items.iter().filter(
                    |item| match &item.shape {
                        ItemShape::Aliased { alias, .. } => copies.contains(alias),
                        ItemShape::Bare { name } => copies.contains(name),
                        ItemShape::Wildcard => copies.contains(&item.span),
                        ItemShape::Computed => false,
                    },
                ));
            }
        }
        found
    }

    /// How the report lists the columns: where the new name begins, then each model, with
    /// the CTEs and subqueries of its query that carry the new name before its own column.
    fn describe_columns(
        &self,
        cascade: &Cascade,
        visited: &[NodeId],
    ) -> Vec<RenamedColumn> {
        let mut columns: Vec<RenamedColumn> = Vec::new();
        if let Start::Relation(column) = self.start {
            columns.push(self.describe_start(column));
        }
        for node in visited {
            for column in self.describe_node(cascade, node) {
                push_unknown(&mut columns, column);
            }
        }
        columns
    }

    /// The column of a model or source where the new name begins.
    fn describe_start(&self, column: &ColumnId) -> RenamedColumn {
        let begins_with_star = self.world.find_view(&column.node).is_some_and(|view| {
            view.renders.iter().any(|render| {
                self.find_named_items(&view, render)
                    .iter()
                    .any(|item| item.shape == ItemShape::Wildcard)
            })
        });
        let why = match begins_with_star {
            true => WRITTEN_OUT,
            false => "named here",
        };
        RenamedColumn {
            why: Some(why.to_string()),
            ..self.describe_relation_column(column.clone())
        }
    }

    /// The columns that the items of the model carry the new name to, each with how.
    fn describe_node(&self, cascade: &Cascade, node: &NodeId) -> Vec<RenamedColumn> {
        let Some(view) = self.world.find_view(node) else {
            return Vec::new();
        };
        let mut columns = Vec::new();
        for render in &view.renders {
            let seeds: Vec<TextSpan> = self
                .find_named_items(&view, render)
                .iter()
                .map(|item| item.span)
                .collect();
            for span in cascade.find_items(node, render.variant) {
                let found = render.syntax.items.iter().find(|item| item.span == *span);
                if let Some(item) = found {
                    let why = say_how(item, seeds.contains(span));
                    columns.extend(self.describe_item(&view, render, item, why));
                }
            }
        }
        columns
    }

    /// The column that an item gives: of the model, or of the CTE or subquery it is in.
    fn describe_item(
        &self,
        view: &ModelView,
        render: &RenderView,
        item: &Item,
        why: &str,
    ) -> Vec<RenamedColumn> {
        let written = self.find_item_name(render, item);
        let columns = match &item.reader {
            Reader::Model => self
                .find_returned_columns(view, render, item)
                .into_iter()
                .map(|column| self.describe_relation_column(column))
                .collect(),
            Reader::Named(holder) if render.wraps_model(holder, &view.node.name) => {
                let column = ColumnId::new(&view.node.id, &written);
                vec![self.describe_relation_column(column)]
            }
            Reader::Named(holder) => {
                vec![self.describe_query_column(view, holder, &written)]
            }
            Reader::Position | Reader::Compared | Reader::Nobody => Vec::new(),
        };
        columns
            .into_iter()
            .map(|column| RenamedColumn {
                why: Some(why.to_string()),
                ..column
            })
            .collect()
    }

    /// The columns of the model that the item gives, by the outputs the lineage places at it.
    fn find_returned_columns(
        &self,
        view: &ModelView,
        render: &RenderView,
        item: &Item,
    ) -> Vec<ColumnId> {
        render
            .lineage
            .outputs
            .iter()
            .filter(|output| {
                s2_sql::locate_span(&render.compiled, output.defined_at)
                    == Some(item.span)
                    && (item.shape != ItemShape::Wildcard
                        || same_column(&output.name, self.old))
            })
            .map(|output| ColumnId::new(&view.node.id, &output.name))
            .collect()
    }

    /// The name an item gives its column, as written; a `*` passes on the old name.
    fn find_item_name(&self, render: &RenderView, item: &Item) -> String {
        match &item.shape {
            ItemShape::Bare { name } => render.compiled.slice(*name).to_string(),
            ItemShape::Aliased { alias, .. } => {
                render.compiled.slice(*alias).to_string()
            }
            ItemShape::Computed | ItemShape::Wildcard => self.old.to_string(),
        }
    }

    fn describe_relation_column(&self, column: ColumnId) -> RenamedColumn {
        RenamedColumn {
            shown: self.show_relation_column(&column),
            column,
            holder: ColumnHolder::Relation,
            new_name: self.new.to_string(),
            why: None,
        }
    }

    fn describe_query_column(
        &self,
        view: &ModelView,
        holder: &str,
        written: &str,
    ) -> RenamedColumn {
        let holder = match holder {
            UNNAMED_SUBQUERY => "(subquery)",
            named => named,
        };
        RenamedColumn {
            shown: format!("{}.{holder}.{written}", view.node.name),
            column: ColumnId::new(&view.node.id, written),
            holder: ColumnHolder::Query,
            new_name: self.new.to_string(),
            why: None,
        }
    }

    /// `model.column` or `source.table.column`.
    fn show_relation_column(&self, column: &ColumnId) -> String {
        let written =
            find_written_name(self.world, column).unwrap_or(column.column.clone());
        match self.world.project.snapshot.nodes.get(&column.node) {
            Some(node) => format!("{}.{written}", display_node(node)),
            None => written,
        }
    }
}

/// Whether the column an origin names has the new name.
fn is_renamed(
    origin: &Origin,
    items: &[TextSpan],
    renamed: &BTreeSet<ColumnId>,
) -> bool {
    match origin {
        Origin::Project(column) => renamed.contains(column),
        Origin::Item(span) => items.contains(span),
        Origin::Unknown => false,
    }
}

/// How an item came to carry the new name.
fn say_how(item: &Item, names_it_here: bool) -> &'static str {
    match (&item.shape, names_it_here) {
        (ItemShape::Wildcard, true) => WRITTEN_OUT,
        (_, true) => "named here",
        (ItemShape::Wildcard, false) => "reads it with select *",
        (_, false) => "copies it",
    }
}

/// `column` after those of the list, unless the list has it.
fn push_unknown(columns: &mut Vec<RenamedColumn>, column: RenamedColumn) {
    let known = columns.iter().any(|known| {
        known.holder == column.holder
            && known.shown.to_lowercase() == column.shown.to_lowercase()
    });
    if !known {
        columns.push(column);
    }
}
