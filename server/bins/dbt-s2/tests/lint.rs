//! `dbt-s2 lint` and `dbt-s2 chunks` on `fixtures/lint_vault`, against the goldens in
//! `fixtures/lint/goldens/messages.md`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture (the engine's loader adds a line to `.gitignore`) and a
/// cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-lint-tests-{}", std::process::id()))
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

fn run(arguments: &[&str]) -> Ran {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(arguments)
        .env_remove("S2_HOST")
        .env_remove("S2_USER")
        .env_remove("S2_PASSWORD")
        .env_remove("DBT_S2_PROJECT")
        .env_remove("DBT_S2_FORMAT")
        .output()
        .unwrap();
    Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// `dbt-s2 <command> --project <copy> --cache-dir <cache> <more>`.
fn run_on_vault(name: &str, command: &str, more: &[&str]) -> Ran {
    let (project, cache) = prepare_copy(name);
    let mut arguments = vec![
        command,
        "--project",
        project.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
    ];
    arguments.extend(more);
    run(&arguments)
}

/// The fenced blocks of one section, in order.
fn golden_blocks(name: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("lint/goldens/messages.md")).unwrap();
    let section = text.split(&format!("\n## {name}\n")).nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

fn golden(name: &str) -> String {
    golden_blocks(name).remove(0)
}

#[test]
fn lint_output_matches_the_golden() {
    let ran = run_on_vault("output", "lint", &[]);
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("lint-output"));
}

#[test]
fn lint_of_one_clean_model_says_no_findings() {
    let ran = run_on_vault("clean", "lint", &["customer_orders"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("lint-output-clean"));
}

#[test]
fn lint_exit_code_follows_fail_on() {
    let only_a_hint = |fail_on: &str| {
        let ran = run_on_vault(
            &format!("fail-on-{fail_on}"),
            "lint",
            &["stg_orders_stream", "--fail-on", fail_on],
        );
        assert!(ran.stdout.contains("1 hint."), "{}", ran.stdout);
        ran.code
    };
    assert_eq!(only_a_hint("error"), 0);
    assert_eq!(only_a_hint("warning"), 0);
    assert_eq!(only_a_hint("hint"), 1);
    let everything = run_on_vault("fail-on-never", "lint", &["--fail-on", "never"]);
    assert_eq!(everything.code, 0, "{}", everything.stderr);
    assert!(
        everything.stdout.contains("5 errors"),
        "{}",
        everything.stdout
    );
}

#[test]
fn lint_json_lists_every_finding() {
    let ran = run_on_vault("json", "lint", &["--format", "json"]);
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let findings = output["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 15);
    let join = findings
        .iter()
        .find(|finding| finding["rule"] == "chunk-join")
        .unwrap();
    assert_eq!(join["severity"], "warning");
    assert_eq!(join["model"], "customer_orders_lost");
    assert_eq!(join["file"], "models/marts/customer_orders_lost.sql");
    assert_eq!(
        (join["line"].as_u64(), join["column"].as_u64()),
        (Some(16), Some(19))
    );
    assert_eq!(join["related"][0]["line"], 9);
    assert_eq!(
        join["related"][0]["message"],
        "`sat_order` is filtered here"
    );
    let summary = &output["summary"];
    for (key, expected) in [
        ("findings", 15),
        ("models", 12),
        ("errors", 5),
        ("warnings", 8),
        ("hints", 2),
        ("allowed", 1),
        ("checked", 18),
        ("not_checked", 0),
    ] {
        assert_eq!(summary[key], expected, "{key}");
    }
}

#[test]
fn skip_and_only_select_rules() {
    let only = run_on_vault(
        "only",
        "lint",
        &["--only", "chunk-join", "--only", "key-column"],
    );
    assert!(
        only.stdout.ends_with(
            "2 findings in 2 models: 1 error, 1 warning. 18 models checked.\n"
        ),
        "{}",
        only.stdout
    );
    let skipped = run_on_vault(
        "skip",
        "lint",
        &[
            "--skip",
            "shard-key",
            "--skip",
            "select-star",
            "--fail-on",
            "never",
        ],
    );
    assert!(
        skipped
            .stdout
            .contains("13 findings in 10 models: 5 errors, 8 warnings. 1 allowed"),
        "{}",
        skipped.stdout
    );
    assert!(!skipped.stdout.contains("shard-key"), "{}", skipped.stdout);
}

#[test]
fn explain_prints_the_golden_text_without_a_project() {
    let ran = run(&["lint", "--explain", "chunk-join"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("explain"));
    let ran = run(&["lint", "--explain", "select-star"]);
    assert_eq!(
        ran.stdout.trim_end(),
        golden_blocks("explanations").last().unwrap().as_str()
    );
}

#[test]
fn chunks_output_matches_the_goldens() {
    for (model, section) in [
        ("customer_orders", "chunk-plan"),
        ("customer_orders_lost", "chunk-plan-findings"),
        ("order_amounts", "chunk-plan-incremental-output"),
        ("dim_customer", "chunk-plan-none"),
    ] {
        let ran = run_on_vault(&format!("chunks-{model}"), "chunks", &[model]);
        assert_eq!(ran.code, 0, "{model}: {}", ran.stderr);
        assert_eq!(ran.stdout.trim_end(), golden(section), "{model}");
    }
}

#[test]
fn unknown_rule_names_the_rules() {
    for arguments in [
        vec!["lint", "--explain", "chunk-joins"],
        vec!["lint", "--project", ".", "--skip", "nope"],
    ] {
        let ran = run(&arguments);
        assert_eq!(ran.code, 2, "{arguments:?}");
        assert!(
            ran.stderr.contains(
                "the rules are: chunk-join, chunk-repeat, chunk-group, chunk-window, \
                 chunk-limit, chunk-no-key, chunk-output, key-column, table-keys, \
                 shard-key, yaml-column, contract-column, select-star"
            ),
            "{}",
            ran.stderr
        );
    }
}

const IMPORTS_MACRO: &str = r#"{% macro imports(tables) -%}
with {% for table in tables -%}
{{ table[0] }} as (
    select * from {{ ref(table[0]) }}
    {{ chunk_where(table[1]) }}
){% if not loop.last %},{% endif %}
{% endfor %}
{%- endmacro %}
"#;

const IMPORTING_MODEL: &str = r#"{{ imports([
    ('hub_customer', 'hub_customer_hkey'),
    ('link_customer_order', 'hub_customer_hkey'),
]) }}
select
    hub_customer.hub_customer_hkey,
    link_customer_order.hub_order_hkey
from hub_customer
join link_customer_order
    on link_customer_order.hub_customer_hkey = hub_customer.hub_customer_hkey
{{ config(materialized='table', chunks=4) }}
"#;

#[test]
fn input_inside_a_macro_call_sits_on_the_argument_that_names_it() {
    let (project, cache) = prepare_copy("imports-macro");
    std::fs::write(project.join("macros/imports.sql"), IMPORTS_MACRO).unwrap();
    std::fs::write(
        project.join("models/marts/imported_orders.sql"),
        IMPORTING_MODEL,
    )
    .unwrap();
    let ran = run(&[
        "chunks",
        "imported_orders",
        "--project",
        project.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let inputs: Vec<(String, u64, u64)> = output["inputs"]
        .as_array()
        .unwrap_or_else(|| panic!("{output:#}"))
        .iter()
        .map(|input| {
            (
                input["name"].as_str().unwrap().to_string(),
                input["line"].as_u64().unwrap(),
                input["column"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        inputs,
        [
            ("hub_customer".to_string(), 2, 7),
            ("link_customer_order".to_string(), 3, 7)
        ]
    );
}

#[test]
fn chunk_inputs_sit_on_the_name_inside_ref() {
    let ran = run_on_vault(
        "chunks-json",
        "chunks",
        &["customer_orders_lost", "--format", "json"],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let positions: Vec<(u64, u64)> = output["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| {
            (
                input["line"].as_u64().unwrap(),
                input["column"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(positions, [(2, 27), (6, 27), (9, 20)]);
}

/// `dbt-s2 lint` on a copy whose `_marts.yml` has `from` replaced by `to`.
fn lint_with_yaml(name: &str, from: &str, to: &str, more: &[&str]) -> (Ran, String) {
    let (project, cache) = prepare_copy(name);
    let yaml = project.join("models/marts/_marts.yml");
    let text = std::fs::read_to_string(&yaml).unwrap();
    assert!(text.contains(from), "{from}");
    let text = text.replace(from, to);
    std::fs::write(&yaml, &text).unwrap();
    let mut arguments = vec![
        "lint",
        "--project",
        project.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
    ];
    arguments.extend(more);
    (run(&arguments), text)
}

/// `line:column` of the first `needle` in `text`, from 1.
fn place_of(text: &str, needle: &str) -> String {
    let offset = text.find(needle).unwrap();
    let line = text[..offset].matches('\n').count() + 1;
    let column = offset - text[..offset].rfind('\n').map_or(0, |found| found + 1) + 1;
    format!("{line}:{column}")
}

#[test]
fn lint_reports_an_unknown_allow_name() {
    let (ran, yaml) = lint_with_yaml(
        "unknown-allow",
        "allow: [chunk-group]",
        "allow: [chunk-group, chunk-gruop]",
        &["orders_per_customer_bk", "--fail-on", "warning"],
    );
    let place = place_of(&yaml, "chunk-gruop");
    let header = format!("models/marts/_marts.yml:{place}  warning  unknown-rule");
    let lines: Vec<&str> = ran.stdout.lines().collect();
    let at = lines
        .iter()
        .position(|line| *line == header)
        .unwrap_or_else(|| panic!("{header} in\n{}", ran.stdout));
    assert!(lines[at + 1].contains("chunk-gruop"), "{}", lines[at + 1]);
    assert!(lines[at + 1].contains("chunk-group"), "{}", lines[at + 1]);
    assert_eq!(ran.code, 1, "an unknown name counts for --fail-on warning");
    let (skipped, _) = lint_with_yaml(
        "unknown-allow-skip",
        "allow: [chunk-group]",
        "allow: [chunk-group, chunk-gruop]",
        &["orders_per_customer_bk", "--skip", "chunk-group"],
    );
    assert!(skipped.stdout.contains(&header), "no setting turns it off");
}

#[test]
fn lint_places_findings_of_a_flow_style_entry() {
    let block = "  - name: order_facts\n    config:\n      materialized: incremental\n      unique_key: [hub_order_hkey, order_ts]\n      chunks: 4\n";
    let flow = "  - {name: order_facts, config: {materialized: incremental, unique_key: [hub_order_hkey, order_ts], chunks: 4}}\n";
    let (ran, yaml) = lint_with_yaml("flow-entry", block, flow, &["order_facts"]);
    let place = place_of(&yaml, "chunks: 4}}");
    let header = format!("models/marts/_marts.yml:{place}  error  chunk-no-key");
    assert!(
        ran.stdout.lines().any(|line| line == header),
        "{header} in\n{}",
        ran.stdout
    );
}
