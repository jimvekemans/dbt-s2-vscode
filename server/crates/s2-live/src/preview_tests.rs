//! Statement resolution, the preview statement, result pages and headers, on a
//! hand-built project shaped like `fixtures/live_shop`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arrow::array::{
    ArrayRef, BinaryArray, Decimal128Array, Decimal256Array, Float32Array,
    Float64Array, Int64Array, StringArray, Time64MicrosecondArray,
    TimestampMicrosecondArray, TimestampSecondArray, UInt64Array,
};
use arrow::datatypes::{DataType, Field, Schema, TimeUnit, i256};
use arrow::record_batch::RecordBatch;
use s2_catalog::{DatabaseName, RelationKey};
use s2_graph::{ProjectLineage, build_project_lineage};
use s2_project::{
    CompiledRender, Materialization, NodeConfig, NodeId, NodeKind, ProjectNode,
    ProjectSnapshot, RenderVariant, SourceColumns, gather_declared_schemas,
};
use s2_sourcemap::{RenderSpans, SourceMap, SpanPair, TextSpan};
use s2_warehouse::{
    QueryResult, StoppedBy, WarehouseError, prepare_read_only_statement,
};

use super::*;

const DATABASE: &str = "dbt_s2_fixture";

fn golden(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/messages.md");
    let text = std::fs::read_to_string(path).unwrap();
    let section = text
        .split(&format!("\n## {name}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no golden {name}"));
    let block = section.split("```\n").nth(1).unwrap();
    block.trim_end_matches('\n').to_string()
}

fn config(materialization: Materialization) -> NodeConfig {
    NodeConfig {
        materialization,
        ..NodeConfig::default()
    }
}

fn source(table: &str) -> ProjectNode {
    ProjectNode {
        id: NodeId(format!("source.live_shop.shop.{table}")),
        kind: NodeKind::Source,
        name: table.to_string(),
        relation: RelationKey::new(DATABASE, table),
        file_path: Some(PathBuf::from("models/sources.yml")),
        yaml_path: Some(PathBuf::from("models/sources.yml")),
        depends_on: Vec::new(),
        declared_columns: Vec::new(),
        config: config(Materialization::Other),
        renders: Vec::new(),
        csv_header: None,
    }
}

fn model_id(name: &str) -> NodeId {
    NodeId(format!("model.live_shop.{name}"))
}

fn render(variant: RenderVariant, sql: &str) -> CompiledRender {
    CompiledRender {
        variant,
        sql: sql.to_string(),
        compiled_path: None,
        source_map: None,
    }
}

fn model(name: &str, sql: &str, parents: &[&str]) -> ProjectNode {
    ProjectNode {
        id: model_id(name),
        kind: NodeKind::Model,
        name: name.to_string(),
        relation: RelationKey::new(DATABASE, name),
        file_path: Some(PathBuf::from(format!("models/{name}.sql"))),
        yaml_path: None,
        depends_on: parents.iter().map(|parent| model_id(parent)).collect(),
        declared_columns: Vec::new(),
        config: config(Materialization::View),
        renders: vec![render(RenderVariant::Normal, sql)],
        csv_header: None,
    }
}

const ORDER_PAYMENTS: &str = "with orders as (
    select order_id, customer_id, amount, ordered_at
    from `dbt_s2_fixture`.`stg_orders`
),

payments as (
    select order_id, paid_amount, paid_at
    from `dbt_s2_fixture`.`stg_payments`
),

paid as (
    select
        order_id,
        sum(paid_amount) as paid_amount,
        max(paid_at) as last_paid_at
    from payments
    group by order_id
)

select
    o.order_id,
    o.amount - coalesce(p.paid_amount, 0) as open_amount
from orders o
left join paid p on p.order_id = o.order_id";

const DAILY_REVENUE: &str = "with __dbt__cte__paid_orders as (


select
    order_id,
    ordered_at,
    amount
from `dbt_s2_fixture`.`stg_orders`
where status = 'paid'
)
-- EPHEMERAL-SELECT-WRAPPER-START
select * from (
with days as (
    select date(ordered_at) as order_date, amount
    from __dbt__cte__paid_orders
),

totals as (
    select order_date, sum(amount) as revenue
    from days
    group by order_date
)

select * from totals
-- EPHEMERAL-SELECT-WRAPPER-END
) as daily_revenue";

const INCREMENTAL_RUN: &str = "select order_id, ordered_at
from `dbt_s2_fixture`.`stg_orders`
where ordered_at > (select coalesce(max(ordered_at), '1900-01-01') from `dbt_s2_fixture`.`orders_incremental`)";

const FULL_REFRESH: &str = "select order_id, ordered_at
from `dbt_s2_fixture`.`stg_orders`";

fn shop_project() -> ProjectSnapshot {
    let mut incremental = model("orders_incremental", INCREMENTAL_RUN, &["stg_orders"]);
    incremental.config = config(Materialization::Incremental);
    incremental.renders = vec![
        render(RenderVariant::Normal, INCREMENTAL_RUN),
        render(RenderVariant::FullRefresh, FULL_REFRESH),
    ];
    let mut paid_orders = model(
        "paid_orders",
        "select order_id from `dbt_s2_fixture`.`stg_orders`",
        &["stg_orders"],
    );
    paid_orders.config = config(Materialization::Ephemeral);
    let nodes = vec![
        source("raw_customers"),
        source("raw_orders"),
        source("raw_payments"),
        model(
            "stg_customers",
            "select customer_id, region from `dbt_s2_fixture`.`raw_customers`",
            &[],
        ),
        model(
            "stg_orders",
            "select order_id, customer_id, amount, status, ordered_at\nfrom `dbt_s2_fixture`.`raw_orders`",
            &[],
        ),
        model(
            "stg_payments",
            "select *\nfrom `dbt_s2_fixture`.`raw_payments`",
            &[],
        ),
        model(
            "order_payments",
            ORDER_PAYMENTS,
            &["stg_orders", "stg_payments"],
        ),
        model(
            "customer_orders",
            "select c.region, count(*) as orders\nfrom `dbt_s2_fixture`.`stg_customers` c\njoin `dbt_s2_fixture`.`stg_orders` o on o.customer_id = c.customer_id\ngroup by c.region",
            &["stg_customers", "stg_orders"],
        ),
        paid_orders,
        model("daily_revenue", DAILY_REVENUE, &["paid_orders"]),
        incremental,
    ];
    ProjectSnapshot {
        project_name: "live_shop".to_string(),
        project_root: None,
        default_database: DatabaseName(DATABASE.to_string()),
        nodes: nodes
            .into_iter()
            .map(|node| (node.id.clone(), node))
            .collect::<BTreeMap<_, _>>(),
        problems: Vec::new(),
        load_problems: Vec::new(),
    }
}

fn trace(project: &ProjectSnapshot) -> ProjectLineage {
    let mut catalog = gather_declared_schemas(project, SourceColumns::Complete);
    build_project_lineage(project, &mut catalog)
}

/// Knows which tables exist, and records every lookup. Compares as the server does:
/// the database exactly, the table without case.
struct FakeTables {
    existing: BTreeSet<RelationKey>,
    asked: RefCell<Vec<Vec<RelationKey>>>,
}

impl FakeTables {
    fn with(tables: &[&str]) -> FakeTables {
        FakeTables {
            existing: tables
                .iter()
                .map(|table| RelationKey::new(DATABASE, table))
                .collect(),
            asked: RefCell::new(Vec::new()),
        }
    }

    /// The fixture warehouse: sources and every model but stg_customers and
    /// customer_orders.
    fn fixture() -> FakeTables {
        FakeTables::with(&[
            "raw_customers",
            "raw_orders",
            "raw_payments",
            "stg_orders",
            "stg_payments",
            "order_payments",
            "daily_revenue",
            "orders_incremental",
        ])
    }
}

impl TableLookup for FakeTables {
    fn find_existing(
        &self,
        relations: &[RelationKey],
    ) -> Result<BTreeSet<RelationKey>, WarehouseError> {
        self.asked.borrow_mut().push(relations.to_vec());
        Ok(relations
            .iter()
            .filter(|asked| {
                self.existing.iter().any(|known| {
                    known.database == asked.database
                        && known.table.eq_ignore_ascii_case(&asked.table)
                })
            })
            .cloned()
            .collect())
    }
}

fn request<'a>(
    project: &'a ProjectSnapshot,
    name: &str,
    scope: StatementScope,
) -> StatementRequest<'a> {
    StatementRequest {
        project,
        model: model_id(name),
        variant: VariantChoice::Auto,
        scope,
        session_database: None,
        target: "default".to_string(),
        user: "dbt_s2_dev".to_string(),
        upstream: UpstreamPolicy::stop_at_missing(),
    }
}

fn resolve(
    name: &str,
    scope: StatementScope,
    tables: &FakeTables,
) -> Result<ResolvedStatement, CannotResolve> {
    let project = shop_project();
    let lineage = trace(&project);
    resolve_statement(&request(&project, name, scope), &lineage, tables)
}

fn key(table: &str) -> RelationKey {
    RelationKey::new(DATABASE, table)
}

#[test]
fn model_preview_is_the_models_own_statement_and_one_lookup() {
    let tables = FakeTables::fixture();
    let resolved = resolve("order_payments", StatementScope::Model, &tables).unwrap();
    assert_eq!(resolved.statement.as_str(), ORDER_PAYMENTS);
    assert_eq!(resolved.cte, None);
    assert_eq!(resolved.reads, [key("stg_orders"), key("stg_payments")]);
    assert_eq!(resolved.describe_variant(), None);
    assert_eq!(
        *tables.asked.borrow(),
        [vec![key("stg_orders"), key("stg_payments")]],
        "one lookup holding every name"
    );
}

#[test]
fn cte_preview_keeps_earlier_ctes_and_recursive() {
    let tables = FakeTables::fixture();
    let resolved = resolve(
        "order_payments",
        StatementScope::Cte("PAYMENTS".to_string()),
        &tables,
    )
    .unwrap();
    let expected = "with orders as (
    select order_id, customer_id, amount, ordered_at
    from `dbt_s2_fixture`.`stg_orders`
),

payments as (
    select order_id, paid_amount, paid_at
    from `dbt_s2_fixture`.`stg_payments`
)
select * from payments";
    assert_eq!(resolved.statement.as_str(), expected);
    assert_eq!(resolved.cte.as_deref(), Some("payments"));

    let mut project = shop_project();
    let recursive = "with recursive numbers as (\n    select order_id as n from \
                     `dbt_s2_fixture`.`stg_orders`\n    union all\n    select n + 1 \
                     from numbers where n < 3\n),\nlater as (select n from numbers)\n\
                     select * from later";
    project
        .nodes
        .get_mut(&model_id("stg_customers"))
        .unwrap()
        .renders = vec![render(RenderVariant::Normal, recursive)];
    let lineage = trace(&project);
    let resolved = resolve_statement(
        &request(
            &project,
            "stg_customers",
            StatementScope::Cte("numbers".to_string()),
        ),
        &lineage,
        &tables,
    )
    .unwrap();
    assert_eq!(
        resolved.statement.as_str(),
        "with recursive numbers as (\n    select order_id as n from \
         `dbt_s2_fixture`.`stg_orders`\n    union all\n    select n + 1 from numbers \
         where n < 3\n)\nselect * from numbers"
    );
    assert_eq!(resolved.reads, [key("stg_orders")], "a CTE is not a table");
}

#[test]
fn cte_preview_inside_the_ephemeral_wrapper_keeps_the_text_around_it() {
    assert_eq!(
        gather_main_query_ctes(DAILY_REVENUE)
            .iter()
            .map(|cte| cte.name.as_str())
            .collect::<Vec<_>>(),
        ["days", "totals"],
        "the main query is the one inside the wrapper"
    );
    let tables = FakeTables::fixture();
    let resolved = resolve(
        "daily_revenue",
        StatementScope::Cte("days".to_string()),
        &tables,
    )
    .unwrap();
    let expected = "with __dbt__cte__paid_orders as (


select
    order_id,
    ordered_at,
    amount
from `dbt_s2_fixture`.`stg_orders`
where status = 'paid'
)
-- EPHEMERAL-SELECT-WRAPPER-START
select * from (
with days as (
    select date(ordered_at) as order_date, amount
    from __dbt__cte__paid_orders
)
select * from days
-- EPHEMERAL-SELECT-WRAPPER-END
) as daily_revenue";
    assert_eq!(resolved.statement.as_str(), expected);
    assert_eq!(resolved.reads, [key("stg_orders")]);
    let whole = resolve("daily_revenue", StatementScope::Model, &tables).unwrap();
    assert_eq!(whole.statement.as_str(), DAILY_REVENUE);
}

#[test]
fn unknown_cte_names_the_ones_there_are() {
    let tables = FakeTables::fixture();
    let refused = resolve(
        "order_payments",
        StatementScope::Cte("nope".to_string()),
        &tables,
    )
    .unwrap_err();
    assert_eq!(
        refused.message(),
        "order_payments has no CTE nope in its main query; it has orders, payments, paid."
    );
}

fn spot(template: &str, before: &str) -> StatementScope {
    let offset = template.find(before).unwrap();
    StatementScope::At(TemplateSpot {
        template: template.to_string(),
        offset,
    })
}

#[test]
fn cursor_picks_the_main_query_cte_it_is_in() {
    let tables = FakeTables::fixture();
    let in_paid = spot(ORDER_PAYMENTS, "paid_amount) as paid_amount");
    let resolved = resolve("order_payments", in_paid, &tables).unwrap();
    assert_eq!(resolved.cte.as_deref(), Some("paid"));
    let in_main = spot(ORDER_PAYMENTS, "open_amount");
    let resolved = resolve("order_payments", in_main, &tables).unwrap();
    assert_eq!(resolved.cte, None, "the main select is the whole model");

    let mut project = shop_project();
    let nested = "with outer_cte as (\n    with inner_cte as (select order_id from \
                  `dbt_s2_fixture`.`stg_orders`)\n    select order_id from inner_cte\n)\n\
                  select * from outer_cte";
    project
        .nodes
        .get_mut(&model_id("stg_customers"))
        .unwrap()
        .renders = vec![render(RenderVariant::Normal, nested)];
    let lineage = trace(&project);
    let resolved = resolve_statement(
        &request(&project, "stg_customers", spot(nested, "order_id from `")),
        &lineage,
        &tables,
    )
    .unwrap();
    assert_eq!(
        resolved.cte.as_deref(),
        Some("outer_cte"),
        "the enclosing one"
    );
}

/// `with {{ import_ctes(['orders', 'payments']) }}, paid as (…) select …`.
fn macro_project() -> (ProjectSnapshot, String) {
    let call = "{{ import_ctes(['orders', 'payments']) }}";
    let output = "orders as (\n    select order_id from `dbt_s2_fixture`.`stg_orders`\n), \
                  payments as (\n    select order_id from `dbt_s2_fixture`.`stg_payments`\n)";
    let after =
        ",\npaid as (\n    select order_id from payments\n)\nselect * from paid";
    let template = format!("with {call}{after}");
    let compiled = format!("with {output}{after}");
    let call_span = TextSpan::new(5, 5 + call.len());
    let spans = RenderSpans {
        macro_calls: vec![SpanPair {
            template: call_span,
            rendered: TextSpan::new(5, 5 + output.len()),
        }],
        literal_runs: vec![
            SpanPair {
                template: TextSpan::new(0, 5),
                rendered: TextSpan::new(0, 5),
            },
            SpanPair {
                template: TextSpan::new(call_span.end, template.len()),
                rendered: TextSpan::new(5 + output.len(), compiled.len()),
            },
        ],
        ..RenderSpans::default()
    };
    let mut project = shop_project();
    let node = project.nodes.get_mut(&model_id("stg_customers")).unwrap();
    node.renders = vec![CompiledRender {
        variant: RenderVariant::Normal,
        sql: compiled.clone(),
        compiled_path: None,
        source_map: Some(SourceMap::from_render_spans(&spans, &template, &compiled)),
    }];
    (project, template)
}

#[test]
fn cursor_on_a_macro_that_makes_several_ctes_picks_the_one_it_names() {
    let tables = FakeTables::fixture();
    let (project, template) = macro_project();
    let lineage = trace(&project);
    let at = |before: &str| {
        let scope = spot(&template, before);
        resolve_statement(
            &request(&project, "stg_customers", scope),
            &lineage,
            &tables,
        )
        .unwrap()
        .cte
    };
    assert_eq!(at("ayments']").as_deref(), Some("payments"));
    assert_eq!(at("orders',").as_deref(), Some("orders"));
    assert_eq!(at("import_ctes"), None, "the macro's name names no CTE");
    assert_eq!(at("order_id from payments").as_deref(), Some("paid"));
}

#[test]
fn variant_is_full_refresh_when_the_own_table_is_missing() {
    let built = FakeTables::fixture();
    let resolved =
        resolve("orders_incremental", StatementScope::Model, &built).unwrap();
    assert_eq!(resolved.variant, RenderVariant::Normal);
    assert_eq!(resolved.describe_variant(), Some("incremental run"));
    assert_eq!(resolved.statement.as_str(), INCREMENTAL_RUN);
    assert_eq!(
        *built.asked.borrow(),
        [vec![key("orders_incremental"), key("stg_orders")]],
        "both variants' tables in one lookup"
    );

    let unbuilt = FakeTables::with(&["stg_orders"]);
    let resolved =
        resolve("orders_incremental", StatementScope::Model, &unbuilt).unwrap();
    assert_eq!(resolved.variant, RenderVariant::FullRefresh);
    assert_eq!(resolved.describe_variant(), Some("full refresh"));
    assert_eq!(resolved.statement.as_str(), FULL_REFRESH);
    assert_eq!(resolved.variants.len(), 2);

    let project = shop_project();
    let lineage = trace(&project);
    let mut forced = request(&project, "orders_incremental", StatementScope::Model);
    forced.variant = VariantChoice::Incremental;
    let refused = resolve_statement(&forced, &lineage, &unbuilt).unwrap_err();
    assert_eq!(
        refused.message(),
        "Cannot preview orders_incremental as an incremental run: it is not built on \
         target default (no table dbt_s2_fixture.orders_incremental), so there is no \
         table to run incrementally against."
    );
    assert_eq!(
        refused.command(),
        Some("dbt run --select orders_incremental")
    );
    let resolved =
        resolve_statement(&forced, &lineage, &FakeTables::fixture()).unwrap();
    assert_eq!(
        resolved.variant,
        RenderVariant::Normal,
        "its own table exists"
    );
    forced.variant = VariantChoice::FullRefresh;
    let resolved = resolve_statement(&forced, &lineage, &unbuilt).unwrap();
    assert_eq!(resolved.variant, RenderVariant::FullRefresh);
}

#[test]
fn missing_upstream_models_give_the_build_command_in_dependency_order() {
    let tables = FakeTables::fixture();
    let refused =
        resolve("customer_orders", StatementScope::Model, &tables).unwrap_err();
    let golden_text = golden("upstream-missing");
    let (message, command) = golden_text.split_once('\n').unwrap();
    assert_eq!(refused.message(), message);
    assert_eq!(refused.command(), Some(command));
    assert!(refused.sql().unwrap().contains("`stg_customers`"));

    let only_sources = FakeTables::with(&["raw_orders", "raw_payments"]);
    let refused =
        resolve("order_payments", StatementScope::Model, &only_sources).unwrap_err();
    let golden_text = golden("upstream-missing-several");
    let (message, command) = golden_text.split_once('\n').unwrap();
    assert_eq!(refused.message(), message);
    assert_eq!(refused.command(), Some(command));
}

#[test]
fn a_missing_source_comes_before_missing_models() {
    let nothing = FakeTables::with(&[]);
    let refused = resolve("stg_orders", StatementScope::Model, &nothing).unwrap_err();
    assert_eq!(refused.message(), golden("source-missing"));
    assert_eq!(refused.command(), None);
    assert!(matches!(refused, CannotResolve::TableMissing(_)));
}

#[test]
fn a_statement_the_guard_refuses_is_not_sent() {
    let mut project = shop_project();
    project
        .nodes
        .get_mut(&model_id("stg_customers"))
        .unwrap()
        .renders = vec![render(
        RenderVariant::Normal,
        "select * from `dbt_s2_fixture`.`raw_customers` for update",
    )];
    let lineage = trace(&project);
    let tables = FakeTables::fixture();
    let refused = resolve_statement(
        &request(&project, "stg_customers", StatementScope::Model),
        &lineage,
        &tables,
    )
    .unwrap_err();
    assert_eq!(
        refused.message(),
        "Not sent: this SELECT locks rows (FOR UPDATE). dbt S2 does not send it."
    );
    assert!(tables.asked.borrow().is_empty(), "nothing was looked up");
}

#[test]
fn header_statements_are_left_out() {
    let mut project = shop_project();
    project
        .nodes
        .get_mut(&model_id("stg_customers"))
        .unwrap()
        .renders = vec![render(
        RenderVariant::Normal,
        "set @x = 1;\nselect customer_id from `dbt_s2_fixture`.`raw_customers`;\n",
    )];
    let lineage = trace(&project);
    let resolved = resolve_statement(
        &request(&project, "stg_customers", StatementScope::Model),
        &lineage,
        &FakeTables::fixture(),
    )
    .unwrap();
    assert_eq!(
        resolved.statement.as_str(),
        "select customer_id from `dbt_s2_fixture`.`raw_customers`"
    );
}

#[test]
fn spliced_statement_names_only_known_tables() {
    let reads = gather_table_reads(
        "with a as (select * from t1) select * from a join db2.t2 on 1 = 1 \
         where x in (select y from `T1`)",
        "dbt_s2_fixture",
    )
    .unwrap();
    assert_eq!(reads.relations, [key("t1"), RelationKey::new("db2", "t2")]);
    assert_eq!(reads.unqualified, [key("t1")]);
}

/// `stg_customers` replaced by a model whose compiled SQL is `sql`.
fn resolve_sql(
    sql: &str,
    tables: &FakeTables,
) -> Result<ResolvedStatement, CannotResolve> {
    let mut project = shop_project();
    project
        .nodes
        .get_mut(&model_id("stg_customers"))
        .unwrap()
        .renders = vec![render(RenderVariant::Normal, sql)];
    let lineage = trace(&project);
    resolve_statement(
        &request(&project, "stg_customers", StatementScope::Model),
        &lineage,
        tables,
    )
}

#[test]
fn a_table_with_uppercase_letters_is_found() {
    let resolved = resolve_sql(
        "select order_id from dbt_s2_fixture.RAW_ORDERS",
        &FakeTables::fixture(),
    )
    .unwrap();
    assert_eq!(resolved.reads, [RelationKey::new(DATABASE, "RAW_ORDERS")]);
}

#[test]
fn a_database_in_another_case_is_not_found() {
    let refused = resolve_sql(
        "select order_id from DBT_S2_FIXTURE.raw_orders",
        &FakeTables::fixture(),
    )
    .unwrap_err();
    assert_eq!(
        refused.message(),
        "Cannot preview stg_customers: source shop.raw_orders was not found (no table \
         DBT_S2_FIXTURE.raw_orders that dbt_s2_dev may read).",
        "named as the statement spells it"
    );
}

#[test]
fn reads_of_information_schema_resolve_in_any_case() {
    let mut tables = FakeTables::fixture();
    tables
        .existing
        .insert(RelationKey::new("information_schema", "TABLES"));
    for written in [
        "information_schema.tables",
        "INFORMATION_SCHEMA.TABLES",
        "Information_Schema.Tables",
    ] {
        let sql = format!("select table_name from {written}");
        let resolved = resolve_sql(&sql, &tables).unwrap();
        assert_eq!(resolved.reads.len(), 1, "{written}");
        assert_eq!(
            resolved.reads[0].database, "information_schema",
            "{written}"
        );
        assert!(
            resolved.reads[0].table.eq_ignore_ascii_case("tables"),
            "{written}"
        );
    }
}

#[test]
fn one_part_table_names_resolve_in_the_sessions_database() {
    let mut project = shop_project();
    let mut elsewhere = model(
        "marts_orders",
        "select order_id from raw_orders join `dbt_s2_fixture`.`raw_payments` using \
         (order_id)",
        &[],
    );
    elsewhere.relation = RelationKey::new("marts", "marts_orders");
    project.nodes.insert(elsewhere.id.clone(), elsewhere);
    let lineage = trace(&project);
    let tables = FakeTables::fixture();
    let mut asked = request(&project, "marts_orders", StatementScope::Model);
    asked.session_database = Some(DATABASE.to_string());
    let resolved = resolve_statement(&asked, &lineage, &tables).unwrap();
    assert_eq!(resolved.reads, [key("raw_orders"), key("raw_payments")]);
    assert_eq!(resolved.unqualified_reads, [key("raw_orders")]);

    asked.session_database = None;
    let refused = resolve_statement(&asked, &lineage, &tables).unwrap_err();
    assert!(
        refused.message().contains("(no table marts.raw_orders"),
        "without a session the model's own database: {}",
        refused.message()
    );
}

// ----------------------------------------------------------------------------------
// The preview statement
// ----------------------------------------------------------------------------------

fn shaped(sql: &str, max_rows: usize) -> String {
    shape_preview_statement(&resolved_from(sql), max_rows)
        .as_str()
        .to_string()
}

fn resolved_from(sql: &str) -> ResolvedStatement {
    ResolvedStatement {
        model: model_id("m"),
        model_name: "m".to_string(),
        cte: None,
        variant: RenderVariant::Normal,
        variants: vec![RenderVariant::Normal],
        materialization: Materialization::View,
        statement: prepare_read_only_statement(sql).unwrap(),
        reads: Vec::new(),
        unqualified_reads: Vec::new(),
        substitutions: Vec::new(),
        shared_target: None,
    }
}

#[test]
fn model_preview_appends_one_row_more_than_shown() {
    assert_eq!(shaped("select * from t", 200), "select * from t limit 201");
    assert_eq!(
        shaped("with a as (select 1 x) select x from a", 50),
        "with a as (select 1 x) select x from a limit 51"
    );
}

#[test]
fn a_union_is_wrapped_because_the_engine_binds_its_limit_to_the_last_branch() {
    assert_eq!(
        shaped("select 1 union all select 2", 50),
        "select * from (\nselect 1 union all select 2\n) as s2_preview limit 51"
    );
}

#[test]
fn query_ending_in_order_by_gets_the_limit_appended() {
    assert_eq!(
        shaped("select * from t order by x desc", 3),
        "select * from t order by x desc limit 4"
    );
}

#[test]
fn a_limit_of_its_own_is_sent_as_written() {
    assert_eq!(
        shaped("select * from t limit 10", 200),
        "select * from t limit 10"
    );
    assert_eq!(
        shaped("select * from t limit 5, 10", 200),
        "select * from t limit 5, 10"
    );
}

#[test]
fn the_limit_goes_before_a_trailing_option_clause() {
    assert_eq!(
        shaped("select * from t\noption (interpreter_mode = compile)", 200),
        "select * from t limit 201 option (interpreter_mode = compile)"
    );
}

fn shape_of(sql: &str) -> PreviewShape {
    shape_preview(&resolved_from(sql), 5).shape
}

#[test]
fn parenthesised_query_is_wrapped() {
    assert_eq!(
        shaped("(select 1 as a)", 4),
        "select * from (\n(select 1 as a)\n) as s2_preview limit 5"
    );
    assert_eq!(shape_of("(select 1 as a)"), PreviewShape::Wrapped);
    assert_eq!(shape_of("select 1 as a"), PreviewShape::LimitAppended);
    assert_eq!(shape_of("select 1 as a limit 2"), PreviewShape::OwnLimit);
}

#[test]
fn wrapped_union_keeps_its_options_after_the_limit() {
    assert_eq!(
        shaped(
            "select 1 as a union all select 2 option (materialize_ctes = 'off')",
            4
        ),
        "select * from (\nselect 1 as a union all select 2\n) as s2_preview limit 5 \
         option (materialize_ctes = 'off')"
    );
}

// ----------------------------------------------------------------------------------
// Pages
// ----------------------------------------------------------------------------------

fn field(name: &str, data_type: DataType, engine: &[(&str, &str)]) -> Field {
    let metadata = engine
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    Field::new(name, data_type, true).with_metadata(metadata)
}

fn result_of(fields: Vec<Field>, columns: Vec<ArrayRef>) -> QueryResult {
    let schema = Arc::new(Schema::new(fields));
    let batch = RecordBatch::try_new(schema.clone(), columns).unwrap();
    QueryResult {
        schema,
        rows: batch.num_rows(),
        bytes: batch.get_array_memory_size(),
        batches: vec![batch],
        stopped_by: StoppedBy::EndOfResult,
        elapsed: Duration::from_millis(400),
    }
}

fn text_cell(text: &str) -> ResultCell {
    ResultCell::Text(text.to_string())
}

#[test]
fn cells_keep_full_precision_for_decimals_and_big_integers() {
    let decimal = |p: &'static str, s: &'static str| {
        [
            ("sql.database_type_name", "DECIMAL"),
            ("sql.precision", p),
            ("sql.scale", s),
        ]
    };
    let big = i256::from_string(
        "12345678901234567890123456789012345123456789012345678901234567890",
    )
    .unwrap();
    let result = result_of(
        vec![
            field(
                "u",
                DataType::UInt64,
                &[("sql.database_type_name", "BIGINT UNSIGNED")],
            ),
            field("d38", DataType::Decimal128(38, 8), &decimal("38", "8")),
            field("d65", DataType::Decimal256(65, 30), &decimal("65", "30")),
            field(
                "f",
                DataType::Float32,
                &[("sql.database_type_name", "FLOAT")],
            ),
            field(
                "g",
                DataType::Float64,
                &[("sql.database_type_name", "DOUBLE")],
            ),
        ],
        vec![
            Arc::new(UInt64Array::from(vec![u64::MAX, 0])),
            Arc::new(
                Decimal128Array::from(vec![
                    12_345_678_901_234_567_890_123_456_789_012_345_678_i128,
                    0,
                ])
                .with_precision_and_scale(38, 8)
                .unwrap(),
            ),
            Arc::new(
                Decimal256Array::from(vec![big, i256::ZERO])
                    .with_precision_and_scale(65, 30)
                    .unwrap(),
            ),
            Arc::new(Float32Array::from(vec![3.25, 0.0])),
            Arc::new(Float64Array::from(vec![1.5e300, 0.0])),
        ],
    );
    let page = shape_result_page(&result, 200);
    assert_eq!(
        page.rows[0],
        [
            text_cell("18446744073709551615"),
            text_cell("123456789012345678901234567890.12345678"),
            text_cell(
                "12345678901234567890123456789012345.123456789012345678901234567890"
            ),
            text_cell("3.25"),
            text_cell("1.5e300"),
        ]
    );
    assert_eq!(
        page.rows[1],
        [
            text_cell("0"),
            text_cell("0.00000000"),
            text_cell("0.000000000000000000000000000000"),
            text_cell("0"),
            text_cell("0"),
        ]
    );
    let types: Vec<(&str, CellKind)> = page
        .columns
        .iter()
        .map(|column| (column.type_name.as_str(), column.kind))
        .collect();
    assert_eq!(
        types,
        [
            ("bigint unsigned", CellKind::Number),
            ("decimal(38,8)", CellKind::Number),
            ("decimal(65,30)", CellKind::Number),
            ("float", CellKind::Number),
            ("double", CellKind::Number),
        ]
    );
}

#[test]
fn null_and_empty_string_are_different_cells() {
    let result = result_of(
        vec![
            field(
                "t",
                DataType::Utf8,
                &[("sql.database_type_name", "VARCHAR")],
            ),
            field("b", DataType::Binary, &[("sql.database_type_name", "BLOB")]),
        ],
        vec![
            Arc::new(StringArray::from(vec![Some(""), None])),
            Arc::new(BinaryArray::from(vec![Some(&b""[..]), None])),
        ],
    );
    let page = shape_result_page(&result, 200);
    assert_eq!(page.rows[0], [text_cell(""), text_cell("0x")]);
    assert_eq!(page.rows[1], [ResultCell::Null, ResultCell::Null]);
    assert_eq!(read_cell_text(&result, 1, 0), Some(None));
    assert_eq!(read_cell_text(&result, 0, 0), Some(Some(String::new())));
    assert_eq!(read_cell_text(&result, 2, 0), None);
}

#[test]
fn times_are_shown_as_the_engine_holds_them() {
    let time = |fraction: &'static str| {
        [
            ("sql.database_type_name", "TIMESTAMP"),
            ("sql.fractional_seconds_precision", fraction),
        ]
    };
    let result = result_of(
        vec![
            field(
                "ts",
                DataType::Timestamp(TimeUnit::Second, Some("UTC".into())),
                &time("0"),
            ),
            field(
                "dt6",
                DataType::Timestamp(TimeUnit::Microsecond, None),
                &[
                    ("sql.database_type_name", "DATETIME"),
                    ("sql.fractional_seconds_precision", "6"),
                ],
            ),
            field(
                "t6",
                DataType::Time64(TimeUnit::Microsecond),
                &[
                    ("sql.database_type_name", "TIME"),
                    ("sql.fractional_seconds_precision", "6"),
                ],
            ),
        ],
        vec![
            Arc::new(
                TimestampSecondArray::from(vec![1_796_379_243]).with_timezone("UTC"),
            ),
            Arc::new(TimestampMicrosecondArray::from(vec![
                -30_610_224_000_000_000,
            ])),
            Arc::new(Time64MicrosecondArray::from(vec![86_398_123_456])),
        ],
    );
    let page = shape_result_page(&result, 200);
    assert_eq!(
        page.rows[0],
        [
            text_cell("2026-12-04 10:14:03"),
            text_cell("1000-01-01 00:00:00.000000"),
            text_cell("23:59:58.123456"),
        ]
    );
    assert_eq!(page.columns[0].type_name, "timestamp");
    assert_eq!(page.columns[1].type_name, "datetime(6)");
    assert_eq!(page.columns[2].kind, CellKind::Time);
}

#[test]
fn long_text_is_shortened_and_whole_on_request() {
    let long = "é".repeat(2_500);
    let result = result_of(
        vec![field("t", DataType::Utf8, &[])],
        vec![Arc::new(StringArray::from(vec![long.as_str()]))],
    );
    let page = shape_result_page(&result, 200);
    assert_eq!(
        page.rows[0][0],
        ResultCell::Long {
            text: "é".repeat(2_000),
            length: 2_500
        }
    );
    assert_eq!(read_cell_text(&result, 0, 0), Some(Some(long)));
}

#[test]
fn a_page_holds_at_most_the_rows_asked_for() {
    let result = result_of(
        vec![field("n", DataType::Int64, &[])],
        vec![Arc::new(Int64Array::from(vec![1, 2, 3]))],
    );
    assert_eq!(shape_result_page(&result, 2).rows.len(), 2);
}

#[test]
fn the_golden_page_round_trips_byte_for_byte() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/result_page_type_probe.json");
    let golden_text = std::fs::read_to_string(path).unwrap();
    let page: ResultPage = serde_json::from_str(&golden_text).unwrap();
    assert_eq!(render_page_json(&page), golden_text);
    assert!(matches!(page.rows[1][1], ResultCell::Null));
    assert!(matches!(
        page.rows[0][28],
        ResultCell::Long { length: 10_000, .. }
    ));
}

// ----------------------------------------------------------------------------------
// Headers
// ----------------------------------------------------------------------------------

fn facts(model: &str, cte: Option<&str>) -> HeaderFacts {
    HeaderFacts {
        model: model.to_string(),
        cte: cte.map(str::to_string),
        target: "default".to_string(),
        variant: None,
        substitutions: None,
        saved: SavedState::Saved,
    }
}

fn rows(shown: usize, more: MoreRows, millis: u64) -> PreviewEnd {
    PreviewEnd::Rows {
        shown,
        more,
        elapsed: Duration::from_millis(millis),
    }
}

#[test]
fn every_header_matches_its_golden_text() {
    let after = |millis: u64| Duration::from_millis(millis);
    let mut incremental = facts("orders_incremental", None);
    incremental.variant = Some("incremental run".to_string());
    incremental.saved = SavedState::UnsavedChanges;
    let cases = [
        (
            "result-header-model",
            facts("order_payments", None),
            rows(37, MoreRows::No, 400),
        ),
        (
            "result-header-cte-capped",
            facts("order_payments", Some("paid")),
            rows(200, MoreRows::Exist, 1_800),
        ),
        (
            "result-header-incremental",
            incremental,
            rows(12, MoreRows::No, 300),
        ),
        (
            "result-header-empty",
            facts("stg_payments", None),
            rows(0, MoreRows::No, 200),
        ),
        (
            "result-header-cancelled",
            facts("order_payments", None),
            PreviewEnd::Cancelled {
                after: after(4_200),
            },
        ),
        (
            "result-header-time-limit",
            facts("customer_orders", None),
            PreviewEnd::TimeLimit {
                timeout_seconds: 60,
            },
        ),
        (
            "result-header-size-limit",
            facts("stg_customers", None),
            PreviewEnd::SizeLimit {
                shown: 1_204,
                max_bytes: 16 * 1024 * 1024,
                elapsed: after(3_100),
            },
        ),
        (
            "result-header-rejected",
            facts("order_payments", None),
            PreviewEnd::Rejected { after: after(300) },
        ),
        (
            "result-header-not-sent",
            facts("customer_orders", None),
            PreviewEnd::NotSent,
        ),
        (
            "result-header-connection-lost",
            facts("order_payments", None),
            PreviewEnd::ConnectionLost {
                after: after(12_000),
            },
        ),
        (
            "result-header-substituted",
            HeaderFacts {
                substitutions: Some(
                    "2 tables from the shared build (run), 1 computed on the fly"
                        .to_string(),
                ),
                ..facts("daily_revenue", None)
            },
            rows(200, MoreRows::Exist, 2_300),
        ),
    ];
    for (name, facts, end) in cases {
        assert_eq!(render_result_header(&facts, &end), golden(name), "{name}");
    }
    assert_eq!(
        render_result_header(&facts("m", None), &rows(1, MoreRows::No, 50)),
        "m · default · 1 row · 0.1 s"
    );
}

#[test]
fn rows_and_cap_read_from_the_result() {
    let mut result = result_of(
        vec![field("n", DataType::Int64, &[])],
        vec![Arc::new(Int64Array::from(vec![1, 2, 3]))],
    );
    assert_eq!(
        PreviewEnd::of_rows(&result, 2, 100),
        rows(2, MoreRows::Exist, 400),
        "one row more than shown means more exist"
    );
    assert_eq!(
        PreviewEnd::of_rows(&result, 3, 100),
        rows(3, MoreRows::No, 400)
    );
    result.stopped_by = StoppedBy::ByteCap;
    assert!(matches!(
        PreviewEnd::of_rows(&result, 200, 100),
        PreviewEnd::SizeLimit {
            shown: 3,
            max_bytes: 100,
            ..
        }
    ));
}

#[test]
fn engine_rejections_read_like_the_diagnostics() {
    assert_eq!(
        describe_rejection(1054, "Unknown column 'o.statuss' in 'field list'"),
        golden("diagnostic-unknown-column")
    );
    assert_eq!(
        describe_rejection(
            1064,
            "You have an error in your SQL syntax; check the manual that corresponds to \
             your MySQL server version for the right syntax to use near 'form stg_orders \
             o' at line 3"
        ),
        golden("diagnostic-syntax")
    );
}

// ----------------------------------------------------------------------------------
// Missing upstream: the shared build, then on the fly
// ----------------------------------------------------------------------------------

fn shared_build(pairs: &[(&str, &str)]) -> SharedBuild {
    SharedBuild {
        target: "run".to_string(),
        relations: pairs
            .iter()
            .map(|(model, table)| (model_id(model), key(table)))
            .collect(),
    }
}

fn resolve_with(
    project: &ProjectSnapshot,
    name: &str,
    upstream: UpstreamPolicy,
    tables: &FakeTables,
) -> Result<ResolvedStatement, CannotResolve> {
    let lineage = trace(project);
    let mut asked = request(project, name, StatementScope::Model);
    asked.upstream = upstream;
    resolve_statement(&asked, &lineage, tables)
}

#[test]
fn a_missing_upstream_uses_the_shared_build() {
    let tables = FakeTables::with(&["stg_orders", "nightly_stg_customers"]);
    let policy = UpstreamPolicy::default().shared(Some(shared_build(&[(
        "stg_customers",
        "nightly_stg_customers",
    )])));
    let resolved =
        resolve_with(&shop_project(), "customer_orders", policy, &tables).unwrap();
    assert_eq!(
        resolved.statement.as_str(),
        "select c.region, count(*) as orders\nfrom `dbt_s2_fixture`.`nightly_stg_customers` c\n\
         join `dbt_s2_fixture`.`stg_orders` o on o.customer_id = c.customer_id\ngroup by c.region"
    );
    assert_eq!(
        resolved.describe_substitutions().as_deref(),
        Some("1 table from the shared build (run)")
    );
    assert_eq!(
        *tables.asked.borrow(),
        [
            vec![key("stg_customers"), key("stg_orders")],
            vec![key("nightly_stg_customers")]
        ]
    );
}

#[test]
fn a_missing_upstream_without_a_shared_build_is_computed_on_the_fly() {
    let tables = FakeTables::fixture();
    let resolved = resolve_with(
        &shop_project(),
        "customer_orders",
        UpstreamPolicy::default(),
        &tables,
    )
    .unwrap();
    assert_eq!(
        resolved.statement.as_str(),
        "with `__s2__stg_customers` as (\n\
         select customer_id, region from `dbt_s2_fixture`.`raw_customers`\n)\n\
         select c.region, count(*) as orders\nfrom `__s2__stg_customers` c\n\
         join `dbt_s2_fixture`.`stg_orders` o on o.customer_id = c.customer_id\ngroup by c.region"
    );
    assert_eq!(
        resolved.describe_substitutions().as_deref(),
        Some("1 computed on the fly")
    );
    let reads: BTreeSet<RelationKey> = resolved.reads.iter().cloned().collect();
    assert_eq!(reads, [key("raw_customers"), key("stg_orders")].into());
    assert_eq!(tables.asked.borrow().len(), 2, "one lookup per level");
}

#[test]
fn missing_upstream_prefers_own_then_shared_then_on_the_fly() {
    let tables = FakeTables::with(&["raw_payments", "nightly_stg_orders"]);
    let policy = UpstreamPolicy::default().shared(Some(shared_build(&[
        ("stg_orders", "nightly_stg_orders"),
        ("stg_payments", "nightly_stg_payments"),
    ])));
    let resolved =
        resolve_with(&shop_project(), "order_payments", policy, &tables).unwrap();
    let sql = resolved.statement.as_str();
    assert!(
        sql.starts_with(
            "with `__s2__stg_payments` as (\nselect *\nfrom `dbt_s2_fixture`.`raw_payments`\n),\norders as ("
        ),
        "{sql}"
    );
    assert!(sql.contains("from `dbt_s2_fixture`.`nightly_stg_orders` as `stg_orders`"));
    assert!(sql.contains("from `__s2__stg_payments` as `stg_payments`"));
    assert_eq!(
        resolved.describe_substitutions().as_deref(),
        Some("1 table from the shared build (run), 1 computed on the fly")
    );
}

#[test]
fn an_upstream_of_an_ephemeral_model_is_computed_before_it() {
    let tables = FakeTables::with(&["raw_orders"]);
    let resolved = resolve_with(
        &shop_project(),
        "daily_revenue",
        UpstreamPolicy::default(),
        &tables,
    )
    .unwrap();
    let sql = resolved.statement.as_str();
    assert!(
        sql.starts_with(
            "with `__s2__stg_orders` as (\nselect order_id, customer_id, amount, status, ordered_at\n\
             from `dbt_s2_fixture`.`raw_orders`\n),\n__dbt__cte__paid_orders as ("
        ),
        "{sql}"
    );
    assert_eq!(resolved.reads, [key("raw_orders")]);
}

#[test]
fn a_source_missing_under_a_computed_model_stops_the_preview() {
    let tables = FakeTables::with(&["raw_orders", "stg_orders"]);
    let refused = resolve_with(
        &shop_project(),
        "customer_orders",
        UpstreamPolicy::default(),
        &tables,
    )
    .unwrap_err();
    assert_eq!(
        refused.message(),
        "Cannot preview customer_orders: source shop.raw_customers was not found (no \
         table dbt_s2_fixture.raw_customers that dbt_s2_dev may read)."
    );
}

/// `wide` reads `count` models; each reads the source raw_orders.
fn wide_project(count: usize) -> ProjectSnapshot {
    let mut project = shop_project();
    let names: Vec<String> = (1..=count).map(|index| format!("m{index:02}")).collect();
    for name in &names {
        let node = model(
            name,
            "select order_id from `dbt_s2_fixture`.`raw_orders`",
            &[],
        );
        project.nodes.insert(node.id.clone(), node);
    }
    let selects: Vec<String> = names
        .iter()
        .map(|name| format!("select order_id from `dbt_s2_fixture`.`{name}`"))
        .collect();
    let parents: Vec<&str> = names.iter().map(String::as_str).collect();
    let wide = model("daily_revenue", &selects.join("\nunion all\n"), &parents);
    project.nodes.insert(wide.id.clone(), wide);
    project
}

#[test]
fn more_than_twenty_upstream_models_stop_with_the_golden() {
    let project = wide_project(23);
    let refused = resolve_with(
        &project,
        "daily_revenue",
        UpstreamPolicy::default(),
        &FakeTables::fixture(),
    )
    .unwrap_err();
    let golden_text = golden("upstream-cap");
    let (message, _) = golden_text.split_once('\n').unwrap();
    assert_eq!(refused.message(), message);
    let names: Vec<String> = (1..=23).map(|index| format!("m{index:02}")).collect();
    assert_eq!(
        refused.command(),
        Some(format!("dbt run --select {}", names.join(" ")).as_str())
    );
    let CannotResolve::TableMissing(missing) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(missing.models.len(), 23);

    let resolved = resolve_with(
        &wide_project(20),
        "daily_revenue",
        UpstreamPolicy::default(),
        &FakeTables::fixture(),
    )
    .unwrap();
    assert_eq!(
        resolved.describe_substitutions().as_deref(),
        Some("20 computed on the fly")
    );
}

#[test]
fn inlining_stops_at_the_cap_and_lists_what_to_build() {
    let mut project = shop_project();
    let mut previous = "raw_orders".to_string();
    for index in 1..=21 {
        let name = format!("chain{index:02}");
        let node = model(
            &name,
            &format!("select order_id from `dbt_s2_fixture`.`{previous}`"),
            &[],
        );
        project.nodes.insert(node.id.clone(), node);
        previous = name;
    }
    let top = model(
        "daily_revenue",
        &format!("select order_id from `dbt_s2_fixture`.`{previous}`"),
        &[previous.as_str()],
    );
    project.nodes.insert(top.id.clone(), top);
    let tables = FakeTables::fixture();
    let refused = resolve_with(
        &project,
        "daily_revenue",
        UpstreamPolicy::default(),
        &tables,
    )
    .unwrap_err();
    assert!(
        refused.message().starts_with(
            "Cannot preview daily_revenue: 21 upstream models are not built"
        ),
        "{}",
        refused.message()
    );
    assert_eq!(tables.asked.borrow().len(), 21, "one lookup per level");
    let limited = UpstreamPolicy::default().on_the_fly(OnTheFly::UpTo(30));
    let resolved = resolve_with(&project, "daily_revenue", limited, &tables).unwrap();
    let sql = resolved.statement.as_str();
    assert!(sql.starts_with("with `__s2__chain01` as ("), "{sql}");
    assert_eq!(resolved.reads, [key("raw_orders")]);
}

#[test]
fn self_join_renames_every_reference() {
    let sql = "select stg_customers.region, other.customer_id\n\
               from dbt_s2_fixture.stg_customers\n\
               join `dbt_s2_fixture`.`STG_CUSTOMERS` other on other.customer_id = stg_customers.customer_id";
    let tables = FakeTables::with(&["raw_customers"]);
    let mut project = shop_project();
    let node = model("customer_orders", sql, &["stg_customers"]);
    project.nodes.insert(node.id.clone(), node);
    let resolved = resolve_with(
        &project,
        "customer_orders",
        UpstreamPolicy::default(),
        &tables,
    )
    .unwrap();
    assert_eq!(
        resolved.statement.as_str(),
        "with `__s2__stg_customers` as (\n\
         select customer_id, region from `dbt_s2_fixture`.`raw_customers`\n)\n\
         select stg_customers.region, other.customer_id\n\
         from `__s2__stg_customers` as stg_customers\n\
         join `__s2__stg_customers` other on other.customer_id = stg_customers.customer_id"
    );
    assert_eq!(resolved.substitutions.len(), 1);
}

#[test]
fn every_substituted_statement_passes_the_guard() {
    let project = shop_project();
    let only_sources =
        FakeTables::with(&["raw_customers", "raw_orders", "raw_payments"]);
    let sources: BTreeSet<RelationKey> =
        [key("raw_customers"), key("raw_orders"), key("raw_payments")].into();
    let mut substituted = 0;
    for node in project.enabled_nodes() {
        if node.kind != NodeKind::Model
            || node.config.materialization == Materialization::Ephemeral
        {
            continue;
        }
        let ctes = gather_main_query_ctes(&node.renders[0].sql);
        let scopes = std::iter::once(StatementScope::Model)
            .chain(ctes.into_iter().map(|cte| StatementScope::Cte(cte.name)));
        for scope in scopes {
            let lineage = trace(&project);
            let mut asked = request(&project, &node.name, scope.clone());
            asked.upstream = UpstreamPolicy::default();
            let resolved = resolve_statement(&asked, &lineage, &only_sources)
                .unwrap_or_else(|refused| {
                    panic!("{} {scope:?}: {refused:?}", node.name)
                });
            let again =
                prepare_read_only_statement(resolved.statement.as_str()).unwrap();
            assert_eq!(again.as_str(), resolved.statement.as_str());
            for read in &resolved.reads {
                assert!(sources.contains(read), "{} reads {read:?}", node.name);
            }
            substituted += resolved.substitutions.len();
        }
    }
    assert!(substituted >= 8, "{substituted}");
}

#[test]
fn a_model_that_cannot_be_computed_is_named_to_build() {
    let mut project = shop_project();
    project
        .nodes
        .get_mut(&model_id("stg_customers"))
        .unwrap()
        .renders
        .clear();
    let refused = resolve_with(
        &project,
        "customer_orders",
        UpstreamPolicy::default(),
        &FakeTables::fixture(),
    )
    .unwrap_err();
    let golden_text = golden("upstream-missing");
    let (message, command) = golden_text.split_once('\n').unwrap();
    assert_eq!(refused.message(), message);
    assert_eq!(refused.command(), Some(command));
}

/// customer_orders replaced by a model whose compiled SQL is `sql`, reading
/// stg_customers.
fn resolve_customer_orders(
    sql: &str,
    tables: &[&str],
) -> Result<ResolvedStatement, CannotResolve> {
    let mut project = shop_project();
    let node = model("customer_orders", sql, &["stg_customers"]);
    project.nodes.insert(node.id.clone(), node);
    resolve_with(
        &project,
        "customer_orders",
        UpstreamPolicy::default(),
        &FakeTables::with(tables),
    )
}

#[test]
fn a_cte_hides_a_table_only_where_it_is_in_scope() {
    let resolved = resolve_customer_orders(
        "with stg_customers as (select * from stg_customers) select region from stg_customers",
        &["raw_customers"],
    )
    .unwrap();
    assert_eq!(
        resolved.statement.as_str(),
        "with `__s2__stg_customers` as (\nselect customer_id, region from \
         `dbt_s2_fixture`.`raw_customers`\n),\nstg_customers as (select * from \
         `__s2__stg_customers` as stg_customers) select region from stg_customers"
    );
    let resolved = resolve_customer_orders(
        "select * from stg_customers where region in \
         (with stg_customers as (select 'a' as region) select region from stg_customers)",
        &["raw_customers"],
    )
    .unwrap();
    assert!(
        resolved
            .statement
            .as_str()
            .contains("select * from `__s2__stg_customers` as stg_customers where"),
        "{}",
        resolved.statement.as_str()
    );
    assert_eq!(resolved.substitutions.len(), 1);

    let reads = |sql: &str| {
        gather_table_reads(sql, DATABASE)
            .unwrap()
            .relations
            .into_iter()
            .map(|read| read.table)
            .collect::<Vec<_>>()
    };
    assert_eq!(reads("with x as (select * from x) select * from x"), ["x"]);
    assert_eq!(
        reads("with a as (select * from b), b as (select 1) select * from a, b"),
        ["b"],
        "a later CTE is not in scope in an earlier one"
    );
    assert!(
        reads(
            "with recursive r as (select 1 union all select * from r) select * from r"
        )
        .is_empty()
    );
    assert_eq!(
        reads("select * from (with t as (select 1) select * from t) d, t"),
        ["t"],
        "a CTE of a subquery is not in scope outside it"
    );
}

#[test]
fn a_read_is_the_model_whose_table_it_spells() {
    let mut project = shop_project();
    for (name, value) in [("Dup", 1), ("dup", 2)] {
        let sql = format!("select {value} as a from `dbt_s2_fixture`.`raw_orders`");
        let node = model(name, &sql, &[]);
        project.nodes.insert(node.id.clone(), node);
    }
    let resolve = |project: &ProjectSnapshot, sql: &str| {
        let mut project = project.clone();
        let top = model("customer_orders", sql, &["Dup", "dup"]);
        project.nodes.insert(top.id.clone(), top);
        resolve_with(
            &project,
            "customer_orders",
            UpstreamPolicy::default(),
            &FakeTables::with(&["raw_orders"]),
        )
    };
    let resolved = resolve(
        &project,
        "select x.a, y.a from `dbt_s2_fixture`.`Dup` x, `dbt_s2_fixture`.`dup` y",
    )
    .unwrap();
    let sql = resolved.statement.as_str();
    assert!(sql.contains("`__s2__Dup` as (\nselect 1 as a"), "{sql}");
    assert!(sql.contains("`__s2__dup_2` as (\nselect 2 as a"), "{sql}");
    assert!(
        sql.ends_with("select x.a, y.a from `__s2__Dup` x, `__s2__dup_2` y"),
        "{sql}"
    );

    let refused =
        resolve(&project, "select a from `dbt_s2_fixture`.`DUP`").unwrap_err();
    assert_eq!(refused.message(), golden("upstream-case"));

    project.nodes.remove(&model_id("dup"));
    let resolved = resolve(&project, "select a from `dbt_s2_fixture`.`DUP`").unwrap();
    assert!(
        resolved
            .statement
            .as_str()
            .ends_with("select a from `__s2__Dup` as `DUP`"),
        "the only model alike: {}",
        resolved.statement.as_str()
    );
}

#[test]
fn computed_models_stand_in_the_order_of_what_they_read() {
    let resolve = |nodes: Vec<ProjectNode>| {
        let mut project = shop_project();
        for node in nodes {
            project.nodes.insert(node.id.clone(), node);
        }
        resolve_with(
            &project,
            "customer_orders",
            UpstreamPolicy::default(),
            &FakeTables::with(&["raw_orders"]),
        )
    };
    let top = || {
        model(
            "customer_orders",
            "select order_id from `dbt_s2_fixture`.`aa_mid`",
            &["aa_mid"],
        )
    };
    let resolved = resolve(vec![
        model(
            "zz_base",
            "select order_id from `dbt_s2_fixture`.`raw_orders`",
            &[],
        ),
        model(
            "aa_mid",
            "select order_id from `dbt_s2_fixture`.`zz_base`",
            &[],
        ),
        top(),
    ])
    .unwrap();
    let sql = resolved.statement.as_str();
    let base = sql.find("`__s2__zz_base` as (").unwrap();
    let mid = sql.find("`__s2__aa_mid` as (").unwrap();
    assert!(base < mid, "{sql}");

    let refused = resolve(vec![
        model(
            "zz_base",
            "select order_id from `dbt_s2_fixture`.`aa_mid`",
            &[],
        ),
        model(
            "aa_mid",
            "select order_id from `dbt_s2_fixture`.`zz_base`",
            &[],
        ),
        top(),
    ])
    .unwrap_err();
    assert_eq!(refused.message(), golden("upstream-cycle"));

    let beside = resolve(vec![
        model(
            "zz_base",
            "select order_id from `dbt_s2_fixture`.`aa_mid`",
            &[],
        ),
        model(
            "aa_mid",
            "select order_id from `dbt_s2_fixture`.`zz_base`",
            &[],
        ),
        model(
            "mm_third",
            "select order_id from `dbt_s2_fixture`.`aa_mid`",
            &[],
        ),
        model(
            "customer_orders",
            "select order_id from `dbt_s2_fixture`.`aa_mid`, `dbt_s2_fixture`.`mm_third`",
            &[],
        ),
    ])
    .unwrap_err();
    assert_eq!(
        beside.message(),
        golden("upstream-cycle"),
        "mm_third only reads the cycle, it is not on it"
    );
}

#[test]
fn a_model_whose_sql_cannot_be_read_says_why() {
    let refused = resolve_sql(
        "select order_id\nform `dbt_s2_fixture`.`raw_orders`",
        &FakeTables::fixture(),
    )
    .unwrap_err();
    let message = refused.message();
    assert!(
        message.starts_with("Not sent: dbt S2 could not read this SQL ("),
        "{message}"
    );
}

#[test]
fn a_cte_named_like_one_dbt_s2_adds_is_refused() {
    let refused = resolve_customer_orders(
        "with `__s2__stg_customers` as (select 1 as a) \
         select * from `__s2__stg_customers`, dbt_s2_fixture.stg_customers",
        &["raw_customers"],
    )
    .unwrap_err();
    assert_eq!(refused.message(), golden("upstream-cte-name-taken"));
}

#[test]
fn a_cte_named_like_one_dbt_s2_adds_names_the_model_that_holds_it() {
    let mut project = shop_project();
    for node in [
        model(
            "up",
            "with `__s2__up` as (select 1 as order_id) select order_id from `__s2__up`",
            &[],
        ),
        model(
            "customer_orders",
            "select order_id from `dbt_s2_fixture`.`up`",
            &["up"],
        ),
    ] {
        project.nodes.insert(node.id.clone(), node);
    }
    let refused = resolve_with(
        &project,
        "customer_orders",
        UpstreamPolicy::default(),
        &FakeTables::fixture(),
    )
    .unwrap_err();
    assert_eq!(
        refused.message(),
        golden("upstream-cte-name-taken-upstream")
    );
}

#[test]
fn a_missing_seed_is_called_a_seed() {
    let mut project = shop_project();
    let mut seed = model("regions", "", &[]);
    seed.id = NodeId("seed.live_shop.regions".to_string());
    seed.kind = NodeKind::Seed;
    seed.renders.clear();
    project.nodes.insert(seed.id.clone(), seed);
    let top = model(
        "customer_orders",
        "select region from `dbt_s2_fixture`.`regions`",
        &[],
    );
    project.nodes.insert(top.id.clone(), top);
    let refused = resolve_with(
        &project,
        "customer_orders",
        UpstreamPolicy::default(),
        &FakeTables::fixture(),
    )
    .unwrap_err();
    let golden_text = golden("seed-missing");
    let (message, command) = golden_text.split_once('\n').unwrap();
    assert_eq!(refused.message(), message);
    assert_eq!(refused.command(), Some(command));
}
