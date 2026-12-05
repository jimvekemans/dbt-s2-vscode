//! Which relations a sync reads.

use std::collections::{BTreeMap, BTreeSet};

use s2_catalog::RelationKey;
use s2_project::{IntrospectedRelation, NodeKind, ProjectNode, ProjectSnapshot};

use crate::{DeclaringSource, RelationToSync};

/// Every enabled source table, plus every relation a macro asked about that no model,
/// seed or snapshot of the project writes (their columns come from lineage). In
/// relation order.
pub fn gather_relations_to_sync(
    snapshot: &ProjectSnapshot,
    asked_by_macros: &[IntrospectedRelation],
) -> Vec<RelationToSync> {
    let mut by_relation: BTreeMap<RelationKey, RelationToSync> = BTreeMap::new();
    for node in snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Source)
    {
        by_relation
            .entry(fold(&node.relation))
            .or_insert_with(|| RelationToSync {
                relation: node.relation.clone(),
                source: Some(describe_source(node)),
                asked_by: Vec::new(),
            });
    }
    let written_by_project: BTreeSet<RelationKey> = snapshot
        .enabled_nodes()
        .filter(|node| node.kind != NodeKind::Source)
        .map(|node| fold(&node.relation))
        .collect();
    for asked in asked_by_macros {
        let folded = fold(&asked.relation);
        if written_by_project.contains(&folded) {
            continue;
        }
        let entry = by_relation.entry(folded).or_insert_with(|| RelationToSync {
            relation: asked.relation.clone(),
            source: None,
            asked_by: Vec::new(),
        });
        entry.asked_by.extend(asked.asked_by.iter().cloned());
        entry.asked_by.sort();
        entry.asked_by.dedup();
    }
    by_relation.into_values().collect()
}

/// From the unique id `source.<project>.<source>.<table>`.
pub(crate) fn describe_source(node: &ProjectNode) -> DeclaringSource {
    let parts: Vec<&str> = node.id.0.splitn(4, '.').collect();
    let (source_name, table_name) = match parts.as_slice() {
        [_, _, source, table] => (source.to_string(), table.to_string()),
        _ => (node.relation.database.clone(), node.name.clone()),
    };
    DeclaringSource {
        node: node.id.clone(),
        source_name,
        table_name,
        yaml_path: node.yaml_path.clone().or_else(|| node.file_path.clone()),
    }
}

fn fold(key: &RelationKey) -> RelationKey {
    RelationKey::new(&key.database.to_lowercase(), &key.table.to_lowercase())
}
