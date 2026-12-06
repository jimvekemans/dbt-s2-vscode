//! Traces, impact and neighbourhoods: read-only walks over the indexed edges.

use std::collections::{BTreeMap, HashMap, HashSet};

use s2_project::NodeId;

use crate::{
    ColumnEdge, ColumnId, ColumnTrace, Depth, ImpactCounts, ImpactLayer, ImpactReport,
    ImpactedColumn, NeighbourNode, Neighbourhood, ProjectLineage, Reach, RowUse,
    TraceStep,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Upstream,
    Downstream,
}

impl ProjectLineage {
    pub fn trace_upstream(&self, column: &ColumnId, depth: Depth) -> ColumnTrace {
        self.walk_columns(column, depth, Direction::Upstream)
    }

    pub fn trace_downstream(&self, column: &ColumnId, depth: Depth) -> ColumnTrace {
        self.walk_columns(column, depth, Direction::Downstream)
    }

    /// Breadth first; each column is expanded once, so self edges and cycles end.
    fn walk_columns(
        &self,
        start: &ColumnId,
        depth: Depth,
        direction: Direction,
    ) -> ColumnTrace {
        let mut seen: HashSet<ColumnId> = HashSet::from([start.clone()]);
        let mut frontier = vec![start.clone()];
        let mut steps = Vec::new();
        let mut hop = 0;
        let mut truncated = false;
        while !frontier.is_empty() {
            hop += 1;
            let mut next = Vec::new();
            for column in &frontier {
                let edges = self.edges_towards(column, direction);
                if !depth.allows(hop) {
                    truncated |= !edges.is_empty();
                    continue;
                }
                for edge in edges {
                    let reached = match direction {
                        Direction::Upstream => &edge.from,
                        Direction::Downstream => &edge.to,
                    };
                    if seen.insert(reached.clone()) {
                        next.push(reached.clone());
                    }
                    steps.push(TraceStep {
                        edge: edge.clone(),
                        hop,
                    });
                }
            }
            frontier = next;
        }
        ColumnTrace {
            start: start.clone(),
            steps,
            truncated,
        }
    }

    fn edges_towards(
        &self,
        column: &ColumnId,
        direction: Direction,
    ) -> Vec<&ColumnEdge> {
        match direction {
            Direction::Upstream => self.upstream_edges(column),
            Direction::Downstream => self.downstream_edges(column),
        }
    }

    /// Every column the changed columns flow into, and every node whose rows depend
    /// on one of them (filters, joins, grouping), grouped by database.
    pub fn gather_impact(&self, columns: &[ColumnId]) -> ImpactReport {
        let mut nearest: HashMap<ColumnId, u32> = HashMap::new();
        for column in columns {
            let trace = self.trace_downstream(column, Depth::Unlimited);
            for step in trace.steps {
                let hop = nearest.entry(step.edge.to).or_insert(step.hop);
                *hop = (*hop).min(step.hop);
            }
        }
        for column in columns {
            nearest.remove(column);
        }
        let mut layers: BTreeMap<String, ImpactLayer> = BTreeMap::new();
        let mut value_flow: Vec<(ColumnId, u32)> = nearest.into_iter().collect();
        value_flow.sort_by(|left, right| (left.1, &left.0).cmp(&(right.1, &right.0)));
        let mut layer_rank: HashMap<String, u32> = HashMap::new();
        for (column, hop) in &value_flow {
            let database = self.database_of(&column.node);
            layer_rank.entry(database.clone()).or_insert(*hop);
            let layer = layers.entry(database.clone()).or_default();
            layer.database = database;
            layer.value_flow.push(ImpactedColumn {
                column: column.clone(),
                hop: *hop,
            });
        }
        let affected = columns
            .iter()
            .chain(value_flow.iter().map(|(column, _)| column));
        for column in affected {
            for edge in self.row_uses_of(column) {
                let database = self.database_of(&edge.node);
                layer_rank.entry(database.clone()).or_insert(u32::MAX);
                let layer = layers.entry(database.clone()).or_default();
                layer.database = database;
                layer.row_uses.push(RowUse {
                    column: edge.column.clone(),
                    node: edge.node.clone(),
                    role: edge.role,
                });
            }
        }
        let mut layers: Vec<ImpactLayer> = layers.into_values().collect();
        layers
            .sort_by_key(|layer| (layer_rank[&layer.database], layer.database.clone()));
        ImpactReport {
            changed: columns.to_vec(),
            layers,
        }
    }

    /// What `gather_impact` of the column adds up to, without building the report.
    pub fn count_impact(&self, column: &ColumnId) -> ImpactCounts {
        let mut seen: HashSet<&ColumnId> = HashSet::from([column]);
        let mut waiting = vec![column];
        let mut reached: Vec<&ColumnId> = Vec::new();
        while let Some(next) = waiting.pop() {
            for edge in self.downstream_edges(next) {
                if seen.insert(&edge.to) {
                    reached.push(&edge.to);
                    waiting.push(&edge.to);
                }
            }
        }
        let models: HashSet<&NodeId> =
            reached.iter().map(|reached| &reached.node).collect();
        let row_use_models: HashSet<&NodeId> = std::iter::once(column)
            .chain(reached.iter().copied())
            .flat_map(|affected| self.row_uses_of(affected))
            .map(|edge| &edge.node)
            .collect();
        ImpactCounts {
            columns: reached.len(),
            models: models.len(),
            row_use_models: row_use_models.len(),
        }
    }

    fn database_of(&self, node: &NodeId) -> String {
        match self.nodes.get(node) {
            Some(lineage) => lineage.summary.relation.database.clone(),
            None => node
                .0
                .strip_prefix("relation.")
                .and_then(|rest| rest.split('.').next())
                .unwrap_or_default()
                .to_string(),
        }
    }

    /// The nodes around `centre` within `reach`, with the edges among them.
    pub fn select_neighbourhood(&self, centre: &NodeId, reach: Reach) -> Neighbourhood {
        let Some(_) = self.nodes.get(centre) else {
            return Neighbourhood::default();
        };
        let mut distances: BTreeMap<NodeId, i32> =
            BTreeMap::from([(centre.clone(), 0)]);
        self.walk_nodes(centre, reach.upstream, Direction::Upstream, &mut distances);
        self.walk_nodes(
            centre,
            reach.downstream,
            Direction::Downstream,
            &mut distances,
        );

        let mut nodes: Vec<NeighbourNode> = distances
            .iter()
            .filter_map(|(id, distance)| {
                let lineage = self.nodes.get(id)?;
                Some(NeighbourNode {
                    summary: lineage.summary.clone(),
                    status: lineage.status,
                    columns: lineage.columns.clone(),
                    distance: *distance,
                })
            })
            .collect();
        nodes.sort_by_key(|node| (node.distance, node.summary.id.clone()));
        let inside = |id: &NodeId| distances.contains_key(id);
        let node_edges = nodes
            .iter()
            .flat_map(|node| {
                let child = &node.summary.id;
                let parents = node.summary.depends_on.iter().filter(|id| inside(id));
                parents.map(move |parent| (parent.clone(), child.clone()))
            })
            .collect();
        let column_edges = self
            .column_edges
            .iter()
            .filter(|edge| inside(&edge.from.node) && inside(&edge.to.node))
            .cloned()
            .collect();
        let row_edges = self
            .row_edges
            .iter()
            .filter(|edge| inside(&edge.column.node) && inside(&edge.node))
            .cloned()
            .collect();
        Neighbourhood {
            nodes,
            node_edges,
            column_edges,
            row_edges,
        }
    }

    fn walk_nodes(
        &self,
        centre: &NodeId,
        depth: Depth,
        direction: Direction,
        distances: &mut BTreeMap<NodeId, i32>,
    ) {
        let sign = match direction {
            Direction::Upstream => -1,
            Direction::Downstream => 1,
        };
        let mut frontier = vec![centre.clone()];
        let mut hop = 0;
        while !frontier.is_empty() && depth.allows(hop + 1) {
            hop += 1;
            let mut next = Vec::new();
            for id in &frontier {
                for neighbour in self.node_neighbours(id, direction) {
                    if !distances.contains_key(&neighbour) {
                        distances.insert(neighbour.clone(), sign * hop as i32);
                        next.push(neighbour);
                    }
                }
            }
            frontier = next;
        }
    }

    fn node_neighbours(&self, id: &NodeId, direction: Direction) -> Vec<NodeId> {
        match direction {
            Direction::Upstream => match self.nodes.get(id) {
                Some(lineage) => lineage.summary.depends_on.clone(),
                None => Vec::new(),
            },
            Direction::Downstream => self.children.get(id).cloned().unwrap_or_default(),
        }
    }

    /// By unique id, else by name (case-insensitive).
    pub fn find_node_named(&self, id_or_name: &str) -> Option<&crate::NodeLineage> {
        if let Some(lineage) = self.nodes.get(&NodeId(id_or_name.to_string())) {
            return Some(lineage);
        }
        self.nodes()
            .find(|lineage| lineage.summary.name.eq_ignore_ascii_case(id_or_name))
    }
}
