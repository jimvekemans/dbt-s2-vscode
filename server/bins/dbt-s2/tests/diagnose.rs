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
    stderr: String,
}

/// `dbt-s2 diagnose --project <copy> --cache-dir <cache> <more>`, with `stdin`.
fn diagnose(name: &str, more: &[&str], stdin: Option<&str>) -> Ran {
    diagnose_with(name, &[], more, stdin)
}

/// As `diagnose`, with `extra_files` written into the copy of the fixture first.
fn diagnose_with(
    name: &str,
    extra_files: &[(&str, &str)],
    more: &[&str],
    stdin: Option<&str>,
) -> Ran {
    let (project, cache) = prepare_copy(name);
    for (path, text) in extra_files {
        std::fs::create_dir_all(project.join(path).parent().unwrap()).unwrap();
        std::fs::write(project.join(path), text).unwrap();
    }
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
        stderr: String::from_utf8(output.stderr).unwrap(),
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

/// The fenced blocks of one section of `fixtures/edit/goldens/errors.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/errors.md")).unwrap();
    let section = text.split(&format!("\n## {section}\n")).nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

/// One example of `errors.md`: a line of `customer_orders.sql` typed differently, and
/// the problem it gives.
struct Example {
    line: usize,
    typed: &'static str,
    code: &'static str,
    severity: &'static str,
    place: &'static str,
    message: (&'static str, usize),
}

const EXAMPLES: [Example; 14] = [
    Example {
        line: 34,
        typed: "    join links on links.hub_custmer_hkey = customers.hub_customer_hkey",
        code: "unknown-column",
        severity: "warning",
        place: "34:25-34:41",
        message: ("unknown-column", 0),
    },
    Example {
        line: 26,
        typed: "        amont,",
        code: "unknown-column",
        severity: "warning",
        place: "26:9-26:14",
        message: ("unknown-column", 2),
    },
    Example {
        line: 39,
        typed: "    customer_key,",
        code: "unknown-column",
        severity: "warning",
        place: "39:5-39:17",
        message: ("unknown-column", 4),
    },
    Example {
        line: 29,
        typed: "            partition by hub_customer_hkey",
        code: "ambiguous-column",
        severity: "warning",
        place: "29:26-29:43",
        message: ("ambiguous-column", 0),
    },
    Example {
        line: 32,
        typed: "    from custmers",
        code: "unknown-table",
        severity: "warning",
        place: "32:10-32:18",
        message: ("unknown-table", 0),
    },
    Example {
        line: 2,
        typed: "    select * from hub_customer",
        code: "not-a-ref",
        severity: "warning",
        place: "2:19-2:31",
        message: ("not-a-ref", 0),
    },
    Example {
        line: 44,
        typed: "    sum(amount, 2) as total_amount,",
        code: "argument-count",
        severity: "error",
        place: "44:5-44:8",
        message: ("argument-count", 0),
    },
    Example {
        line: 26,
        typed: "        orders.amount",
        code: "sql-syntax",
        severity: "error",
        place: "26:16-26:22",
        message: ("sql-syntax", 0),
    },
    Example {
        line: 31,
        typed: "        ) as order_rank,",
        code: "sql-syntax",
        severity: "error",
        place: "31:24-31:25",
        message: ("sql-syntax", 1),
    },
    Example {
        line: 36,
        typed: "    left join countries on",
        code: "sql-syntax",
        severity: "error",
        place: "36:25-36:27",
        message: ("sql-syntax", 2),
    },
    Example {
        line: 37,
        typed: "",
        code: "sql-syntax",
        severity: "error",
        place: "38:1-38:7",
        message: ("sql-syntax", 3),
    },
    Example {
        line: 37,
        typed: "))",
        code: "sql-syntax",
        severity: "error",
        place: "37:2-37:3",
        message: ("sql-syntax", 5),
    },
    Example {
        line: 38,
        typed: "selct",
        code: "sql-syntax",
        severity: "error",
        place: "38:1-38:6",
        message: ("sql-syntax", 6),
    },
    Example {
        line: 2,
        typed: "    select * from {{ ref('hub_customer') ",
        code: "jinja",
        severity: "error",
        place: "2:19-2:21",
        message: ("jinja", 0),
    },
];

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

/// `customer_orders.sql` without its three chunk macros; the lines stay where they are.
fn customer_orders() -> String {
    let text =
        std::fs::read_to_string(fixtures().join("lint_vault").join(CUSTOMER_ORDERS))
            .unwrap();
    [3, 7, 12]
        .iter()
        .fold(text, |text, line| change_line(&text, *line, ""))
}

fn change_line(text: &str, line: usize, new_text: &str) -> String {
    text.split_inclusive('\n')
        .enumerate()
        .map(|(index, old)| match index + 1 == line {
            true => format!("{new_text}\n"),
            false => old.to_string(),
        })
        .collect()
}

/// The lines of `errors.md`'s codes.
fn golden_lines(stdout: &str) -> Vec<String> {
    let codes = [
        "sql-syntax",
        "unknown-column",
        "ambiguous-column",
        "unknown-table",
        "not-a-ref",
        "not-a-source",
        "jinja",
        "unsupported-function",
        "argument-count",
    ];
    stdout
        .lines()
        .filter(|line| codes.iter().any(|code| line.contains(&format!(" {code} "))))
        .map(str::to_string)
        .collect()
}

#[test]
fn diagnose_matches_every_golden() {
    let base = diagnose(
        "golden-base",
        &[CUSTOMER_ORDERS, "--stdin"],
        Some(&customer_orders()),
    );
    assert_eq!(
        golden_lines(&base.stdout),
        Vec::<String>::new(),
        "{}",
        base.stdout
    );
    let mut examples: Vec<(String, String)> = EXAMPLES
        .iter()
        .map(|example| {
            let text = change_line(&customer_orders(), example.line, example.typed);
            let (section, index) = example.message;
            let message = &golden_blocks(section)[index];
            let expected = format!(
                "{CUSTOMER_ORDERS}:{} {} {} {message}",
                example.place, example.severity, example.code
            );
            (text, expected)
        })
        .collect();
    let unknown_macro = change_line(
        &customer_orders(),
        3,
        "    {{ chunk_were('hub_customer_hkey') }}",
    );
    examples.push((
        unknown_macro,
        format!(
            "{CUSTOMER_ORDERS}:3:8-3:18 error jinja {}",
            golden_blocks("jinja")[1]
        ),
    ));
    let far_table = change_line(&customer_orders(), 32, "    from archive.old_orders");
    examples.push((
        far_table,
        format!(
            "{CUSTOMER_ORDERS}:32:10-32:28 hint unknown-table {}",
            golden_blocks("unknown-table")[2]
        ),
    ));
    for (index, (text, expected)) in examples.iter().enumerate() {
        let ran = diagnose(
            &format!("golden-{index}"),
            &[CUSTOMER_ORDERS, "--stdin"],
            Some(text),
        );
        assert_eq!(
            golden_lines(&ran.stdout),
            std::slice::from_ref(expected),
            "example {index}"
        );
    }
}

/// A macro file outside `macros/`, a package's macro file, and a model turned off.
#[test]
fn diagnose_reads_macro_files_anywhere_and_turned_off_models() {
    let (project, cache) = prepare_copy("roles");
    let macro_text =
        std::fs::read_to_string(project.join("macros/import_chunked.sql")).unwrap();
    std::fs::create_dir_all(project.join("analyses")).unwrap();
    std::fs::create_dir_all(project.join("dbt_packages/pkg/macros")).unwrap();
    std::fs::write(project.join("analyses/a_macro_here.sql"), &macro_text).unwrap();
    std::fs::write(project.join("dbt_packages/pkg/macros/m.sql"), &macro_text).unwrap();
    let all_keys = project.join("models/marts/all_keys.sql");
    let text = std::fs::read_to_string(&all_keys).unwrap();
    std::fs::write(
        &all_keys,
        format!("{{{{ config(enabled=false) }}}}\n{text}"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(["diagnose", "--project", project.to_str().unwrap()])
        .args(["--cache-dir", cache.to_str().unwrap()])
        .args([
            "analyses/a_macro_here.sql",
            "dbt_packages/pkg/macros/m.sql",
            "models/marts/all_keys.sql",
        ])
        .env_remove("DBT_S2_PROJECT")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    assert!(
        lines[0].starts_with("models/marts/all_keys.sql:1:1-2:1 hint turned-off "),
        "{stdout}"
    );
    assert!(lines[0].contains("turned off"), "{stdout}");
    assert!(!stdout.contains("s2_jinja"));
}

/// What overflowed the stack: a chain of operators the parser reads in a loop, and the
/// same in a Jinja expression.
fn chains_too_long_to_read() -> Vec<(&'static str, String)> {
    let filter = "customer_bk = 'a' or ".repeat(12_000);
    vec![
        (
            "sql-syntax",
            format!(
                "select 1 from {{{{ ref('hub_customer') }}}} where {filter}customer_bk = 'a'\n"
            ),
        ),
        ("sql-syntax", format!("select 1{}\n", " + 1".repeat(10_000))),
        (
            "sql-syntax",
            format!("select 'a'{}\n", " || 'a'".repeat(20_000)),
        ),
        (
            "sql-syntax",
            format!(
                "select 1 from {{{{ ref('hub_customer') }}}} where {}\n",
                "customer_bk = 'a' and ".repeat(20_000) + "customer_bk = 'a'"
            ),
        ),
        (
            "jinja",
            format!("select {{{{ 1{} }}}}\n", " + 1".repeat(20_000)),
        ),
    ]
}

#[test]
fn diagnose_names_a_chain_of_operators_it_cannot_read_instead_of_aborting() {
    for (index, (code, text)) in chains_too_long_to_read().into_iter().enumerate() {
        let ran = diagnose(
            &format!("chain-{index}"),
            &[ORDERS_PER_COUNTRY, "--stdin"],
            Some(&text),
        );
        assert_eq!(ran.code, 1, "{index}: {}", ran.stdout);
        let lines: Vec<&str> = ran
            .stdout
            .lines()
            .filter(|line| line.contains("expression chains more than 5000 operators"))
            .collect();
        assert_eq!(lines.len(), 1, "{index}: {}", ran.stdout);
        assert!(
            lines[0].starts_with(&format!("{ORDERS_PER_COUNTRY}:1:")),
            "{}",
            lines[0]
        );
        assert!(
            lines[0].contains(&format!(" error {code} ")),
            "{}",
            lines[0]
        );
    }
}

#[test]
fn diagnose_says_so_when_standard_input_was_empty() {
    let ran = diagnose("nothing-read", &[ORDERS_PER_COUNTRY, "--stdin"], None);
    assert_eq!(ran.code, 1);
    assert_eq!(ran.stdout, "");
    assert!(
        ran.stderr.contains(
            "Standard input was empty: --stdin reads the text of the file from it."
        ),
        "{}",
        ran.stderr
    );
}

#[test]
fn diagnose_refuses_stdin_together_with_all() {
    let ran = diagnose("all-and-stdin", &["--all", "--stdin"], Some("select 1"));
    assert_eq!(ran.code, 2);
    assert!(
        ran.stderr
            .contains("the argument '--all' cannot be used with '--stdin'"),
        "{}",
        ran.stderr
    );
}

#[test]
fn an_env_file_that_is_not_there_is_refused() {
    let ran = diagnose(
        "env-file",
        &[ORDERS_PER_COUNTRY, "--env-file", "/nonexistent.env"],
        None,
    );
    assert_eq!(ran.code, 1);
    assert!(
        ran.stderr.contains(
            "cannot read the env file /nonexistent.env: No such file or directory"
        ),
        "{}",
        ran.stderr
    );
}

#[test]
fn a_model_with_no_text_is_told_the_same_typed_saved_and_with_all() {
    let said = "error jinja the engine produced no SQL for it";
    let files = [
        ("models/bk/empty_disk.sql", ""),
        ("models/bk/blank_disk.sql", "\n  \n"),
    ];
    for (file, _) in files {
        let ran = diagnose_with("no-text", &files, &[file], None);
        assert_eq!(ran.code, 1, "{file}: {}", ran.stdout);
        assert!(
            ran.stdout.contains(&format!("{file}:1:1-1:1 {said}")),
            "{file}: {}",
            ran.stdout
        );
        assert!(ran.stdout.contains("1 problem: 1 error"), "{}", ran.stdout);
    }
    let ran = diagnose_with(
        "no-text-typed",
        &files,
        &["models/bk/empty_disk.sql", "--stdin"],
        Some("\n\n"),
    );
    assert_eq!(ran.code, 1);
    assert!(ran.stdout.contains(said), "{}", ran.stdout);
    let details = std::env::temp_dir()
        .join(format!("dbt-s2-diagnose-empty-{}.txt", std::process::id()));
    let ran = diagnose_with(
        "no-text-all",
        &files,
        &["--all", "--details", details.to_str().unwrap()],
        None,
    );
    let written = std::fs::read_to_string(&details).unwrap();
    let _ = std::fs::remove_file(&details);
    assert_eq!(ran.code, 0, "{}", ran.stdout);
    for (file, _) in files {
        let row = written
            .lines()
            .find(|line| line.starts_with(&format!("{file}\t")))
            .unwrap_or_else(|| panic!("{file} in {written}"));
        assert!(row.contains("\tequal\t"), "{row}");
    }
}

#[test]
fn a_macro_that_raises_is_placed_at_the_call_the_engine_names() {
    let files = [
        (
            "macros/raises.sql",
            "{% macro raises() %}{{ exceptions.raise_compiler_error('it raised') }}{% endmacro %}\n",
        ),
        (
            "models/bk/raising.sql",
            "select 1 as a, {{ raises() }} as b\n",
        ),
    ];
    let ran = diagnose_with("raises", &files, &["models/bk/raising.sql"], None);
    assert_eq!(ran.code, 1, "{}", ran.stdout);
    let line = ran.stdout.lines().next().unwrap();
    assert!(
        line.starts_with("models/bk/raising.sql:1:16-1:17 error jinja "),
        "{line}"
    );
    assert!(
        line.contains("it raised (in macros/raises.sql:1:"),
        "{line}"
    );
    assert!(!line.contains("(in models/bk/raising.sql"), "{line}");
    let typed = "select 1 as a,\n  {{ raises() }} as b\n";
    let ran = diagnose_with(
        "raises-typed",
        &files,
        &["models/bk/raising.sql", "--stdin"],
        Some(typed),
    );
    assert!(
        ran.stdout
            .starts_with("models/bk/raising.sql:2:3-2:4 error jinja "),
        "{}",
        ran.stdout
    );
}

#[test]
fn a_ref_to_no_model_is_one_error_in_dbts_words() {
    let said = "Ref '' not found in project. Searched for 'lint_vault., '";
    let saved = [("models/bk/ref_empty.sql", "select * from {{ ref('') }}\n")];
    let ran = diagnose_with("ref-saved", &saved, &["models/bk/ref_empty.sql"], None);
    assert_eq!(ran.code, 1, "{}", ran.stdout);
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", ran.stdout);
    assert!(
        lines[0].starts_with("models/bk/ref_empty.sql:1:15-1:16 error "),
        "{}",
        lines[0]
    );
    assert!(lines[0].ends_with(said), "{}", lines[0]);
    let ran = diagnose(
        "ref-typed",
        &[ORDERS_PER_COUNTRY, "--stdin"],
        Some("select * from {{ ref('no_such_model') }}\n"),
    );
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", ran.stdout);
    assert!(
        lines[0].ends_with(
            "error jinja Ref 'no_such_model' not found in project. \
             Searched for 'lint_vault.no_such_model, no_such_model'"
        ),
        "{}",
        lines[0]
    );
}

#[test]
fn a_string_that_never_ends_is_named_at_its_quote() {
    let ran = diagnose(
        "unclosed-string",
        &[ORDERS_PER_COUNTRY, "--stdin"],
        Some("select 'abc from {{ ref('hub_customer') }}\n"),
    );
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", ran.stdout);
    assert_eq!(
        lines[0],
        format!(
            "{ORDERS_PER_COUNTRY}:1:8-1:9 error sql-syntax SQL syntax error: Unterminated string literal"
        )
    );
}

#[test]
fn a_statement_nested_too_deep_says_so_whatever_the_construct() {
    for (kind, text) in [
        ("not", format!("select {}a from t\n", "not ".repeat(5000))),
        (
            "case",
            format!(
                "select {}1{}\n",
                "case when 1 = 1 then ".repeat(2000),
                " end".repeat(2000)
            ),
        ),
    ] {
        let ran = diagnose(
            &format!("nested-{kind}"),
            &[ORDERS_PER_COUNTRY, "--stdin"],
            Some(&text),
        );
        let lines: Vec<&str> = ran.stdout.lines().collect();
        assert_eq!(lines.len(), 2, "{kind}: {}", ran.stdout);
        assert_eq!(
            lines[0],
            format!(
                "{ORDERS_PER_COUNTRY}:1:1-1:7 error sql-syntax SQL syntax error: expression nested deeper than 300 levels"
            ),
            "{kind}"
        );
    }
}

#[test]
fn a_leading_byte_order_mark_is_no_error() {
    let saved =
        std::fs::read_to_string(fixtures().join("lint_vault").join(ORDERS_PER_COUNTRY))
            .unwrap();
    let with_mark = format!("\u{feff}{saved}");
    let marked = diagnose("mark", &[ORDERS_PER_COUNTRY, "--stdin"], Some(&with_mark));
    let plain = diagnose("no-mark", &[ORDERS_PER_COUNTRY, "--stdin"], Some(&saved));
    assert_eq!(marked.stdout, plain.stdout);
    assert_eq!(marked.code, plain.code);
    let files = [(
        "models/bk/marked.sql",
        "\u{feff}with a as (select 1 as x)\nselect x from a\n",
    )];
    let ran = diagnose_with("mark-on-disk", &files, &["models/bk/marked.sql"], None);
    assert_eq!(ran.stdout, "no problems\n");
}
