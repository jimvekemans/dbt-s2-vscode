//! Put the table name before the column names of a select that reads several tables.

use std::path::Path;

use s2_lineage::{Block, SymbolKind};
use s2_sql::TextSpan;

use crate::World;
use crate::changes::{ChangeSet, Edit, Proof};
use crate::column::{Ambiguity, find_error_line};
use crate::names::same_column;
use crate::refusal::Refusal;
use crate::star::{nothing, prove};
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
    let edits = find_unqualified(&view, offset)?;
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

fn find_unqualified(view: &ModelView, offset: usize) -> Result<Vec<Edit>, Refusal> {
    for render in &view.renders {
        for copy in render.gather_compiled_copies(TextSpan::new(offset, offset)) {
            let Some(select) = find_select_around(render, copy.start) else {
                continue;
            };
            return find_in_select(view, render, select);
        }
    }
    Err(nothing("There is no select here."))
}

fn find_select_around(render: &RenderView, at: usize) -> Option<TextSpan> {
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
    select: TextSpan,
) -> Result<Vec<Edit>, Refusal> {
    let tables = tables_of(render, select);
    if tables.len() < 2 {
        return Err(nothing(
            "This select reads one table: its columns need no table name.",
        ));
    }
    let mut edits = Vec::new();
    for symbol in &render.symbols {
        let inside = select.contains(symbol.at)
            && find_select_around(render, symbol.at.start) == Some(select);
        if !inside || symbol.kind != SymbolKind::Column {
            continue;
        }
        let before = render.compiled.as_str()[..symbol.at.start].trim_end();
        if before.ends_with('.')
            || render
                .syntax
                .usings
                .iter()
                .any(|using| using.at == symbol.at)
        {
            continue;
        }
        let Some(table) = find_table_with(render, &tables, symbol) else {
            continue;
        };
        let Place::Written(at) = view.find_place(render, symbol.at) else {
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

/// The one table that has a column of the symbol's name.
fn find_table_with(
    render: &RenderView,
    tables: &[(String, s2_lineage::InputSource)],
    symbol: &crate::view::Symbol,
) -> Option<String> {
    let mut holders = Vec::new();
    for (name, source) in tables {
        let has = match (source, symbol.targets.as_slice()) {
            (s2_lineage::InputSource::Relation(key), [Target::Column(base)]) => {
                key.table.eq_ignore_ascii_case(&base.relation.table)
                    && key.database.eq_ignore_ascii_case(&base.relation.database)
                    && same_column(&base.column, &symbol.name)
            }
            (s2_lineage::InputSource::Block(_), [Target::Definition(at)]) => {
                holds_definition(render, source, *at)
            }
            _ => false,
        };
        if has {
            holders.push(name.clone());
        }
    }
    match holders.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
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
