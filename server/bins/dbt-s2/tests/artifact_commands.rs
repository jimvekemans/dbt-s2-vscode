//! The artifact commands, run as the binary on the synthetic fixture project.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/artifacts/shop")
}

fn run(arguments: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(arguments)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    (output.status.code().unwrap_or(-1), stdout, stderr)
}

#[test]
fn trace_up_stops_at_the_ephemeral_model() {
    let artifacts = fixture().join("target");
    let (code, stdout, _) = run(&[
        "trace",
        "--artifacts",
        artifacts.to_str().unwrap(),
        "--model",
        "fct_orders",
        "--column",
        "customer_name",
        "--direction",
        "up",
    ]);
    assert_eq!(code, 0);
    let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
    assert_eq!(lines[0], "fct_orders.customer_name");
    assert!(lines[1].starts_with("<- customer_names.customer_name  (copied"));
    assert!(lines[2].starts_with("<- raw.customers.name"));
}

#[test]
fn corpus_writes_a_report_and_prints_the_summary() {
    let report = std::env::temp_dir().join("dbt-s2-corpus-test-report.json");
    let artifacts = fixture().join("target");
    let (code, stdout, _) = run(&[
        "corpus",
        "--artifacts",
        artifacts.to_str().unwrap(),
        "--project-dir",
        fixture().to_str().unwrap(),
        "--report",
        report.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);
    assert!(
        stdout.contains("4 models, 3 compiled, 3 parsed, 3 traced"),
        "{stdout}"
    );
    assert!(stdout.contains("NotCompiled"), "{stdout}");
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(report["totals"]["models"], 4);
    assert_eq!(report["untraced"][0]["reason"], "NodeNotCompiled");
}

#[test]
fn unknown_model_or_column_fails_with_a_message() {
    let artifacts = fixture().join("target");
    let artifacts = artifacts.to_str().unwrap();
    let (code, _, stderr) = run(&[
        "impact",
        "--artifacts",
        artifacts,
        "--model",
        "fct_orders",
        "--column",
        "nope",
    ]);
    assert_eq!(code, 1);
    assert!(stderr.contains("has no column \"nope\""), "{stderr}");
    let (code, _, stderr) = run(&[
        "trace",
        "--artifacts",
        "/nowhere",
        "--model",
        "m",
        "--column",
        "c",
    ]);
    assert_eq!(code, 1);
    assert!(stderr.contains("/nowhere"), "{stderr}");
}
