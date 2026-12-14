//! What makes code test code, in every form it takes inside a file.

use super::support::{facts_of, function};
use crate::model::Scope;

fn in_test(source: &str, item: &str) -> bool {
    function(&facts_of(source), item).scope == Scope::Test
}

#[test]
fn a_function_with_the_test_attribute_is_test_code() {
    assert!(in_test("#[test] fn t() {}", "fn t"));
    assert!(in_test(
        "#[inline]\n#[test]\n#[should_panic]\nfn t() {}",
        "fn t"
    ));
}

#[test]
fn an_async_test_attribute_of_a_runtime_is_test_code() {
    assert!(in_test("#[tokio::test] async fn t() {}", "fn t"));
    assert!(in_test("#[bench] fn t() {}", "fn t"));
}

#[test]
fn a_function_in_a_cfg_test_module_is_test_code_however_deep() {
    let source =
        "#[cfg(test)] mod tests { fn helper() {} mod deeper { fn more() {} } }";
    assert!(in_test(source, "mod tests::fn helper"));
    assert!(in_test(source, "mod tests::mod deeper::fn more"));
}

#[test]
fn an_impl_under_cfg_test_is_test_code() {
    assert!(in_test("#[cfg(test)] impl S { fn a() {} }", "impl S::fn a"));
}

#[test]
fn a_function_under_cfg_test_is_test_code_with_the_functions_nested_in_it() {
    let source = "#[cfg(test)] fn a() { fn b() {} }";
    assert!(in_test(source, "fn a") && in_test(source, "fn a::fn b"));
}

#[test]
fn cfg_all_with_test_is_test_code() {
    assert!(in_test("#[cfg(all(test, unix))] fn a() {}", "fn a"));
    assert!(!in_test(
        "#[cfg(all(unix, any(test, foo)))] fn a() {}",
        "fn a"
    ));
    assert!(in_test(
        "#[cfg(all(unix, all(feature = \"x\", test)))] fn a() {}",
        "fn a"
    ));
}

#[test]
fn cfg_any_not_and_other_conditions_are_not_test_code() {
    assert!(!in_test(
        "#[cfg(any(test, feature = \"x\"))] fn a() {}",
        "fn a"
    ));
    assert!(!in_test("#[cfg(not(test))] fn a() {}", "fn a"));
    assert!(!in_test("#[cfg(unix)] fn a() {}", "fn a"));
    assert!(!in_test("#[cfg(feature = \"test\")] fn a() {}", "fn a"));
}

#[test]
fn a_function_beside_a_test_module_is_production_code() {
    let source = "fn a() {}\n#[cfg(test)] mod tests { fn t() {} }\nfn b() {}\n";
    assert!(!in_test(source, "fn a") && !in_test(source, "fn b"));
}

#[test]
fn a_method_named_test_without_the_attribute_is_production_code() {
    assert!(!in_test("fn test() {}", "fn test"));
}

#[test]
fn a_type_under_cfg_test_is_test_code() {
    let facts = facts_of("#[cfg(test)] struct TestManager; struct RealManager;");
    let flags: Vec<(String, bool)> = facts
        .managers
        .iter()
        .map(|m| (m.item.to_string(), m.scope == Scope::Test))
        .collect();
    assert_eq!(
        flags,
        [
            ("struct TestManager".to_string(), true),
            ("struct RealManager".to_string(), false)
        ]
    );
}
