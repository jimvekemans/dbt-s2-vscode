//! What the warehouse knows that the YAML does not, and the other way round.

use std::collections::BTreeSet;

use s2_catalog::{Catalog, RelationKey, SchemaLookup};
use s2_graph::{ColumnId, ProjectLineage};
use s2_project::NodeId;

use crate::{
    DeclaringSource, NotFoundReason, RelationToSync, WarehouseColumn,
    WarehouseRelation, WarehouseSnapshot,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriftReport {
    pub asked: usize,
    pub found: usize,
    pub not_found: Vec<MissingRelation>,
    /// Sources only, in relation order.
    pub declared_but_absent: Vec<AbsentColumn>,
    /// Sources only: the columns models read first, then by relation and position.
    pub undeclared: Vec<UndeclaredColumn>,
    /// Relations a macro asked about that no source declares.
    pub not_a_source: Vec<OutsideRelation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingRelation {
    pub relation: RelationKey,
    pub source: Option<DeclaringSource>,
    pub reason: NotFoundReason,
    /// Model names.
    pub asked_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbsentColumn {
    pub source: DeclaringSource,
    pub column: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndeclaredColumn {
    pub source: DeclaringSource,
    pub column: WarehouseColumn,
    /// In the table, from 0.
    pub position: usize,
    /// Names of the models that read it straight from the source.
    pub read_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideRelation {
    pub relation: RelationKey,
    pub columns: usize,
    pub asked_by: Vec<String>,
}

/// `declared`: sources as their YAML declares them. `lineage`: traced with the
/// warehouse columns, so that reads of undeclared columns are known.
pub fn compare_declared_with_warehouse(
    relations: &[RelationToSync],
    declared: &Catalog,
    snapshot: &WarehouseSnapshot,
    lineage: &ProjectLineage,
) -> DriftReport {
    let mut report = DriftReport {
        asked: relations.len(),
        ..DriftReport::default()
    };
    let mut undeclared = Vec::new();
    for asked in relations {
        let asked_by = name_nodes(lineage, &asked.asked_by);
        let state = snapshot.relations.get(&asked.relation);
        let columns = match state {
            Some(WarehouseRelation::Found(columns)) => columns,
            Some(WarehouseRelation::NotFound(reason)) => {
                report.not_found.push(MissingRelation {
                    relation: asked.relation.clone(),
                    source: asked.source.clone(),
                    reason: *reason,
                    asked_by,
                });
                continue;
            }
            None => continue,
        };
        report.found += 1;
        let Some(source) = &asked.source else {
            report.not_a_source.push(OutsideRelation {
                relation: asked.relation.clone(),
                columns: columns.len(),
                asked_by,
            });
            continue;
        };
        let declared_names = gather_declared_names(declared, &asked.relation);
        for name in &declared_names {
            if !columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(name))
            {
                report.declared_but_absent.push(AbsentColumn {
                    source: source.clone(),
                    column: name.clone(),
                });
            }
        }
        for (position, column) in columns.iter().enumerate() {
            let is_declared = declared_names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&column.name));
            if is_declared {
                continue;
            }
            let read_by = gather_readers(lineage, &source.node, &column.name);
            let entry = UndeclaredColumn {
                source: source.clone(),
                column: column.clone(),
                position,
                read_by,
            };
            undeclared.push((asked.relation.clone(), entry));
        }
    }
    undeclared.sort_by(|(left_key, left), (right_key, right)| {
        let order =
            |entry: &UndeclaredColumn| (entry.read_by.is_empty(), entry.position);
        (order(left).0, left_key, order(left).1).cmp(&(
            order(right).0,
            right_key,
            order(right).1,
        ))
    });
    report.undeclared = undeclared.into_iter().map(|(_, entry)| entry).collect();
    report
}

fn gather_declared_names(declared: &Catalog, relation: &RelationKey) -> Vec<String> {
    declared
        .find_relation(relation)
        .map(|(_, schema)| schema.columns.iter().map(|c| c.name.clone()).collect())
        .unwrap_or_default()
}

/// Models whose values or rows depend on the column directly.
fn gather_readers(
    lineage: &ProjectLineage,
    source: &NodeId,
    column: &str,
) -> Vec<String> {
    let id = ColumnId::new(source, column);
    let mut nodes: BTreeSet<NodeId> = lineage
        .downstream_edges(&id)
        .into_iter()
        .map(|edge| edge.to.node.clone())
        .collect();
    nodes.extend(
        lineage
            .row_uses_of(&id)
            .into_iter()
            .map(|edge| edge.node.clone()),
    );
    let nodes: Vec<NodeId> = nodes.into_iter().collect();
    name_nodes(lineage, &nodes)
}

fn name_nodes(lineage: &ProjectLineage, nodes: &[NodeId]) -> Vec<String> {
    let mut names: Vec<String> = nodes
        .iter()
        .map(|id| match lineage.find_node(id) {
            Some(node) => node.summary.name.clone(),
            None => id.0.clone(),
        })
        .collect();
    names.sort();
    names.dedup();
    names
}
