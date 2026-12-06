//! The lineage of the text on screen: one model, traced against the project's
//! schemas as its saved file was, without changing the project.

use std::collections::HashMap;
use std::ops::Range;

use s2_catalog::{RelationKey, RelationSchema, SchemaLookup};
use s2_project::{NodeId, ProjectNode, RenderProblem};

use crate::build::{
    apply_warehouse_types, describe_render_problems, differs_in_columns, fold_key,
    gather_injected_models, prepare_fallback_schema, prepare_model_schema,
    prepare_summary, reads_own_relation, trace_model_reporting,
};
use crate::{
    ColumnEdge, ColumnId, IndexedProject, NodeLineage, ProjectLineage, RowEdge,
};

impl IndexedProject {
    /// `node` carries the renders of the text on screen; `problems` are those
    /// renders' failures. As the saved trace, a model that reads its own relation is
    /// traced once more against the schema it infers when that differs.
    pub fn trace_buffer(
        &self,
        node: &ProjectNode,
        problems: &[RenderProblem],
    ) -> NodeLineage {
        self.trace_buffer_against(&self.catalog, node, problems)
    }

    /// `trace_buffer` against `schemas` in place of the project's catalog: what the
    /// model would read if the relations it reads had these columns.
    pub fn trace_buffer_against(
        &self,
        schemas: &(dyn SchemaLookup + Sync),
        node: &ProjectNode,
        problems: &[RenderProblem],
    ) -> NodeLineage {
        let injected = gather_injected_models(&self.snapshot);
        let render_problems = describe_render_problems(node, problems);
        let summary = prepare_summary(node);
        let mut lineage = trace_model_reporting(
            node,
            summary.clone(),
            &self.snapshot,
            schemas,
            &injected,
            render_problems.clone(),
        );
        apply_warehouse_types(&mut lineage, &self.catalog, &node.relation);
        let registered = prepare_model_schema(node, &lineage);
        let seen = match schemas.find_relation(&node.relation) {
            Some((_, schema)) => schema.clone(),
            None => prepare_fallback_schema(node),
        };
        if !differs_in_columns(&seen, &registered) || !reads_own_relation(&lineage) {
            return lineage;
        }
        let with_own = WithOwnSchema {
            schemas,
            key: node.relation.clone(),
            schema: registered,
        };
        let mut lineage = trace_model_reporting(
            node,
            summary,
            &self.snapshot,
            &with_own,
            &injected,
            render_problems,
        );
        apply_warehouse_types(&mut lineage, &self.catalog, &node.relation);
        lineage
    }
}

/// The schemas, with one relation's schema in place of its own.
struct WithOwnSchema<'a> {
    schemas: &'a (dyn SchemaLookup + Sync),
    key: RelationKey,
    schema: RelationSchema,
}

impl SchemaLookup for WithOwnSchema<'_> {
    fn find_relation(
        &self,
        key: &RelationKey,
    ) -> Option<(&RelationKey, &RelationSchema)> {
        match fold_key(key) == fold_key(&self.key) {
            true => Some((&self.key, &self.schema)),
            false => self.schemas.find_relation(key),
        }
    }
}

impl ProjectLineage {
    /// The column edges into `node`'s columns, as the project index has them for a
    /// node in the project.
    pub fn gather_column_edges_of(&self, node: &NodeLineage) -> Vec<ColumnEdge> {
        self.prepare_column_edges(node)
    }

    /// Puts `lineage` in place of its node's and updates the edge index for that node
    /// only; returns the lineage it replaced.
    pub fn replace_node(&mut self, lineage: NodeLineage) -> Option<NodeLineage> {
        let id = lineage.summary.id.clone();
        let columns = self.prepare_column_edges(&lineage);
        let rows = self.prepare_row_edges(&lineage);
        let previous = self.nodes.insert(id.clone(), lineage);
        let positions: HashMap<&NodeId, usize> = self
            .order
            .iter()
            .enumerate()
            .map(|(position, node)| (node, position))
            .collect();
        let own = positions.get(&id).copied().unwrap_or(usize::MAX);
        let range =
            find_node_edges(&self.column_edges, own, &positions, |edge| &edge.to.node);
        splice_edges(
            &mut self.column_edges,
            range,
            columns,
            &mut [
                (&mut self.upstream, |edge: &ColumnEdge| &edge.to),
                (&mut self.downstream, |edge: &ColumnEdge| &edge.from),
            ],
        );
        let range =
            find_node_edges(&self.row_edges, own, &positions, |edge| &edge.node);
        splice_edges(
            &mut self.row_edges,
            range,
            rows,
            &mut [(&mut self.row_uses, |edge: &RowEdge| &edge.column)],
        );
        previous
    }
}

/// Edges are kept per node in dependency order: where the node's run is, or would be.
fn find_node_edges<E>(
    edges: &[E],
    own: usize,
    positions: &HashMap<&NodeId, usize>,
    node_of: impl Fn(&E) -> &NodeId,
) -> Range<usize> {
    let position_of = |edge: &E| positions.get(node_of(edge)).copied().unwrap_or(0);
    let start = edges.partition_point(|edge| position_of(edge) < own);
    let end = start
        + edges[start..]
            .iter()
            .take_while(|edge| position_of(edge) == own)
            .count();
    start..end
}

type EdgeIndex<'a, E> = (&'a mut HashMap<ColumnId, Vec<usize>>, fn(&E) -> &ColumnId);

/// Replaces `range` with `replacement` and moves every index past it.
fn splice_edges<E>(
    edges: &mut Vec<E>,
    range: Range<usize>,
    replacement: Vec<E>,
    indexes: &mut [EdgeIndex<'_, E>],
) {
    let shift = replacement.len() as isize - range.len() as isize;
    for (index, key_of) in indexes.iter_mut() {
        for removed in range.clone() {
            let key = key_of(&edges[removed]);
            if let Some(found) = index.get_mut(key) {
                found.retain(|at| *at != removed);
                if found.is_empty() {
                    index.remove(key);
                }
            }
        }
        for found in index.values_mut() {
            for at in found.iter_mut().filter(|at| **at >= range.end) {
                *at = at.saturating_add_signed(shift);
            }
        }
    }
    let start = range.start;
    let added = replacement.len();
    edges.splice(range, replacement);
    for (index, key_of) in indexes.iter_mut() {
        for (at, edge) in edges.iter().enumerate().skip(start).take(added) {
            let found = index.entry(key_of(edge).clone()).or_default();
            found.push(at);
            found.sort_unstable();
        }
    }
}
