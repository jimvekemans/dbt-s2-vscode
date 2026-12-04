use std::collections::BTreeMap;
use std::path::Path;

use s2_catalog::{Catalog, DatabaseName, RelationKey};
use s2_lineage::{InputRole, UsageRole};
use s2_project::{
    ArtifactProject, CompiledRender, DeclaredColumn, Materialization, NodeConfig,
    ProjectNode, ProjectSnapshot, ProjectSource, RenderVariant, SourceColumns,
    gather_declared_schemas,
};

use super::*;

fn config(materialization: Materialization) -> NodeConfig {
    NodeConfig {
        enabled: true,
        materialization,
        shard_key: Vec::new(),
        sort_key: Vec::new(),
        chunks: None,
        full_refresh_strategy: None,
        tags: Vec::new(),
        node_color: None,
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
    let (_, lineage) = build(&snapshot(nodes));

    let coverage = lineage.summarize_coverage();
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
        DocumentedCheck::Missing {
            columns: vec!["not_in_output".to_string()],
            schema_open: false
        }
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

    let coverage = lineage.summarize_coverage();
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
