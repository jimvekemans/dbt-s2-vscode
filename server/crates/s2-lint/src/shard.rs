//! `shard-key`: the joins on each table, counted across the project, against its
//! shard key.

use std::collections::BTreeMap;

use s2_catalog::RelationKey;
use s2_graph::{ColumnId, ProjectLineage};
use s2_lineage::{
    Block, BlockId, BlockOutput, ColumnRef, Condition, InputRole, InputSource,
    OutputSource, QueryShape, SelectBlock, Transform,
};
use s2_project::{
    Materialization, NodeId, NodeKind, ProjectNode, ProjectSnapshot, RenderVariant,
    TableKind,
};
use s2_sql::sqlparser::tokenizer::Span;

use crate::messages::{self, ShardKeyCounts};
use crate::{Finding, Place, RelatedPlace, Rule};

/// Models crossed, or CTEs followed, before giving up.
const MAX_HOPS: usize = 32;

/// A join between two tables in one model, with its column pairs.
#[derive(Debug, Clone)]
struct TableJoin {
    holder: NodeId,
    at: Span,
    tables: [NodeId; 2],
    /// `(column of tables[0], column of tables[1])`.
    pairs: Vec<(String, String)>,
}

/// The joins that would be local if the table were sharded on `columns`.
#[derive(Debug, Clone, Default)]
struct Candidate {
    joins: Vec<(TableJoin, NodeId)>,
}

#[derive(Debug, Default)]
struct TableCounts {
    local: usize,
    candidates: BTreeMap<Vec<String>, Candidate>,
}

pub(crate) fn check_shard_keys(
    snapshot: &ProjectSnapshot,
    lineage: &ProjectLineage,
) -> Vec<Finding> {
    let joins = gather_table_joins(snapshot, lineage);
    let mut counts: BTreeMap<NodeId, TableCounts> = BTreeMap::new();
    for join in joins {
        let [first, second] = &join.tables;
        let (Some(first_key), Some(second_key)) = (
            find_shard_key(snapshot, first),
            find_shard_key(snapshot, second),
        ) else {
            continue;
        };
        let reversed: Vec<(String, String)> = join
            .pairs
            .iter()
            .map(|(left, right)| (right.clone(), left.clone()))
            .collect();
        if is_local(&first_key, &second_key, &join.pairs) {
            counts.entry(first.clone()).or_default().local += 1;
            counts.entry(second.clone()).or_default().local += 1;
            continue;
        }
        let sides = [
            (first, &first_key, second, &second_key, &join.pairs),
            (second, &second_key, first, &first_key, &reversed),
        ];
        for (table, table_key, other, other_key, pairs) in sides {
            let Some(candidate) = find_candidate(table_key, other_key, pairs) else {
                continue;
            };
            let entry = counts.entry(table.clone()).or_default();
            let joins = &mut entry.candidates.entry(candidate).or_default().joins;
            joins.push((join.clone(), other.clone()));
        }
    }
    counts
        .into_iter()
        .filter_map(|(table, counts)| describe_table(snapshot, &table, counts))
        .collect()
}

fn describe_table(
    snapshot: &ProjectSnapshot,
    table: &NodeId,
    counts: TableCounts,
) -> Option<Finding> {
    let node = snapshot.nodes.get(table)?;
    let mut ranked: Vec<(&Vec<String>, &Candidate)> =
        counts.candidates.iter().collect();
    ranked.sort_by_key(|(_, candidate)| std::cmp::Reverse(candidate.joins.len()));
    let (best_columns, best) = ranked.first()?;
    let best_count = best.joins.len();
    if best_count < 3 || best_count <= 2 * counts.local {
        return None;
    }
    let joins = counts.local
        + ranked
            .iter()
            .map(|(_, candidate)| candidate.joins.len())
            .sum::<usize>();
    let shard_key = find_shard_key(snapshot, table).unwrap_or_default();
    let runner_up = ranked
        .get(1)
        .map(|(columns, candidate)| (columns.as_slice(), candidate.joins.len()));
    let message = messages::shard_key(&ShardKeyCounts {
        table: &node.name,
        shard_key: &shard_key,
        joins,
        local: counts.local,
        candidate: best_columns,
        best: best_count,
        runner_up,
    });
    let mut related: Vec<(String, Span, RelatedPlace)> = Vec::new();
    for (columns, candidate) in &ranked {
        for (join, other) in &candidate.joins {
            let other_name = snapshot
                .nodes
                .get(other)
                .map_or(other.0.as_str(), |found| found.name.as_str());
            let file = snapshot
                .nodes
                .get(&join.holder)
                .and_then(|holder| holder.file_path.as_ref())
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            related.push((
                file,
                join.at,
                RelatedPlace {
                    node: join.holder.clone(),
                    place: Place::Sql {
                        variant: RenderVariant::Normal,
                        span: join.at,
                        relation: None,
                    },
                    message: messages::shard_key_related(columns, other_name),
                },
            ));
        }
    }
    related.sort_by_key(|(file, at, _)| (file.clone(), at.start.line, at.start.column));
    let at = match node.config.shard_key.is_empty() {
        true => Place::Model,
        false => Place::Setting {
            key: "shard_key".to_string(),
            item: None,
        },
    };
    Some(Finding {
        rule: Rule::ShardKey,
        severity: Rule::ShardKey.severity(),
        node: node.id.clone(),
        message,
        at,
        related: related.into_iter().map(|(_, _, place)| place).collect(),
    })
}

/// The shard key SingleStore uses, lowercased; `None` for a reference table or a
/// node that is not a table.
fn find_shard_key(snapshot: &ProjectSnapshot, table: &NodeId) -> Option<Vec<String>> {
    let config = &snapshot.nodes.get(table)?.config;
    if config.table_kind == TableKind::Reference
        || config.has_dropped(&[
            "shard_key",
            "unique_table_key",
            "primary_key",
            "reference",
            "materialized",
        ])
    {
        return None;
    }
    let in_force = [
        &config.shard_key,
        &config.unique_table_key,
        &config.primary_key,
    ]
    .into_iter()
    .find(|columns| !columns.is_empty());
    let columns = in_force.map(|columns| {
        columns
            .iter()
            .map(|column| column.trim().trim_matches(['`', '"']).to_lowercase())
            .collect()
    });
    Some(columns.unwrap_or_default())
}

/// The pairs match both whole shard keys, column by column.
fn is_local(first: &[String], second: &[String], pairs: &[(String, String)]) -> bool {
    !first.is_empty()
        && first.len() == second.len()
        && first
            .iter()
            .zip(second)
            .all(|(left, right)| pairs.contains(&(left.clone(), right.clone())))
}

fn matches_whole(shard_key: &[String], columns: &[&String]) -> bool {
    !shard_key.is_empty() && shard_key.iter().all(|column| columns.contains(&column))
}

/// The table's columns paired with the other's whole shard key, when the join does
/// not match the table's own.
fn find_candidate(
    table_key: &[String],
    other_key: &[String],
    pairs: &[(String, String)],
) -> Option<Vec<String>> {
    let own: Vec<&String> = pairs.iter().map(|(own, _)| own).collect();
    let other: Vec<&String> = pairs.iter().map(|(_, other)| other).collect();
    if !matches_whole(other_key, &other) || matches_whole(table_key, &own) {
        return None;
    }
    other_key
        .iter()
        .map(|column| {
            pairs
                .iter()
                .find(|(_, other)| other == column)
                .map(|(own, _)| own.clone())
        })
        .collect()
}

fn gather_table_joins(
    snapshot: &ProjectSnapshot,
    lineage: &ProjectLineage,
) -> Vec<TableJoin> {
    let mut joins = Vec::new();
    for node in snapshot.enabled_nodes() {
        if node.kind != NodeKind::Model {
            continue;
        }
        let traced = lineage.find_node(&node.id).and_then(|found| {
            found
                .variants
                .iter()
                .find(|traced| traced.variant == RenderVariant::Normal)
        });
        let Some(traced) = traced else {
            continue;
        };
        let shape = &traced.lineage.shape;
        let resolver = Resolver {
            snapshot,
            lineage,
            shape,
        };
        for block in &shape.blocks {
            let Block::Select(select) = block else {
                continue;
            };
            let mut groups: Vec<(&[Condition], Span)> = select
                .joins
                .iter()
                .map(|join| (join.conditions.as_slice(), join.at))
                .collect();
            if let Some(first) = select
                .conditions
                .iter()
                .find(|condition| matches!(condition, Condition::Equality { .. }))
            {
                groups.push((select.conditions.as_slice(), first.at()));
            }
            for (conditions, at) in groups {
                joins.extend(resolver.gather_joins(&node.id, select, conditions, at));
            }
        }
    }
    joins
}

struct Resolver<'a> {
    snapshot: &'a ProjectSnapshot,
    lineage: &'a ProjectLineage,
    shape: &'a QueryShape,
}

impl Resolver<'_> {
    /// One join per pair of tables the equalities connect.
    fn gather_joins(
        &self,
        holder: &NodeId,
        select: &SelectBlock,
        conditions: &[Condition],
        at: Span,
    ) -> Vec<TableJoin> {
        let mut joins: Vec<TableJoin> = Vec::new();
        for condition in conditions {
            let Condition::Equality { left, right, .. } = condition else {
                continue;
            };
            if left.input == right.input {
                continue;
            }
            let (Some(left), Some(right)) = (
                self.resolve_in_select(select, left, 0),
                self.resolve_in_select(select, right, 0),
            ) else {
                continue;
            };
            if left.0 == right.0 {
                continue;
            }
            let (tables, pair) = match left.0 < right.0 {
                true => ([left.0, right.0], (left.1, right.1)),
                false => ([right.0, left.0], (right.1, left.1)),
            };
            match joins.iter_mut().find(|join| join.tables == tables) {
                Some(join) => join.pairs.push(pair),
                None => joins.push(TableJoin {
                    holder: holder.clone(),
                    at,
                    tables,
                    pairs: vec![pair],
                }),
            }
        }
        joins
    }

    fn resolve_in_select(
        &self,
        select: &SelectBlock,
        column: &ColumnRef,
        hops: usize,
    ) -> Option<(NodeId, String)> {
        if hops > MAX_HOPS {
            return None;
        }
        match &select.inputs.get(column.input)?.source {
            InputSource::Relation(key) => self.resolve_relation(key, &column.column),
            InputSource::Block(id) => {
                self.resolve_output(*id, &column.column, hops + 1)
            }
            InputSource::Opaque => None,
        }
    }

    fn resolve_output(
        &self,
        id: BlockId,
        name: &str,
        hops: usize,
    ) -> Option<(NodeId, String)> {
        let Some(Block::Select(select)) = self.shape.block(id) else {
            return None;
        };
        for output in &select.outputs {
            match output {
                BlockOutput::Column {
                    name: output_name,
                    from,
                    ..
                } if output_name.eq_ignore_ascii_case(name) => {
                    return match from {
                        OutputSource::Copy(column) => {
                            self.resolve_in_select(select, column, hops)
                        }
                        OutputSource::Computed => None,
                    };
                }
                _ => {}
            }
        }
        select.outputs.iter().find_map(|output| match output {
            BlockOutput::Star { input, at } => {
                let column = ColumnRef {
                    input: *input,
                    column: name.to_lowercase(),
                    at: *at,
                };
                self.resolve_in_select(select, &column, hops)
            }
            BlockOutput::Column { .. } => None,
        })
    }

    /// Through views and ephemeral models along plain copies, to a table.
    fn resolve_relation(
        &self,
        key: &RelationKey,
        column: &str,
    ) -> Option<(NodeId, String)> {
        let mut node = self.snapshot.enabled_nodes().find(|node| {
            node.relation.database.eq_ignore_ascii_case(&key.database)
                && node.relation.table.eq_ignore_ascii_case(&key.table)
        })?;
        let mut column = column.to_lowercase();
        for _ in 0..MAX_HOPS {
            if node.kind != NodeKind::Model {
                return None;
            }
            match node.config.materialization {
                Materialization::Table | Materialization::Incremental => {
                    return self
                        .has_column(node, &column)
                        .then(|| (node.id.clone(), column));
                }
                Materialization::View | Materialization::Ephemeral => {}
                _ => return None,
            }
            let edges: Vec<_> = self
                .lineage
                .upstream_edges(&ColumnId::new(&node.id, &column))
                .into_iter()
                .filter(|edge| edge.role == InputRole::Value)
                .collect();
            let [edge] = edges.as_slice() else {
                return None;
            };
            if !matches!(edge.transform, Transform::Copied | Transform::Renamed) {
                return None;
            }
            node = self.snapshot.nodes.get(&edge.from.node)?;
            column = edge.from.column.clone();
        }
        None
    }

    /// A star names every column; only a column the table returns is one of its.
    fn has_column(&self, node: &ProjectNode, column: &str) -> bool {
        match self.lineage.find_node(&node.id) {
            Some(found) if !found.columns.is_empty() => {
                found.find_column(column).is_some()
            }
            _ => true,
        }
    }
}
