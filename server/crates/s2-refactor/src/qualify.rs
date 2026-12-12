//! Put the table name before the column names of a select that reads several tables.

use std::path::Path;

use s2_catalog::{Completeness, SchemaLookup};
use s2_lineage::{Block, SymbolKind};
use s2_sql::TextSpan;

use crate::World;
use crate::changes::{ChangeSet, Edit, Proof};
use crate::column::{Ambiguity, find_error_line};
use crate::names::same_column;
use crate::refusal::Refusal;
use crate::star::{nothing, prove};
use crate::style::QualifyOrderBy;
use crate::view::{ModelView, Place, RenderView, Target};

/// The columns of the select at `offset` that one of its tables has, with the table
/// name before them.
pub fn plan_qualify(
    world: &World,
    file: &Path,
    offset: usize,
) -> Result<ChangeSet, Refusal> {
    let view = world.find_view_of_file(file).ok_or(Refusal::NoName)?;
    if let Some(line) = find_error_line(&view, Ambiguity::Allowed) {
        return Err(Refusal::ChangeFileError {
            file: view.path.clone(),
            line,
        });
    }
    let edits = find_unqualified(&view, &world.project.catalog, offset)?;
    let count = edits.len();
    let noun = if count == 1 { "column" } else { "columns" };
    let mut changes = ChangeSet::new(
        format!("Add the table name to {count} {noun}"),
        Proof::SameResult,
    );
    changes.edits = edits;
    prove(world, &view, &changes)?;
    Ok(changes)
}

fn find_unqualified(
    view: &ModelView,
    catalog: &dyn SchemaLookup,
    offset: usize,
) -> Result<Vec<Edit>, Refusal> {
    for render in &view.renders {
        for copy in render.gather_compiled_copies(TextSpan::new(offset, offset)) {
            let Some(select) = find_select_around(render, copy.start) else {
                continue;
            };
            return find_in_select(view, render, catalog, select);
        }
    }
    Err(nothing("There is no select here."))
}

pub(crate) fn find_select_around(render: &RenderView, at: usize) -> Option<TextSpan> {
    render
        .syntax
        .selects
        .iter()
        .filter(|select| select.span.start <= at && at <= select.span.end)
        .min_by_key(|select| select.span.len())
        .map(|select| select.span)
}

fn find_in_select(
    view: &ModelView,
    render: &RenderView,
    catalog: &dyn SchemaLookup,
    select: TextSpan,
) -> Result<Vec<Edit>, Refusal> {
    let scope = QualifyReading {
        min_inputs: 2,
        order_by: QualifyOrderBy::Ignore,
    };
    let Some(readings) = read_select(view, render, catalog, select, scope) else {
        return Err(nothing(
            "This select reads one table: its columns need no table name.",
        ));
    };
    let mut edits = Vec::new();
    for reading in readings {
        let Reading::Known { at, table, .. } = reading else {
            continue;
        };
        let start = TextSpan::new(at.start, at.start);
        let text = format!("{table}.");
        let edit = Edit::replace(view.path.clone(), &view.template, start, &text, None);
        if !edits.iter().any(|known: &Edit| known.span == edit.span) {
            edits.push(edit);
        }
    }
    match edits.is_empty() {
        true => Err(nothing("Every column here has its table name.")),
        false => Ok(edits),
    }
}

/// A column of a select that reads several inputs, written without its input's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reading {
    /// One input has it, and the file writes it itself.
    Known {
        at: TextSpan,
        name: String,
        table: String,
    },
    /// More than one input could have it, or none is known to.
    Unsure {
        at: TextSpan,
        name: String,
        holders: Vec<String>,
    },
    /// A Jinja tag of the file writes it: the tag.
    ByJinja { call: TextSpan, name: String },
    /// An input of the select (`input`) may have columns that are not known.
    Open {
        at: TextSpan,
        name: String,
        input: String,
    },
    /// In `group by` or `having`, where the name may stand for an alias of the select.
    AliasToo { at: TextSpan, name: String },
}

impl Reading {
    /// Where it is in the template, and its name.
    fn spot(&self) -> (TextSpan, &str) {
        match self {
            Reading::Known { at, name, .. }
            | Reading::Unsure { at, name, .. }
            | Reading::Open { at, name, .. }
            | Reading::AliasToo { at, name } => (*at, name),
            Reading::ByJinja { call, name } => (*call, name),
        }
    }
}

/// Which selects and which clauses a reading looks at.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QualifyReading {
    /// A select that reads fewer inputs is not read.
    pub min_inputs: usize,
    pub order_by: QualifyOrderBy,
}

/// The columns of the select that carry no input's name; `None` when it reads fewer
/// inputs than the reading asks for.
pub(crate) fn read_select(
    view: &ModelView,
    render: &RenderView,
    catalog: &dyn SchemaLookup,
    select: TextSpan,
    scope: QualifyReading,
) -> Option<Vec<Reading>> {
    let tables = tables_of(render, select);
    if tables.len() < scope.min_inputs.max(1) {
        return None;
    }
    let columns: Vec<InputColumns> = tables
        .iter()
        .map(|(_, source)| read_input_columns(render, catalog, source, 0))
        .collect();
    let aliases = gather_aliases(render, select);
    let info = render
        .syntax
        .selects
        .iter()
        .find(|info| info.span == select);
    let grouping_from = info.and_then(|info| info.grouping_from);
    // The `order by` of the query, when the project asks for it to be read: it stands
    // outside the select, and reads an alias of the select as `group by` does.
    let ordering = info
        .and_then(|info| info.ordering)
        .filter(|_| scope.order_by == QualifyOrderBy::Qualify);
    let mut readings: Vec<Reading> = Vec::new();
    for symbol in &render.symbols {
        let in_ordering = ordering.is_some_and(|ordering| {
            ordering.contains(symbol.at)
                && find_select_around(render, symbol.at.start)
                    == find_select_around(render, ordering.start)
        });
        let inside = in_ordering
            || (select.contains(symbol.at)
                && find_select_around(render, symbol.at.start) == Some(select));
        let grouping =
            in_ordering || grouping_from.is_some_and(|from| symbol.at.start >= from);
        // An alias read in `group by` or `having` is named when an input has a column
        // of that name too: the reader cannot tell which one it is.
        let alias_read = symbol.kind == SymbolKind::ColumnAlias
            && grouping
            && columns.iter().any(|known| {
                known
                    .names
                    .iter()
                    .any(|column| same_column(column, &symbol.name))
            });
        if !inside || (symbol.kind != SymbolKind::Column && !alias_read) {
            continue;
        }
        let before = render
            .compiled
            .as_str()
            .get(..symbol.at.start)
            .unwrap_or_default()
            .trim_end();
        if before.ends_with('.')
            || render
                .syntax
                .usings
                .iter()
                .any(|using| using.at == symbol.at)
        {
            continue;
        }
        let holders = find_holders(render, &tables, symbol);
        let alias_too =
            grouping && aliases.iter().any(|alias| same_column(alias, &symbol.name));
        let open = |except: Option<&String>| {
            tables
                .iter()
                .zip(&columns)
                .find(|((name, _), known)| Some(name) != except && !known.complete)
                .map(|((name, _), _)| name.clone())
        };
        let knows = |holder: &String| {
            tables.iter().zip(&columns).any(|((name, _), known)| {
                name == holder
                    && known
                        .names
                        .iter()
                        .any(|column| same_column(column, &symbol.name))
            })
        };
        let judged = match holders.as_slice() {
            _ if alias_too => Judged::AliasToo,
            [only] if !knows(only) => Judged::Open(only.clone()),
            [only] => match open(Some(only)) {
                Some(other) => Judged::Open(other),
                None => Judged::Known(only.clone()),
            },
            [] if symbol.targets.is_empty() => Judged::Unsure,
            // Read from no input of this select: one that may have it, an alias of the
            // select, or the query around it.
            [] => match open(None) {
                Some(input) => Judged::Open(input),
                None => continue,
            },
            _ => Judged::Unsure,
        };
        let name = symbol.name.clone();
        let reading = match (view.find_place(render, symbol.at), judged) {
            (Place::Written(at), Judged::Known(table)) => {
                Reading::Known { at, name, table }
            }
            (Place::Written(at), Judged::Unsure) => {
                Reading::Unsure { at, name, holders }
            }
            (Place::Written(at), Judged::Open(input)) => {
                Reading::Open { at, name, input }
            }
            (Place::Written(at), Judged::AliasToo) => Reading::AliasToo { at, name },
            (Place::Jinja(call), _) => Reading::ByJinja { call, name },
            (Place::Nowhere, _) => continue,
        };
        if !readings.iter().any(|known| known.spot() == reading.spot()) {
            readings.push(reading);
        }
    }
    Some(readings)
}

/// What a column reference of the select is, before where it is written is known.
enum Judged {
    Known(String),
    Unsure,
    Open(String),
    AliasToo,
}

/// The columns dbt S2 knows an input to have, and whether it has no others.
struct InputColumns {
    names: Vec<String>,
    complete: bool,
}

impl InputColumns {
    fn unknown() -> InputColumns {
        InputColumns {
            names: Vec::new(),
            complete: false,
        }
    }
}

/// A CTE in a CTE in … is read this deep at most; deeper counts as not known.
const MOST_BLOCK_DEPTH: usize = 32;

fn read_input_columns(
    render: &RenderView,
    catalog: &dyn SchemaLookup,
    source: &s2_lineage::InputSource,
    depth: usize,
) -> InputColumns {
    match source {
        s2_lineage::InputSource::Relation(key) => match catalog.find_relation(key) {
            Some((_, schema)) => InputColumns {
                names: schema
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect(),
                complete: schema.completeness == Completeness::Closed,
            },
            None => InputColumns::unknown(),
        },
        s2_lineage::InputSource::Block(id) if depth < MOST_BLOCK_DEPTH => {
            read_block_columns(render, catalog, *id, depth + 1)
        }
        _ => InputColumns::unknown(),
    }
}

fn read_block_columns(
    render: &RenderView,
    catalog: &dyn SchemaLookup,
    id: s2_lineage::BlockId,
    depth: usize,
) -> InputColumns {
    match render.lineage.shape.block(id) {
        Some(Block::Select(select)) => {
            let mut columns = InputColumns {
                names: Vec::new(),
                complete: true,
            };
            for output in &select.outputs {
                match output {
                    s2_lineage::BlockOutput::Column { name, .. } => {
                        columns.names.push(name.clone())
                    }
                    s2_lineage::BlockOutput::Star { input, .. } => {
                        let read = match select.inputs.get(*input) {
                            Some(input) => read_input_columns(
                                render,
                                catalog,
                                &input.source,
                                depth,
                            ),
                            None => InputColumns::unknown(),
                        };
                        columns.names.extend(read.names);
                        columns.complete &= read.complete;
                    }
                }
            }
            columns
        }
        Some(Block::SetOperation(operation)) => {
            let mut branches = operation.branches.iter();
            let Some(first) = branches.next() else {
                return InputColumns::unknown();
            };
            let mut columns = read_block_columns(render, catalog, *first, depth + 1);
            for branch in branches {
                columns.complete &=
                    read_block_columns(render, catalog, *branch, depth + 1).complete;
            }
            columns
        }
        _ => InputColumns::unknown(),
    }
}

/// The aliases the select list of the select gives its columns.
fn gather_aliases(render: &RenderView, select: TextSpan) -> Vec<String> {
    render
        .syntax
        .items
        .iter()
        .filter(|item| {
            select.contains(item.span)
                && find_select_around(render, item.span.start) == Some(select)
        })
        .filter_map(|item| match &item.shape {
            crate::syntax::ItemShape::Aliased { alias, .. } => render
                .compiled
                .as_str()
                .get(alias.start..alias.end)
                .map(|text| text.trim_matches(['`', '"']).to_string()),
            _ => None,
        })
        .collect()
}

/// The inputs of the select, by the name that qualifies their columns.
fn tables_of(
    render: &RenderView,
    select: TextSpan,
) -> Vec<(String, s2_lineage::InputSource)> {
    for block in &render.lineage.shape.blocks {
        let Block::Select(found) = block else {
            continue;
        };
        let at = s2_sql::locate_span(&render.compiled, found.at);
        let within =
            at.is_some_and(|at| select.start <= at.start && at.end <= select.end);
        let first = at.is_some_and(|at| select.start == at.start);
        if within && first {
            return found
                .inputs
                .iter()
                .map(|input| (input.name.clone(), input.source.clone()))
                .collect();
        }
    }
    Vec::new()
}

/// The tables that have a column of the symbol's name.
fn find_holders(
    render: &RenderView,
    tables: &[(String, s2_lineage::InputSource)],
    symbol: &crate::view::Symbol,
) -> Vec<String> {
    let mut holders = Vec::new();
    for (name, source) in tables {
        let has = symbol.targets.iter().any(|target| match (source, target) {
            (s2_lineage::InputSource::Relation(key), Target::Column(base)) => {
                key.table.eq_ignore_ascii_case(&base.relation.table)
                    && key.database.eq_ignore_ascii_case(&base.relation.database)
                    && same_column(&base.column, &symbol.name)
            }
            (s2_lineage::InputSource::Block(_), Target::Definition(at)) => {
                holds_definition(render, source, *at)
            }
            _ => false,
        });
        if has && !holders.contains(name) {
            holders.push(name.clone());
        }
    }
    holders
}

/// Whether the item or star a symbol reads is written inside the CTE or the derived
/// table the input stands for.
fn holds_definition(
    render: &RenderView,
    source: &s2_lineage::InputSource,
    at: TextSpan,
) -> bool {
    let s2_lineage::InputSource::Block(id) = source else {
        return false;
    };
    let mut blocks = vec![*id];
    while let Some(block) = blocks.pop() {
        match render.lineage.shape.block(block) {
            Some(Block::Select(select)) => {
                for output in &select.outputs {
                    let output_at = match output {
                        s2_lineage::BlockOutput::Column { at, .. }
                        | s2_lineage::BlockOutput::Star { at, .. } => *at,
                    };
                    if s2_sql::locate_span(&render.compiled, output_at) == Some(at) {
                        return true;
                    }
                }
            }
            Some(Block::SetOperation(operation)) => {
                blocks.extend(operation.branches.iter().copied())
            }
            _ => {}
        }
    }
    false
}
