//! Tracing every node in dependency order, and re-tracing changed ones.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use s2_catalog::{
    Catalog, Column, ColumnOrder, Completeness, RelationKey, RelationSchema,
    SchemaChange, SchemaLookup, SchemaOrigin,
};
use s2_lineage::{
    Confidence, InjectedModel, IssueKind, LineageContext, OutputColumn, QueryLineage,
    ReadKind, Transform, trace_query,
};
use s2_project::{
    CompiledRender, NodeId, NodeKind, ProjectNode, ProjectSnapshot, RenderProblem,
    standardize_columns,
};

use crate::turns::{THREAD_STACK_BYTES, Traced, trace_in_turns};
use crate::{
    ColumnCoverage, NodeColumn, NodeLineage, NodeStatus, NodeSummary, ProjectLineage,
    RefreshReport, UntracedReason, VariantLineage,
};

/// dbt's prefix for the CTE that stands in for an ephemeral model.
const EPHEMERAL_CTE_PREFIX: &str = "__dbt__cte__";

pub fn build_project_lineage(
    snapshot: &ProjectSnapshot,
    catalog: &mut Catalog,
) -> ProjectLineage {
    let mut project = build_unindexed(snapshot, catalog);
    project.rebuild_index();
    project
}

/// Without the edge index, for callers that index once at the end.
pub(crate) fn build_unindexed(
    snapshot: &ProjectSnapshot,
    catalog: &mut Catalog,
) -> ProjectLineage {
    let mut project = ProjectLineage::default();
    project.retrace_nodes(&[], snapshot, catalog);
    project
}

impl ProjectLineage {
    /// Re-traces `changed`, then the dependents of every node whose schema changed.
    /// Sources and seeds are read from the catalog: update their declared schemas
    /// in it first.
    pub fn refresh_nodes(
        &mut self,
        changed: &[NodeId],
        snapshot: &ProjectSnapshot,
        catalog: &mut Catalog,
    ) -> RefreshReport {
        let report = self.retrace_nodes(changed, snapshot, catalog);
        self.rebuild_index();
        report
    }

    /// `refresh_nodes` without the edge index, for callers that index once at the end.
    pub(crate) fn retrace_nodes(
        &mut self,
        changed: &[NodeId],
        snapshot: &ProjectSnapshot,
        catalog: &mut Catalog,
    ) -> RefreshReport {
        let order = self.prepare_structure(snapshot);
        let enabled: HashSet<NodeId> = order.iter().cloned().collect();
        self.nodes.retain(|id, _| enabled.contains(id));
        let injected = gather_injected_models(snapshot);
        let dirty: HashSet<NodeId> = changed.iter().cloned().collect();
        let in_turns =
            trace_in_turns(&order, snapshot, catalog, &injected, &self.nodes, &dirty);
        match in_turns {
            Some(outcomes) => self.apply_turns(order, outcomes, snapshot, catalog),
            None => self.refresh_in_order(order, dirty, snapshot, catalog, &injected),
        }
    }

    fn apply_turns(
        &mut self,
        order: Vec<NodeId>,
        outcomes: Vec<Option<Traced>>,
        snapshot: &ProjectSnapshot,
        catalog: &mut Catalog,
    ) -> RefreshReport {
        let mut report = RefreshReport::default();
        for (id, outcome) in order.into_iter().zip(outcomes) {
            let Some(traced) = outcome else {
                continue;
            };
            if let Some(schema) = traced.registered {
                let key = snapshot.nodes[&id].relation.clone();
                catalog.update_or_create_relation(key, schema);
            }
            if traced.dirties_children {
                report.schema_changed.push(id.clone());
            }
            self.nodes.insert(id.clone(), traced.lineage);
            report.retraced.push(id);
        }
        report
    }

    /// One node after the other: the reference `trace_in_turns` must match.
    fn refresh_in_order(
        &mut self,
        order: Vec<NodeId>,
        mut dirty: HashSet<NodeId>,
        snapshot: &ProjectSnapshot,
        catalog: &mut Catalog,
        injected: &[InjectedModel],
    ) -> RefreshReport {
        let mut report = RefreshReport::default();
        for id in order {
            if !dirty.contains(&id) && self.nodes.contains_key(&id) {
                continue;
            }
            let node = &snapshot.nodes[&id];
            let (lineage, change) =
                trace_and_register(node, snapshot, catalog, injected);
            let previous = self.nodes.insert(id.clone(), lineage);
            let shape_changed = match &previous {
                Some(previous) => differs_for_readers(previous, &self.nodes[&id]),
                None => true,
            };
            if shape_changed || change == SchemaChange::Changed {
                report.schema_changed.push(id.clone());
                dirty.extend(self.children.get(&id).cloned().unwrap_or_default());
            }
            report.retraced.push(id);
        }
        report
    }

    /// Sets the order, children and relation index; returns the enabled nodes in
    /// dependency order.
    fn prepare_structure(&mut self, snapshot: &ProjectSnapshot) -> Vec<NodeId> {
        let order = prepare_dependency_order(snapshot);
        self.children.clear();
        self.relations.clear();
        for id in &order {
            let node = &snapshot.nodes[id];
            let key = fold_key(&node.relation);
            self.relations.entry(key).or_insert(id.clone());
            for parent in &node.depends_on {
                if parent != id {
                    let children = self.children.entry(parent.clone()).or_default();
                    children.push(id.clone());
                }
            }
        }
        self.order = order.clone();
        order
    }
}

/// What a retrace leaves: the lineage, the catalog and the report.
#[cfg(test)]
pub(crate) type Retraced = (ProjectLineage, Catalog, RefreshReport);

#[cfg(test)]
impl ProjectLineage {
    /// From the same start: in turns (panics when they do not apply), and one node
    /// after the other.
    pub(crate) fn retrace_both_ways(
        &self,
        changed: &[NodeId],
        snapshot: &ProjectSnapshot,
        catalog: &Catalog,
    ) -> [Retraced; 2] {
        let dirty: HashSet<NodeId> = changed.iter().cloned().collect();
        let injected = gather_injected_models(snapshot);
        let mut in_turns = self.clone();
        let mut turns_catalog = catalog.clone();
        let order = in_turns.prepare_structure(snapshot);
        let outcomes = trace_in_turns(
            &order,
            snapshot,
            catalog,
            &injected,
            &in_turns.nodes,
            &dirty,
        )
        .expect("turns apply");
        let turns_report =
            in_turns.apply_turns(order.clone(), outcomes, snapshot, &mut turns_catalog);
        let mut in_order = self.clone();
        let mut order_catalog = catalog.clone();
        in_order.prepare_structure(snapshot);
        let order_report = in_order.refresh_in_order(
            order,
            dirty,
            snapshot,
            &mut order_catalog,
            &injected,
        );
        [
            (in_turns, turns_catalog, turns_report),
            (in_order, order_catalog, order_report),
        ]
    }
}

pub(crate) fn fold_key(key: &RelationKey) -> RelationKey {
    RelationKey::new(&key.database.to_lowercase(), &key.table.to_lowercase())
}

/// What the models downstream read of it: column names, their types, and openness.
pub(crate) fn differs_for_readers(left: &NodeLineage, right: &NodeLineage) -> bool {
    let columns = |lineage: &NodeLineage| -> Vec<(String, Option<String>)> {
        lineage
            .columns
            .iter()
            .map(|column| (column.name.to_lowercase(), column.data_type.clone()))
            .collect()
    };
    columns(left) != columns(right) || left.completeness != right.completeness
}

/// Whether a model that reads its own relation is traced once more against `registered`.
pub(crate) fn differs_in_columns(
    seen: &RelationSchema,
    registered: &RelationSchema,
) -> bool {
    let types = |schema: &RelationSchema| -> Vec<Option<String>> {
        schema
            .columns
            .iter()
            .map(|column| column.data_type.clone())
            .collect()
    };
    seen.differs_in_shape(registered) || types(seen) != types(registered)
}

/// Where the warehouse gave a model's column a type, that type wins over the inferred
/// one, as the catalog keeps it.
pub(crate) fn apply_warehouse_types(
    lineage: &mut NodeLineage,
    catalog: &Catalog,
    key: &RelationKey,
) {
    for column in &mut lineage.columns {
        if let Some(data_type) = catalog.find_warehouse_type(key, &column.name) {
            column.data_type = Some(data_type.to_string());
        }
    }
}

/// Kahn's algorithm over enabled nodes, ties broken by id; a cycle's nodes follow
/// at the end in id order.
fn prepare_dependency_order(snapshot: &ProjectSnapshot) -> Vec<NodeId> {
    let enabled: BTreeSet<&NodeId> =
        snapshot.enabled_nodes().map(|node| &node.id).collect();
    let mut waiting_on: HashMap<&NodeId, usize> = HashMap::new();
    let mut children: HashMap<&NodeId, Vec<&NodeId>> = HashMap::new();
    for id in &enabled {
        let parents: BTreeSet<&NodeId> = snapshot.nodes[*id]
            .depends_on
            .iter()
            .filter(|parent| *parent != *id && enabled.contains(parent))
            .collect();
        waiting_on.insert(id, parents.len());
        for parent in parents {
            children.entry(parent).or_default().push(id);
        }
    }
    let mut ready: BTreeSet<&NodeId> = enabled
        .iter()
        .filter(|id| waiting_on[*id] == 0)
        .copied()
        .collect();
    let mut order = Vec::with_capacity(enabled.len());
    while let Some(id) = ready.pop_first() {
        order.push(id.clone());
        for child in children.get(id).map(Vec::as_slice).unwrap_or_default() {
            let count = waiting_on.get_mut(child).expect("every child is enabled");
            *count -= 1;
            if *count == 0 {
                ready.insert(child);
            }
        }
    }
    let placed: HashSet<NodeId> = order.iter().cloned().collect();
    let in_cycle = enabled.into_iter().filter(|id| !placed.contains(*id));
    order.extend(in_cycle.cloned());
    order
}

pub(crate) fn gather_injected_models(snapshot: &ProjectSnapshot) -> Vec<InjectedModel> {
    let mut injected = Vec::new();
    for node in snapshot.enabled_nodes().filter(|node| node.is_ephemeral()) {
        for name in [&node.relation.table, &node.name] {
            let cte_name = format!("{EPHEMERAL_CTE_PREFIX}{name}");
            if !injected
                .iter()
                .any(|known: &InjectedModel| known.cte_name == cte_name)
            {
                injected.push(InjectedModel {
                    cte_name,
                    relation: node.relation.clone(),
                });
            }
        }
    }
    injected
}

fn trace_and_register(
    node: &ProjectNode,
    snapshot: &ProjectSnapshot,
    catalog: &mut Catalog,
    injected: &[InjectedModel],
) -> (NodeLineage, SchemaChange) {
    let summary = prepare_summary(node);
    match node.kind {
        NodeKind::Source | NodeKind::Seed => {
            let lineage = prepare_declared_lineage(summary, catalog, &node.relation);
            (lineage, SchemaChange::Unchanged)
        }
        NodeKind::Model | NodeKind::Snapshot => {
            trace_and_register_model(node, summary, snapshot, catalog, injected)
        }
    }
}

/// A model that reads its own relation (incremental) is traced against its YAML
/// columns first, then once more against its inferred schema.
fn trace_and_register_model(
    node: &ProjectNode,
    summary: NodeSummary,
    snapshot: &ProjectSnapshot,
    catalog: &mut Catalog,
    injected: &[InjectedModel],
) -> (NodeLineage, SchemaChange) {
    let key = node.relation.clone();
    let first_time = catalog.find_relation(&key).is_none();
    if first_time {
        catalog.update_or_create_relation(key.clone(), prepare_fallback_schema(node));
    }
    let mut lineage = trace_model(node, summary.clone(), snapshot, catalog, injected);
    apply_warehouse_types(&mut lineage, catalog, &key);
    let registered = prepare_model_schema(node, &lineage);
    let seen = catalog.find_relation(&key).map(|(_, seen)| seen.clone());
    let change = catalog.update_or_create_relation(key.clone(), registered.clone());
    let differs = seen.is_none_or(|seen| differs_in_columns(&seen, &registered));
    if differs && reads_own_relation(&lineage) {
        lineage = trace_model(node, summary, snapshot, catalog, injected);
        apply_warehouse_types(&mut lineage, catalog, &key);
        catalog.update_or_create_relation(key, prepare_model_schema(node, &lineage));
    }
    match first_time {
        true => (lineage, SchemaChange::Created),
        false => (lineage, change),
    }
}

pub(crate) fn reads_own_relation(lineage: &NodeLineage) -> bool {
    lineage.variants.iter().any(|variant| {
        let reads = &variant.lineage.relations_read;
        reads.iter().any(|read| read.kind == ReadKind::OwnRelation)
    })
}

pub(crate) fn prepare_summary(node: &ProjectNode) -> NodeSummary {
    NodeSummary {
        id: node.id.clone(),
        kind: node.kind,
        name: node.name.clone(),
        relation: node.relation.clone(),
        materialization: node.config.materialization,
        node_color: node.config.node_color.clone(),
        tags: node.config.tags.clone(),
        depends_on: node.depends_on.clone(),
        documented_columns: node
            .declared_columns
            .iter()
            .map(|column| column.name.clone())
            .collect(),
    }
}

pub(crate) fn prepare_declared_lineage(
    summary: NodeSummary,
    catalog: &Catalog,
    relation: &RelationKey,
) -> NodeLineage {
    let open = RelationSchema::open();
    let schema = match catalog.find_relation(relation) {
        Some((_, schema)) => schema,
        None => &open,
    };
    let columns = schema
        .columns
        .iter()
        .map(|column| NodeColumn {
            name: column.name.clone(),
            data_type: column.data_type.clone(),
            coverage: ColumnCoverage::Declared,
            detail: None,
        })
        .collect();
    NodeLineage {
        summary,
        status: NodeStatus::Declared,
        problems: Vec::new(),
        columns,
        completeness: schema.completeness,
        variants: Vec::new(),
    }
}

/// Every render variant is traced; the node fails only if none traces.
pub(crate) fn trace_model(
    node: &ProjectNode,
    summary: NodeSummary,
    snapshot: &ProjectSnapshot,
    catalog: &(dyn SchemaLookup + Sync),
    injected: &[InjectedModel],
) -> NodeLineage {
    let render_problems = gather_render_problems(node, snapshot);
    trace_model_reporting(node, summary, snapshot, catalog, injected, render_problems)
}

/// `trace_model` with the render problems given rather than read from the snapshot.
pub(crate) fn trace_model_reporting(
    node: &ProjectNode,
    summary: NodeSummary,
    snapshot: &ProjectSnapshot,
    catalog: &(dyn SchemaLookup + Sync),
    injected: &[InjectedModel],
    render_problems: Vec<String>,
) -> NodeLineage {
    let trace_variant = |render: &CompiledRender| {
        let context = LineageContext {
            schemas: catalog,
            default_database: snapshot.default_database.clone(),
            model: Some(node.relation.clone()),
            injected_models: injected,
        };
        trace_render(&render.sql, &context)
    };
    // An incremental model's two renders are about as long as each other.
    let traced: Vec<_> = match node.renders.as_slice() {
        [first, second] => std::thread::scope(|scope| {
            let spawned = std::thread::Builder::new()
                .stack_size(THREAD_STACK_BYTES)
                .spawn_scoped(scope, || trace_variant(second));
            let first = trace_variant(first);
            // When no thread can start, the second render is traced after the first.
            let second = match spawned {
                Ok(thread) => thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                Err(_) => trace_variant(second),
            };
            vec![first, second]
        }),
        renders => renders.iter().map(trace_variant).collect(),
    };
    let mut variants = Vec::new();
    let mut problems = Vec::new();
    let mut failure = NodeStatus::NotCompiled;
    for (render, traced) in node.renders.iter().zip(traced) {
        match traced {
            Ok((mut lineage, parse_problems)) => {
                explain_unknown_relations(&mut lineage, snapshot);
                problems.extend(parse_problems);
                variants.push(VariantLineage {
                    variant: render.variant,
                    lineage,
                });
            }
            Err((status, message)) => {
                failure = status;
                problems.push(format!("{:?}: {message}", render.variant));
            }
        }
    }
    problems.extend(render_problems);
    match variants.is_empty() {
        true => prepare_fallback_lineage(node, summary, failure, problems),
        false => prepare_traced_lineage(summary, variants, problems),
    }
}

/// An unknown relation is one no node of the project declares; say what the project
/// does declare in its database, which tells a missing source entry from a typo.
fn explain_unknown_relations(lineage: &mut QueryLineage, snapshot: &ProjectSnapshot) {
    let reads = &lineage.relations_read;
    let unknown = lineage
        .issues
        .iter_mut()
        .filter(|issue| issue.kind == IssueKind::UnknownRelation);
    for issue in unknown {
        let Some(read) = reads.iter().find(|read| read.at == issue.at) else {
            continue;
        };
        let RelationKey { database, table } = &read.relation;
        let declared_there = snapshot
            .enabled_nodes()
            .filter(|node| node.relation.database.eq_ignore_ascii_case(database))
            .count();
        issue.message = match declared_there {
            0 => format!(
                "{database}.{table} is unknown: the project declares nothing in \
                 database {database}; its columns are unknown"
            ),
            count => format!(
                "{database}.{table} is unknown: no source, seed or model declares it, \
                 though {count} other relations in {database} are; its columns are \
                 unknown"
            ),
        };
    }
}

fn gather_render_problems(
    node: &ProjectNode,
    snapshot: &ProjectSnapshot,
) -> Vec<String> {
    describe_render_problems(node, &snapshot.problems)
}

pub(crate) fn describe_render_problems(
    node: &ProjectNode,
    problems: &[RenderProblem],
) -> Vec<String> {
    problems
        .iter()
        .filter(|problem| problem.node == node.id)
        .map(|problem| format!("{:?}: {}", problem.variant, problem.message))
        .collect()
}

/// Parse problems of other statements (a `sql_header`) do not fail the model.
fn trace_render(
    sql: &str,
    context: &LineageContext,
) -> Result<(QueryLineage, Vec<String>), (NodeStatus, String)> {
    let parsed = s2_sql::parse_statements(sql);
    let problems: Vec<String> = parsed
        .problems
        .iter()
        .map(|problem| problem.message.clone())
        .collect();
    let Some(query) = s2_sql::find_model_query(&parsed) else {
        return match problems.first() {
            Some(message) => Err((NodeStatus::ParseFailed, message.clone())),
            None => Err((NodeStatus::NoModelQuery, "no query statement".to_string())),
        };
    };
    match catch_unwind(AssertUnwindSafe(|| {
        trace_query(query, &parsed.text, context)
    })) {
        Ok(lineage) => Ok((lineage, problems)),
        Err(_) => Err((NodeStatus::TraceFailed, "the resolver panicked".to_string())),
    }
}

/// YAML columns stand in so that downstream models still connect.
fn prepare_fallback_lineage(
    node: &ProjectNode,
    summary: NodeSummary,
    status: NodeStatus,
    problems: Vec<String>,
) -> NodeLineage {
    let reason = match status {
        NodeStatus::ParseFailed => UntracedReason::NodeNotParsed,
        NodeStatus::NoModelQuery => UntracedReason::NoModelQuery,
        NodeStatus::TraceFailed => UntracedReason::TraceFailed,
        _ => UntracedReason::NodeNotCompiled,
    };
    let columns = standardize_columns(node)
        .into_iter()
        .map(|column| NodeColumn {
            name: column.name,
            data_type: column.data_type,
            coverage: ColumnCoverage::Untraced(reason),
            detail: problems.first().cloned(),
        })
        .collect();
    NodeLineage {
        summary,
        status,
        problems,
        columns,
        completeness: Completeness::Open,
        variants: Vec::new(),
    }
}

/// Columns of all variants, the first variant's order first.
fn prepare_traced_lineage(
    summary: NodeSummary,
    variants: Vec<VariantLineage>,
    problems: Vec<String>,
) -> NodeLineage {
    let mut columns: Vec<NodeColumn> = Vec::new();
    for variant in &variants {
        for output in &variant.lineage.outputs {
            if columns
                .iter()
                .any(|known| known.name.eq_ignore_ascii_case(&output.name))
            {
                continue;
            }
            let same_name = gather_outputs_named(&variants, &output.name);
            let (coverage, detail) = prepare_coverage(&same_name, &variants);
            columns.push(NodeColumn {
                name: output.name.clone(),
                data_type: output.data_type.clone(),
                coverage,
                detail,
            });
        }
    }
    let any_open = variants
        .iter()
        .any(|variant| variant.lineage.schema.completeness == Completeness::Open);
    NodeLineage {
        summary,
        status: NodeStatus::Traced,
        problems,
        columns,
        completeness: match any_open {
            true => Completeness::Open,
            false => Completeness::Closed,
        },
        variants,
    }
}

fn gather_outputs_named<'a>(
    variants: &'a [VariantLineage],
    name: &str,
) -> Vec<&'a OutputColumn> {
    variants
        .iter()
        .flat_map(|variant| &variant.lineage.outputs)
        .filter(|output| output.name.eq_ignore_ascii_case(name))
        .collect()
}

/// No inputs is fine for `count(*)`, `now()` or a literal; it is untraced when a bare
/// reference did not resolve or a lineage issue sits inside the select item.
fn prepare_coverage(
    outputs: &[&OutputColumn],
    variants: &[VariantLineage],
) -> (ColumnCoverage, Option<String>) {
    let worst = outputs
        .iter()
        .flat_map(|output| &output.inputs)
        .map(|input| input.confidence)
        .max();
    if let Some(confidence) = worst {
        return (ColumnCoverage::Traced(confidence), None);
    }
    let issue_inside = outputs
        .iter()
        .find_map(|output| find_issue_inside(output, variants));
    let unresolved_reference = outputs
        .iter()
        .any(|output| output.transform == Transform::Computed);
    if issue_inside.is_none() && !unresolved_reference {
        return (ColumnCoverage::Traced(Confidence::Certain), None);
    }
    let detail = issue_inside.or_else(|| find_issue_naming(outputs[0], variants));
    let coverage = ColumnCoverage::Untraced(UntracedReason::InputsUnresolved);
    (coverage, detail)
}

/// The first lineage issue reported inside the select item.
fn find_issue_inside(
    output: &OutputColumn,
    variants: &[VariantLineage],
) -> Option<String> {
    let item = output.computed_at;
    let position = |at: s2_sql::sqlparser::tokenizer::Location| (at.line, at.column);
    variants
        .iter()
        .flat_map(|variant| &variant.lineage.issues)
        .find(|issue| {
            position(issue.at.start) >= position(item.start)
                && position(issue.at.end) <= position(item.end)
        })
        .map(|issue| format!("{:?}: {}", issue.kind, issue.message))
}

/// For a column passed on by a star: the issue that names it, e.g. `` `t.x` ``.
fn find_issue_naming(
    output: &OutputColumn,
    variants: &[VariantLineage],
) -> Option<String> {
    let name = output.name.to_lowercase();
    variants
        .iter()
        .flat_map(|variant| &variant.lineage.issues)
        .find(|issue| {
            let message = issue.message.to_lowercase();
            message.contains(&format!("`{name}`"))
                || message.contains(&format!(".{name}`"))
        })
        .map(|issue| format!("{:?}: {}", issue.kind, issue.message))
}

pub(crate) fn prepare_fallback_schema(node: &ProjectNode) -> RelationSchema {
    RelationSchema {
        columns: standardize_columns(node),
        completeness: Completeness::Open,
        order: ColumnOrder::Untrusted,
        origin: SchemaOrigin::Declared,
    }
}

/// Inferred when traced; otherwise the YAML columns, open.
pub(crate) fn prepare_model_schema(
    node: &ProjectNode,
    lineage: &NodeLineage,
) -> RelationSchema {
    if lineage.status != NodeStatus::Traced {
        return prepare_fallback_schema(node);
    }
    let columns = lineage
        .columns
        .iter()
        .map(|column| Column {
            name: column.name.clone(),
            data_type: column.data_type.clone(),
        })
        .collect();
    let all_trusted = lineage
        .variants
        .iter()
        .all(|variant| variant.lineage.schema.order == ColumnOrder::Trusted);
    RelationSchema {
        columns,
        completeness: lineage.completeness,
        order: match all_trusted {
            true => ColumnOrder::Trusted,
            false => ColumnOrder::Untrusted,
        },
        origin: SchemaOrigin::Inferred,
    }
}
