//! The card beside the list: what the item under the selection is.

use s2_lineage::{BaseColumn, Transform, VisibleColumn};

use crate::jinja::{describe_home, write_macro_signature};
use crate::words;
use crate::world::DeclaredColumns;
use crate::{Candidate, Subject, World};

/// Column names shown on a card before the rest is counted.
const SHOWN_COLUMNS: usize = 12;

/// A copy of a copy is followed this far.
const MAX_COPY_STEPS: usize = 8;

pub(crate) fn describe_subject(candidate: &Candidate, world: &World) -> String {
    match &candidate.subject {
        Subject::Model { name } => describe_model(name, world),
        Subject::Column { input, column } => describe_column(input, column, world),
        Subject::Cte { name, columns } => {
            let names: Vec<&str> =
                columns.iter().map(|column| column.name.as_str()).collect();
            format!("{name} · CTE\n{}", list_columns(&names))
        }
        Subject::Source { source, table } => describe_source(source, table, world),
        Subject::SourceName { source } => {
            let tables: Vec<&str> = world
                .sources
                .iter()
                .filter(|known| known.source == *source)
                .map(|known| known.table.as_str())
                .collect();
            format!("{source} · source\n{}", tables.join(", "))
        }
        Subject::Function { name } => {
            let catalogue = world.functions;
            [
                Some(catalogue.describe_signature(name)),
                catalogue.describe_purpose(name),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")
        }
        Subject::Macro { name } => {
            let Some(info) = world.macros.iter().find(|info| info.name == *name) else {
                return String::new();
            };
            [
                Some(write_macro_signature(info)),
                info.comment.clone(),
                Some(describe_home(&info.home).to_string()),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")
        }
        Subject::Setting { key } => format!("{key} · {}", candidate.grey),
        Subject::Variable { name } => format!("{name} = {}", candidate.grey),
        Subject::Plain => String::new(),
    }
}

fn list_columns(names: &[&str]) -> String {
    if names.is_empty() {
        return "Its columns are not known yet.".to_string();
    }
    let shown = names[..names.len().min(SHOWN_COLUMNS)].join(", ");
    let rest = names.len().saturating_sub(SHOWN_COLUMNS);
    match rest {
        0 => format!("{}: {shown}", words::count_columns(names.len())),
        rest => format!(
            "{}: {shown} and {rest} more",
            words::count_columns(names.len())
        ),
    }
}

fn describe_model(name: &str, world: &World) -> String {
    let Some(model) = world.find_model(name) else {
        return String::new();
    };
    let names: Vec<&str> = model
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    format!(
        "{} · {}\n{}\n{}\n{}",
        model.name,
        model.materialized,
        model.file,
        list_columns(&names),
        words::describe_readers(world.usage.count_readers(&model.relation))
    )
}

fn describe_source(source: &str, table: &str, world: &World) -> String {
    let Some(known) = world
        .sources
        .iter()
        .find(|known| known.source == source && known.table == table)
    else {
        return String::new();
    };
    let columns = match &known.columns {
        DeclaredColumns::Declared(columns) => {
            let names: Vec<&str> = columns.iter().map(String::as_str).collect();
            list_columns(&names)
        }
        DeclaredColumns::NotDeclared => "Its columns are not declared.".to_string(),
    };
    format!(
        "{source}.{table} · source\n{}.{}\n{columns}\n{}",
        known.relation.database,
        known.relation.table,
        words::describe_readers(world.usage.count_readers(&known.relation))
    )
}

/// The column, then where its value comes from, one copy at a time.
fn describe_column(input: &str, column: &VisibleColumn, world: &World) -> String {
    let title = match &column.data_type {
        Some(data_type) => format!("{input}.{} · {data_type}", column.name),
        None => format!("{input}.{}", column.name),
    };
    let mut lines = vec![title];
    match (column.transform, column.from.as_slice()) {
        (Transform::Copied | Transform::Renamed, [only]) => {
            let mut steps = vec![only.clone()];
            while steps.len() < MAX_COPY_STEPS
                && let Some(next) = find_copied(steps.last().unwrap_or(only), world)
            {
                steps.push(next);
            }
            for (index, step) in steps.iter().enumerate() {
                let lead = match index {
                    0 => "Copied from",
                    _ => "which copies",
                };
                let end = match index + 1 == steps.len() {
                    true => ".",
                    false => ",",
                };
                lines.push(format!("{lead} {}{end}", name_column(step, world)));
            }
        }
        (Transform::Constant, _) => lines.push("A constant.".to_string()),
        (_, []) => {}
        (transform, from) => {
            let named: Vec<String> =
                from.iter().map(|base| name_column(base, world)).collect();
            let lead = match transform {
                Transform::Aggregated => "Aggregated from",
                Transform::Windowed => "A window over",
                Transform::Cast => "Converted from",
                _ => "Computed from",
            };
            lines.push(format!("{lead} {}.", named.join(", ")));
        }
    }
    lines.join("\n")
}

/// What a model's column copies, when the world says it copies one.
fn find_copied(column: &BaseColumn, world: &World) -> Option<BaseColumn> {
    let model = world.find_model_of(&column.relation)?;
    model
        .columns
        .iter()
        .find(|known| known.name.eq_ignore_ascii_case(&column.column))?
        .copies
        .clone()
}

fn name_column(column: &BaseColumn, world: &World) -> String {
    if let Some(model) = world.find_model_of(&column.relation) {
        return format!("{}.{} (model)", model.name, column.column);
    }
    if let Some(source) = world.find_source_of(&column.relation) {
        return format!(
            "{}.{}.{} (source)",
            source.source, source.table, column.column
        );
    }
    format!(
        "{}.{}.{} (table)",
        column.relation.database, column.relation.table, column.column
    )
}
