//! The typed builders: every statement besides a guarded SELECT that may be sent.

use std::collections::BTreeMap;

use s2_catalog::RelationKey;

use crate::guard::{NotReadOnly, ReadOnlySql, RefusalReason};

/// Names per `lower(table_name) in (…)` list: cheap and stable on a cold plan cache.
pub const MAX_NAMES_PER_STATEMENT: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    /// A guarded SELECT.
    Select,
    Explain,
    Profile,
    ShowProfile,
    ListColumns,
    ListTables,
    Identify,
    ReadingCheck,
    SessionDetails,
}

impl StatementKind {
    pub fn name(self) -> &'static str {
        match self {
            StatementKind::Select => "select",
            StatementKind::Explain => "explain",
            StatementKind::Profile => "profile",
            StatementKind::ShowProfile => "show profile",
            StatementKind::ListColumns => "list columns",
            StatementKind::ListTables => "list tables",
            StatementKind::Identify => "identify",
            StatementKind::ReadingCheck => "reading check",
            StatementKind::SessionDetails => "session details",
        }
    }
}

/// `explain json <select>`; refuses anything but a guarded SELECT.
pub fn explain_statement(statement: &ReadOnlySql) -> Result<ReadOnlySql, NotReadOnly> {
    let select = require_select(statement)?;
    Ok(ReadOnlySql::new(
        format!("explain json {select}"),
        StatementKind::Explain,
    ))
}

/// `profile <select>`; run [`show_profile_statement`] next on the same channel.
pub fn profile_statement(statement: &ReadOnlySql) -> Result<ReadOnlySql, NotReadOnly> {
    let select = require_select(statement)?;
    Ok(ReadOnlySql::new(
        format!("profile {select}"),
        StatementKind::Profile,
    ))
}

pub fn show_profile_statement() -> ReadOnlySql {
    ReadOnlySql::new("show profile json".to_string(), StatementKind::ShowProfile)
}

/// Columns of the relations, one statement per database and 500 names. The database
/// is compared as written, the table without case: [`prepare_name_lists`].
pub fn list_columns_statement(relations: &[RelationKey]) -> Vec<ReadOnlySql> {
    prepare_name_lists(relations)
        .into_iter()
        .map(|(database, names)| {
            let text = format!(
                "select table_schema, table_name, column_name, ordinal_position, \
                 column_type, is_nullable\n\
                 from information_schema.columns\n\
                 where table_schema = {} and lower(table_name) in ({})\n\
                 order by table_schema, table_name, ordinal_position",
                quote_text(&database),
                names
            );
            ReadOnlySql::new(text, StatementKind::ListColumns)
        })
        .collect()
}

/// Which of the relations exist, one statement per database and 500 names; compared
/// as in [`list_columns_statement`].
pub fn list_tables_statement(relations: &[RelationKey]) -> Vec<ReadOnlySql> {
    prepare_name_lists(relations)
        .into_iter()
        .map(|(database, names)| {
            let text = format!(
                "select table_schema, table_name, table_type\n\
                 from information_schema.tables\n\
                 where table_schema = {} and lower(table_name) in ({})",
                quote_text(&database),
                names
            );
            ReadOnlySql::new(text, StatementKind::ListTables)
        })
        .collect()
}

/// Sent on every new session: who we are, the engine, its string rules and how it
/// converts values.
pub fn identify_statement() -> ReadOnlySql {
    ReadOnlySql::new(
        "select current_user(), @@memsql_version, @@sql_mode, \
         @@data_conversion_compatibility_level"
            .to_string(),
        StatementKind::Identify,
    )
}

/// Each comment and quoting rule the guard's reader relies on, once; sent on every
/// new session, after identify. The line breaks and the tab after the second `--`
/// are part of it. [`crate::check_reading_answer`] reads the answer.
pub fn reading_check_statement() -> ReadOnlySql {
    ReadOnlySql::new(READING_CHECK.to_string(), StatementKind::ReadingCheck)
}

pub(crate) const READING_CHECK: &str = "select 5 -- 7\n as dash_comment, 5 --\t7\n as \
     tab_comment, 5 # 7\n as hash_comment, 5 /*/ 7 */ as block_comment, 'a''b\\'c' as \
     single_quotes, \"a\"\"b\\\"c\" as double_quotes, 1 as `a``b\\`";

/// What a colleague needs to find the session on the server.
pub fn session_details_statement() -> ReadOnlySql {
    ReadOnlySql::new(
        "select connection_id(), aggregator_id(), @@session.time_zone".to_string(),
        StatementKind::SessionDetails,
    )
}

fn require_select(statement: &ReadOnlySql) -> Result<&str, NotReadOnly> {
    match statement.kind() {
        StatementKind::Select => Ok(statement.as_str()),
        other => Err(RefusalReason::NotAQuery {
            keyword: other.name().to_uppercase(),
        }
        .into()),
    }
}

/// Per database, in name order without repeats: quoted name lists of at most 500.
/// The server compares database names exactly, as it reads them in a statement
/// (`information_schema` in any case); table names are lowercased, because the
/// engine's own tables are listed in uppercase and a server may ignore their case.
fn prepare_name_lists(relations: &[RelationKey]) -> Vec<(String, String)> {
    let mut by_database: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for relation in relations {
        by_database
            .entry(standardize_database_name(&relation.database))
            .or_default()
            .push(relation.table.to_lowercase());
    }
    let mut lists = Vec::new();
    for (database, mut tables) in by_database {
        tables.sort_unstable();
        tables.dedup();
        for chunk in tables.chunks(MAX_NAMES_PER_STATEMENT) {
            let quoted: Vec<String> =
                chunk.iter().map(|table| quote_text(table)).collect();
            lists.push((database.clone(), quoted.join(", ")));
        }
    }
    lists
}

/// `information_schema` is read in any case and listed in lowercase.
pub fn standardize_database_name(database: &str) -> String {
    match database.eq_ignore_ascii_case("information_schema") {
        true => "information_schema".to_string(),
        false => database.to_string(),
    }
}

/// A string literal under the session's checked string rules (no `ANSI_QUOTES`, no
/// `NO_BACKSLASH_ESCAPES`).
fn quote_text(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('\'', "\\'");
    format!("'{escaped}'")
}
