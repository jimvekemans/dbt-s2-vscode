//! `dbt-s2 complete` and `dbt-s2 functions` on `fixtures/lint_vault`, offline, against
//! the lists of `fixtures/edit/goldens/completions.md`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-complete-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(&fixtures().join("lint_vault"), &root.join("project"));
    std::fs::write(root.join("project/scratch.sql"), "select 1\n").unwrap();
    std::fs::write(root.join("project/empty.sql"), "").unwrap();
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

fn run(name: &str, arguments: &[&str], stdin: Option<&str>) -> Ran {
    let (project, cache) = prepare_copy(name);
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command.arg(arguments[0]);
    if arguments[0] != "functions" {
        command
            .args(["--project", project.to_str().unwrap()])
            .args(["--cache-dir", cache.to_str().unwrap()]);
    }
    command
        .args(&arguments[1..])
        .env_remove("S2_HOST")
        .env_remove("S2_USER")
        .env_remove("S2_PASSWORD")
        .env_remove("DBT_S2_PROJECT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(stdin.unwrap_or_default().as_bytes())
        .unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// The fenced blocks of one section of `completions.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text = std::fs::read_to_string(fixtures().join("edit/goldens/completions.md"))
        .unwrap();
    let section_text = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section_text = section_text.split("\n## ").next().unwrap();
    section_text
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

fn typed_line(line: usize, text: &str) -> String {
    let saved =
        std::fs::read_to_string(fixtures().join("lint_vault").join(CUSTOMER_ORDERS))
            .unwrap();
    let mut lines: Vec<&str> = saved.lines().collect();
    lines[line - 1] = text;
    format!("{}\n", lines.join("\n"))
}

#[test]
fn complete_prints_the_golden_list() {
    let typed = typed_line(47, "group by ");
    let ran = run(
        "group-by",
        &["complete", CUSTOMER_ORDERS, "--at", "47:10", "--stdin"],
        Some(&typed),
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden_blocks("group-by")[0]);

    let ran = run(
        "from-saved",
        &["complete", CUSTOMER_ORDERS, "--at", "47:10"],
        None,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stdout.starts_with(
            "hub_customer_hkey, customer_bk, customer_name, country_name | "
        ),
        "{}",
        ran.stdout
    );
}

#[test]
fn complete_exits_one_with_the_reason_where_the_list_is_empty() {
    let typed = typed_line(11, "    where dv_load_ts >= '2020-");
    let ran = run(
        "in-a-string",
        &["complete", CUSTOMER_ORDERS, "--at", "11:32", "--stdin"],
        Some(&typed),
    );
    assert_eq!(ran.code, 1);
    assert_eq!(ran.stdout, "");
    assert!(ran.stderr.contains("string"), "{}", ran.stderr);
}

#[test]
fn complete_lists_the_columns_a_yaml_does_not_list_yet() {
    let yaml = "models/marts/_marts.yml";
    let saved =
        std::fs::read_to_string(fixtures().join("lint_vault").join(yaml)).unwrap();
    let mut lines: Vec<&str> = saved.lines().collect();
    lines.splice(9..9, ["    columns:", "      - name: "]);
    let typed = format!("{}\n", lines.join("\n"));
    let ran = run(
        "yaml",
        &["complete", yaml, "--at", "11:15", "--stdin"],
        Some(&typed),
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden_blocks("yaml-columns")[0]);

    let listed = [
        "hub_customer_hkey",
        "customer_bk",
        "customer_name",
        "country_name",
        "order_count",
        "total_amount",
        "last_order_ts",
    ];
    let mut rows = vec!["    columns:".to_string()];
    rows.extend(listed.iter().map(|name| format!("      - name: {name}")));
    rows.push("      - name: ".to_string());
    let mut lines: Vec<String> = saved.lines().map(str::to_string).collect();
    lines.splice(9..9, rows);
    let typed = format!("{}\n", lines.join("\n"));
    let ran = run(
        "yaml-all",
        &["complete", yaml, "--at", "18:15", "--stdin"],
        Some(&typed),
    );
    assert_eq!(ran.code, 1);
    assert_eq!(ran.stdout, "");
    assert_eq!(
        ran.stderr.trim_end().lines().last().unwrap(),
        golden_blocks("yaml-columns")[1]
    );
}

#[test]
fn functions_lists_the_catalogue() {
    let ran = run("catalogue", &["functions"], None);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert!(lines.len() > 300, "{} functions", lines.len());
    assert!(
        lines.contains(&"nullif | function | 2 arguments | in a query"),
        "{:?}",
        lines
            .iter()
            .filter(|line| line.starts_with("nullif"))
            .collect::<Vec<_>>()
    );
    assert!(
        lines.iter().any(|line| line.starts_with("cume_dist | ")
            && line.ends_with("| nowhere: SingleStore refuses it")),
        "cume_dist is refused"
    );
    assert!(
        lines.iter().any(|line| line.starts_with("collect | ")
            && line.ends_with("| only inside a stored procedure")),
        "collect is for procedures"
    );

    let ran = run("card", &["functions", "date_format"], None);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stdout.starts_with("**date_format**(date, format)"),
        "{}",
        ran.stdout
    );

    let ran = run("none", &["functions", "no_such_function"], None);
    assert_eq!(ran.code, 1);
    assert!(ran.stderr.contains("no_such_function"));
}

/// What overflowed the stack: a chain of operators the parser reads in a loop, and the
/// same in a Jinja expression.
fn chains_too_long_to_read() -> Vec<String> {
    let filter = "customer_bk = 'a' or ".repeat(12_000);
    vec![
        format!(
            "select 1 from {{{{ ref('hub_customer') }}}} where {filter}customer_bk = 'a'\n"
        ),
        format!("select 1{}\n", " + 1".repeat(10_000)),
        format!("select 'a'{}\n", " || 'a'".repeat(20_000)),
        format!("select {{{{ 1{} }}}}\n", " + 1".repeat(20_000)),
    ]
}

#[test]
fn complete_does_not_abort_on_a_chain_of_operators_it_cannot_read() {
    for (index, text) in chains_too_long_to_read().into_iter().enumerate() {
        let ran = run(
            &format!("chain-{index}"),
            &[
                "complete",
                "models/marts/customer_orders.sql",
                "--at",
                "1:10",
                "--stdin",
            ],
            Some(&text),
        );
        assert!(
            ran.code == 0 || ran.code == 1,
            "{index}: exit {} {}",
            ran.code,
            ran.stderr
        );
        assert!(!ran.stdout.is_empty() || !ran.stderr.is_empty(), "{index}");
    }
}

#[test]
fn json_is_refused_on_the_command_line_and_not_when_only_the_environment_says_it() {
    let command = |format: &[&str], environment: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
        command
            .arg("functions")
            .args(format)
            .env_remove("DBT_S2_FORMAT");
        if let Some(value) = environment {
            command.env("DBT_S2_FORMAT", value);
        }
        command.output().unwrap()
    };
    let refused = command(&["--format", "json"], None);
    assert_eq!(refused.status.code(), Some(2));
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(
        stderr.contains(
            "`dbt-s2 functions` does not write JSON: it prints one line per function, \
             or the card of one as Markdown. `--format json` is for trace, impact, \
             corpus, lint, chunks, style, rules and sweep."
        ),
        "{stderr}"
    );
    assert!(refused.stdout.is_empty());
    let from_environment = command(&[], Some("json"));
    assert_eq!(from_environment.status.code(), Some(0));
    assert!(
        String::from_utf8(from_environment.stdout)
            .unwrap()
            .starts_with("abs | function")
    );
}

#[test]
fn complete_answers_on_the_line_after_the_last_line_break() {
    let ran = run(
        "empty-file",
        &["complete", "empty.sql", "--at", "1:1"],
        None,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stdout
            .lines()
            .any(|line| line.starts_with("select | keyword")),
        "{}",
        ran.stdout
    );
    let ran = run(
        "after-the-last-break",
        &["complete", "scratch.sql", "--at", "2:1", "--stdin"],
        Some("select 1;\n"),
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stdout
            .lines()
            .any(|line| line.starts_with("select | keyword")),
        "{}",
        ran.stdout
    );
    let ran = run(
        "beyond",
        &["complete", "scratch.sql", "--at", "3:1", "--stdin"],
        Some("select 1;\n"),
    );
    assert_eq!(ran.code, 1);
    assert!(
        ran.stderr.contains("the file has no line 3"),
        "{}",
        ran.stderr
    );
    let ran = run(
        "crlf",
        &["complete", "scratch.sql", "--at", "1:10", "--stdin"],
        Some("select 1;\r\n"),
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
}

#[test]
fn complete_says_so_when_standard_input_was_empty() {
    let ran = run(
        "nothing-read",
        &["complete", "scratch.sql", "--at", "1:1", "--stdin"],
        None,
    );
    assert_eq!(ran.code, 1);
    assert!(
        ran.stderr.contains(
            "Standard input was empty: --stdin reads the text of the file from it."
        ),
        "{}",
        ran.stderr
    );
}
