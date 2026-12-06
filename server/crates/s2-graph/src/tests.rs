mod typing;

use std::collections::BTreeMap;
use std::path::Path;

use s2_catalog::{Catalog, DatabaseName, RelationKey};
use s2_catalog::{Completeness, SchemaLookup};
use s2_lineage::{Confidence, InputRole, IssueKind, UsageRole};
use s2_project::{
    ArtifactProject, CompiledRender, DeclaredColumn, Materialization, NodeConfig,
    ProjectNode, ProjectSnapshot, ProjectSource, RenderVariant, SourceColumns,
    gather_declared_schemas,
};

use super::*;

fn config(materialization: Materialization) -> NodeConfig {
    NodeConfig {
        materialization,
        ..NodeConfig::default()
    }
}

fn declared(names: &[&str]) -> Vec<DeclaredColumn> {
    names
        .iter()
        .map(|name| DeclaredColumn {
            name: name.to_string(),
            data_type: None,
            description: String::new(),
        })
        .collect()
}

/// `raw.<name>` with the given columns.
fn source(name: &str, columns: &[&str]) -> ProjectNode {
    ProjectNode {
        id: NodeId(format!("source.shop.raw.{name}")),
        kind: NodeKind::Source,
        name: name.to_string(),
        relation: RelationKey::new("raw", name),
        file_path: None,
        yaml_path: None,
        depends_on: Vec::new(),
        declared_columns: declared(columns),
        config: config(Materialization::Other),
        renders: Vec::new(),
        csv_header: None,
    }
}

/// `<database>.<name>`, compiled once with `sql`.
fn model_in(database: &str, name: &str, sql: &str, parents: &[&str]) -> ProjectNode {
    let render = CompiledRender {
        variant: RenderVariant::Normal,
        sql: sql.to_string(),
        compiled_path: None,
        source_map: None,
    };
    ProjectNode {
        id: model_id(name),
        kind: NodeKind::Model,
        name: name.to_string(),
        relation: RelationKey::new(database, name),
        file_path: None,
        yaml_path: None,
        depends_on: parents
            .iter()
            .map(|parent| NodeId(parent.to_string()))
            .collect(),
        declared_columns: Vec::new(),
        config: config(Materialization::View),
        renders: vec![render],
        csv_header: None,
    }
}

fn model(name: &str, sql: &str, parents: &[&str]) -> ProjectNode {
    model_in("dw", name, sql, parents)
}

fn model_id(name: &str) -> NodeId {
    NodeId(format!("model.shop.{name}"))
}

fn column(node: &str, column: &str) -> ColumnId {
    let node = match node.starts_with("source.") {
        true => NodeId(node.to_string()),
        false => model_id(node),
    };
    ColumnId::new(&node, column)
}

fn snapshot(nodes: Vec<ProjectNode>) -> ProjectSnapshot {
    ProjectSnapshot {
        project_name: "shop".to_string(),
        project_root: None,
        default_database: DatabaseName("dw".to_string()),
        nodes: nodes
            .into_iter()
            .map(|node| (node.id.clone(), node))
            .collect::<BTreeMap<_, _>>(),
        problems: Vec::new(),
        load_problems: Vec::new(),
    }
}

fn build(snapshot: &ProjectSnapshot) -> (Catalog, ProjectLineage) {
    let mut catalog = gather_declared_schemas(snapshot, SourceColumns::Complete);
    let lineage = build_project_lineage(snapshot, &mut catalog);
    (catalog, lineage)
}

fn render_steps(trace: &ColumnTrace) -> Vec<String> {
    trace
        .steps
        .iter()
        .map(|step| {
            let edge = &step.edge;
            format!(
                "{} {}.{} -> {}.{}",
                step.hop,
                edge.from.node.0,
                edge.from.column,
                edge.to.node.0,
                edge.to.column
            )
        })
        .collect()
}

fn three_model_chain() -> ProjectSnapshot {
    snapshot(vec![
        source("orders", &["id", "amount", "status"]),
        model(
            "stg_orders",
            "select id, amount from `raw`.`orders`",
            &["source.shop.raw.orders"],
        ),
        model(
            "int_orders",
            "select id, amount * 2 as doubled from dw.stg_orders",
            &["model.shop.stg_orders"],
        ),
        model(
            "fct_orders",
            "select doubled as total from int_orders",
            &["model.shop.int_orders"],
        ),
    ])
}

#[test]
fn traces_a_column_across_three_models() {
    let (_, lineage) = build(&three_model_chain());
    let trace =
        lineage.trace_upstream(&column("fct_orders", "TOTAL"), Depth::Unlimited);
    assert_eq!(
        render_steps(&trace),
        [
            "1 model.shop.int_orders.doubled -> model.shop.fct_orders.total",
            "2 model.shop.stg_orders.amount -> model.shop.int_orders.doubled",
            "3 source.shop.raw.orders.amount -> model.shop.stg_orders.amount",
        ]
    );
    assert!(!trace.truncated);
    assert_eq!(trace.steps[0].edge.transform, Transform::Renamed);
    assert_eq!(trace.steps[1].edge.transform, Transform::Computed);

    let first_hop =
        lineage.trace_upstream(&column("fct_orders", "total"), Depth::Hops(1));
    assert_eq!(first_hop.steps.len(), 1);
    assert!(first_hop.truncated);

    let down = lineage.trace_downstream(
        &column("source.shop.raw.orders", "amount"),
        Depth::Unlimited,
    );
    let reached: Vec<&ColumnId> = down.steps.iter().map(|step| &step.edge.to).collect();
    assert_eq!(reached.last().unwrap(), &&column("fct_orders", "total"));
}

#[test]
fn refresh_retraces_dependents_only_when_schema_changed() {
    let mut nodes = vec![
        source("orders", &["id", "amount", "status"]),
        model(
            "a",
            "select id, amount from raw.orders",
            &["source.shop.raw.orders"],
        ),
        model("b", "select id from dw.a", &["model.shop.a"]),
        model("c", "select id from dw.b", &["model.shop.b"]),
    ];
    let (mut catalog, mut lineage) = build(&snapshot(nodes.clone()));

    nodes[1].renders[0].sql =
        "select id, amount from raw.orders where status = 'done'".to_string();
    let report =
        lineage.refresh_nodes(&[model_id("a")], &snapshot(nodes.clone()), &mut catalog);
    assert_eq!(report.retraced, [model_id("a")]);
    assert!(report.schema_changed.is_empty());

    nodes[1].renders[0].sql = "select id, amount, status from raw.orders".to_string();
    let report =
        lineage.refresh_nodes(&[model_id("a")], &snapshot(nodes.clone()), &mut catalog);
    assert_eq!(report.retraced, [model_id("a"), model_id("b")]);
    assert_eq!(report.schema_changed, [model_id("a")]);
    let status = lineage
        .find_node(&model_id("a"))
        .unwrap()
        .find_column("status");
    assert!(status.is_some());
    let trace = lineage.trace_upstream(&column("c", "id"), Depth::Unlimited);
    assert_eq!(trace.steps.len(), 3);
}

#[test]
fn impact_separates_value_flow_from_filter_and_join_use() {
    let nodes = vec![
        source("orders", &["id", "customer_id", "amount", "status"]),
        source("customers", &["id", "name"]),
        model(
            "stg_orders",
            "select o.id, o.amount, c.name from raw.orders as o \
             join raw.customers as c on c.id = o.customer_id \
             where o.status = 'done'",
            &["source.shop.raw.orders", "source.shop.raw.customers"],
        ),
        model_in(
            "marts",
            "fct_orders",
            "select id, amount from dw.stg_orders",
            &["model.shop.stg_orders"],
        ),
    ];
    let (_, lineage) = build(&snapshot(nodes));

    let status = lineage.gather_impact(&[column("source.shop.raw.orders", "status")]);
    assert_eq!(status.layers.len(), 1);
    assert!(status.layers[0].value_flow.is_empty());
    let uses: Vec<(&str, UsageRole)> = status.layers[0]
        .row_uses
        .iter()
        .map(|row_use| (row_use.node.0.as_str(), row_use.role))
        .collect();
    assert_eq!(uses, [("model.shop.stg_orders", UsageRole::Filter)]);

    let amount = lineage.gather_impact(&[column("source.shop.raw.orders", "amount")]);
    let layers: Vec<(&str, Vec<String>)> = amount
        .layers
        .iter()
        .map(|layer| {
            let columns = layer
                .value_flow
                .iter()
                .map(|impacted| format!("{}@{}", impacted.column.column, impacted.hop))
                .collect();
            (layer.database.as_str(), columns)
        })
        .collect();
    assert_eq!(
        layers,
        [
            ("dw", vec!["amount@1".to_string()]),
            ("marts", vec!["amount@2".to_string()])
        ]
    );
    assert!(amount.layers.iter().all(|layer| layer.row_uses.is_empty()));

    let key = lineage.gather_impact(&[column("source.shop.raw.customers", "id")]);
    assert_eq!(key.layers[0].row_uses[0].role, UsageRole::JoinKey);
}

#[test]
fn counting_the_impact_of_a_column_adds_up_its_report() {
    let nodes = vec![
        source("orders", &["id", "customer_id", "amount", "status"]),
        source("customers", &["id", "name"]),
        model(
            "stg_orders",
            "select o.id, o.amount, c.name from raw.orders as o \
             join raw.customers as c on c.id = o.customer_id \
             where o.status = 'done'",
            &["source.shop.raw.orders", "source.shop.raw.customers"],
        ),
        model_in(
            "marts",
            "fct_orders",
            "select id, amount, amount + 1 as next_amount from dw.stg_orders",
            &["model.shop.stg_orders"],
        ),
        model_in(
            "marts",
            "fct_big",
            "select id from dw.stg_orders where amount > 100",
            &["model.shop.stg_orders"],
        ),
    ];
    let (_, lineage) = build(&snapshot(nodes));
    let mut counted = 0;
    for node in lineage.nodes() {
        for node_column in &node.columns {
            let column = column(&node.summary.id.0, &node_column.name);
            let report = lineage.gather_impact(std::slice::from_ref(&column));
            let flowing: Vec<&ColumnId> = report
                .layers
                .iter()
                .flat_map(|layer| layer.value_flow.iter().map(|item| &item.column))
                .collect();
            let models: std::collections::BTreeSet<&NodeId> =
                flowing.iter().map(|column| &column.node).collect();
            let row_use_models: std::collections::BTreeSet<&NodeId> = report
                .layers
                .iter()
                .flat_map(|layer| layer.row_uses.iter().map(|item| &item.node))
                .collect();
            assert_eq!(
                lineage.count_impact(&column),
                ImpactCounts {
                    columns: flowing.len(),
                    models: models.len(),
                    row_use_models: row_use_models.len(),
                },
                "{column:?}"
            );
            counted += 1;
        }
    }
    assert!(counted >= 10, "{counted}");
    let amount = lineage.count_impact(&column("source.shop.raw.orders", "amount"));
    assert_eq!(
        amount,
        ImpactCounts {
            columns: 3,
            models: 2,
            row_use_models: 1
        }
    );
}

#[test]
fn coverage_counts_every_untraced_column_with_a_reason() {
    let mut not_compiled = model("not_compiled", "", &["source.shop.raw.orders"]);
    not_compiled.renders.clear();
    not_compiled.declared_columns = declared(&["id", "amount"]);
    let mut documented = model(
        "documented",
        "select id, missing_column, 1 as one, count(*) as n from raw.orders group by id",
        &["source.shop.raw.orders"],
    );
    documented.declared_columns = declared(&["id", "not_in_output"]);
    let nodes = vec![
        source("orders", &["id", "amount"]),
        not_compiled,
        documented,
    ];
    let project_snapshot = snapshot(nodes);
    let (_, lineage) = build(&project_snapshot);

    let coverage = lineage.summarize_coverage(&project_snapshot);
    let untraced: Vec<(String, UntracedReason)> = coverage
        .untraced
        .iter()
        .map(|column| {
            (
                format!("{}.{}", column.column.node.0, column.column.column),
                column.reason,
            )
        })
        .collect();
    assert_eq!(
        untraced,
        [
            (
                "model.shop.documented.missing_column".to_string(),
                UntracedReason::InputsUnresolved
            ),
            (
                "model.shop.not_compiled.id".to_string(),
                UntracedReason::NodeNotCompiled
            ),
            (
                "model.shop.not_compiled.amount".to_string(),
                UntracedReason::NodeNotCompiled
            ),
        ]
    );
    let detail = coverage.untraced[0].detail.as_deref().unwrap();
    assert!(detail.contains("UnknownColumn"), "{detail}");

    let totals = coverage.totals;
    assert_eq!(
        (totals.models, totals.compiled, totals.parsed, totals.traced),
        (2, 1, 1, 1)
    );
    assert_eq!(totals.columns.certain, 3);
    assert_eq!(totals.columns.untraced, 3);
    assert_eq!(totals.documented_models, 2);
    assert_eq!(totals.documented_missing, 1);
    let documented_node = &coverage
        .nodes
        .iter()
        .find(|node| node.node == model_id("documented"))
        .unwrap();
    assert_eq!(
        documented_node.documented,
        DocumentedCheck::Missing(vec![MissingColumn {
            name: "not_in_output".to_string(),
            reason: MissingReason::NotInSql,
        }])
    );
    assert_eq!(coverage.node_statuses[&NodeStatus::NotCompiled], 1);
    assert_eq!(coverage.lineage_issues[&IssueKind::UnknownColumn], 1);
}

#[test]
fn unparseable_model_keeps_downstream_chain_connected() {
    let mut broken = model(
        "broken",
        "select from from where",
        &["source.shop.raw.orders"],
    );
    broken.declared_columns = declared(&["id"]);
    let nodes = vec![
        source("orders", &["id"]),
        broken,
        model(
            "after",
            "select id, extra from dw.broken",
            &["model.shop.broken"],
        ),
    ];
    let (_, lineage) = build(&snapshot(nodes));

    let node = lineage.find_node(&model_id("broken")).unwrap();
    assert_eq!(node.status, NodeStatus::ParseFailed);
    assert_eq!(
        node.columns[0].coverage,
        ColumnCoverage::Untraced(UntracedReason::NodeNotParsed)
    );
    let trace = lineage.trace_upstream(&column("after", "id"), Depth::Unlimited);
    assert_eq!(
        render_steps(&trace),
        ["1 model.shop.broken.id -> model.shop.after.id"]
    );
    let extra = lineage
        .find_node(&model_id("after"))
        .unwrap()
        .find_column("extra");
    assert_eq!(
        extra.unwrap().coverage,
        ColumnCoverage::Traced(s2_lineage::Confidence::ThroughUnknownColumns)
    );
}

#[test]
fn incremental_model_unions_both_variants_and_reads_itself_without_a_cycle() {
    let mut incremental = model(
        "inc",
        "select s.id, s.v + coalesce((select max(v) from dw.inc), 0) as v \
         from raw.orders as s where s.id > (select max(id) from dw.inc)",
        &["source.shop.raw.orders"],
    );
    incremental.config.materialization = Materialization::Incremental;
    incremental.renders.push(CompiledRender {
        variant: RenderVariant::FullRefresh,
        sql: "select s.id, s.v from raw.orders as s".to_string(),
        compiled_path: None,
        source_map: None,
    });
    let nodes = vec![source("orders", &["id", "v"]), incremental];
    let (_, lineage) = build(&snapshot(nodes));

    let edges = lineage.upstream_edges(&column("inc", "v"));
    let rendered: Vec<(String, Vec<RenderVariant>)> = edges
        .iter()
        .map(|edge| {
            (
                format!("{}.{}", edge.from.node.0, edge.from.column),
                edge.variants.clone(),
            )
        })
        .collect();
    assert_eq!(
        rendered,
        [
            (
                "source.shop.raw.orders.v".to_string(),
                vec![RenderVariant::Normal, RenderVariant::FullRefresh]
            ),
            ("model.shop.inc.v".to_string(), vec![RenderVariant::Normal]),
        ]
    );
    let self_filter = lineage.row_uses_of(&column("inc", "id"));
    assert_eq!(self_filter[0].node, model_id("inc"));
    assert_eq!(self_filter[0].role, UsageRole::Filter);
    let trace = lineage.trace_upstream(&column("inc", "v"), Depth::Unlimited);
    assert_eq!(trace.steps.len(), 2);
}

#[test]
fn ephemeral_cte_points_at_the_ephemeral_model() {
    let mut ephemeral = model(
        "customer_names",
        "select id, upper(name) as name from raw.customers",
        &["source.shop.raw.customers"],
    );
    ephemeral.config.materialization = Materialization::Ephemeral;
    let consumer = model(
        "orders_named",
        "with __dbt__cte__customer_names as (\
         select id, upper(name) as name from raw.customers) \
         select c.name as customer_name from __dbt__cte__customer_names as c",
        &["model.shop.customer_names"],
    );
    let nodes = vec![source("customers", &["id", "name"]), ephemeral, consumer];
    let (_, lineage) = build(&snapshot(nodes));

    let trace = lineage
        .trace_upstream(&column("orders_named", "customer_name"), Depth::Unlimited);
    assert_eq!(
        render_steps(&trace),
        [
            "1 model.shop.customer_names.name -> model.shop.orders_named.customer_name",
            "2 source.shop.raw.customers.name -> model.shop.customer_names.name",
        ]
    );
}

#[test]
fn relation_outside_the_project_gets_its_own_column_ids() {
    let nodes = vec![model("m", "select a from ext.t", &[])];
    let (_, lineage) = build(&snapshot(nodes));
    let edges = lineage.upstream_edges(&column("m", "a"));
    assert_eq!(edges[0].from.node.0, "relation.ext.t");
    assert_eq!(edges[0].role, InputRole::Value);
}

#[test]
fn neighbourhood_holds_nodes_and_edges_within_reach() {
    let (_, lineage) = build(&three_model_chain());
    let reach = Reach {
        upstream: Depth::Hops(1),
        downstream: Depth::Hops(1),
    };
    let around = lineage.select_neighbourhood(&model_id("int_orders"), reach);
    let nodes: Vec<(&str, i32)> = around
        .nodes
        .iter()
        .map(|node| (node.summary.name.as_str(), node.distance))
        .collect();
    assert_eq!(
        nodes,
        [("stg_orders", -1), ("int_orders", 0), ("fct_orders", 1)]
    );
    assert_eq!(around.node_edges.len(), 2);
    assert!(around.column_edges.iter().all(|edge| {
        edge.from.node != NodeId("source.shop.raw.orders".to_string())
    }));
    assert_eq!(around.column_edges.len(), 3);
}

#[test]
fn builds_lineage_from_the_artifact_fixture() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/artifacts/shop");
    let snapshot = ArtifactProject::open(&fixture.join("target"))
        .with_project_directory(&fixture)
        .with_full_refresh_artifacts(&fixture.join("target_full_refresh"))
        .load_project()
        .unwrap();
    let (_, lineage) = build(&snapshot);

    let name = ColumnId::new(&model_id("fct_orders"), "customer_name");
    let trace = lineage.trace_upstream(&name, Depth::Unlimited);
    assert_eq!(
        render_steps(&trace),
        [
            "1 model.shop.customer_names.customer_name -> model.shop.fct_orders.customer_name",
            "2 source.shop.raw.customers.name -> model.shop.customer_names.customer_name",
        ]
    );
    let order_id =
        lineage.upstream_edges(&ColumnId::new(&model_id("fct_orders"), "order_id"));
    assert_eq!(
        order_id[0].variants,
        [RenderVariant::Normal, RenderVariant::FullRefresh]
    );

    let coverage = lineage.summarize_coverage(&snapshot);
    assert_eq!(coverage.totals.models, 4);
    assert_eq!(coverage.totals.traced, 3);
    assert_eq!(coverage.node_statuses[&NodeStatus::NotCompiled], 1);
    assert!(
        coverage.lineage_issues.is_empty(),
        "{:?}",
        coverage.lineage_issues
    );
    assert_eq!(coverage.totals.documented_all_inferred, 2);
}

/// Renders `wide` from what the catalog says `base` has, as a macro calling
/// `get_columns_in_relation` would; `answers_change_forever` never settles.
struct IntrospectingSource {
    rendered_with: Option<Vec<String>>,
    answers_change_forever: bool,
}

impl IntrospectingSource {
    fn snapshot(&self) -> ProjectSnapshot {
        let select_list = match &self.rendered_with {
            Some(columns) if !columns.is_empty() => columns.join(", "),
            _ => "1 as marker".to_string(),
        };
        let wide_sql = format!("select {select_list} from dw.base");
        snapshot(vec![
            source("orders", &["id", "amount"]),
            model(
                "base",
                "select id, amount from raw.orders",
                &["source.shop.raw.orders"],
            ),
            model("wide", &wide_sql, &["model.shop.base"]),
        ])
    }
}

impl ProjectSource for IntrospectingSource {
    fn load_project(&mut self) -> Result<ProjectSnapshot, s2_project::ProjectError> {
        Ok(self.snapshot())
    }

    fn refresh_changed_files(
        &mut self,
        _changed_files: &[std::path::PathBuf],
    ) -> Result<s2_project::SnapshotUpdate, s2_project::ProjectError> {
        Ok(s2_project::SnapshotUpdate {
            snapshot: self.snapshot(),
            changed_nodes: Vec::new(),
        })
    }

    fn refresh_introspection(
        &mut self,
        catalog: &Catalog,
    ) -> Result<Option<s2_project::SnapshotUpdate>, s2_project::ProjectError> {
        use s2_catalog::SchemaLookup;
        let answer: Vec<String> = catalog
            .find_relation(&RelationKey::new("dw", "base"))
            .map(|(_, schema)| schema.columns.iter().map(|c| c.name.clone()).collect())
            .unwrap_or_default();
        if self.rendered_with.as_ref() == Some(&answer) && !self.answers_change_forever
        {
            return Ok(None);
        }
        self.rendered_with = Some(answer);
        Ok(Some(s2_project::SnapshotUpdate {
            snapshot: self.snapshot(),
            changed_nodes: vec![model_id("wide")],
        }))
    }
}

#[test]
fn index_re_renders_until_introspection_answers_settle() {
    let mut source = IntrospectingSource {
        rendered_with: Some(Vec::new()),
        answers_change_forever: false,
    };
    let project = index_project(&mut source, SourceColumns::Complete).unwrap();
    assert_eq!(project.introspection.passes, 1);
    assert_eq!(project.introspection.re_rendered, [model_id("wide")]);
    assert_eq!(project.introspection.settled, Settled::Stable);
    let wide = project.lineage.find_node(&model_id("wide")).unwrap();
    let names: Vec<&str> = wide.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "amount"]);
}

#[test]
fn index_stops_at_the_pass_limit_when_answers_never_settle() {
    let mut source = IntrospectingSource {
        rendered_with: None,
        answers_change_forever: true,
    };
    let project = index_project(&mut source, SourceColumns::Complete).unwrap();
    assert_eq!(project.introspection.passes, MAX_INTROSPECTION_PASSES);
    assert_eq!(project.introspection.settled, Settled::PassLimitReached);
}

/// Loads the first snapshot; each file refresh moves to the next and reports
/// `changed` as recompiled. Introspection never changes anything.
struct SnapshotSequence {
    snapshots: Vec<ProjectSnapshot>,
    changed: Vec<NodeId>,
}

impl ProjectSource for SnapshotSequence {
    fn load_project(&mut self) -> Result<ProjectSnapshot, s2_project::ProjectError> {
        Ok(self.snapshots[0].clone())
    }

    fn refresh_changed_files(
        &mut self,
        _changed_files: &[std::path::PathBuf],
    ) -> Result<s2_project::SnapshotUpdate, s2_project::ProjectError> {
        self.snapshots.remove(0);
        Ok(s2_project::SnapshotUpdate {
            snapshot: self.snapshots[0].clone(),
            changed_nodes: self.changed.clone(),
        })
    }

    fn refresh_introspection(
        &mut self,
        _catalog: &Catalog,
    ) -> Result<Option<s2_project::SnapshotUpdate>, s2_project::ProjectError> {
        Ok(None)
    }
}

fn index_auto(snapshots: Vec<ProjectSnapshot>) -> (IndexedProject, SnapshotSequence) {
    let mut source = SnapshotSequence {
        snapshots,
        changed: vec![model_id("stg_orders")],
    };
    let project = index_project(&mut source, SourceColumns::Auto).unwrap();
    (project, source)
}

fn orders_and_customers(stg_orders_sql: &str) -> ProjectSnapshot {
    snapshot(vec![
        source("orders", &["id", "amount"]),
        source("customers", &["id", "name"]),
        model("stg_orders", stg_orders_sql, &["source.shop.raw.orders"]),
        model(
            "stg_customers",
            "select id, name from raw.customers",
            &["source.shop.raw.customers"],
        ),
    ])
}

fn coverage_of(project: &IndexedProject, node: &str, name: &str) -> ColumnCoverage {
    let lineage = project.lineage.find_node(&model_id(node)).unwrap();
    lineage.find_column(name).unwrap().coverage
}

fn source_completeness(project: &IndexedProject, table: &str) -> Completeness {
    use s2_catalog::SchemaLookup;
    let key = RelationKey::new("raw", table);
    project.catalog.find_relation(&key).unwrap().1.completeness
}

#[test]
fn auto_makes_a_source_partial_once_a_model_reads_a_column_it_does_not_list() {
    let sql = "with o as (select * from raw.orders) select o.id, o.discount from o";
    let (project, _) = index_auto(vec![orders_and_customers(sql)]);

    let coverage = project.summarize_coverage();
    assert_eq!(
        coverage.partial_sources,
        [PartialSource {
            node: NodeId("source.shop.raw.orders".to_string()),
            missing_columns: vec!["discount".to_string()],
            read_by: vec![model_id("stg_orders")],
        }]
    );
    assert!(coverage.lineage_issues.is_empty(), "{coverage:?}");
    assert_eq!(
        coverage_of(&project, "stg_orders", "discount"),
        ColumnCoverage::Traced(Confidence::ThroughUnknownColumns)
    );
    assert_eq!(
        coverage_of(&project, "stg_orders", "id"),
        ColumnCoverage::Traced(Confidence::Certain)
    );
    assert_eq!(source_completeness(&project, "orders"), Completeness::Open);
    assert_eq!(
        source_completeness(&project, "customers"),
        Completeness::Closed
    );
}

#[test]
fn auto_counts_unlisted_columns_that_only_filter_rows() {
    let sql = "select id from raw.orders where is_deleted = 0";
    let (project, _) = index_auto(vec![orders_and_customers(sql)]);
    let partial = &project.summarize_coverage().partial_sources;
    assert_eq!(partial.len(), 1);
    assert_eq!(partial[0].missing_columns, ["is_deleted"]);
}

#[test]
fn auto_follows_a_model_star_back_to_the_source() {
    let project_snapshot = snapshot(vec![
        source("orders", &["id", "amount"]),
        model(
            "all_orders",
            "select * from raw.orders",
            &["source.shop.raw.orders"],
        ),
        model(
            "stg_orders",
            "select a.id, a.discount from dw.all_orders a",
            &["model.shop.all_orders"],
        ),
    ]);
    let (project, _) = index_auto(vec![project_snapshot]);
    let partial = &project.summarize_coverage().partial_sources;
    assert_eq!(partial.len(), 1);
    assert_eq!(partial[0].missing_columns, ["discount"]);
    assert_eq!(partial[0].read_by, [model_id("stg_orders")]);
}

#[test]
fn auto_leaves_sources_complete_when_the_reading_is_ambiguous() {
    let sql =
        "select o.id, discount from raw.orders o join raw.customers c on o.id = c.id";
    let (project, _) = index_auto(vec![orders_and_customers(sql)]);
    let coverage = project.summarize_coverage();
    assert!(coverage.partial_sources.is_empty());
    assert_eq!(
        coverage.lineage_issues.get(&IssueKind::UnknownColumn),
        Some(&1)
    );
}

#[test]
fn auto_closes_a_source_again_when_the_unlisted_read_goes_away() {
    let before = orders_and_customers("select id, discount from raw.orders");
    let after = orders_and_customers("select id, amount from raw.orders");
    let (mut project, mut source) = index_auto(vec![before, after]);
    assert_eq!(source_completeness(&project, "orders"), Completeness::Open);

    project.refresh_changed_files(&mut source, &[]).unwrap();
    assert!(project.summarize_coverage().partial_sources.is_empty());
    assert_eq!(
        source_completeness(&project, "orders"),
        Completeness::Closed
    );
    assert_eq!(
        coverage_of(&project, "stg_orders", "amount"),
        ColumnCoverage::Traced(Confidence::Certain)
    );
}

#[test]
fn an_untraced_column_behind_a_star_names_the_issue_where_it_is_computed() {
    let project_snapshot = snapshot(vec![
        source("orders", &["id"]),
        model(
            "stg_orders",
            "with v as (select id from raw.orders), \
             final as (select v.missing :> datetime(6) as renamed, \
             cast(v.gone as char(3)) as recast from v) \
             select * from final",
            &["source.shop.raw.orders"],
        ),
    ]);
    let (_, lineage) = build(&project_snapshot);
    let untraced = lineage.summarize_coverage(&project_snapshot).untraced;
    let details: Vec<(&str, Option<&str>)> = untraced
        .iter()
        .map(|column| (column.column.column.as_str(), column.detail.as_deref()))
        .collect();
    assert_eq!(
        details,
        [
            (
                "renamed",
                Some("UnknownColumn: `v.missing` is not a column of v")
            ),
            (
                "recast",
                Some("UnknownColumn: `v.gone` is not a column of v")
            ),
        ]
    );
}

#[test]
fn a_missing_documented_column_says_why() {
    let mut stale = model(
        "stale",
        "select o.id as order_id from raw.orders o where o.amount > 0",
        &["source.shop.raw.orders"],
    );
    stale.declared_columns = declared(&["order_id", "id", "amount", "never_written"]);
    let mut open = model(
        "open",
        "select * from raw.events",
        &["source.shop.raw.events"],
    );
    open.declared_columns = declared(&["id", "payload"]);
    let project_snapshot = snapshot(vec![
        source("orders", &["id", "amount"]),
        source("events", &[]),
        stale,
        open,
    ]);
    let (_, lineage) = build(&project_snapshot);
    let coverage = lineage.summarize_coverage(&project_snapshot);
    let reasons = |name: &str| -> Vec<(String, MissingReason)> {
        let node = coverage
            .nodes
            .iter()
            .find(|node| node.node == model_id(name));
        match &node.unwrap().documented {
            DocumentedCheck::Missing(columns) => columns
                .iter()
                .map(|column| (column.name.clone(), column.reason))
                .collect(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        reasons("stale"),
        [
            ("id".to_string(), MissingReason::DroppedBySql),
            ("amount".to_string(), MissingReason::DroppedBySql),
            ("never_written".to_string(), MissingReason::NotInSql),
        ]
    );
    assert_eq!(
        reasons("open"),
        [
            ("id".to_string(), MissingReason::ThroughOpenStar),
            ("payload".to_string(), MissingReason::ThroughOpenStar),
        ]
    );
    assert_eq!(
        coverage.documented_missing_by_reason[&MissingReason::DroppedBySql],
        2
    );
}

#[test]
fn an_unknown_relation_says_what_its_database_declares() {
    let project_snapshot = snapshot(vec![
        source("orders", &["id"]),
        model(
            "reads_unknown",
            "select a.x, b.y from raw.not_declared a cross join elsewhere.thing b",
            &["source.shop.raw.orders"],
        ),
    ]);
    let (_, lineage) = build(&project_snapshot);
    let node = lineage.find_node(&model_id("reads_unknown")).unwrap();
    let messages: Vec<&str> = node.variants[0]
        .lineage
        .issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::UnknownRelation)
        .map(|issue| issue.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            "raw.not_declared is unknown: no source, seed or model declares it, \
             though 1 other relations in raw are; its columns are unknown",
            "elsewhere.thing is unknown: the project declares nothing in database \
             elsewhere; its columns are unknown",
        ]
    );
}

#[test]
fn auto_lists_a_new_unlisted_column_of_a_source_already_partial() {
    let before = orders_and_customers("select id, discount from raw.orders");
    let after = orders_and_customers("select id, discount, coupon from raw.orders");
    let (mut project, mut source) = index_auto(vec![before, after]);

    project.refresh_changed_files(&mut source, &[]).unwrap();
    let partial = &project.summarize_coverage().partial_sources;
    assert_eq!(partial[0].missing_columns, ["coupon", "discount"]);
}

fn assert_same_retrace([in_turns, in_order]: [crate::build::Retraced; 2]) {
    let (turns_lineage, turns_catalog, turns_report) = in_turns;
    let (order_lineage, order_catalog, order_report) = in_order;
    assert_eq!(turns_lineage.nodes, order_lineage.nodes);
    let relations =
        |catalog: &Catalog| -> Vec<(RelationKey, s2_catalog::RelationSchema)> {
            catalog
                .relations()
                .map(|(key, schema)| (key.clone(), schema.clone()))
                .collect()
        };
    assert_eq!(relations(&turns_catalog), relations(&order_catalog));
    assert_eq!(turns_report, order_report);
}

/// Sources first, a chain, an incremental model that reads itself, and a model that
/// reads `dw.b` without declaring it, whose turn comes after `b`'s.
fn turns_project(b_sql: &str) -> Vec<ProjectNode> {
    let mut incremental = model(
        "inc",
        "select s.id, s.v + coalesce((select max(v) from dw.inc), 0) as v \
         from raw.orders as s",
        &["source.shop.raw.orders"],
    );
    incremental.config.materialization = Materialization::Incremental;
    incremental.renders.push(CompiledRender {
        variant: RenderVariant::FullRefresh,
        sql: "select s.id, s.v from raw.orders as s".to_string(),
        compiled_path: None,
        source_map: None,
    });
    vec![
        source("orders", &["id", "v"]),
        source("people", &["id", "name"]),
        model(
            "a",
            "select id, v from raw.orders",
            &["source.shop.raw.orders"],
        ),
        model("b", b_sql, &["model.shop.a"]),
        model(
            "c",
            "select p.id, p.name, b.v from raw.people as p join dw.b as b on b.id = p.id",
            &["source.shop.raw.people"],
        ),
        model("d", "select * from dw.c", &["model.shop.c"]),
        model("e", "select id from dw.inc", &["model.shop.inc"]),
        incremental,
    ]
}

#[test]
fn tracing_in_turns_matches_tracing_one_after_the_other() {
    let start = snapshot(turns_project("select id, v from dw.a"));
    let catalog = gather_declared_schemas(&start, SourceColumns::Complete);
    let empty = ProjectLineage::default();
    assert_same_retrace(empty.retrace_both_ways(&[], &start, &catalog));

    let (catalog, lineage) = build(&start);
    let changed = snapshot(turns_project("select id, v, v * 2 as w from dw.a"));
    assert_same_retrace(lineage.retrace_both_ways(
        &[model_id("b")],
        &changed,
        &catalog,
    ));
}

fn warehouse_orders(names: &[&str]) -> Catalog {
    let columns = names
        .iter()
        .map(|name| s2_catalog::Column {
            name: name.to_string(),
            data_type: Some("bigint(20)".to_string()),
        })
        .collect();
    let mut warehouse = Catalog::new();
    warehouse.update_or_create_relation(
        RelationKey::new("raw", "orders"),
        s2_catalog::RelationSchema::from_warehouse(columns),
    );
    warehouse
}

#[test]
fn warehouse_columns_close_a_partial_source_and_retrace_its_readers() {
    let sql = "select id, discount from raw.orders";
    let (mut project, mut source) = index_auto(vec![orders_and_customers(sql)]);
    assert_eq!(source_completeness(&project, "orders"), Completeness::Open);

    let warehouse = warehouse_orders(&["id", "amount", "discount"]);
    let report = project
        .apply_warehouse_schemas(&mut source, warehouse)
        .unwrap();
    assert!(report.retraced.contains(&model_id("stg_orders")));
    assert!(project.summarize_coverage().partial_sources.is_empty());
    assert_eq!(
        source_completeness(&project, "orders"),
        Completeness::Closed
    );
    assert_eq!(
        coverage_of(&project, "stg_orders", "discount"),
        ColumnCoverage::Traced(Confidence::Certain)
    );
    let orders = project
        .lineage
        .find_node(&NodeId("source.shop.raw.orders".to_string()))
        .unwrap();
    assert_eq!(orders.columns.len(), 3);
    assert_eq!(orders.columns[0].data_type.as_deref(), Some("bigint(20)"));
}

#[test]
fn warehouse_columns_stay_when_a_save_reloads_the_yaml() {
    let sql = "select id, discount from raw.orders";
    let snapshots = vec![orders_and_customers(sql), orders_and_customers(sql)];
    let (mut project, mut source) = index_auto(snapshots);
    let warehouse = warehouse_orders(&["id", "amount", "discount"]);
    project
        .apply_warehouse_schemas(&mut source, warehouse)
        .unwrap();

    project.refresh_changed_files(&mut source, &[]).unwrap();
    use s2_catalog::SchemaLookup;
    let (_, schema) = project
        .catalog
        .find_relation(&RelationKey::new("raw", "orders"))
        .unwrap();
    assert_eq!(schema.origin, s2_catalog::SchemaOrigin::Warehouse);
    assert!(project.summarize_coverage().partial_sources.is_empty());
    assert_eq!(
        coverage_of(&project, "stg_orders", "discount"),
        ColumnCoverage::Traced(Confidence::Certain)
    );
}

#[test]
fn a_relation_left_out_of_the_warehouse_columns_falls_back_to_its_yaml() {
    let sql = "select id, discount from raw.orders";
    let (mut project, mut source) = index_auto(vec![orders_and_customers(sql)]);
    let warehouse = warehouse_orders(&["id", "amount", "discount"]);
    project
        .apply_warehouse_schemas(&mut source, warehouse)
        .unwrap();

    project
        .apply_warehouse_schemas(&mut source, Catalog::new())
        .unwrap();
    assert!(project.warehouse_schemas().relations().next().is_none());
    assert_eq!(source_completeness(&project, "orders"), Completeness::Open);
    assert_eq!(
        coverage_of(&project, "stg_orders", "discount"),
        ColumnCoverage::Traced(Confidence::ThroughUnknownColumns)
    );
}

#[test]
fn children_of_lists_the_direct_readers() {
    let project_snapshot = three_model_chain();
    let (_, lineage) = build(&project_snapshot);
    let source = NodeId("source.shop.raw.orders".to_string());
    assert_eq!(lineage.children_of(&source), [model_id("stg_orders")]);
    assert!(lineage.children_of(&model_id("nothing")).is_empty());
}

/// `fct_orders` reads its own relation, as an incremental model does.
fn incremental_orders(fct_sql: &str) -> ProjectSnapshot {
    let mut fct = model("fct_orders", fct_sql, &["model.shop.stg_orders"]);
    fct.config = config(Materialization::Incremental);
    snapshot(vec![
        source("orders", &["id", "amount"]),
        model(
            "stg_orders",
            "select id, amount from raw.orders",
            &["source.shop.raw.orders"],
        ),
        fct,
    ])
}

const FCT_ORDERS: &str = "select id, amount from dw.stg_orders where id > (select max(id) from dw.fct_orders)";

fn with_sql(node: &ProjectNode, sql: &str) -> ProjectNode {
    let mut edited = node.clone();
    edited.renders[0].sql = sql.to_string();
    edited
}

#[test]
fn a_buffer_equal_to_the_saved_file_traces_as_the_saved_file() {
    let (project, _) = index_auto(vec![incremental_orders(FCT_ORDERS)]);
    for node in project.snapshot.enabled_nodes() {
        if node.kind != NodeKind::Model {
            continue;
        }
        let saved = project.lineage.find_node(&node.id).unwrap();
        assert_eq!(&project.trace_buffer(node, &[]), saved, "{}", node.name);
    }
}

#[test]
fn a_buffer_trace_leaves_the_project_as_it_was() {
    let (project, _) = index_auto(vec![incremental_orders(FCT_ORDERS)]);
    let before = project.clone();
    let fct = &project.snapshot.nodes[&model_id("fct_orders")];
    let edited = with_sql(
        fct,
        "select id, amount, amount * 2 as doubled from dw.stg_orders where id > (select max(id) from dw.fct_orders)",
    );
    let traced = project.trace_buffer(&edited, &[]);
    assert!(traced.find_column("doubled").is_some());
    let fct_id = model_id("fct_orders");
    assert_eq!(
        project.lineage.find_node(&fct_id),
        before.lineage.find_node(&fct_id)
    );
    assert_eq!(
        project.catalog.find_relation(&fct.relation),
        before.catalog.find_relation(&fct.relation)
    );
}

#[test]
fn a_buffer_traced_against_other_schemas_reads_the_names_they_carry() {
    let (project, _) = index_auto(vec![incremental_orders(FCT_ORDERS)]);
    let stg = &project.snapshot.nodes[&model_id("stg_orders")];
    let mut schemas = project.catalog.clone();
    let renamed = s2_catalog::RelationSchema::declared(vec![
        s2_catalog::Column::named("id"),
        s2_catalog::Column::named("total"),
    ]);
    schemas.replace_relation(RelationKey::new("raw", "orders"), renamed);

    let as_saved = project.trace_buffer_against(&schemas, stg, &[]);
    let issues = &as_saved.variants[0].lineage.issues;
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].kind, IssueKind::UnknownColumn);

    let edited = with_sql(stg, "select id, total as amount from raw.orders");
    let traced = project.trace_buffer_against(&schemas, &edited, &[]);
    let lineage = &traced.variants[0].lineage;
    assert!(lineage.issues.is_empty());
    let amount = &lineage.outputs[1];
    assert_eq!(amount.name, "amount");
    assert_eq!(amount.inputs[0].column.column, "total");
    assert_eq!(
        project.trace_buffer(&edited, &[]).variants[0]
            .lineage
            .issues
            .len(),
        1
    );
}

#[test]
fn replacing_a_node_keeps_the_index_as_a_rebuild_would() {
    let (project, _) = index_auto(vec![incremental_orders(FCT_ORDERS)]);
    let mut lineage = project.lineage.clone();
    let original = lineage.clone();
    let stg = &project.snapshot.nodes[&model_id("stg_orders")];
    let edited = project.trace_buffer(
        &with_sql(stg, "select id, amount, id as order_key from raw.orders"),
        &[],
    );
    let mut rebuilt = lineage.clone();
    rebuilt.nodes.insert(model_id("stg_orders"), edited.clone());
    rebuilt.rebuild_index();

    let previous = lineage.replace_node(edited).unwrap();
    assert_same_index(&lineage, &rebuilt);
    assert_eq!(
        lineage
            .upstream_edges(&column("stg_orders", "order_key"))
            .len(),
        1
    );
    lineage.replace_node(previous);
    assert_same_index(&lineage, &original);
}

fn assert_same_index(left: &ProjectLineage, right: &ProjectLineage) {
    assert_eq!(left.nodes, right.nodes);
    assert_eq!(left.column_edges, right.column_edges);
    assert_eq!(left.row_edges, right.row_edges);
    assert_eq!(left.upstream, right.upstream);
    assert_eq!(left.downstream, right.downstream);
    assert_eq!(left.row_uses, right.row_uses);
}
