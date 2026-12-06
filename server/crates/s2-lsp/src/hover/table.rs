//! The facts of a model, seed, snapshot or source table.

use std::collections::BTreeSet;

use dbt_yaml::Value;
use s2_cards::{
    Built, Rebuild, RefreshStrategy, TableColumns, TableFacts, TableKeys, TypedColumn,
};
use s2_project::{Materialization, NodeId, NodeKind, ProjectNode, TableKind};

use crate::analysis::Analysis;
use crate::hover::link::{link_declaration, link_definition, link_node};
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
        keys: describe_keys(found),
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

fn describe_keys(found: &ProjectNode) -> TableKeys {
    let config = &found.config;
    let rebuilt = found.kind == NodeKind::Model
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
        shard_key: config.shard_key.clone(),
        sort_key: config.sort_key.clone(),
        primary_key: config.primary_key.clone(),
        rebuild,
    }
}

/// What the node's YAML entry says about it.
fn find_description(analysis: &Analysis, found: &ProjectNode) -> Option<String> {
    let yaml = found.yaml_path.as_ref()?;
    let text = std::fs::read_to_string(analysis.root.join(yaml)).ok()?;
    let document: Value = dbt_yaml::from_str(&text).ok()?;
    let entry = match found.kind {
        NodeKind::Source => find_source_table(&document, found)?,
        NodeKind::Model => find_entry(&document, "models", &found.name)?,
        NodeKind::Seed => find_entry(&document, "seeds", &found.name)?,
        NodeKind::Snapshot => find_entry(&document, "snapshots", &found.name)?,
    };
    read_description(entry)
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
