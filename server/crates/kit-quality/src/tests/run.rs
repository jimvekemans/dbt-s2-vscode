//! A whole run on a small tree: the report, the baseline file and the exit code.

use super::support::{Scratch, function_of_lines};
use crate::model::{Check, Scope};
use crate::run::{Exit, run};
use crate::thresholds::limit_of;

const BASELINE: &str = "quality-baseline.txt";

fn over_the_limit() -> u32 {
    limit_of(Check::FunctionLength, Scope::Production).expect("a limit") + 1
}

/// A tree whose one function is over its limit by one line.
fn tree_with_a_long_function() -> Scratch {
    let scratch = Scratch::new();
    let source = format!(
        "//! A crate.\n{}",
        function_of_lines("long", over_the_limit())
    );
    scratch.write("crates/a/src/lib.rs", &source);
    scratch
}

fn gate(scratch: &Scratch, extra: &[&str]) -> (Exit, String, String) {
    let mut args = vec!["--root".to_string(), scratch.path().display().to_string()];
    args.extend(extra.iter().map(|a| a.to_string()));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(&args, &mut out, &mut err);
    (
        exit,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

fn baseline_line(value: u32) -> String {
    format!("function-length | crates/a/src/lib.rs | fn long | {value}\n")
}

#[test]
fn a_tree_that_matches_its_baseline_passes() {
    let scratch = tree_with_a_long_function();
    scratch.write(BASELINE, &baseline_line(over_the_limit()));
    let (exit, out, _) = gate(&scratch, &[]);
    assert_eq!(exit, Exit::Pass);
    assert!(
        out.contains(
            "quality gate PASSED: 0 new, 0 worse, 0 improved, 0 gone, 1 baselined"
        ),
        "{out}"
    );
}

#[test]
fn a_violation_that_is_not_in_the_baseline_fails_and_is_named_with_its_place() {
    let scratch = tree_with_a_long_function();
    scratch.write(BASELINE, "");
    let (exit, out, _) = gate(&scratch, &[]);
    assert_eq!(exit, Exit::Failed);
    assert!(out.contains("crates/a/src/lib.rs:2  fn long  "), "{out}");
    assert!(out.contains("quality gate FAILED: 1 new"), "{out}");
}

#[test]
fn a_value_worse_than_its_baseline_fails() {
    let scratch = tree_with_a_long_function();
    scratch.write(BASELINE, &baseline_line(over_the_limit() - 1));
    let (exit, out, _) = gate(&scratch, &[]);
    assert_eq!(exit, Exit::Failed);
    assert!(out.contains("worse, the baseline has "), "{out}");
}

#[test]
fn a_value_better_than_its_baseline_passes_and_says_so() {
    let scratch = tree_with_a_long_function();
    scratch.write(BASELINE, &baseline_line(over_the_limit() + 9));
    let (exit, out, _) = gate(&scratch, &[]);
    assert_eq!(exit, Exit::Pass);
    assert!(
        out.contains("Better than the baseline") && out.contains("1 improved"),
        "{out}"
    );
}

#[test]
fn a_baselined_violation_that_has_disappeared_passes_and_says_so() {
    let scratch = tree_with_a_long_function();
    scratch.write(
        BASELINE,
        &(baseline_line(over_the_limit())
            + "nesting | crates/a/src/lib.rs | fn gone | 9\n"),
    );
    let (exit, out, _) = gate(&scratch, &[]);
    assert_eq!(exit, Exit::Pass);
    assert!(
        out.contains("Gone from the baseline") && out.contains("1 gone"),
        "{out}"
    );
}

#[test]
fn update_baseline_writes_exactly_the_current_state_and_passes() {
    let scratch = tree_with_a_long_function();
    scratch.write(BASELINE, "nesting | crates/a/src/lib.rs | fn gone | 9\n");
    let (exit, out, _) = gate(&scratch, &["--update-baseline"]);
    assert_eq!(exit, Exit::Pass);
    assert!(
        out.contains("1 entries") || out.contains("1 entry"),
        "{out}"
    );
    let written =
        std::fs::read_to_string(scratch.path().join(BASELINE)).expect("the baseline");
    let lines: Vec<&str> = written.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(lines, [baseline_line(over_the_limit()).trim_end()]);
    assert_eq!(gate(&scratch, &[]).0, Exit::Pass);
}

#[test]
fn update_baseline_makes_a_baseline_where_there_is_none() {
    let scratch = tree_with_a_long_function();
    assert_eq!(gate(&scratch, &["--update-baseline"]).0, Exit::Pass);
    assert!(scratch.path().join(BASELINE).exists());
}

#[test]
fn a_baseline_somewhere_else_is_read_from_there() {
    let scratch = tree_with_a_long_function();
    let elsewhere = Scratch::new();
    let path = elsewhere.write("known.txt", &baseline_line(over_the_limit()));
    let (exit, _, _) = gate(&scratch, &["--baseline", &path.display().to_string()]);
    assert_eq!(exit, Exit::Pass);
}

#[test]
fn a_missing_baseline_is_a_usage_error_that_names_the_flag_that_makes_one() {
    let (exit, out, err) = gate(&tree_with_a_long_function(), &[]);
    assert_eq!((exit, out.as_str()), (Exit::Usage, ""));
    assert!(err.contains("--update-baseline"), "{err}");
}

#[test]
fn an_unknown_flag_is_a_usage_error_with_a_pointer_to_help() {
    let (exit, _, err) = gate(&tree_with_a_long_function(), &["--fast"]);
    assert_eq!(exit, Exit::Usage);
    assert!(err.contains("Try: quality-gate --help"), "{err}");
}

#[test]
fn a_root_with_no_rust_files_is_a_usage_error() {
    let (exit, _, err) = gate(&Scratch::new(), &["--update-baseline"]);
    assert_eq!(exit, Exit::Usage);
    assert!(err.contains("no Rust files"), "{err}");
}

#[test]
fn a_root_that_does_not_exist_is_a_usage_error() {
    let scratch = Scratch::new();
    let args = vec![
        "--root".to_string(),
        scratch.path().join("none").display().to_string(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run(&args, &mut out, &mut err), Exit::Usage);
}

#[test]
fn a_file_that_does_not_parse_is_a_usage_error_naming_the_file_and_the_place() {
    let scratch = tree_with_a_long_function();
    scratch.write("crates/a/src/broken.rs", "fn broken( {\n");
    let (exit, _, err) = gate(&scratch, &["--update-baseline"]);
    assert_eq!(exit, Exit::Usage);
    assert!(err.contains("crates/a/src/broken.rs:1:"), "{err}");
}

#[test]
fn a_malformed_baseline_is_a_usage_error_naming_its_line() {
    let scratch = tree_with_a_long_function();
    scratch.write(BASELINE, "# fine\nnonsense\n");
    let (exit, _, err) = gate(&scratch, &[]);
    assert_eq!(exit, Exit::Usage);
    assert!(err.contains("quality-baseline.txt:2"), "{err}");
}

#[test]
fn json_output_is_one_json_object_on_standard_output() {
    let scratch = tree_with_a_long_function();
    scratch.write(BASELINE, "");
    let (exit, out, _) = gate(&scratch, &["--format", "json"]);
    assert_eq!(exit, Exit::Failed);
    assert!(
        out.starts_with("{\"status\":\"failed\"")
            && out.ends_with("}\n")
            && out.lines().count() == 1,
        "{out}"
    );
}

#[test]
fn help_is_exit_zero_and_states_every_check_with_its_limits() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run(&["--help".to_string()], &mut out, &mut err), Exit::Pass);
    let text = String::from_utf8_lossy(&out);
    for rule in crate::thresholds::RULES.iter() {
        assert!(
            text.contains(rule.check.name())
                && text
                    .contains(rule.counted.split_whitespace().next().expect("a word")),
            "{}",
            rule.check
        );
        assert!(
            text.contains(&format!("{}", rule.production.expect("a production limit")))
        );
    }
    assert!(text.contains("--update-baseline") && text.contains("Exit codes"));
}

#[test]
fn a_file_that_says_it_is_generated_is_left_out() {
    let scratch = Scratch::new();
    let long = function_of_lines("long", over_the_limit());
    scratch.write("src/lib.rs", "//! A crate.\n");
    scratch.write("src/made.rs", &format!("// @generated by a tool\n{long}"));
    scratch.write(BASELINE, "");
    assert_eq!(gate(&scratch, &[]).0, Exit::Pass);
}

#[test]
fn the_exit_codes_are_zero_one_and_two() {
    assert_eq!(
        [Exit::Pass.code(), Exit::Failed.code(), Exit::Usage.code()],
        [0, 1, 2]
    );
}
