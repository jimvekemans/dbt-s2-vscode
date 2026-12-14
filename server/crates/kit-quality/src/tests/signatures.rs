//! What a signature and a body say: parameters, bool parameters, string errors, unwraps,
//! types named Manager.

use super::support::{facts_of, function};
use crate::facts::SignatureOrigin;

#[test]
fn the_parameters_of_a_free_function_are_counted() {
    let facts = facts_of("fn f(a: u8, b: u8, c: u8) {}");
    assert_eq!(function(&facts, "fn f").parameters, 3);
}

#[test]
fn self_is_not_a_parameter() {
    let source = "struct S; impl S { fn a(&self, x: u8) {} fn b(self, x: u8) {} fn c(&mut self) {} fn d(self: Box<Self>, x: u8) {} }";
    let facts = facts_of(source);
    assert_eq!(function(&facts, "impl S::fn a").parameters, 1);
    assert_eq!(function(&facts, "impl S::fn b").parameters, 1);
    assert_eq!(function(&facts, "impl S::fn c").parameters, 0);
    assert_eq!(function(&facts, "impl S::fn d").parameters, 1);
}

#[test]
fn a_bool_parameter_is_counted_and_other_types_that_hold_a_bool_are_not() {
    let facts = facts_of(
        "fn f(a: bool, b: u8, c: bool) {} fn g(a: &bool, b: Option<bool>, c: Vec<bool>) {}",
    );
    assert_eq!(function(&facts, "fn f").bool_parameters, 2);
    assert_eq!(function(&facts, "fn g").bool_parameters, 0);
}

#[test]
fn a_method_of_a_trait_impl_has_the_signature_of_its_trait() {
    let facts = facts_of(
        "impl Handler for S { fn run(&self, a: bool) {} } impl S { fn own(&self, a: bool) {} }",
    );
    let fixed = function(&facts, "impl Handler for S::fn run");
    assert_eq!(fixed.signature, SignatureOrigin::FixedByTrait);
    assert_eq!(
        function(&facts, "impl S::fn own").signature,
        SignatureOrigin::Own
    );
}

#[test]
fn a_trait_declaration_owns_its_signature() {
    let facts = facts_of("trait T { fn a(&self, x: bool, y: u8); }");
    let declared = function(&facts, "trait T::fn a");
    assert_eq!(
        (
            declared.signature,
            declared.parameters,
            declared.bool_parameters
        ),
        (SignatureOrigin::Own, 2, 1)
    );
}

#[test]
fn a_result_with_a_string_error_is_counted() {
    let source = "fn a() -> Result<u8, String> {} fn b() -> std::result::Result<(), String> {} fn c() -> Result<Option<u8>, String> {}";
    let facts = facts_of(source);
    for name in ["fn a", "fn b", "fn c"] {
        assert_eq!(function(&facts, name).string_errors, 1, "{name}");
    }
}

#[test]
fn a_result_with_a_typed_error_or_an_alias_is_not_counted() {
    let source = "fn a() -> Result<u8, MyError> {} fn b() -> io::Result<u8> {} fn c() -> Result<String, Error> {} fn d() -> Option<String> {} fn e() -> Result<u8, &'static str> {} fn f() {}";
    let facts = facts_of(source);
    let counts: Vec<u32> = facts.functions.iter().map(|f| f.string_errors).collect();
    assert_eq!(counts, [0, 0, 0, 0, 0, 0]);
}

#[test]
fn an_unwrap_with_no_argument_is_counted_and_an_expect_is_not() {
    let facts = facts_of(
        "fn f() { a.unwrap(); b().c().unwrap(); d.expect(\"why\"); e.unwrap_or(1); f.unwrap_or_default(); }",
    );
    assert_eq!(function(&facts, "fn f").unwraps, 2);
}

#[test]
fn an_unwrap_in_a_closure_counts_in_its_function_and_in_a_macro_is_not_read() {
    let facts =
        facts_of("fn f() { let g = || a.unwrap(); println!(\"{}\", b.unwrap()); }");
    assert_eq!(function(&facts, "fn f").unwraps, 1);
}

#[test]
fn types_that_end_in_manager_are_found_whatever_their_kind() {
    let source = "struct FooManager; enum BarManager {} trait Manager {} type TaskManager = u8; union UManager { a: u8 } struct Managers; struct ManagerOf; struct Fine;";
    let facts = facts_of(source);
    let found: Vec<&str> = facts.managers.iter().map(|m| m.item.as_str()).collect();
    assert_eq!(
        found,
        [
            "struct FooManager",
            "enum BarManager",
            "trait Manager",
            "type TaskManager",
            "union UManager"
        ]
    );
}

#[test]
fn a_file_has_a_header_when_it_starts_with_inner_doc_lines() {
    assert!(facts_of("//! Does one thing.\n\nfn a() {}\n").has_header);
    assert!(facts_of("#![doc = \"Does one thing.\"]\n").has_header);
    assert!(!facts_of("/// Not a header.\nfn a() {}\n").has_header);
    assert!(!facts_of("// Not a header.\nfn a() {}\n").has_header);
}
