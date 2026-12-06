//! Tiny hand-built projects, compiled SQL written in the test, traced for real.

mod allow;
mod chunks;
mod columns;
mod goldens;
mod locate;
mod settings;
mod shard;
mod speed;
mod yaml;

use std::path::PathBuf;

use s2_catalog::{DatabaseName, RelationKey};
use s2_graph::build_project_lineage;
use s2_project::{
    CompiledRender, DeclaredColumn, Materialization, NodeConfig, NodeId, NodeKind,
    ProjectNode, ProjectSnapshot, RenderVariant, SourceColumns,
    gather_declared_schemas,
};

use crate::*;

/// `(k is null or crc32(k) % 4 = 0) /* dbt_chunk: k */`, as `get_chunk_filter` writes it.
pub(crate) fn tag(column: &str) -> String {
    format!("({column} is null or crc32({column}) % 4 = 0) /* dbt_chunk: {column} */")
}

pub(crate) fn chunk_where(column: &str) -> String {
    format!("where {}", tag(column))
}

/// A model in `analytics`; incremental models get the same SQL in both renders.
pub(crate) fn model(
    name: &str,
    materialization: Materialization,
    sql: &str,
) -> ProjectNode {
    let mut renders = vec![render(RenderVariant::Normal, sql)];
    if materialization == Materialization::Incremental {
        renders.push(render(RenderVariant::FullRefresh, sql));
    }
    ProjectNode {
        id: NodeId(format!("model.p.{name}")),
        kind: NodeKind::Model,
        name: name.to_string(),
        relation: RelationKey::new("analytics", name),
        file_path: Some(PathBuf::from(format!("models/{name}.sql"))),
        yaml_path: Some(PathBuf::from("models/schema.yml")),
        depends_on: Vec::new(),
        declared_columns: Vec::new(),
        config: NodeConfig {
            materialization,
            ..NodeConfig::default()
        },
        renders,
        csv_header: None,
    }
}

pub(crate) fn render(variant: RenderVariant, sql: &str) -> CompiledRender {
    CompiledRender {
        variant,
        sql: sql.to_string(),
        compiled_path: None,
        source_map: None,
    }
}

/// A table model rebuilt in 4 chunks.
pub(crate) fn chunked(name: &str, sql: &str) -> ProjectNode {
    let mut node = model(name, Materialization::Table, sql);
    node.config.chunks = Some(4);
    node
}

/// `raw.<table>` with these columns; none makes its columns unknown.
pub(crate) fn source(table: &str, columns: &[&str]) -> ProjectNode {
    ProjectNode {
        id: NodeId(format!("source.p.raw.{table}")),
        kind: NodeKind::Source,
        name: table.to_string(),
        relation: RelationKey::new("raw", table),
        file_path: Some(PathBuf::from("models/sources.yml")),
        yaml_path: Some(PathBuf::from("models/sources.yml")),
        depends_on: Vec::new(),
        declared_columns: declared(columns),
        config: NodeConfig::default(),
        renders: Vec::new(),
        csv_header: None,
    }
}

pub(crate) fn declared(columns: &[&str]) -> Vec<DeclaredColumn> {
    columns
        .iter()
        .map(|name| DeclaredColumn {
            name: name.to_string(),
            data_type: None,
            description: String::new(),
        })
        .collect()
}

/// `raw.a`, `raw.b`, `raw.c` with the columns most tests read.
pub(crate) fn raw_tables() -> Vec<ProjectNode> {
    vec![
        source("a", &["k", "m", "v"]),
        source("b", &["k", "p", "w"]),
        source("c", &["k", "x"]),
    ]
}

/// Every node depends on the nodes whose relation its SQL names.
pub(crate) fn snapshot(nodes: Vec<ProjectNode>) -> ProjectSnapshot {
    let relations: Vec<(NodeId, String)> = nodes
        .iter()
        .map(|node| {
            let key = &node.relation;
            (node.id.clone(), format!("{}.{}", key.database, key.table))
        })
        .collect();
    let nodes = nodes
        .into_iter()
        .map(|mut node| {
            for (id, written) in &relations {
                let reads = node.renders.iter().any(|render| {
                    render
                        .sql
                        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                        .any(|word| word == written)
                });
                if reads && *id != node.id {
                    node.depends_on.push(id.clone());
                }
            }
            (node.id.clone(), node)
        })
        .collect();
    ProjectSnapshot {
        project_name: "p".to_string(),
        project_root: None,
        default_database: DatabaseName("analytics".to_string()),
        nodes,
        problems: Vec::new(),
        load_problems: Vec::new(),
    }
}

pub(crate) struct Linted {
    pub snapshot: ProjectSnapshot,
    pub lineage: s2_graph::ProjectLineage,
    pub report: LintReport,
}

pub(crate) fn lint(nodes: Vec<ProjectNode>) -> Linted {
    let snapshot = snapshot(nodes);
    let mut catalog = gather_declared_schemas(&snapshot, SourceColumns::Complete);
    let lineage = build_project_lineage(&snapshot, &mut catalog);
    let coverage = lineage.summarize_coverage(&snapshot);
    let report = check_project(&snapshot, &lineage, &coverage, &LintOptions::default());
    Linted {
        snapshot,
        lineage,
        report,
    }
}

/// The chunk models of a test read `raw.a`, `raw.b` and `raw.c`.
pub(crate) fn lint_with_raw(models: Vec<ProjectNode>) -> Linted {
    let mut nodes = raw_tables();
    nodes.extend(models);
    lint(nodes)
}

/// `rule line:column` per finding, SQL places in the compiled SQL.
pub(crate) fn rendered(report: &LintReport) -> Vec<String> {
    report
        .findings
        .iter()
        .map(|finding| format!("{} {}", finding.rule.id(), render_place(&finding.at)))
        .collect()
}

pub(crate) fn render_place(place: &Place) -> String {
    match place {
        Place::Sql { span, .. } => format!("{}:{}", span.start.line, span.start.column),
        Place::Setting { key, item: None } => format!("setting {key}"),
        Place::Setting {
            key,
            item: Some(item),
        } => format!("setting {key} {item}"),
        Place::DeclaredColumn { name } => format!("column {name}"),
        Place::Model => "model".to_string(),
    }
}

pub(crate) fn messages(report: &LintReport) -> Vec<&str> {
    report
        .findings
        .iter()
        .map(|finding| finding.message.as_str())
        .collect()
}
