//! `dbt-s2 corpus --shadow-ddl <dir>`: the DDL of a schema-only copy of the project,
//! in the folder format `server/scripts/shadow.sh up` checks and applies. Nothing
//! here connects; nothing of the project is printed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use s2_graph::IndexedProject;
use s2_project::{Materialization, NodeKind, ProjectNode, RenderVariant};
use s2_sql::locate_tokens;
use s2_sql::sqlparser::tokenizer::Token;
use s2_warehouse::prepare_read_only_statement;

use crate::guard_report::split_off_header_statements;

pub const DELIMITER: &str = "//s2-shadow//";
const NO_COLUMNS: &str = "s2_shadow_no_columns";
const SNAPSHOT_COLUMNS: [&str; 4] = [
    "dbt_scd_id",
    "dbt_updated_at",
    "dbt_valid_from",
    "dbt_valid_to",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ShadowCounts {
    pub databases: usize,
    pub source_tables: usize,
    pub seed_tables: usize,
    pub models_with_engine_statement: usize,
    pub models_fallback_only: usize,
    pub snapshots: usize,
    /// By reason.
    pub skipped: BTreeMap<&'static str, usize>,
}

/// A column with the type to create it with.
struct ShadowColumn {
    name: String,
    data_type: String,
}

/// Writes `databases.txt`, `sources.sql` and `models.sql` into `dir`.
pub fn write_shadow_ddl(
    project: &IndexedProject,
    dir: &Path,
) -> std::io::Result<ShadowCounts> {
    let mut counts = ShadowCounts::default();
    let mut databases = BTreeSet::new();
    let sources = prepare_sources(project, &mut counts, &mut databases);
    let models = prepare_models(project, &mut counts, &mut databases);
    counts.databases = databases.len();
    let names: Vec<String> = databases.into_iter().collect();
    for (file, text) in [("sources.sql", &sources), ("models.sql", &models)] {
        let (_, bad) = check_shadow_file(&names, text);
        if bad > 0 {
            return Err(std::io::Error::other(format!(
                "{file} would hold {bad} statements shadow.sh refuses; nothing was written"
            )));
        }
    }
    std::fs::create_dir_all(dir)?;
    let mut listed = names.join("\n");
    listed.push('\n');
    std::fs::write(dir.join("databases.txt"), listed)?;
    std::fs::write(dir.join("sources.sql"), sources)?;
    std::fs::write(dir.join("models.sql"), models)?;
    Ok(counts)
}

pub fn render_shadow_counts(counts: &ShadowCounts) -> String {
    let mut text = format!(
        "Shadow DDL: {} databases, {} source tables, {} seed tables, {} models with an \
         engine statement, {} models with inferred columns only, {} snapshots\n",
        counts.databases,
        counts.source_tables,
        counts.seed_tables,
        counts.models_with_engine_statement,
        counts.models_fallback_only,
        counts.snapshots
    );
    for (reason, count) in &counts.skipped {
        text.push_str(&format!("   skipped, {reason:<38} {count:>7}\n"));
    }
    text
}

/// Declared columns (declared type, else `text`) plus the columns models read that
/// YAML lacks; then the same table with every column `text`.
fn prepare_sources(
    project: &IndexedProject,
    counts: &mut ShadowCounts,
    databases: &mut BTreeSet<String>,
) -> String {
    let missing: BTreeMap<_, _> = project
        .summarize_coverage()
        .partial_sources
        .into_iter()
        .map(|partial| (partial.node, partial.missing_columns))
        .collect();
    let mut text = format!("delimiter {DELIMITER}\n");
    let tables = project
        .snapshot
        .enabled_nodes()
        .filter(|node| matches!(node.kind, NodeKind::Source | NodeKind::Seed));
    for node in tables {
        let Some(table) = name_table(node, counts) else {
            continue;
        };
        let mut columns = gather_declared_columns(node);
        for name in missing.get(&node.id).into_iter().flatten() {
            push_column(&mut columns, name, None);
        }
        let as_text = to_text_columns(&columns);
        let comment = "comment 's2-shadow source'";
        push_statement(&mut text, &create_table(&table, &columns, comment));
        push_statement(&mut text, &create_table(&table, &as_text, comment));
        databases.insert(node.relation.database.clone());
        match node.kind {
            NodeKind::Seed => counts.seed_tables += 1,
            _ => counts.source_tables += 1,
        }
    }
    text
}

/// In dependency order: the engine's own types through `create table … as select`
/// when the SQL passes the guard, then always the inferred columns as `text`.
fn prepare_models(
    project: &IndexedProject,
    counts: &mut ShadowCounts,
    databases: &mut BTreeSet<String>,
) -> String {
    let mut text = format!("delimiter {DELIMITER}\n");
    for lineage in project.lineage.nodes() {
        let Some(node) = project.snapshot.nodes.get(&lineage.summary.id) else {
            continue;
        };
        if !node.config.enabled
            || !matches!(node.kind, NodeKind::Model | NodeKind::Snapshot)
        {
            continue;
        }
        if node.config.materialization == Materialization::Ephemeral {
            *counts.skipped.entry("ephemeral").or_default() += 1;
            continue;
        }
        let mut columns: Vec<ShadowColumn> = Vec::new();
        for column in &lineage.columns {
            push_column(&mut columns, &column.name, None);
        }
        if node.kind == NodeKind::Snapshot {
            if columns.is_empty() {
                *counts
                    .skipped
                    .entry("snapshot without known columns")
                    .or_default() += 1;
                continue;
            }
            for name in SNAPSHOT_COLUMNS {
                push_column(&mut columns, name, None);
            }
        }
        let Some(table) = name_table(node, counts) else {
            continue;
        };
        let engine = match node.kind {
            NodeKind::Model => prepare_engine_statement(node, &table),
            _ => None,
        };
        match (&engine, node.kind) {
            (_, NodeKind::Snapshot) => counts.snapshots += 1,
            (Some(_), _) => counts.models_with_engine_statement += 1,
            (None, _) => counts.models_fallback_only += 1,
        }
        if let Some(statement) = engine {
            push_statement(&mut text, &statement);
        }
        let fallback = create_table(&table, &columns, "comment 's2-shadow inferred'");
        push_statement(&mut text, &fallback);
        databases.insert(node.relation.database.clone());
    }
    text
}

/// The full-refresh render where there is one: what a first build runs.
fn prepare_engine_statement(node: &ProjectNode, table: &str) -> Option<String> {
    let render = node
        .find_render(RenderVariant::FullRefresh)
        .or_else(|| node.find_render(RenderVariant::Normal))?;
    let (statement, _) = split_off_header_statements(&render.sql);
    let guarded = prepare_read_only_statement(statement).ok()?;
    let sql = guarded.as_str();
    if !is_safe_for_the_client(sql) {
        return None;
    }
    Some(format!(
        "create table if not exists {table} as select * from (\n{sql}\n) s limit 0"
    ))
}

/// The container's client reads its own commands in the text: a line with the
/// delimiter or starting with `delimiter`, and a backslash outside a quoted string.
fn is_safe_for_the_client(sql: &str) -> bool {
    if sql.contains(DELIMITER)
        || sql
            .lines()
            .any(|line| line.trim_start().to_lowercase().starts_with("delimiter"))
    {
        return false;
    }
    if !sql.contains('\\') {
        return true;
    }
    let Some(tokens) = locate_tokens(sql) else {
        return false;
    };
    tokens.iter().all(|located| {
        let holds_backslash = sql[located.span.start..located.span.end].contains('\\');
        let quoted = match &located.token {
            Token::SingleQuotedString(_) | Token::DoubleQuotedString(_) => true,
            Token::Word(word) => word.quote_style.is_some(),
            _ => false,
        };
        !holds_backslash || quoted
    })
}

/// Their tables exist on every server, and `shadow.sh` never touches them.
fn is_engine_database(database: &str) -> bool {
    ["information_schema", "memsql", "cluster"]
        .contains(&database.to_lowercase().as_str())
}

/// `` `db`.`table` ``, or `None` (counted) when the table is the engine's own or a
/// name would not be read back as is.
fn name_table(node: &ProjectNode, counts: &mut ShadowCounts) -> Option<String> {
    let database = &node.relation.database;
    let table = &node.relation.table;
    if is_engine_database(database) {
        *counts
            .skipped
            .entry("in a database of SingleStore itself")
            .or_default() += 1;
        return None;
    }
    let plain_database = !database.is_empty()
        && database
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    let clean_table = !table.is_empty()
        && !table
            .chars()
            .any(|character| character == '`' || character.is_control());
    match plain_database && clean_table {
        true => Some(format!("`{database}`.`{table}`")),
        false => {
            *counts.skipped.entry("name not plain").or_default() += 1;
            None
        }
    }
}

fn gather_declared_columns(node: &ProjectNode) -> Vec<ShadowColumn> {
    let declared_type = |name: &str| {
        node.declared_columns
            .iter()
            .find(|declared| declared.name.eq_ignore_ascii_case(name))
            .and_then(|declared| declared.data_type.clone())
    };
    let mut columns = Vec::new();
    match &node.csv_header {
        Some(header) => {
            for name in header {
                push_column(&mut columns, name, declared_type(name).as_deref());
            }
        }
        None => {
            for declared in &node.declared_columns {
                push_column(
                    &mut columns,
                    &declared.name,
                    declared.data_type.as_deref(),
                );
            }
        }
    }
    columns
}

/// Once per name; a name with a control character or a type that is not a plain
/// type name falls back (the name is dropped, the type becomes `text`).
fn push_column(columns: &mut Vec<ShadowColumn>, name: &str, data_type: Option<&str>) {
    if name.is_empty() || name.chars().any(char::is_control) {
        return;
    }
    if columns
        .iter()
        .any(|known| known.name.eq_ignore_ascii_case(name))
    {
        return;
    }
    let plain_type = data_type.filter(|data_type| {
        !data_type.trim().is_empty()
            && data_type.len() <= 64
            && data_type.chars().all(|character| {
                character.is_ascii_alphanumeric() || " _(),".contains(character)
            })
    });
    columns.push(ShadowColumn {
        name: name.to_string(),
        data_type: plain_type.unwrap_or("text").trim().to_string(),
    });
}

fn to_text_columns(columns: &[ShadowColumn]) -> Vec<ShadowColumn> {
    columns
        .iter()
        .map(|column| ShadowColumn {
            name: column.name.clone(),
            data_type: "text".to_string(),
        })
        .collect()
}

fn create_table(table: &str, columns: &[ShadowColumn], comment: &str) -> String {
    let listed: Vec<String> = match columns.is_empty() {
        true => vec![format!("`{NO_COLUMNS}` text")],
        false => columns
            .iter()
            .map(|column| {
                format!("`{}` {}", column.name.replace('`', "``"), column.data_type)
            })
            .collect(),
    };
    format!(
        "create table if not exists {table} ({}) {comment}",
        listed.join(", ")
    )
}

fn push_statement(text: &mut String, statement: &str) {
    text.push_str(statement);
    text.push('\n');
    text.push_str(DELIMITER);
    text.push('\n');
}

/// `shadow.sh`'s `check_statements`: statements, and how many do not start with
/// ``create table if not exists `<listed database>`.`<table>` ``.
pub fn check_shadow_file(databases: &[String], text: &str) -> (usize, usize) {
    let mut lines = text.lines();
    if lines.next() != Some(&format!("delimiter {DELIMITER}")) {
        return (0, 1);
    }
    let (mut statements, mut bad, mut expect) = (0, 0, true);
    for line in lines {
        if line == DELIMITER {
            expect = true;
            statements += 1;
            continue;
        }
        if expect && line.trim().is_empty() {
            continue;
        }
        if expect {
            bad += usize::from(!starts_with_listed_table(databases, line));
            expect = false;
        }
    }
    (statements, bad)
}

fn starts_with_listed_table(databases: &[String], line: &str) -> bool {
    let lowered = line.to_lowercase();
    let Some(rest) = lowered.strip_prefix("create table if not exists `") else {
        return false;
    };
    databases.iter().any(|database| {
        let Some(rest) = rest.strip_prefix(&format!("{}`.`", database.to_lowercase()))
        else {
            return false;
        };
        let table_end = rest.find('`');
        table_end.is_some_and(|end| end > 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_refuses_what_shadow_sh_refuses() {
        let databases = vec!["shop".to_string()];
        let good = format!(
            "delimiter {DELIMITER}\ncreate table if not exists `shop`.`t` (`a` text)\n\
             {DELIMITER}\n\ncreate table if not exists `SHOP`.`u` as select * from (\n\
             select 1\n) s limit 0\n{DELIMITER}\n"
        );
        assert_eq!(check_shadow_file(&databases, &good), (2, 0));
        let bad = format!(
            "delimiter {DELIMITER}\ndrop database shop\n{DELIMITER}\n\
             create table if not exists `other`.`t` (a text)\n{DELIMITER}\n"
        );
        assert_eq!(check_shadow_file(&databases, &bad), (2, 2));
        assert_eq!(check_shadow_file(&databases, "create table x"), (0, 1));
    }

    #[test]
    fn column_types_and_names_cannot_carry_statements() {
        let mut columns = Vec::new();
        push_column(&mut columns, "a", Some("decimal(18, 2)"));
        push_column(&mut columns, "b", Some("int); drop table x; --"));
        push_column(&mut columns, "c`d", None);
        push_column(&mut columns, "A", Some("int"));
        push_column(&mut columns, "e\nf", None);
        assert_eq!(
            create_table("`db`.`t`", &columns, "comment 's2-shadow source'"),
            "create table if not exists `db`.`t` (`a` decimal(18, 2), `b` text, \
             `c``d` text) comment 's2-shadow source'"
        );
        assert_eq!(
            create_table("`db`.`t`", &[], "comment 's2-shadow inferred'"),
            "create table if not exists `db`.`t` (`s2_shadow_no_columns` text) comment \
             's2-shadow inferred'"
        );
    }

    #[test]
    fn tables_of_the_engine_itself_are_left_out() {
        assert!(is_engine_database("information_schema"));
        assert!(is_engine_database("INFORMATION_SCHEMA"));
        assert!(is_engine_database("memsql"));
        assert!(is_engine_database("cluster"));
        assert!(!is_engine_database("shop"));
    }

    #[test]
    fn client_commands_keep_a_statement_out() {
        assert!(is_safe_for_the_client("select 'a\\'b' as x"));
        assert!(!is_safe_for_the_client("select 1 \\g"));
        assert!(!is_safe_for_the_client("select 1 -- \\q\n"));
        assert!(!is_safe_for_the_client("select 1\ndelimiter ;"));
        assert!(!is_safe_for_the_client("select '//s2-shadow//'"));
    }
}
