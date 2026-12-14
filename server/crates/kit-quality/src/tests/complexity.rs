//! Cyclomatic complexity: 1, and what adds to it.

use super::support::probe;

fn complexity(body: &str) -> u32 {
    probe(body).complexity
}

#[test]
fn a_body_with_no_branch_has_complexity_one() {
    assert_eq!(complexity("let a = 1;"), 1);
}

#[test]
fn an_if_adds_one() {
    assert_eq!(complexity("if a { b(); }"), 2);
}

#[test]
fn an_if_let_adds_one() {
    assert_eq!(complexity("if let Some(x) = a { b(x); }"), 2);
}

#[test]
fn an_else_if_adds_one_and_a_plain_else_adds_nothing() {
    assert_eq!(complexity("if a { } else if b { } else { }"), 3);
}

#[test]
fn a_while_a_while_let_a_for_and_a_loop_add_one_each() {
    assert_eq!(complexity("while a { }"), 2);
    assert_eq!(complexity("while let Some(x) = a() { b(x); }"), 2);
    assert_eq!(complexity("for x in a { b(x); }"), 2);
    assert_eq!(complexity("loop { break; }"), 2);
}

#[test]
fn a_match_adds_its_arms_beyond_the_first() {
    assert_eq!(complexity("match a { 1 => b(), 2 => c(), _ => d() };"), 3);
    assert_eq!(complexity("match a { _ => b() };"), 1);
}

#[test]
fn a_match_guard_adds_one() {
    assert_eq!(complexity("match a { x if x > 1 => b(), _ => c() };"), 3);
}

#[test]
fn and_and_or_add_one_each() {
    assert_eq!(complexity("let a = b && c;"), 2);
    assert_eq!(complexity("let a = b || c;"), 2);
    assert_eq!(complexity("let a = b && c || d;"), 3);
}

#[test]
fn a_question_mark_adds_one_each() {
    assert_eq!(complexity("a()?;"), 2);
    assert_eq!(complexity("a()?.b()?;"), 3);
}

#[test]
fn a_let_else_adds_one() {
    assert_eq!(complexity("let Some(x) = a() else { return; };"), 2);
}

#[test]
fn what_a_closure_decides_counts_in_its_function_and_the_closure_alone_adds_nothing() {
    assert_eq!(complexity("let f = |x| if x { 1 } else { 2 };"), 2);
    assert_eq!(complexity("let f = |x| x;"), 1);
    assert_eq!(complexity("let f = || 1;"), 1);
}

#[test]
fn a_nested_function_is_measured_on_its_own() {
    let facts = super::support::facts_of("fn outer() { fn inner() { if a { } } }");
    assert_eq!(super::support::function(&facts, "fn outer").complexity, 1);
    let inner = super::support::function(&facts, "fn outer::fn inner");
    assert_eq!(inner.complexity, 2);
}

#[test]
fn the_arguments_of_a_macro_are_not_read() {
    assert_eq!(complexity("assert!(a && b);"), 1);
}

#[test]
fn a_function_without_a_body_has_nothing_to_measure() {
    let facts = super::support::facts_of("trait T { fn declared(&self, a: u8); }");
    let declared = super::support::function(&facts, "trait T::fn declared");
    assert_eq!((declared.body_lines, declared.complexity), (0, 0));
}
