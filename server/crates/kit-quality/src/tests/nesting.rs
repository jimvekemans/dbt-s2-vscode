//! Nesting depth: how many bodies of if, match, loops and closures lie inside each other.

use super::support::probe;

fn nesting(body: &str) -> u32 {
    probe(body).nesting
}

#[test]
fn a_body_with_no_construct_has_nesting_zero() {
    assert_eq!(nesting("let a = 1;"), 0);
}

#[test]
fn one_if_is_one_level() {
    assert_eq!(nesting("if a { b(); }"), 1);
}

#[test]
fn an_if_in_a_for_in_a_while_is_three_levels() {
    assert_eq!(nesting("while a { for x in b { if x { c(); } } }"), 3);
}

#[test]
fn an_else_if_chain_is_one_level() {
    assert_eq!(nesting("if a { } else if b { } else if c { } else { }"), 1);
}

#[test]
fn an_if_in_the_else_branch_is_one_level_deeper() {
    assert_eq!(nesting("if a { } else { if b { } }"), 2);
}

#[test]
fn the_arms_of_a_match_are_one_level_and_a_match_in_an_arm_is_two() {
    assert_eq!(nesting("match a { _ => b() };"), 1);
    assert_eq!(nesting("match a { _ => match b { _ => c() } };"), 2);
}

#[test]
fn a_closure_is_a_level() {
    assert_eq!(nesting("let f = || { if a { } };"), 2);
}

#[test]
fn the_condition_of_an_if_is_on_the_level_of_the_if() {
    assert_eq!(nesting("if a(|x| x) { }"), 1);
    assert_eq!(nesting("if let Some(x) = a { }"), 1);
}

#[test]
fn a_loop_and_a_let_else_are_levels() {
    assert_eq!(nesting("loop { if a { break; } }"), 2);
    assert_eq!(nesting("let Some(x) = a() else { if b { } return; };"), 2);
}

#[test]
fn the_deepest_branch_counts() {
    assert_eq!(nesting("if a { if b { } } if c { }"), 2);
}

#[test]
fn a_nested_function_does_not_add_to_its_parent() {
    let facts =
        super::support::facts_of("fn outer() { fn inner() { if a { if b { } } } }");
    assert_eq!(super::support::function(&facts, "fn outer").nesting, 0);
    assert_eq!(
        super::support::function(&facts, "fn outer::fn inner").nesting,
        2
    );
}
