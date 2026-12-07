//! Previews against the local warehouse. Ignored unless run through
//! `server/scripts/fixture-warehouse.sh run`.

use std::path::{Path, PathBuf};

use s2_adbc::{AdbcWarehouse, locate_driver};
use s2_live::{
    ResolvedStatement, render_page_json, shape_preview_statement, shape_result_page,
};
use s2_project::{Materialization, NodeId, RenderVariant};
use s2_warehouse::{
    Channel, ConnectionDetails, QueryLimits, SessionSetup, SettingValue, Warehouse,
    prepare_read_only_statement,
};

fn live_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is not set: run through server/scripts/fixture-warehouse.sh run")
    })
}

fn connect_live() -> AdbcWarehouse {
    assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1");
    let text = |name: &str| SettingValue::Text(live_env(name));
    let details = ConnectionDetails::for_target("live_shop", "default")
        .with_setting("host", text("SINGLESTORE_HOST"))
        .with_setting("port", SettingValue::Number(live_env("SINGLESTORE_PORT")))
        .with_setting("user", text("SINGLESTORE_USER"))
        .with_setting("password", text("SINGLESTORE_PASS"))
        .with_setting("database", text("SINGLESTORE_DB"));
    let setting = PathBuf::from(live_env("DBT_S2_DRIVER"));
    let driver =
        locate_driver(Some(&setting), Path::new("/nonexistent/bin/x")).unwrap();
    AdbcWarehouse::connect(&details, &driver, &SessionSetup::default())
        .unwrap_or_else(|error| panic!("connect: {error}"))
}

fn count_rows(warehouse: &AdbcWarehouse, sql: &str) -> usize {
    let statement = prepare_read_only_statement(sql).unwrap();
    let limits = QueryLimits::preview().max_rows(10_000);
    warehouse
        .query(&statement, Channel::Interactive, &limits)
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
        .rows
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_union_is_limited_by_wrapping_because_an_appended_limit_binds_to_its_last_branch() {
    let warehouse = connect_live();
    let union = "select order_id from stg_orders where order_id <= 5 \
                 union all select order_id from stg_orders where order_id <= 5";
    assert_eq!(count_rows(&warehouse, union), 10);
    assert_eq!(
        count_rows(&warehouse, &format!("{union} limit 3")),
        8,
        "SingleStore applies a trailing limit to the last branch only"
    );
    let resolved = resolved_select(union);
    let shaped = shape_preview_statement(&resolved, 2);
    assert!(shaped.as_str().starts_with("select * from (\n"), "{shaped}");
    assert_eq!(count_rows(&warehouse, shaped.as_str()), 3);
    let _ = warehouse.close();
}

fn resolved_select(sql: &str) -> ResolvedStatement {
    ResolvedStatement {
        model: NodeId("model.live_shop.probe".to_string()),
        model_name: "probe".to_string(),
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
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn the_type_probe_page_equals_its_golden_file() {
    let warehouse = connect_live();
    let statement =
        prepare_read_only_statement("select * from type_probe order by id").unwrap();
    let result = warehouse
        .query(&statement, Channel::Interactive, &QueryLimits::preview())
        .unwrap();
    let _ = warehouse.close();
    let page = shape_result_page(&result, 200);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/result_page_type_probe.json");
    let expected = std::fs::read_to_string(golden).unwrap();
    let actual = render_page_json(&page);
    if actual != expected {
        let first = actual
            .lines()
            .zip(expected.lines())
            .position(|(left, right)| left != right);
        panic!("differs at line {first:?}");
    }
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn wrapped_shapes_run_on_the_engine_and_stop_one_row_past_the_page() {
    let warehouse = connect_live();
    for sql in [
        "select order_id from stg_orders where order_id <= 5 \
         union all select order_id from stg_orders where order_id <= 5 \
         option (materialize_ctes = 'off')",
        "(select order_id from stg_orders where order_id <= 5)",
    ] {
        let shaped = shape_preview_statement(&resolved_select(sql), 2);
        assert!(shaped.as_str().starts_with("select * from (\n"), "{shaped}");
        assert!(count_rows(&warehouse, shaped.as_str()) <= 3, "{shaped}");
    }
    let _ = warehouse.close();
}
