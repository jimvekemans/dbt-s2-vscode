//! What macros of `fixtures/live_shop` ask the warehouse, and how warehouse columns
//! reach their answers.
//!
//! A plain `main`: the environment is set before any thread exists, and the fork
//! allows one project per process.

use std::path::{Path, PathBuf};

use s2_catalog::{Catalog, Column, RelationKey, RelationSchema};
use s2_engine::{
    COLUMNS_UNKNOWN_CODE, EngineMessages, EngineOptions, EngineProject,
    take_engine_notes,
};
use s2_graph::index_project;
use s2_project::{NodeId, ProjectSource, RenderVariant, SourceColumns};

fn main() {
    for (name, value) in [
        ("SINGLESTORE_HOST", "127.0.0.1"),
        ("SINGLESTORE_USER", "dbt_s2_dev"),
        ("SINGLESTORE_PASS", "not-used"),
        ("SINGLESTORE_DB", "dbt_s2_fixture"),
        ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true"),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    println!("\nrunning 3 tests");
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-introspected-{}", std::process::id()));
    let project = copy_fixture(&scratch.join("project"));
    let options = EngineOptions::for_project(&project)
        .cache_in(&scratch.join("cache"))
        .messages(EngineMessages::Hidden);
    let mut engine = EngineProject::open(options).expect("open");
    introspected_relations_name_the_models_that_asked(&mut engine);
    println!("test introspected_relations_name_the_models_that_asked ... ok");
    the_engine_keeps_its_warnings_for_the_caller();
    println!("test the_engine_keeps_its_warnings_for_the_caller ... ok");
    warehouse_columns_answer_macros_and_survive_a_reload(&mut engine);
    println!("test warehouse_columns_answer_macros_and_survive_a_reload ... ok");
    println!("\ntest result: ok. 3 passed; 0 failed\n");
    let _ = std::fs::remove_dir_all(&scratch);
}

fn the_engine_keeps_its_warnings_for_the_caller() {
    let notes = take_engine_notes();
    let unknown: Vec<_> = notes
        .iter()
        .filter(|note| note.code == Some(COLUMNS_UNKNOWN_CODE))
        .collect();
    assert_eq!(unknown.len(), 1, "{notes:?}");
    assert!(
        unknown[0].message.contains("raw_payments_archive"),
        "{notes:?}"
    );
    assert!(take_engine_notes().is_empty(), "taken once");
}

fn payment_columns() -> NodeId {
    NodeId("model.live_shop.payment_columns".to_string())
}

fn introspected_relations_name_the_models_that_asked(engine: &mut EngineProject) {
    engine.load_project().expect("load");
    let asked = engine.gather_introspected_relations();
    let shown: Vec<(String, Vec<NodeId>)> = asked
        .iter()
        .map(|asked| {
            let key = &asked.relation;
            (
                format!("{}.{}", key.database, key.table),
                asked.asked_by.clone(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (
                "dbt_s2_fixture.raw_payments".to_string(),
                vec![payment_columns()]
            ),
            (
                "dbt_s2_fixture.raw_payments_archive".to_string(),
                vec![payment_columns()]
            ),
        ]
    );
}

fn warehouse_columns_answer_macros_and_survive_a_reload(engine: &mut EngineProject) {
    let mut project = index_project(engine, SourceColumns::Auto).expect("index");
    assert!(
        compiled_payment_columns(&project.snapshot).contains("0 as columns_shared")
    );

    let mut warehouse = Catalog::new();
    for table in ["raw_payments", "raw_payments_archive"] {
        let mut names =
            vec!["payment_id", "order_id", "paid_amount", "method", "paid_at"];
        if table == "raw_payments_archive" {
            names.push("archived_at");
        }
        let columns = names
            .into_iter()
            .map(|name| Column {
                name: name.to_string(),
                data_type: Some("bigint(20)".to_string()),
            })
            .collect();
        warehouse.update_or_create_relation(
            RelationKey::new("dbt_s2_fixture", table),
            RelationSchema::from_warehouse(columns),
        );
    }
    let report = project
        .apply_warehouse_schemas(engine, warehouse)
        .expect("apply");
    assert!(report.retraced.contains(&payment_columns()), "{report:?}");
    assert!(
        compiled_payment_columns(&project.snapshot).contains("5 as columns_shared")
    );

    let reloaded = engine.load_project().expect("reload");
    assert!(
        compiled_payment_columns(&reloaded).contains("5 as columns_shared"),
        "a reload answers from the warehouse columns at once"
    );
}

fn compiled_payment_columns(snapshot: &s2_project::ProjectSnapshot) -> String {
    let node = &snapshot.nodes[&payment_columns()];
    node.find_render(RenderVariant::Normal)
        .expect("rendered")
        .sql
        .clone()
}

fn copy_fixture(to: &Path) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop");
    copy_directory(&from, to);
    to.to_path_buf()
}

fn copy_directory(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_directory(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}
