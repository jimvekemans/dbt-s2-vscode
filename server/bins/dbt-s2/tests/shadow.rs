//! `dbt-s2 corpus --shadow-ddl` on the fixtures, checked by `server/scripts/shadow.sh`'s
//! own rule.

use std::path::{Path, PathBuf};
use std::process::Command;

fn server() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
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

/// The DDL folder for a copy of the fixture, and what the command printed.
fn write_ddl(fixture: &str) -> (PathBuf, String, String) {
    write_ddl_with(fixture, fixture, &[])
}

/// As `write_ddl`, with extra files written into the copy.
fn write_ddl_with(
    fixture: &str,
    name: &str,
    extra_files: &[(&str, &str)],
) -> (PathBuf, String, String) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-shadow-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(
        &server().join("fixtures").join(fixture),
        &root.join("project"),
    );
    for (path, text) in extra_files {
        std::fs::write(root.join("project").join(path), text).unwrap();
    }
    let ddl = root.join("ddl");
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(["corpus", "--project"])
        .arg(root.join("project"))
        .arg("--cache-dir")
        .arg(root.join("cache"))
        .arg("--shadow-ddl")
        .arg(&ddl)
        .env("SINGLESTORE_HOST", "127.0.0.1")
        .env("SINGLESTORE_USER", "dbt_s2_dev")
        .env("SINGLESTORE_PASS", "not-used")
        .env("SINGLESTORE_DB", "dbt_s2_fixture")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    (
        ddl,
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

/// `statements bad`, from the script's `check_statements`.
fn check_with_the_script(ddl: &Path, file: &str) -> (usize, usize) {
    let script = server().join("scripts/shadow.sh");
    let output = Command::new("bash")
        .arg("-c")
        .arg(
            "set -euo pipefail; delimiter='//s2-shadow//'; \
             source <(sed -n '/^check_statements()/,/^}/p' \"$0\"); \
             check_statements \"$1\" \"$2\"",
        )
        .arg(&script)
        .arg(ddl.join("databases.txt"))
        .arg(ddl.join(file))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let mut numbers = text.split_whitespace().map(|word| word.parse().unwrap());
    (numbers.next().unwrap(), numbers.next().unwrap())
}

/// The SELECT inside every `create table … as select * from (…) s limit 0`.
fn gather_selects(models_sql: &str) -> Vec<String> {
    let body = models_sql
        .strip_prefix("delimiter //s2-shadow//\n")
        .expect("the delimiter line first");
    body.split("\n//s2-shadow//\n")
        .filter_map(|statement| {
            let (first, rest) = statement.split_once('\n')?;
            if !first.ends_with(" as select * from (") {
                return None;
            }
            Some(rest.strip_suffix("\n) s limit 0")?.to_string())
        })
        .collect()
}

#[test]
fn shadow_ddl_of_the_fixtures_passes_the_scripts_check_and_the_guard() {
    for (fixture, databases, engine_statements) in
        [("live_shop", 1, 8), ("mini_vault", 2, 8)]
    {
        let (ddl, stdout, stderr) = write_ddl(fixture);
        assert!(
            stdout.starts_with(&format!("Shadow DDL: {databases} databases, ")),
            "{stdout}"
        );
        for said in [&stdout, &stderr] {
            assert!(
                !said.contains("stg_"),
                "{fixture}: a name was printed: {said}"
            );
            assert!(
                !said.contains(fixture),
                "{fixture}: a path was printed: {said}"
            );
        }
        let listed = std::fs::read_to_string(ddl.join("databases.txt")).unwrap();
        assert_eq!(listed.lines().count(), databases);
        for name in listed.lines() {
            assert!(
                name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{name}"
            );
        }
        for file in ["sources.sql", "models.sql"] {
            let (statements, bad) = check_with_the_script(&ddl, file);
            assert!(statements > 0, "{fixture} {file}");
            assert_eq!(bad, 0, "{fixture} {file}");
        }
        let models = std::fs::read_to_string(ddl.join("models.sql")).unwrap();
        let selects = gather_selects(&models);
        assert_eq!(selects.len(), engine_statements, "{fixture}");
        for select in selects {
            s2_warehouse::prepare_read_only_statement(&select)
                .unwrap_or_else(|refused| panic!("{fixture}: {refused}"));
        }
    }
}

const OPTED_OUT: &str = "{{ config(materialized='incremental', full_refresh=false) }}

select order_id, ordered_at
from {{ ref('stg_orders') }}
{% if is_incremental() %}
where ordered_at > (select max(ordered_at) from {{ this }})
{% endif %}
";

#[test]
fn the_shadow_statement_of_a_model_never_reads_the_table_it_creates() {
    let (ddl, _, _) = write_ddl_with(
        "live_shop",
        "opted-out",
        &[("models/marts/opted_out.sql", OPTED_OUT)],
    );
    let models = std::fs::read_to_string(ddl.join("models.sql")).unwrap();
    let body = models
        .strip_prefix("delimiter //s2-shadow//\n")
        .expect("the delimiter line first");
    let mut engine_statements = 0;
    for statement in body.split("\n//s2-shadow//\n") {
        let Some((first, select)) = statement.split_once('\n') else {
            continue;
        };
        let Some(table) = first
            .strip_prefix("create table if not exists ")
            .and_then(|rest| rest.strip_suffix(" as select * from ("))
        else {
            continue;
        };
        engine_statements += 1;
        assert!(!select.contains(table), "{table} reads itself:\n{select}");
    }
    assert_eq!(engine_statements, 9, "the fixture's 8 models and opted_out");
    assert!(models.contains("`dbt_s2_fixture`.`opted_out` as select * from ("));
}
