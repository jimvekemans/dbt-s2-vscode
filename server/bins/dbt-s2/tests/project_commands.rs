//! The commands on `fixtures/mini_vault`, compiled offline by the embedded engine.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// A copy of the fixture (the engine's loader adds a line to `.gitignore`) and a
/// cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-bin-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mini_vault");
    copy_directory(&fixture, &root.join("project"));
    (root.join("project"), root.join("cache"))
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

fn run(arguments: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(arguments)
        .env_remove("S2_HOST")
        .env_remove("S2_USER")
        .env_remove("S2_PASSWORD")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    (output.status.code().unwrap_or(-1), stdout, stderr)
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn compiled_prints_the_sql_after_introspection_settles() {
    let (project, cache) = prepare_copy("compiled");
    let (code, stdout, stderr) = run(&[
        "compiled",
        "--project",
        text(&project),
        "--cache-dir",
        text(&cache),
        "customer_profile",
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.contains("customer_bk as profile_customer_bk"),
        "{stdout}"
    );
    assert!(stderr.contains("S2_HOST"), "{stderr}");
}

#[test]
fn compiled_names_a_model_without_that_variant() {
    let (project, cache) = prepare_copy("variant");
    let (code, _, stderr) = run(&[
        "compiled",
        "--project",
        text(&project),
        "--cache-dir",
        text(&cache),
        "dim_customer",
        "--variant",
        "full-refresh",
    ]);
    assert_eq!(code, 1);
    assert!(
        stderr.contains("dim_customer has no compiled SQL"),
        "{stderr}"
    );
}

#[test]
fn lineage_exports_nodes_column_edges_and_row_dependencies() {
    let (project, cache) = prepare_copy("lineage");
    let output = cache.with_file_name("lineage.json");
    let (code, _, stderr) = run(&[
        "lineage",
        "--project",
        text(&project),
        "--cache-dir",
        text(&cache),
        "--output",
        text(&output),
    ]);
    assert_eq!(code, 0, "{stderr}");
    let export: Value =
        serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
    let nodes = export["nodes"].as_array().unwrap();
    let fct = nodes
        .iter()
        .find(|node| node["id"] == "model.mini_vault.fct_orders")
        .unwrap();
    assert_eq!(fct["layer"], "analytics");
    assert_eq!(fct["materialization"], "Incremental");
    assert_eq!(fct["columns"][0]["name"], "order_id");
    let edge = export["column_edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|edge| edge["to"]["node"] == "model.mini_vault.dim_customer")
        .unwrap();
    assert!(edge["role"].is_string() && edge["transform"].is_string());
    assert!(edge["confidence"].is_string());
    let joins = export["row_dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["node"] == "model.mini_vault.dim_customer" && row["role"] == "JoinKey"
        })
        .count();
    assert_eq!(joins, 2);
}

#[test]
fn project_and_artifacts_cannot_both_be_given() {
    let (code, _, stderr) = run(&[
        "trace",
        "--project",
        ".",
        "--artifacts",
        "target",
        "--model",
        "m",
        "--column",
        "c",
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn a_folder_without_dbt_project_yml_is_named() {
    let (project, cache) = prepare_copy("not_a_project");
    let models = project.join("models");
    let (code, _, stderr) = run(&[
        "corpus",
        "--project",
        text(&models),
        "--cache-dir",
        text(&cache),
    ]);
    assert_eq!(code, 1);
    assert!(stderr.contains("there is no dbt_project.yml"), "{stderr}");
}

#[test]
fn corpus_compares_inferred_columns_with_a_columns_dump() {
    let (project, cache) = prepare_copy("actual_columns");
    let dump = project.join("columns.tsv");
    std::fs::write(
        &dump,
        "table_schema\ttable_name\tcolumn_name\tordinal_position\n\
         analytics\tcustomer_order_totals\ttotal_amount\t2\n\
         analytics\tcustomer_order_totals\thub_customer_hkey\t1\n\
         analytics\tdim_customer\tsomething_else\t1\n",
    )
    .unwrap();
    let (code, stdout, stderr) = run(&[
        "corpus",
        "--project",
        text(&project),
        "--cache-dir",
        text(&cache),
        "--actual-columns",
        text(&dump),
    ]);
    assert_eq!(code, 1, "{stdout}\n{stderr}");
    assert!(
        stderr.contains("relations differ from the columns in"),
        "{stderr}"
    );
    assert!(
        stdout.contains("dim_customer (analytics.dim_customer): differs"),
        "{stdout}"
    );
    assert!(
        stdout.contains("not inferred: \"something_else\""),
        "{stdout}"
    );
    assert!(
        !stdout.contains("customer_order_totals (analytics"),
        "{stdout}"
    );
}

#[test]
fn corpus_names_the_models_and_issues_it_counts() {
    let (project, cache) = prepare_copy("corpus-examples");
    let models = project.join("models/breakit");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(
        models.join("broken.sql"),
        "select a,\n  b\nfrom t\nwhere (a = 1\ngroup by\n",
    )
    .unwrap();
    std::fs::write(
        models.join("widths.sql"),
        "select 1 as a, 2 as b union all select 1 as a\n",
    )
    .unwrap();
    let (code, stdout, stderr) = run(&[
        "corpus",
        "--project",
        text(&project),
        "--cache-dir",
        text(&cache),
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.contains("      model.mini_vault.broken: "),
        "{stdout}"
    );
    assert!(
        stdout.contains("      model.mini_vault.widths line "),
        "{stdout}"
    );
}

#[test]
fn corpus_guard_counts_every_compiled_model_by_reason() {
    let (project, cache) = prepare_copy("corpus-guard");
    let models = project.join("models/guarded");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(models.join("locking.sql"), "select 1 as a for update\n").unwrap();
    let report = cache.join("report.json");
    let (code, stdout, stderr) = run(&[
        "corpus",
        "--project",
        text(&project),
        "--cache-dir",
        text(&cache),
        "--guard",
        "--report",
        text(&report),
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.contains("Read-only guard: 10 of 11 compiled renders pass (10 models; 0 with header statements set aside)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("   locks_rows                     1"),
        "{stdout}"
    );
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(
        report["guard"]["refused"][0]["node"],
        "model.mini_vault.locking"
    );
    assert_eq!(report["guard"]["refused"][0]["reason"], "locks_rows");
}
