//! Column and row edges from each node's lineage, indexed both ways.

use std::collections::HashMap;

use s2_lineage::BaseColumn;
use s2_project::NodeId;

use crate::build::fold_key;
use crate::turns::MAX_THREADS;
use crate::{ColumnEdge, ColumnId, NodeLineage, ProjectLineage, RowEdge};

impl ProjectLineage {
    pub(crate) fn rebuild_index(&mut self) {
        let mut column_edges = Vec::new();
        let mut row_edges = Vec::new();
        for (node_columns, node_rows) in self.gather_node_edges() {
            column_edges.extend(node_columns);
            row_edges.extend(node_rows);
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

    /// Per node, in order; nodes split in runs over up to `MAX_THREADS` threads.
    fn gather_node_edges(&self) -> Vec<(Vec<ColumnEdge>, Vec<RowEdge>)> {
        let nodes: Vec<&NodeLineage> = self
            .order
            .iter()
            .filter_map(|id| self.nodes.get(id))
            .collect();
        let run_length = nodes.len().div_ceil(MAX_THREADS).max(1);
        let prepare_run = |run: &[&NodeLineage]| -> Vec<_> {
            run.iter()
                .map(|node| {
                    (
                        self.prepare_column_edges(node),
                        self.prepare_row_edges(node),
                    )
                })
                .collect()
        };
        std::thread::scope(|scope| {
            let threads: Vec<_> = nodes
                .chunks(run_length)
                .map(|run| scope.spawn(move || prepare_run(run)))
                .collect();
            threads
                .into_iter()
                .flat_map(|thread| {
                    thread
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .collect()
        })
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
    pub(crate) fn prepare_column_edges(&self, node: &NodeLineage) -> Vec<ColumnEdge> {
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

    pub(crate) fn prepare_row_edges(&self, node: &NodeLineage) -> Vec<RowEdge> {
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
