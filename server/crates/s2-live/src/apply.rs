//! Warehouse columns into a catalog or an indexed project.

use s2_catalog::{Catalog, Column, RelationKey, RelationSchema, SchemaLookup};
use s2_graph::{ColumnCoverage, IndexedProject, ProjectLineage, RefreshReport};
use s2_lineage::Confidence;
use s2_project::{NodeKind, ProjectError, ProjectSource};

use crate::{WarehouseRelation, WarehouseSnapshot};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotChanges {
    /// The catalog holds the warehouse columns now, and they differ from before.
    pub replaced: Vec<RelationKey>,
    /// A model's inferred schema stays.
    pub kept_inferred: Vec<RelationKey>,
    pub not_found: Vec<RelationKey>,
}

/// Model and snapshot columns traced with certainty, of all their columns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CertainShare {
    pub certain: usize,
    pub total: usize,
}

/// Every found relation as `SchemaOrigin::Warehouse`: it replaces declared columns
/// and never an inferred schema. A relation not found leaves the catalog as it is.
pub fn apply_warehouse_snapshot(
    catalog: &mut Catalog,
    snapshot: &WarehouseSnapshot,
) -> SnapshotChanges {
    let mut changes = SnapshotChanges::default();
    for (key, relation) in &snapshot.relations {
        let WarehouseRelation::Found(columns) = relation else {
            changes.not_found.push(key.clone());
            continue;
        };
        let schema = RelationSchema::from_warehouse(
            columns
                .iter()
                .map(|column| Column {
                    name: column.name.clone(),
                    data_type: Some(column.column_type.clone()),
                })
                .collect(),
        );
        let before = catalog.find_relation(key).map(|(_, found)| found.clone());
        catalog.update_or_create_relation(key.clone(), schema.clone());
        let after = catalog.find_relation(key).map(|(_, found)| found.clone());
        if after.as_ref() != Some(&schema) {
            changes.kept_inferred.push(key.clone());
        } else if before != after {
            changes.replaced.push(key.clone());
        }
    }
    changes
}

/// The snapshot replaces the project's previous warehouse columns; sources and the
/// models reading them are re-traced, and models whose macros asked are re-rendered.
pub fn apply_snapshot_to_project(
    project: &mut IndexedProject,
    source: &mut dyn ProjectSource,
    snapshot: &WarehouseSnapshot,
) -> Result<RefreshReport, ProjectError> {
    let mut schemas = Catalog::new();
    apply_warehouse_snapshot(&mut schemas, snapshot);
    project.apply_warehouse_schemas(source, schemas)
}

pub fn measure_certain_share(lineage: &ProjectLineage) -> CertainShare {
    let mut share = CertainShare::default();
    for node in lineage.nodes().filter(|node| {
        matches!(node.summary.kind, NodeKind::Model | NodeKind::Snapshot)
    }) {
        for column in &node.columns {
            share.total += 1;
            if column.coverage == ColumnCoverage::Traced(Confidence::Certain) {
                share.certain += 1;
            }
        }
    }
    share
}
