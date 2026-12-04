//! Sources whose YAML the project itself proves incomplete.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use s2_catalog::{Catalog, Completeness, RelationKey, SchemaLookup};
use s2_lineage::BaseColumn;
use s2_project::{
    NodeId, NodeKind, ProjectSnapshot, SourceColumns, gather_declared_schemas,
};

use crate::build::fold_key;
use crate::{NodeLineage, NodeStatus, PartialSource, ProjectLineage};

/// Traces the project once more with every declared source open, and keeps the
/// sources a model reads an unlisted column of. A source with warehouse columns is
/// complete by fact, never partial.
pub(crate) fn gather_partial_sources(
    snapshot: &ProjectSnapshot,
    warehouse: &Catalog,
) -> Vec<PartialSource> {
    let mut probe_catalog = gather_declared_schemas(snapshot, SourceColumns::Partial);
    for (key, schema) in warehouse.relations() {
        probe_catalog.update_or_create_relation(key.clone(), schema.clone());
    }
    let presumed_complete = gather_presumed_complete(snapshot, &probe_catalog);
    let probe = crate::build::build_unindexed(snapshot, &mut probe_catalog);

    let mut found: BTreeMap<NodeId, PartialSource> = BTreeMap::new();
    for lineage in probe
        .nodes()
        .filter(|node| node.status == NodeStatus::Traced)
    {
        for read in gather_unknown_reads(lineage) {
            let Some(source) = probe.find_unknown_column_origin(&read.relation) else {
                continue;
            };
            if !presumed_complete.contains(&source) {
                continue;
            }
            let partial = found.entry(source.clone()).or_insert(PartialSource {
                node: source,
                missing_columns: Vec::new(),
                read_by: Vec::new(),
            });
            partial.missing_columns.push(read.column.to_lowercase());
            partial.read_by.push(lineage.summary.id.clone());
        }
    }
    found.into_values().map(deduplicate).collect()
}

/// Sources and seeds that `Complete` closes and `Partial` opens: YAML lists columns.
fn gather_presumed_complete(
    snapshot: &ProjectSnapshot,
    partial_catalog: &Catalog,
) -> HashSet<NodeId> {
    let complete_catalog = gather_declared_schemas(snapshot, SourceColumns::Complete);
    let completeness = |catalog: &Catalog, key: &RelationKey| {
        catalog
            .find_relation(key)
            .map(|(_, schema)| schema.completeness)
    };
    snapshot
        .enabled_nodes()
        .filter(|node| matches!(node.kind, NodeKind::Source | NodeKind::Seed))
        .filter(|node| {
            completeness(&complete_catalog, &node.relation)
                == Some(Completeness::Closed)
                && completeness(partial_catalog, &node.relation)
                    == Some(Completeness::Open)
        })
        .map(|node| node.id.clone())
        .collect()
}

/// Columns a node reads, anywhere in its query, that their relation does not list.
fn gather_unknown_reads(lineage: &NodeLineage) -> impl Iterator<Item = &BaseColumn> {
    lineage
        .variants
        .iter()
        .flat_map(|variant| &variant.lineage.unknown_column_reads)
}

impl ProjectLineage {
    /// The source or seed an unknown column of `relation` comes from, following
    /// models whose star carries the unknown columns of exactly one relation.
    fn find_unknown_column_origin(&self, relation: &RelationKey) -> Option<NodeId> {
        let mut visited = HashSet::new();
        let mut key = fold_key(relation);
        loop {
            let id = self.relations.get(&key)?;
            let node = self.nodes.get(id)?;
            if matches!(node.summary.kind, NodeKind::Source | NodeKind::Seed) {
                return Some(id.clone());
            }
            if !visited.insert(id.clone()) {
                return None;
            }
            let carried: BTreeSet<RelationKey> = node
                .variants
                .iter()
                .flat_map(|variant| &variant.lineage.schema.unknown_columns_from)
                .map(fold_key)
                .collect();
            if carried.len() != 1 {
                return None;
            }
            key = carried.into_iter().next()?;
        }
    }
}

fn deduplicate(mut partial: PartialSource) -> PartialSource {
    partial.missing_columns.sort();
    partial.missing_columns.dedup();
    partial.read_by.sort();
    partial.read_by.dedup();
    partial
}
