//! What a person and a tool read: the text and the JSON of a verdict.

use super::baseline::violation;
use crate::baseline::{Baseline, Entry};
use crate::compare::{Finding, Verdict, compare};
use crate::json::render_json;
use crate::model::{Check, ItemPath, Key, RelPath};
use crate::report::render_text;
use crate::thresholds::rule_of;

fn finding(
    check: Check,
    file: &str,
    item: &str,
    line: u32,
    value: (u32, u32),
    was: Option<u32>,
) -> Finding {
    let mut found = violation(check, file, item, value.0);
    found.line = line;
    found.limit = value.1;
    Finding {
        violation: found,
        was,
    }
}

fn failing_verdict() -> Verdict {
    Verdict {
        new: vec![
            finding(
                Check::FunctionLength,
                "crates/a/src/b.rs",
                "impl Foo::fn bar",
                120,
                (58, 40),
                None,
            ),
            finding(
                Check::FileLength,
                "crates/a/src/big.rs",
                "",
                1,
                (900, 800),
                None,
            ),
            finding(
                Check::FunctionLength,
                "crates/a/src/c.rs",
                "fn small",
                3,
                (42, 40),
                None,
            ),
        ],
        worse: vec![finding(
            Check::FunctionLength,
            "crates/a/src/c.rs",
            "fn baz",
            9,
            (52, 40),
            Some(45),
        )],
        improved: vec![finding(
            Check::Complexity,
            "crates/a/src/d.rs",
            "fn old",
            30,
            (16, 15),
            Some(22),
        )],
        gone: vec![Entry {
            key: Key {
                check: Check::Nesting,
                file: RelPath::new("crates/a/src/e.rs"),
                item: ItemPath::new("fn fixed"),
            },
            value: 6,
        }],
        baselined: 931,
    }
}

const FAILING_TEXT: &str = "\
<file-length>
  crates/a/src/big.rs:1  900 > 800  new

<function-length>
  crates/a/src/b.rs:120  impl Foo::fn bar  58 > 40  new
  crates/a/src/c.rs:9  fn baz  52 > 40  worse, the baseline has 45
  crates/a/src/c.rs:3  fn small  42 > 40  new

Better than the baseline (the gate does not fail on these; --update-baseline keeps the gain):
  complexity  crates/a/src/d.rs:30  fn old  22 -> 16
Gone from the baseline (fixed, renamed, moved or removed):
  nesting  crates/a/src/e.rs  fn fixed  was 6

quality gate FAILED: 3 new, 1 worse, 1 improved, 1 gone, 931 baselined
If the change is meant and reviewed, accept it with --update-baseline and say why in the commit.
";

/// The heading of a check as the limits of the table make it.
fn heading(check: Check) -> String {
    let rule = rule_of(check);
    let production = rule.production.expect("a production limit");
    let test = rule.test.expect("a test limit");
    format!(
        "{check} (limit {production} {}; test code {test})",
        rule.unit
    )
}

#[test]
fn a_failing_run_is_reported_by_check_worst_first_with_a_clickable_place() {
    let expected = FAILING_TEXT
        .replace("<file-length>", &heading(Check::FileLength))
        .replace("<function-length>", &heading(Check::FunctionLength));
    assert_eq!(render_text(&failing_verdict()), expected);
}

#[test]
fn a_passing_run_says_what_improved_and_ends_with_its_counts() {
    let now = [violation(Check::Nesting, "a.rs", "fn f", 5)];
    let before =
        Baseline::of_violations(&[violation(Check::Nesting, "a.rs", "fn f", 7)]);
    let text = render_text(&compare(&before, &now));
    let expected = "\
Better than the baseline (the gate does not fail on these; --update-baseline keeps the gain):
  nesting  a.rs:7  fn f  7 -> 5

quality gate PASSED: 0 new, 0 worse, 1 improved, 0 gone, 0 baselined
";
    assert_eq!(text, expected);
}

#[test]
fn a_function_gone_from_one_file_and_new_in_another_is_said_to_have_moved() {
    let verdict = compare(
        &Baseline::of_violations(&[violation(
            Check::FunctionLength,
            "old.rs",
            "fn f",
            50,
        )]),
        &[violation(Check::FunctionLength, "new.rs", "fn f", 50)],
    );
    let text = render_text(&verdict);
    let moved = "  function-length  old.rs  fn f  was 50  (the same function-length is new in new.rs: moved?)\n";
    assert!(text.contains(moved), "{text}");
}

#[test]
fn a_clean_run_is_one_line() {
    let text = render_text(&Verdict {
        baselined: 12,
        ..Verdict::default()
    });
    assert_eq!(
        text,
        "quality gate PASSED: 0 new, 0 worse, 0 improved, 0 gone, 12 baselined\n"
    );
}

#[test]
fn a_test_finding_is_shown_against_the_limit_of_test_code() {
    let mut found = finding(Check::FunctionLength, "a.rs", "fn t", 4, (90, 80), None);
    found.violation.scope = crate::model::Scope::Test;
    let verdict = Verdict {
        new: vec![found],
        ..Verdict::default()
    };
    assert!(render_text(&verdict).contains("  a.rs:4  fn t  90 > 80  new\n"));
}

#[test]
fn a_check_that_skips_test_code_says_so_in_its_heading() {
    let verdict = Verdict {
        new: vec![finding(
            Check::BoolParameter,
            "a.rs",
            "fn f",
            4,
            (1, 0),
            None,
        )],
        ..Verdict::default()
    };
    assert!(render_text(&verdict).starts_with(
        "bool-parameter (limit 0 bool parameters; test code not checked)\n"
    ));
}

#[test]
fn the_json_of_a_verdict_has_the_status_the_counts_and_every_finding() {
    let expected = concat!(
        r#"{"status":"failed","summary":{"new":3,"worse":1,"improved":1,"gone":1,"baselined":931},"#,
        r#""findings":["#,
        r#"{"status":"new","check":"function-length","file":"crates/a/src/b.rs","line":120,"item":"impl Foo::fn bar","value":58,"limit":40,"scope":"production","was":null},"#,
        r#"{"status":"new","check":"file-length","file":"crates/a/src/big.rs","line":1,"item":null,"value":900,"limit":800,"scope":"production","was":null},"#,
        r#"{"status":"new","check":"function-length","file":"crates/a/src/c.rs","line":3,"item":"fn small","value":42,"limit":40,"scope":"production","was":null},"#,
        r#"{"status":"worse","check":"function-length","file":"crates/a/src/c.rs","line":9,"item":"fn baz","value":52,"limit":40,"scope":"production","was":45}],"#,
        r#""improved":[{"status":"improved","check":"complexity","file":"crates/a/src/d.rs","line":30,"item":"fn old","value":16,"limit":15,"scope":"production","was":22}],"#,
        r#""gone":[{"check":"nesting","file":"crates/a/src/e.rs","item":"fn fixed","was":6}]}"#,
        "\n"
    );
    assert_eq!(render_json(&failing_verdict()), expected);
}

#[test]
fn json_escapes_quotes_backslashes_and_control_characters() {
    let found = finding(
        Check::FunctionLength,
        "a\"b\\c.rs",
        "fn \u{1}x",
        1,
        (50, 40),
        None,
    );
    let json = render_json(&Verdict {
        new: vec![found],
        ..Verdict::default()
    });
    assert!(
        json.contains(r#""file":"a\"b\\c.rs""#)
            && json.contains(r#""item":"fn \u0001x""#)
    );
}

#[test]
fn the_json_of_a_passing_run_says_passed() {
    assert!(render_json(&Verdict::default()).starts_with(r#"{"status":"passed","#));
}
