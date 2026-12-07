//! `dbt-s2 hover` on `fixtures/lint_vault`, offline, against the cards of
//! `fixtures/edit/goldens/hovers.md`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-hover-tests-{}", std::process::id()))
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

/// `dbt-s2 hover --project <copy> <file> --at <at> <more>`, with `stdin`.
fn hover(name: &str, file: &str, at: &str, more: &[&str], stdin: Option<&str>) -> Ran {
    let (project, cache) = prepare_copy(name);
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .args(["hover", "--project", project.to_str().unwrap()])
        .args(["--cache-dir", cache.to_str().unwrap()])
        .args([file, "--at", at])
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
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// The block of `hovers.md` right after the text that holds `sentence`.
fn golden(sentence: &str) -> String {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/hovers.md")).unwrap();
    let (_, after) = text.split_once(sentence).expect(sentence);
    let block = after.split("````\n").nth(1).expect("a block");
    block.trim_end().to_string()
}

fn plain(markdown: &str) -> String {
    s2_cards::strip_link_targets(markdown)
        .trim_end()
        .to_string()
}

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

#[test]
fn hover_prints_the_card_at_a_place() {
    let ran = hover("model", CUSTOMER_ORDERS, "44:24", &[], None);
    assert_eq!(ran.code, 0);
    assert_eq!(plain(&ran.stdout), golden("Line 44, `total_amount`"));
    assert!(ran.stdout.contains("](file://"), "link targets are printed");

    let ran = hover("function", CUSTOMER_ORDERS, "44:6", &[], None);
    assert_eq!(plain(&ran.stdout), golden("Line 44, `sum`"));
    assert_eq!(ran.code, 0);
}

#[test]
fn hover_reads_the_text_on_screen_from_standard_input() {
    let typed = "select nullif(a, 0) from analytics.hub_customer\n";
    let ran = hover("stdin", "scratch.sql", "1:10", &["--stdin"], Some(typed));
    assert_eq!(ran.code, 0);
    assert_eq!(
        plain(&ran.stdout),
        golden("A function whose parameters nobody named yet")
    );
}

#[test]
fn hover_exits_one_where_there_is_no_card() {
    let ran = hover("none", CUSTOMER_ORDERS, "21:6", &[], None);
    assert_eq!(ran.code, 1, "`select` has no card");
    assert_eq!(ran.stdout, "");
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
fn hover_does_not_abort_on_a_chain_of_operators_it_cannot_read() {
    for (index, text) in chains_too_long_to_read().into_iter().enumerate() {
        let ran = hover(
            &format!("chain-{index}"),
            CUSTOMER_ORDERS,
            "1:10",
            &["--stdin"],
            Some(&text),
        );
        assert_eq!(ran.code, 1, "{index}: no card in a text that does not read");
        assert_eq!(ran.stdout, "", "{index}");
    }
}

#[test]
fn hover_accepts_the_line_after_the_last_line_break() {
    for (name, file, at) in [
        ("empty", "empty.sql", "1:1"),
        ("last-line", "scratch.sql", "2:1"),
    ] {
        let ran = hover(name, file, at, &[], None);
        assert_eq!(
            ran.code, 1,
            "{name}: no card, and no complaint about the line"
        );
    }
}

#[test]
fn hover_says_so_when_standard_input_was_empty() {
    let ran = hover("nothing-read", CUSTOMER_ORDERS, "1:1", &["--stdin"], None);
    assert_eq!(ran.code, 1);
    assert!(
        ran.stderr.contains(
            "Standard input was empty: --stdin reads the text of the file from it."
        ),
        "{}",
        ran.stderr
    );
}

#[test]
fn hover_gives_its_card_in_a_text_that_starts_with_a_byte_order_mark() {
    let saved =
        std::fs::read_to_string(fixtures().join("lint_vault").join(CUSTOMER_ORDERS))
            .unwrap();
    let marked = hover(
        "mark",
        CUSTOMER_ORDERS,
        "44:24",
        &["--stdin"],
        Some(&format!("\u{feff}{saved}")),
    );
    assert_eq!(marked.code, 0);
    assert_eq!(plain(&marked.stdout), golden("Line 44, `total_amount`"));
}
