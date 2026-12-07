//! The facts of a model, seed, snapshot or source table.

use std::collections::BTreeSet;

use dbt_yaml::Value;
use s2_cards::{
    Built, Rebuild, RefreshStrategy, TableColumns, TableFacts, TableKeys, TypedColumn,
};
use s2_project::{Materialization, NodeId, NodeKind, ProjectNode, TableKind};

use crate::analysis::Analysis;
use crate::hover::link::{link_declaration, link_definition, link_node};
use crate::hover::written::{
    EnvironmentSetting, SET_FROM_THE_ENVIRONMENT, find_environment_setting,
};
use crate::symbols::source_name_of;

pub fn describe_table(analysis: &Analysis, node: &NodeId) -> Option<TableFacts> {
    let found = analysis.find_project_node(node)?;
    let readers: BTreeSet<&NodeId> = analysis.children_of(node).iter().collect();
    Some(TableFacts {
        name: link_node(analysis, node),
        built: find_built(found),
        database: Some(found.relation.database.clone()),
        description: find_description(analysis, found),
        columns: describe_columns(analysis, found),
        keys: describe_keys(analysis, found),
        warehouse: None,
        read_by: Some(readers.len()),
        defined_in: link_definition(analysis, node),
    })
}

fn find_built(found: &ProjectNode) -> Built {
    match found.kind {
        NodeKind::Source => Built::Source,
        NodeKind::Seed => Built::Seed,
        NodeKind::Snapshot => Built::Snapshot,
        NodeKind::Model => match found.config.materialization {
            Materialization::Ephemeral => Built::Ephemeral,
            Materialization::View => Built::View,
            Materialization::Incremental => Built::Incremental,
            _ if found.config.table_kind == TableKind::Reference => Built::Reference,
            _ => Built::Table,
        },
    }
}

fn describe_columns(analysis: &Analysis, found: &ProjectNode) -> TableColumns {
    let typed: Vec<TypedColumn> = analysis
        .find_lineage(&found.id)
        .map(|lineage| {
            lineage
                .columns
                .iter()
                .map(|column| TypedColumn {
                    name: column.name.clone(),
                    data_type: column.data_type.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    if !typed.is_empty() {
        return TableColumns::Known(typed);
    }
    let declares_columns = matches!(found.kind, NodeKind::Source | NodeKind::Seed);
    match (declares_columns, link_declaration(analysis, &found.id)) {
        (true, Some(declare_in)) => TableColumns::NotDeclared { declare_in },
        _ => TableColumns::NotKnown,
    }
}

/// The keys of the table. A key that was set from the environment is the text that set it,
/// or says so; the rebuild is left out when its settings were.
fn describe_keys(analysis: &Analysis, found: &ProjectNode) -> TableKeys {
    let config = &found.config;
    let key = |name: &str, columns: &[String]| match find_environment_setting(
        analysis, found, name,
    ) {
        Some(EnvironmentSetting::Written(text)) => vec![text],
        Some(EnvironmentSetting::Unknown) if !columns.is_empty() => {
            vec![SET_FROM_THE_ENVIRONMENT.to_string()]
        }
        _ => columns.to_vec(),
    };
    let rebuild_from_environment = ["chunks", "full_refresh_strategy"]
        .iter()
        .any(|name| find_environment_setting(analysis, found, name).is_some());
    let rebuilt = found.kind == NodeKind::Model
        && !rebuild_from_environment
        && matches!(
            config.materialization,
            Materialization::Table | Materialization::Incremental
        )
        && (config.chunks.is_some() || config.full_refresh_strategy.is_some());
    let rebuild = rebuilt.then(|| Rebuild {
        strategy: match config.full_refresh_strategy.as_deref() {
            Some(strategy) if strategy.eq_ignore_ascii_case("swap") => {
                RefreshStrategy::Swap
            }
            _ => RefreshStrategy::InPlace,
        },
        chunks: config.chunks.unwrap_or(0).max(0) as u64,
    });
    TableKeys {
        shard_key: key("shard_key", &config.shard_key),
        sort_key: key("sort_key", &config.sort_key),
        primary_key: key("primary_key", &config.primary_key),
        rebuild,
    }
}

/// What the node's YAML entry says about it.
fn find_description(analysis: &Analysis, found: &ProjectNode) -> Option<String> {
    let document = read_yaml_of(analysis, found)?;
    read_description(find_node_entry(&document, found)?)
}

/// The YAML file that declares the node, parsed.
pub(crate) fn read_yaml_of(analysis: &Analysis, found: &ProjectNode) -> Option<Value> {
    let yaml = found.yaml_path.as_ref()?;
    let text = std::fs::read_to_string(analysis.root.join(yaml)).ok()?;
    dbt_yaml::from_str(&text).ok()
}

/// The entry of the node in its YAML file.
pub(crate) fn find_node_entry<'v>(
    document: &'v Value,
    found: &ProjectNode,
) -> Option<&'v Value> {
    match found.kind {
        NodeKind::Source => find_source_table(document, found),
        NodeKind::Model => find_entry(document, "models", &found.name),
        NodeKind::Seed => find_entry(document, "seeds", &found.name),
        NodeKind::Snapshot => find_entry(document, "snapshots", &found.name),
    }
}

pub(crate) fn find_entry<'v>(
    document: &'v Value,
    section: &str,
    name: &str,
) -> Option<&'v Value> {
    document
        .get(section)?
        .as_sequence()?
        .iter()
        .find(|entry| is_named(entry, name))
}

fn find_source_table<'v>(
    document: &'v Value,
    found: &ProjectNode,
) -> Option<&'v Value> {
    let source = find_entry(document, "sources", &source_name_of(found))?;
    find_entry(source, "tables", &found.name)
}

pub(crate) fn is_named(entry: &Value, name: &str) -> bool {
    entry
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|written| written.eq_ignore_ascii_case(name))
}

pub(crate) fn read_description(entry: &Value) -> Option<String> {
    let text = entry.get("description")?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}
