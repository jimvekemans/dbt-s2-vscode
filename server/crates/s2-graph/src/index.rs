//! Column and row edges from each node's lineage, indexed both ways.

use std::collections::HashMap;

use s2_lineage::BaseColumn;
use s2_project::NodeId;

use crate::build::fold_key;
use crate::{ColumnEdge, ColumnId, NodeLineage, ProjectLineage, RowEdge};

impl ProjectLineage {
    pub(crate) fn rebuild_index(&mut self) {
        let mut column_edges = Vec::new();
        let mut row_edges = Vec::new();
        for id in &self.order {
            let Some(node) = self.nodes.get(id) else {
                continue;
            };
            column_edges.extend(self.prepare_column_edges(node));
            row_edges.extend(self.prepare_row_edges(node));
        }
        self.upstream.clear();
        self.downstream.clear();
        self.row_uses.clear();
        for (index, edge) in column_edges.iter().enumerate() {
            self.upstream
                .entry(edge.to.clone())
                .or_default()
                .push(index);
            self.downstream
                .entry(edge.from.clone())
                .or_default()
                .push(index);
        }
        for (index, edge) in row_edges.iter().enumerate() {
            self.row_uses
                .entry(edge.column.clone())
                .or_default()
                .push(index);
        }
        self.column_edges = column_edges;
        self.row_edges = row_edges;
    }

    /// The node that writes the relation, or `relation.<database>.<table>` for a
    /// relation outside the project.
    pub fn resolve_column(&self, column: &BaseColumn) -> ColumnId {
        let node = match self.relations.get(&fold_key(&column.relation)) {
            Some(node) => node.clone(),
            None => NodeId(format!(
                "relation.{}.{}",
                column.relation.database, column.relation.table
            )),
        };
        ColumnId::new(&node, &column.column)
    }

    /// One edge per input, role and output; variants merged.
    fn prepare_column_edges(&self, node: &NodeLineage) -> Vec<ColumnEdge> {
        let mut edges: Vec<ColumnEdge> = Vec::new();
        let mut positions: HashMap<(ColumnId, ColumnId, s2_lineage::InputRole), usize> =
            HashMap::new();
        for variant in &node.variants {
            for output in &variant.lineage.outputs {
                let to = ColumnId::new(&node.summary.id, &output.name);
                for input in &output.inputs {
                    let from = self.resolve_column(&input.column);
                    let key = (from.clone(), to.clone(), input.role);
                    if let Some(position) = positions.get(&key) {
                        let edge = &mut edges[*position];
                        edge.confidence = edge.confidence.max(input.confidence);
                        if !edge.variants.contains(&variant.variant) {
                            edge.variants.push(variant.variant);
                        }
                        continue;
                    }
                    positions.insert(key, edges.len());
                    edges.push(ColumnEdge {
                        from,
                        to: to.clone(),
                        role: input.role,
                        transform: output.transform,
                        confidence: input.confidence,
                        variants: vec![variant.variant],
                    });
                }
            }
        }
        edges
    }

    fn prepare_row_edges(&self, node: &NodeLineage) -> Vec<RowEdge> {
        let mut edges: Vec<RowEdge> = Vec::new();
        for variant in &node.variants {
            for usage in &variant.lineage.row_dependencies {
                let column = self.resolve_column(&usage.column);
                let known = edges
                    .iter_mut()
                    .find(|edge| edge.column == column && edge.role == usage.role);
                match known {
                    Some(edge) => {
                        edge.confidence = edge.confidence.max(usage.confidence);
                        if !edge.variants.contains(&variant.variant) {
                            edge.variants.push(variant.variant);
                        }
                    }
                    None => edges.push(RowEdge {
                        column,
                        node: node.summary.id.clone(),
                        role: usage.role,
                        confidence: usage.confidence,
                        variants: vec![variant.variant],
                    }),
                }
            }
        }
        edges
    }
}
