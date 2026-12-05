//! `dbt-s2 diagnose` on `fixtures/lint_vault`, offline.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-diagnose-tests-{}", std::process::id()))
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
}

/// `dbt-s2 diagnose --project <copy> --cache-dir <cache> <more>`, with `stdin`.
fn diagnose(name: &str, more: &[&str], stdin: Option<&str>) -> Ran {
    let (project, cache) = prepare_copy(name);
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .args(["diagnose", "--project", project.to_str().unwrap()])
        .args(["--cache-dir", cache.to_str().unwrap()])
        .args(more)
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
    }
}

const ORDERS_PER_COUNTRY: &str = "models/marts/orders_per_country.sql";
const CONTRACT: &str = "models/marts/fct_order_contract.sql";

#[test]
fn diagnose_prints_what_the_editor_would_underline() {
    let ran = diagnose("files", &[ORDERS_PER_COUNTRY, CONTRACT], None);
    let golden = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/goldens/diagnose_lint_vault.txt"),
    )
    .unwrap();
    assert_eq!(ran.stdout, golden);
    assert_eq!(ran.code, 1, "an error among the problems");
}

#[test]
fn diagnose_reads_the_text_from_stdin() {
    let saved =
        std::fs::read_to_string(fixtures().join("lint_vault").join(ORDERS_PER_COUNTRY))
            .unwrap();
    let typed = format!("{saved}{{{{ ref('");
    let ran = diagnose("stdin", &[ORDERS_PER_COUNTRY, "--stdin"], Some(&typed));
    let jinja: Vec<&str> = ran
        .stdout
        .lines()
        .filter(|line| line.contains(" error jinja "))
        .collect();
    assert_eq!(jinja.len(), 1, "{}", ran.stdout);
    assert!(jinja[0].starts_with(ORDERS_PER_COUNTRY), "{}", jinja[0]);
    assert!(
        ran.stdout.contains(" warning chunk-limit "),
        "{}",
        ran.stdout
    );
    assert_eq!(ran.code, 1);

    let ran = diagnose(
        "stdin-saved",
        &[ORDERS_PER_COUNTRY, "--stdin"],
        Some(&saved),
    );
    let from_disk = diagnose("disk", &[ORDERS_PER_COUNTRY], None);
    assert_eq!(ran.stdout, from_disk.stdout);
    assert_eq!(ran.code, 0);
}

#[test]
fn diagnose_all_compares_typed_with_saved() {
    let details = std::env::temp_dir().join(format!(
        "dbt-s2-diagnose-details-{}.txt",
        std::process::id()
    ));
    let ran = diagnose(
        "all",
        &["--all", "--details", details.to_str().unwrap()],
        None,
    );
    assert_eq!(ran.code, 0, "{}", ran.stdout);
    assert!(
        ran.stdout.contains("models read                      18"),
        "{}",
        ran.stdout
    );
    assert!(
        ran.stdout.contains("problems equal to saved          18"),
        "{}",
        ran.stdout
    );
    assert!(
        ran.stdout.contains("contract-column      error"),
        "{}",
        ran.stdout
    );
    for name in ["orders_per_country", "models/", ".sql", "select "] {
        assert!(!ran.stdout.contains(name), "{name} in {}", ran.stdout);
    }
    let written = std::fs::read_to_string(&details).unwrap();
    let _ = std::fs::remove_file(&details);
    assert_eq!(
        written
            .lines()
            .filter(|line| line.contains("\tequal\t"))
            .count(),
        18
    );
    assert!(written.contains(ORDERS_PER_COUNTRY));
}
