//! Which values are over their limits, by check and by kind of code.

use super::support::{facts_of, function_of_lines};
use crate::facts::AnalyzedFile;
use crate::judge::gather_violations;
use crate::model::{Check, RelPath, Scope, Violation};
use crate::thresholds::limit_of;

fn analyzed(path: &str, scope: Scope, source: &str) -> AnalyzedFile {
    AnalyzedFile {
        path: RelPath::new(path),
        scope,
        facts: facts_of(source),
    }
}

fn violations_of(source: &str) -> Vec<Violation> {
    gather_violations(&[analyzed(
        "src/lib.rs",
        Scope::Production,
        &format!("//! Header.\n{source}"),
    )])
}

fn limit(check: Check, scope: Scope) -> u32 {
    limit_of(check, scope).expect("the check looks at this kind of code")
}

fn checks_of(violations: &[Violation]) -> Vec<Check> {
    violations.iter().map(|v| v.key.check).collect()
}

#[test]
fn a_function_one_line_over_the_limit_is_a_violation_and_at_the_limit_is_not() {
    let limit = limit(Check::FunctionLength, Scope::Production);
    assert!(violations_of(&function_of_lines("at_limit", limit)).is_empty());
    let over = violations_of(&function_of_lines("over", limit + 1));
    assert_eq!(checks_of(&over), [Check::FunctionLength]);
    assert_eq!((over[0].value, over[0].limit), (limit + 1, limit));
    assert_eq!(over[0].key.item.as_str(), "fn over");
}

#[test]
fn a_violation_says_the_line_of_its_function() {
    let limit = limit(Check::FunctionLength, Scope::Production);
    let over = violations_of(&format!("\n\n{}", function_of_lines("over", limit + 1)));
    assert_eq!(over[0].line, 4);
}

#[test]
fn a_test_function_has_the_limit_of_test_code() {
    let production = limit(Check::FunctionLength, Scope::Production);
    let test = limit(Check::FunctionLength, Scope::Test);
    let body = function_of_lines("long_test", production + 1);
    assert!(violations_of(&format!("#[test]\n{body}")).is_empty());
    let over = violations_of(&format!(
        "#[test]\n{}",
        function_of_lines("longer_test", test + 1)
    ));
    assert_eq!(
        (checks_of(&over), over[0].scope, over[0].limit),
        (vec![Check::FunctionLength], Scope::Test, test)
    );
}

#[test]
fn a_function_in_a_test_file_has_the_limit_of_test_code() {
    let production = limit(Check::FunctionLength, Scope::Production);
    let file = analyzed(
        "src/tests.rs",
        Scope::Test,
        &function_of_lines("helper", production + 1),
    );
    assert!(gather_violations(&[file]).is_empty());
}

#[test]
fn complexity_nesting_and_parameters_are_judged_by_their_limits() {
    let branches =
        "if a { }\n".repeat(limit(Check::Complexity, Scope::Production) as usize);
    let depth = limit(Check::Nesting, Scope::Production) as usize + 1;
    let nested = "match a { _ => ".repeat(depth) + "()" + &" }".repeat(depth);
    let many = (0..=limit(Check::Parameters, Scope::Production))
        .map(|n| format!("p{n}: u8"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "fn branchy() {{\n{branches}}}\nfn deep() {{\n{nested}\n}}\nfn wide({many}) {{}}\n"
    );
    let found = violations_of(&source);
    assert_eq!(
        checks_of(&found),
        [Check::Complexity, Check::Nesting, Check::Parameters]
    );
}

#[test]
fn a_bool_parameter_a_string_error_and_an_unwrap_are_violations_in_production_code() {
    let found = violations_of(
        "fn a(flag: bool) {}\nfn b() -> Result<u8, String> {}\nfn c() { x.unwrap(); }\n",
    );
    assert_eq!(
        checks_of(&found),
        [Check::BoolParameter, Check::UnwrapCall, Check::StringError]
    );
}

#[test]
fn those_checks_do_not_look_at_test_code() {
    let source = "#[test]\nfn a(flag: bool) { x.unwrap(); }\n#[cfg(test)]\nfn b() -> Result<u8, String> {}\n#[cfg(test)]\nstruct TestManager;\n";
    assert!(violations_of(source).is_empty());
}

#[test]
fn a_method_of_a_trait_impl_is_not_judged_by_its_signature() {
    let source = "impl Handler for S { fn run(&self, a: bool, b: u8, c: u8, d: u8, e: u8, f: u8, g: u8) -> Result<(), String> {} }";
    assert!(violations_of(source).is_empty());
}

#[test]
fn the_body_of_a_method_of_a_trait_impl_is_judged() {
    let limit = limit(Check::FunctionLength, Scope::Production);
    let body: String = (0..=limit).map(|n| format!("let a{n} = {n};\n")).collect();
    let found = violations_of(&format!(
        "impl Handler for S {{ fn run(&self) {{\n{body}}} }}"
    ));
    assert_eq!(checks_of(&found), [Check::FunctionLength]);
}

#[test]
fn a_type_named_manager_is_a_violation_in_production_code() {
    let found = violations_of("struct JobManager;");
    assert_eq!(
        (checks_of(&found), found[0].key.item.as_str()),
        (vec![Check::ManagerType], "struct JobManager")
    );
}

#[test]
fn a_file_over_the_limit_is_a_violation_of_the_whole_file() {
    let limit = limit(Check::FileLength, Scope::Production);
    let source = format!("//! Header.\n{}", "\n".repeat(limit as usize));
    let found =
        gather_violations(&[analyzed("src/big.rs", Scope::Production, &source)]);
    assert_eq!(checks_of(&found), [Check::FileLength]);
    assert!(
        found[0].key.item.is_file()
            && found[0].line == 1
            && found[0].value == limit + 1
    );
}

#[test]
fn a_test_file_has_the_limit_of_test_code() {
    let production = limit(Check::FileLength, Scope::Production);
    let source = "\n".repeat(production as usize + 1);
    assert!(
        gather_violations(&[analyzed("src/tests.rs", Scope::Test, &source)]).is_empty()
    );
}

#[test]
fn a_file_without_a_header_is_a_violation_unless_it_is_test_code() {
    let found =
        gather_violations(&[analyzed("src/lib.rs", Scope::Production, "fn a() {}")]);
    assert_eq!(checks_of(&found), [Check::ModuleHeader]);
    assert!(
        gather_violations(&[analyzed("src/tests.rs", Scope::Test, "fn a() {}")])
            .is_empty()
    );
}

#[test]
fn violations_come_in_the_order_of_the_baseline() {
    let big = format!(
        "//! Header.\n{}",
        "\n".repeat(limit(Check::FileLength, Scope::Production) as usize)
    );
    let files = [
        analyzed("src/b.rs", Scope::Production, &big),
        analyzed(
            "src/a.rs",
            Scope::Production,
            &format!("{big}fn a(x: bool) {{}}"),
        ),
    ];
    let found = gather_violations(&files);
    let order: Vec<(Check, &str)> = found
        .iter()
        .map(|v| (v.key.check, v.key.file.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            (Check::FileLength, "src/a.rs"),
            (Check::FileLength, "src/b.rs"),
            (Check::BoolParameter, "src/a.rs")
        ]
    );
}
