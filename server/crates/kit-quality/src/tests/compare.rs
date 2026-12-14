//! The ratchet: new, worse, equal, improved and gone.

use super::baseline::violation;
use crate::baseline::Baseline;
use crate::compare::{Verdict, compare};
use crate::model::{Check, Violation};

fn known(entries: &[Violation]) -> Baseline {
    Baseline::of_violations(entries)
}

fn length(file: &str, item: &str, value: u32) -> Violation {
    violation(Check::FunctionLength, file, item, value)
}

fn counts(verdict: &Verdict) -> (usize, usize, usize, usize, usize) {
    (
        verdict.new.len(),
        verdict.worse.len(),
        verdict.improved.len(),
        verdict.gone.len(),
        verdict.baselined,
    )
}

#[test]
fn a_violation_that_is_not_in_the_baseline_is_new_and_fails() {
    let verdict = compare(&known(&[]), &[length("a.rs", "fn f", 50)]);
    assert_eq!(counts(&verdict), (1, 0, 0, 0, 0));
    assert!(!verdict.passed() && verdict.new[0].was.is_none());
}

#[test]
fn a_violation_with_a_higher_value_than_its_baseline_is_worse_and_fails() {
    let verdict = compare(
        &known(&[length("a.rs", "fn f", 50)]),
        &[length("a.rs", "fn f", 51)],
    );
    assert_eq!(counts(&verdict), (0, 1, 0, 0, 0));
    assert!(!verdict.passed() && verdict.worse[0].was == Some(50));
}

#[test]
fn a_violation_with_the_value_of_its_baseline_is_known_and_passes() {
    let verdict = compare(
        &known(&[length("a.rs", "fn f", 50)]),
        &[length("a.rs", "fn f", 50)],
    );
    assert_eq!(counts(&verdict), (0, 0, 0, 0, 1));
    assert!(verdict.passed());
}

#[test]
fn a_violation_with_a_lower_value_than_its_baseline_is_improved_and_passes() {
    let verdict = compare(
        &known(&[length("a.rs", "fn f", 50)]),
        &[length("a.rs", "fn f", 45)],
    );
    assert_eq!(counts(&verdict), (0, 0, 1, 0, 0));
    assert!(verdict.passed() && verdict.improved[0].was == Some(50));
}

#[test]
fn a_baselined_violation_that_no_longer_exists_is_gone_and_passes() {
    let verdict = compare(&known(&[length("a.rs", "fn f", 50)]), &[]);
    assert_eq!(counts(&verdict), (0, 0, 0, 1, 0));
    assert!(verdict.passed() && verdict.gone[0].value == 50);
}

#[test]
fn a_function_that_moved_to_another_file_is_new_there_and_gone_from_the_old_one() {
    let verdict = compare(
        &known(&[length("a.rs", "fn f", 50)]),
        &[length("b.rs", "fn f", 50)],
    );
    assert_eq!(counts(&verdict), (1, 0, 0, 1, 0));
}

#[test]
fn the_same_item_under_another_check_is_another_violation() {
    let baseline = known(&[length("a.rs", "fn f", 50)]);
    let verdict = compare(
        &baseline,
        &[violation(Check::Complexity, "a.rs", "fn f", 50)],
    );
    assert_eq!(counts(&verdict), (1, 0, 0, 1, 0));
}

#[test]
fn each_kind_is_counted_on_its_own_in_one_run() {
    let baseline = known(&[
        length("a.rs", "fn same", 50),
        length("a.rs", "fn worse", 50),
        length("a.rs", "fn better", 50),
        length("a.rs", "fn gone", 50),
    ]);
    let now = [
        length("a.rs", "fn same", 50),
        length("a.rs", "fn worse", 60),
        length("a.rs", "fn better", 41),
        length("a.rs", "fn fresh", 42),
    ];
    assert_eq!(counts(&compare(&baseline, &now)), (1, 1, 1, 1, 1));
}

#[test]
fn a_baseline_made_from_the_code_makes_the_code_pass() {
    let now = [
        length("a.rs", "fn f", 50),
        violation(Check::FileLength, "a.rs", "", 900),
    ];
    let verdict = compare(&Baseline::of_violations(&now), &now);
    assert_eq!(counts(&verdict), (0, 0, 0, 0, 2));
    assert!(verdict.passed());
}
