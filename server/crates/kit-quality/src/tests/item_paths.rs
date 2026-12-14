//! The path of a function: what the baseline knows it by.

use super::support::{facts_of, function, item_paths};

#[test]
fn a_free_function_is_fn_and_its_name() {
    assert_eq!(item_paths("fn bar() {}"), ["fn bar"]);
}

#[test]
fn a_function_in_modules_is_named_through_them() {
    assert_eq!(
        item_paths("mod x { mod y { fn z() {} } }"),
        ["mod x::mod y::fn z"]
    );
}

#[test]
fn a_method_is_named_through_its_impl() {
    assert_eq!(
        item_paths("impl Foo { fn bar(&self) {} }"),
        ["impl Foo::fn bar"]
    );
}

#[test]
fn a_method_of_a_trait_impl_is_named_through_the_trait_and_the_type() {
    assert_eq!(
        item_paths("impl fmt::Display for Foo { fn fmt(&self) {} }"),
        ["impl fmt::Display for Foo::fn fmt"]
    );
}

#[test]
fn the_generics_of_the_type_are_part_of_its_name_and_those_of_the_impl_are_not() {
    assert_eq!(
        item_paths("impl<T: Copy> Foo<T> { fn a() {} }"),
        ["impl Foo<T>::fn a"]
    );
    assert_eq!(
        item_paths("impl From<&'a str> for Foo<'a> { fn from() {} }"),
        ["impl From<&'a str> for Foo<'a>::fn from"]
    );
    assert_eq!(
        item_paths("impl dyn Run { fn a() {} }"),
        ["impl dyn Run::fn a"]
    );
}

#[test]
fn a_method_of_a_trait_with_a_default_body_is_named_through_the_trait() {
    assert_eq!(
        item_paths("trait Shape { fn area(&self) {} fn name(&self); }"),
        ["trait Shape::fn area", "trait Shape::fn name"]
    );
}

#[test]
fn a_function_nested_in_a_function_is_named_through_it() {
    assert_eq!(
        item_paths("fn outer() { fn inner() {} }"),
        ["fn outer", "fn outer::fn inner"]
    );
}

#[test]
fn two_functions_of_one_path_are_told_apart_by_their_order() {
    let source =
        "#[cfg(unix)] fn f() {}\n#[cfg(windows)] fn f() {}\n#[cfg(wasm)] fn f() {}\n";
    assert_eq!(item_paths(source), ["fn f", "fn f #2", "fn f #3"]);
}

#[test]
fn two_trait_impls_for_one_type_differ_by_their_trait_and_not_by_a_number() {
    let source = "impl From<A> for X { fn from(a: A) {} } impl From<B> for X { fn from(b: B) {} }";
    assert_eq!(
        item_paths(source),
        ["impl From<A> for X::fn from", "impl From<B> for X::fn from"]
    );
}

#[test]
fn an_edit_elsewhere_in_the_file_does_not_change_a_path() {
    let before = item_paths("fn a() {}\nfn b() {}\n");
    let after = item_paths("fn new() {}\n\n\nfn a() {}\nfn b() {}\n");
    assert!(after.contains(&before[0]) && after.contains(&before[1]));
}

#[test]
fn the_line_of_a_function_is_the_line_of_its_name() {
    let facts = facts_of("\n\n#[inline]\n#[must_use]\npub fn named() {}\n");
    assert_eq!(function(&facts, "fn named").line, 5);
}
