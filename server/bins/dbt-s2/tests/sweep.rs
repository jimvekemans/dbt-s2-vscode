//! `dbt-s2 sweep` on `fixtures/lint_vault`, offline: every kind of request is counted,
//! none fails, and nothing of the project is printed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-sweep-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(&fixtures().join("lint_vault"), &root.join("project"));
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

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

/// `dbt-s2 sweep --project <copy> --cache-dir <cache> <more>`.
fn sweep(name: &str, more: &[&str]) -> Ran {
    let (project, cache) = prepare_copy(name);
    sweep_in(&project, &cache, more)
}

fn sweep_in(project: &Path, cache: &Path, more: &[&str]) -> Ran {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(["sweep", "--project", project.to_str().unwrap()])
        .args(["--cache-dir", cache.to_str().unwrap()])
        .args(more)
        .env_remove("S2_HOST")
        .env_remove("S2_USER")
        .env_remove("S2_PASSWORD")
        .env_remove("DBT_S2_PROJECT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

const KINDS: [&str; 21] = [
    "hover",
    "completion",
    "completion resolve",
    "signature help",
    "definition",
    "references",
    "document highlights",
    "document symbols",
    "workspace symbols",
    "code lens",
    "code actions",
    "inlay hints",
    "document links",
    "semantic tokens",
    "folding ranges",
    "selection ranges",
    "prepare rename",
    "call hierarchy",
    "incoming calls",
    "outgoing calls",
    "diagnostics",
];

fn read_json(ran: &Ran) -> Value {
    assert_eq!(ran.code, 0, "{}\n{}", ran.stdout, ran.stderr);
    serde_json::from_str(&ran.stdout).unwrap_or_else(|error| {
        panic!("{error}: {}", ran.stdout);
    })
}

fn count(row: &Value, field: &str) -> u64 {
    row[field].as_u64().unwrap()
}

#[test]
fn every_kind_of_request_is_counted_without_an_error_or_a_panic() {
    let ran = sweep(
        "json",
        &["--positions", "60", "--seed", "1", "--format", "json"],
    );
    let report = read_json(&ran);
    assert_eq!(report["positions"], 60);
    assert_eq!(report["seed"], 1);
    assert!(report["files_swept"].as_u64().unwrap() > 1);
    assert!(report["models"].as_u64().unwrap() > 0, "{report}");
    assert!(report["indexing_ms"].as_f64().unwrap() > 0.0);
    assert!(report["peak_memory_kib_after_indexing"].as_u64().unwrap() > 0);

    let rows = report["requests"].as_array().unwrap();
    let names: Vec<&str> = rows
        .iter()
        .map(|row| row["request"].as_str().unwrap())
        .collect();
    assert_eq!(names, KINDS);
    for row in rows {
        let name = row["request"].as_str().unwrap();
        assert_eq!(count(row, "errors"), 0, "{name}: {row}");
        assert_eq!(count(row, "panics"), 0, "{name}: {row}");
        assert_eq!(count(row, "timeouts"), 0, "{name}: {row}");
        assert_eq!(
            count(row, "sent"),
            count(row, "answered") + count(row, "empty") + count(row, "refused"),
            "{name}: {row}"
        );
    }
    let sent = |name: &str| {
        count(
            &rows[KINDS.iter().position(|k| *k == name).unwrap()],
            "sent",
        )
    };
    for name in [
        "hover",
        "completion",
        "definition",
        "code lens",
        "semantic tokens",
    ] {
        assert_eq!(sent(name), 60, "{name}");
    }
    assert!(sent("diagnostics") > 0);
    assert!(rows[0]["p50_ms"].as_f64().unwrap() > 0.0);
    assert!(rows[0]["max_ms"].as_f64() >= rows[0]["p95_ms"].as_f64());
    assert_eq!(report["panics_outside_requests"], 0);
    assert_eq!(report["stopped"], Value::Null);
    assert_eq!(report["total"]["errors"], 0);

    let edit = &report["edit_to_diagnostics"];
    assert_eq!(edit["runs"], 5);
    assert_eq!(edit["answered"], 5, "{edit}");
    assert!(edit["median_ms"].as_f64().unwrap() > 0.0);
}

#[test]
fn the_same_seed_asks_at_the_same_places() {
    let (project, cache) = prepare_copy("seed");
    let arguments = ["--positions", "40", "--seed", "11", "--format", "json"];
    let first = read_json(&sweep_in(&project, &cache, &arguments));
    let second = read_json(&sweep_in(&project, &cache, &arguments));
    assert_eq!(first["positions_by_file"], second["positions_by_file"]);
    assert_eq!(first["files_swept"], second["files_swept"]);
    for kind in ["hover", "completion", "document symbols", "diagnostics"] {
        let sent = |report: &Value| {
            let rows = report["requests"].as_array().unwrap();
            let row = rows.iter().find(|row| row["request"] == kind).unwrap();
            row["sent"].clone()
        };
        assert_eq!(sent(&first), sent(&second), "{kind}");
    }
}

#[test]
fn the_text_has_a_row_per_kind_and_names_nothing_of_the_project() {
    let (project, cache) = prepare_copy("text");
    let ran = sweep_in(&project, &cache, &["--positions", "40", "--seed", "3"]);
    assert_eq!(ran.code, 0, "{}\n{}", ran.stdout, ran.stderr);
    for kind in KINDS {
        assert!(
            ran.stdout.lines().any(|line| line.starts_with(kind)),
            "no row for {kind}\n{}",
            ran.stdout
        );
    }
    assert!(ran.stdout.lines().any(|line| line.starts_with("total")));
    for expected in ["p50 ms", "p95 ms", "max ms", "peak memory:", "indexing:"] {
        assert!(ran.stdout.contains(expected), "{expected}\n{}", ran.stdout);
    }

    // Not a file, a model, a column, nor the folder.
    let mut names = vec!["lint_vault".to_string()];
    names.push(project.display().to_string());
    names.push(cache.display().to_string());
    let mut folders = vec![project.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => folders.push(path),
                false => {
                    names.push(path.file_stem().unwrap().to_string_lossy().to_string())
                }
            }
        }
    }
    for text in [&ran.stdout, &ran.stderr] {
        for name in &names {
            assert!(!text.contains(name.as_str()), "{name} is printed:\n{text}");
        }
    }
}

#[test]
fn a_folder_that_is_no_project_is_refused_before_anything_starts() {
    let folder = std::env::temp_dir()
        .join(format!("dbt-s2-sweep-tests-{}", std::process::id()))
        .join("empty");
    std::fs::create_dir_all(&folder).unwrap();
    let ran = sweep_in(&folder, &folder.join("cache"), &["--positions", "5"]);
    assert_eq!(ran.code, 1, "{}", ran.stdout);
    assert!(ran.stdout.is_empty(), "{}", ran.stdout);
    assert!(
        ran.stderr.contains("is not a dbt project"),
        "{}",
        ran.stderr
    );
}
