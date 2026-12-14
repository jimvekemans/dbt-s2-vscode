//! The baseline file: what it looks like, what it refuses, how it is written.

use std::path::Path;

use super::support::Scratch;
use crate::baseline::Baseline;
use crate::errors::GateError;
use crate::model::{Check, ItemPath, Key, RelPath, Scope, Violation};

pub fn violation(check: Check, file: &str, item: &str, value: u32) -> Violation {
    let item = if item.is_empty() {
        ItemPath::of_file()
    } else {
        ItemPath::new(item)
    };
    Violation {
        key: Key {
            check,
            file: RelPath::new(file),
            item,
        },
        line: 7,
        value,
        limit: 1,
        scope: Scope::Production,
    }
}

fn parse(text: &str) -> Result<Baseline, GateError> {
    Baseline::parse(text, Path::new("quality-baseline.txt"))
}

fn problem_of(text: &str) -> String {
    parse(text)
        .expect_err("the text is not a baseline")
        .to_string()
}

#[test]
fn a_baseline_has_one_line_for_each_violation_sorted_by_check_file_and_item() {
    let baseline = Baseline::of_violations(&[
        violation(Check::FunctionLength, "b.rs", "fn z", 50),
        violation(Check::FileLength, "b.rs", "", 900),
        violation(Check::FunctionLength, "a.rs", "impl X::fn y", 41),
        violation(Check::FunctionLength, "b.rs", "fn a", 44),
    ]);
    let lines: Vec<String> = baseline
        .render()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(String::from)
        .collect();
    assert_eq!(
        lines,
        [
            "file-length | b.rs | - | 900",
            "function-length | a.rs | impl X::fn y | 41",
            "function-length | b.rs | fn a | 44",
            "function-length | b.rs | fn z | 50",
        ]
    );
}

#[test]
fn the_text_of_a_baseline_reads_back_as_the_same_baseline() {
    let baseline = Baseline::of_violations(&[
        violation(Check::Complexity, "a.rs", "impl A for B::fn c #2", 21),
        violation(Check::ModuleHeader, "z.rs", "", 1),
    ]);
    assert_eq!(parse(&baseline.render()).expect("it reads back"), baseline);
}

#[test]
fn the_text_of_a_baseline_has_a_header_that_says_how_to_change_it_and_ends_with_a_newline()
 {
    let text = Baseline::default().render();
    assert!(
        text.starts_with("# ")
            && text.contains("--update-baseline")
            && text.ends_with('\n')
    );
}

#[test]
fn comments_and_blank_lines_are_ignored_when_it_is_read() {
    let baseline = parse("# a comment\n\nfile-length | a.rs | - | 900\n   \n# more\n")
        .expect("it reads");
    assert_eq!(baseline.len(), 1);
}

#[test]
fn a_baseline_answers_with_the_value_of_a_key() {
    let baseline = parse("function-length | a.rs | fn f | 44\n").expect("it reads");
    let key = Key {
        check: Check::FunctionLength,
        file: RelPath::new("a.rs"),
        item: ItemPath::new("fn f"),
    };
    assert_eq!(baseline.value_of(&key), Some(44));
    assert_eq!(
        baseline.value_of(&Key {
            item: ItemPath::new("fn g"),
            ..key
        }),
        None
    );
}

#[test]
fn a_line_with_the_wrong_number_of_columns_is_refused_with_its_line_number() {
    assert!(
        problem_of("# c\nfile-length | a.rs | 900\n")
            .contains("quality-baseline.txt:2")
    );
    assert!(problem_of("file-length | a.rs | - | 900 | extra\n").contains("4 columns"));
}

#[test]
fn an_unknown_check_and_a_value_that_is_no_number_are_refused() {
    assert!(problem_of("no-such-check | a.rs | - | 900\n").contains("no-such-check"));
    assert!(problem_of("file-length | a.rs | - | many\n").contains("many"));
    assert!(problem_of("file-length | a.rs | - | -3\n").contains("-3"));
}

#[test]
fn two_lines_for_one_key_are_refused() {
    let text = "file-length | a.rs | - | 900\nfile-length | a.rs | - | 901\n";
    assert!(problem_of(text).contains("twice"));
}

#[test]
fn a_baseline_that_is_written_can_be_read_and_leaves_no_temporary_file() {
    let scratch = Scratch::new();
    let path = scratch.path().join("quality-baseline.txt");
    let baseline =
        Baseline::of_violations(&[violation(Check::Nesting, "a.rs", "fn f", 6)]);
    baseline.write(&path).expect("it is written");
    assert_eq!(Baseline::read(&path).expect("it is read"), baseline);
    let names: Vec<String> = std::fs::read_dir(scratch.path())
        .expect("a folder")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, ["quality-baseline.txt"]);
}

#[test]
fn a_baseline_that_is_not_there_is_an_error_that_names_the_flag_that_makes_one() {
    let scratch = Scratch::new();
    let error =
        Baseline::read(&scratch.path().join("none.txt")).expect_err("there is no file");
    assert!(
        matches!(error, GateError::NoBaseline { .. })
            && error.to_string().contains("--update-baseline")
    );
}
