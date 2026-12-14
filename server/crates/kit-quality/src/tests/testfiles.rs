//! Test code by the path of a file, and by the module declaration that names it.

use super::support::facts_of;
use crate::discover::is_test_path;
use crate::facts::AnalyzedFile;
use crate::model::{RelPath, Scope};
use crate::testfiles::mark_test_files;

fn is_test(path: &str) -> bool {
    is_test_path(&RelPath::new(path))
}

fn scopes(files: &[(&str, &str)]) -> Vec<(String, Scope)> {
    let mut analyzed: Vec<AnalyzedFile> = files
        .iter()
        .map(|(path, source)| AnalyzedFile {
            path: RelPath::new(*path),
            scope: Scope::Production,
            facts: facts_of(source),
        })
        .collect();
    mark_test_files(&mut analyzed);
    analyzed
        .iter()
        .map(|f| (f.path.to_string(), f.scope))
        .collect()
}

fn scope_of(files: &[(&str, &str)], path: &str) -> Scope {
    scopes(files)
        .into_iter()
        .find(|(name, _)| name == path)
        .expect("the file is among them")
        .1
}

#[test]
fn a_file_named_tests_rs_is_test_code() {
    assert!(is_test("crates/a/src/tests.rs"));
    assert!(is_test("tests.rs"));
}

#[test]
fn a_file_under_a_folder_named_tests_is_test_code_at_any_depth() {
    assert!(is_test("crates/a/tests/session.rs"));
    assert!(is_test("crates/a/tests/support/client.rs"));
    assert!(is_test("crates/a/src/tests/describe.rs"));
}

#[test]
fn a_file_under_examples_or_benches_is_run_by_a_person_and_has_the_limits_of_tests() {
    assert!(is_test("crates/a/examples/probe.rs"));
    assert!(is_test("crates/a/benches/speed.rs"));
    assert!(!is_test("crates/a/src/examples.rs"));
}

#[test]
fn a_file_whose_name_only_contains_tests_is_not_test_code() {
    assert!(!is_test("crates/a/src/latests.rs"));
    assert!(!is_test("crates/a/src/tests_util.rs"));
    assert!(!is_test("crates/contests/src/lib.rs"));
    assert!(!is_test("crates/a/src/lib.rs"));
}

#[test]
fn a_module_declared_under_cfg_test_is_test_code() {
    let files = [
        ("src/lib.rs", "#[cfg(test)]\nmod golden;\nmod real;"),
        ("src/golden.rs", "fn a() {}"),
        ("src/real.rs", "fn b() {}"),
    ];
    assert_eq!(scope_of(&files, "src/golden.rs"), Scope::Test);
    assert_eq!(scope_of(&files, "src/real.rs"), Scope::Production);
    assert_eq!(scope_of(&files, "src/lib.rs"), Scope::Production);
}

#[test]
fn a_module_in_a_folder_of_its_own_is_found_too() {
    let files = [
        ("src/lib.rs", "#[cfg(test)] mod golden;"),
        ("src/golden/mod.rs", ""),
    ];
    assert_eq!(scope_of(&files, "src/golden/mod.rs"), Scope::Test);
}

#[test]
fn a_module_declared_inside_an_inline_module_and_under_a_module_file_is_found() {
    let files = [
        ("src/lib.rs", "mod outer { #[cfg(test)] mod golden; }"),
        ("src/outer/golden.rs", ""),
        ("src/style/mod.rs", "#[cfg(test)] mod proofs;"),
        ("src/style/proofs.rs", ""),
        ("src/layout.rs", "#[cfg(test)] mod checks;"),
        ("src/layout/checks.rs", ""),
    ];
    assert_eq!(scope_of(&files, "src/outer/golden.rs"), Scope::Test);
    assert_eq!(scope_of(&files, "src/style/proofs.rs"), Scope::Test);
    assert_eq!(scope_of(&files, "src/layout/checks.rs"), Scope::Test);
}

#[test]
fn every_module_a_test_file_declares_is_test_code() {
    let files = [
        ("src/lib.rs", "#[cfg(test)] mod preview_tests;"),
        ("src/preview_tests.rs", "mod cases;"),
        ("src/preview_tests/cases.rs", "mod deeper;"),
        ("src/preview_tests/cases/deeper.rs", ""),
    ];
    assert_eq!(scope_of(&files, "src/preview_tests/cases.rs"), Scope::Test);
    assert_eq!(
        scope_of(&files, "src/preview_tests/cases/deeper.rs"),
        Scope::Test
    );
}

#[test]
fn a_file_by_the_path_rule_is_test_code_without_any_declaration() {
    let files = [
        ("src/lib.rs", ""),
        ("src/tests.rs", ""),
        ("tests/it.rs", ""),
    ];
    let found = scopes(&files);
    assert_eq!(
        found.iter().map(|(_, scope)| *scope).collect::<Vec<_>>(),
        [Scope::Production, Scope::Test, Scope::Test]
    );
}

#[test]
fn a_module_declared_in_a_cfg_not_test_or_cfg_any_is_not_test_code() {
    let files = [
        (
            "src/lib.rs",
            "#[cfg(not(test))] mod real;\n#[cfg(any(test, unix))] mod both;",
        ),
        ("src/real.rs", ""),
        ("src/both.rs", ""),
    ];
    assert_eq!(scope_of(&files, "src/real.rs"), Scope::Production);
    assert_eq!(scope_of(&files, "src/both.rs"), Scope::Production);
}
