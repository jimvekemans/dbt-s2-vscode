//! Columns and tables a query names: unknown, ambiguous, or a model or a source read by
//! its table name. Nothing is said about what is not known.

use s2_catalog::{Completeness, RelationKey};
use s2_lineage::{
    ColumnLookup, LookupOutcome, QueryLineage, RelationLookup, SymbolKind, SymbolTarget,
};
use s2_sql::{SqlText, TextSpan, find_nearest, locate_span};

use crate::messages::{self, LISTED_COLUMNS, NearKind};
use crate::{Fix, Problem, ProblemCode, Severity, TextKind, World};

/// At most this many "Qualify as" fixes for an ambiguous column.
const MAX_QUALIFY_FIXES: usize = 3;

pub(crate) fn check_names(
    text: &SqlText,
    lineage: &QueryLineage,
    world: &World,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut unknown_names: Vec<String> = Vec::new();
    for lookup in &lineage.column_lookups {
        let Some(at) = locate_span(text, lookup.at) else {
            continue;
        };
        if is_downstream_of_unknown(lookup, &unknown_names) {
            continue;
        }
        let problem = match lookup.outcome {
            LookupOutcome::Unknown => describe_unknown_column(lookup, at),
            LookupOutcome::Ambiguous => describe_ambiguous_column(lookup, at),
        };
        if let Some(mut problem) = problem {
            // Jinja wrote the name: a fix would change text that is not the person's.
            if world.is_produced(at) {
                problem.fixes.clear();
            }
            if problem.code == ProblemCode::UnknownColumn {
                unknown_names.push(lookup.name.to_lowercase());
            }
            problems.push(problem);
        }
    }
    for lookup in &lineage.relation_lookups {
        let Some(at) = locate_span(text, lookup.at) else {
            continue;
        };
        if !world.is_produced(at) {
            problems.extend(describe_unknown_table(lookup, at, world));
        }
    }
    if let TextKind::Model { relation } = &world.kind {
        problems.extend(check_hand_written_tables(text, lineage, world, relation));
    }
    problems
}

/// An input that returns a column named after an unknown one reported before
/// (`select amont` makes a column `amont`) says nothing certain about its columns.
/// Lookups come in the order they are traced: a CTE before its readers.
fn is_downstream_of_unknown(lookup: &ColumnLookup, unknown_names: &[String]) -> bool {
    lookup.inputs.iter().any(|input| {
        input
            .columns
            .iter()
            .any(|column| unknown_names.contains(&column.to_lowercase()))
    })
}

fn problem(
    code: ProblemCode,
    message: String,
    at: TextSpan,
    fixes: Vec<Fix>,
) -> Problem {
    Problem {
        code,
        severity: code.severity(),
        message,
        at,
        related: Vec::new(),
        fixes,
    }
}

fn change_to(at: TextSpan, title: String, with: String) -> Fix {
    Fix {
        title,
        replace: at,
        with,
    }
}

/// Only when every input it could come from has all its columns known.
fn describe_unknown_column(lookup: &ColumnLookup, at: TextSpan) -> Option<Problem> {
    let all_known = !lookup.inputs.is_empty()
        && lookup
            .inputs
            .iter()
            .all(|input| input.completeness == Completeness::Closed);
    if !all_known {
        return None;
    }
    let name = &lookup.name;
    let columns: Vec<String> = lookup
        .inputs
        .iter()
        .flat_map(|input| input.columns.iter().cloned())
        .collect();
    let near = find_nearest(name, &columns);
    let holders: Vec<&str> = match near {
        Some(near) => lookup
            .inputs
            .iter()
            .filter(|input| input.columns.iter().any(|column| column == near))
            .map(|input| input.name.as_str())
            .collect(),
        None => Vec::new(),
    };
    let fixes: Vec<Fix> = match (near, holders.len()) {
        (Some(near), 1) => {
            vec![change_to(at, messages::change_to(near), near.to_string())]
        }
        _ => Vec::new(),
    };
    let message = match (lookup.qualifier.as_deref(), lookup.inputs.as_slice()) {
        (qualifier, [input]) => {
            let name_of_input = qualifier.unwrap_or(&input.name);
            let first = messages::input_has_no_column(name_of_input, name);
            match near {
                Some(near) => first + &messages::did_you_mean(near),
                None if input.columns.len() <= LISTED_COLUMNS => {
                    let listed: Vec<&str> =
                        input.columns.iter().map(String::as_str).collect();
                    first + &messages::its_columns(&listed)
                }
                None => first,
            }
        }
        _ => {
            let first = messages::no_input_has_column(name);
            match near {
                Some(near) => first + &messages::did_you_mean_from(near, &holders),
                None => first,
            }
        }
    };
    Some(problem(ProblemCode::UnknownColumn, message, at, fixes))
}

fn describe_ambiguous_column(lookup: &ColumnLookup, at: TextSpan) -> Option<Problem> {
    let holders: Vec<&str> = lookup
        .inputs
        .iter()
        .map(|input| input.name.as_str())
        .collect();
    if holders.len() < 2 {
        return None;
    }
    let name = &lookup.name;
    let fixes = holders
        .iter()
        .filter(|holder| !holder.is_empty())
        .take(MAX_QUALIFY_FIXES)
        .map(|holder| {
            let qualified = format!("{holder}.{name}");
            change_to(at, messages::qualify_as(&qualified), qualified)
        })
        .collect();
    let message = messages::ambiguous_column(name, &holders);
    Some(problem(ProblemCode::AmbiguousColumn, message, at, fixes))
}

fn same_relation(left: &RelationKey, right: &RelationKey) -> bool {
    left.database.eq_ignore_ascii_case(&right.database)
        && left.table.eq_ignore_ascii_case(&right.table)
}

/// The key a written name stands for, as the resolver reads it.
fn standardize_written(written: &str, world: &World) -> RelationKey {
    match written.split_once('.') {
        Some((database, table)) => RelationKey::new(database, table),
        None => RelationKey::new(&world.default_database.0, written),
    }
}

/// A name the project knows nothing about; a model or source name is left to
/// `not-a-ref`.
fn describe_unknown_table(
    lookup: &RelationLookup,
    at: TextSpan,
    world: &World,
) -> Option<Problem> {
    let written = &lookup.written;
    let key = standardize_written(written, world);
    let declared = world
        .models
        .iter()
        .any(|model| same_relation(&model.relation, &key))
        || world
            .sources
            .iter()
            .any(|source| same_relation(&source.relation, &key));
    if declared {
        return None;
    }
    match find_near_relation(lookup, world) {
        Some((kind, near, replacement)) => {
            let message = messages::unknown_table_near(written, kind, &near);
            let title = messages::change_to(&replacement);
            let fixes = vec![change_to(at, title, replacement)];
            Some(problem(ProblemCode::UnknownTable, message, at, fixes))
        }
        None if world.kind == TextKind::Scratch => None,
        None => Some(Problem {
            severity: Severity::Hint,
            ..problem(
                ProblemCode::UnknownTable,
                messages::unknown_table(written),
                at,
                Vec::new(),
            )
        }),
    }
}

/// A CTE in sight first, then a model, then a source: its kind, its name, and what
/// to write instead.
fn find_near_relation(
    lookup: &RelationLookup,
    world: &World,
) -> Option<(NearKind, String, String)> {
    let written = &lookup.written;
    let table = written.rsplit('.').next().unwrap_or(written);
    if !written.contains('.')
        && let Some(cte) = find_nearest(written, &lookup.visible_ctes)
    {
        return Some((NearKind::Cte, cte.to_string(), cte.to_string()));
    }
    let models: Vec<String> = world
        .models
        .iter()
        .map(|model| model.name.clone())
        .collect();
    if let Some(model) = find_nearest(table, &models) {
        return Some((
            NearKind::Model,
            model.to_string(),
            messages::ref_call(model),
        ));
    }
    let sources: Vec<String> = world
        .sources
        .iter()
        .map(|source| format!("{}.{}", source.source, source.table))
        .collect();
    let relations: Vec<String> = world
        .sources
        .iter()
        .map(|source| format!("{}.{}", source.relation.database, source.relation.table))
        .collect();
    let position = find_nearest(written, &sources)
        .and_then(|near| sources.iter().position(|name| name == near))
        .or_else(|| {
            find_nearest(written, &relations)
                .and_then(|near| relations.iter().position(|name| name == near))
        })?;
    let source = &world.sources[position];
    Some((
        NearKind::Source,
        sources[position].clone(),
        messages::source_call(&source.source, &source.table),
    ))
}

/// A model or a source table of the project read by its table name, written by hand.
fn check_hand_written_tables(
    text: &SqlText,
    lineage: &QueryLineage,
    world: &World,
    own: &RelationKey,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    for symbol in &lineage.symbols {
        if symbol.kind != SymbolKind::Relation {
            continue;
        }
        let Some(SymbolTarget::Relation(key)) = symbol.targets.first() else {
            continue;
        };
        let Some(at) = locate_span(text, symbol.at) else {
            continue;
        };
        if world.is_produced(at) || same_relation(key, own) {
            continue;
        }
        let written = text.slice(at);
        problems.extend(
            describe_not_a_ref(world, key, written, at)
                .or_else(|| describe_not_a_source(world, key, written, at)),
        );
    }
    problems
}

fn describe_not_a_ref(
    world: &World,
    key: &RelationKey,
    written: &str,
    at: TextSpan,
) -> Option<Problem> {
    let model = world
        .models
        .iter()
        .find(|model| same_relation(&model.relation, key))?;
    let message = messages::not_a_ref(written, &model.name);
    let fix = change_to(
        at,
        messages::WRAP_IN_REF.to_string(),
        messages::ref_call(&model.name),
    );
    Some(problem(ProblemCode::NotARef, message, at, vec![fix]))
}

fn describe_not_a_source(
    world: &World,
    key: &RelationKey,
    written: &str,
    at: TextSpan,
) -> Option<Problem> {
    let source = world
        .sources
        .iter()
        .find(|source| same_relation(&source.relation, key))?;
    let message = messages::not_a_source(written, &source.source, &source.table);
    let fix = change_to(
        at,
        messages::WRAP_IN_SOURCE.to_string(),
        messages::source_call(&source.source, &source.table),
    );
    Some(problem(ProblemCode::NotASource, message, at, vec![fix]))
}
