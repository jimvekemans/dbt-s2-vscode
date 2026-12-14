//! How lines are counted: the body of a function, and a file.

use super::support::{facts_of, function, function_of_lines, probe};

fn body_lines(body: &str) -> u32 {
    probe(body).body_lines
}

#[test]
fn a_body_counts_the_lines_between_its_braces() {
    assert_eq!(body_lines("let a = 1;\nlet b = 2;\nlet c = 3;"), 3);
}

#[test]
fn blank_lines_are_not_counted() {
    assert_eq!(body_lines("let a = 1;\n\n   \n\t\nlet b = 2;"), 2);
}

#[test]
fn line_comments_and_doc_comments_are_not_counted() {
    let body = "// why\nlet a = 1;\n/// docs on a statement\nlet b = 2;";
    assert_eq!(body_lines(body), 2);
}

#[test]
fn block_comments_are_not_counted_on_any_of_their_lines() {
    assert_eq!(body_lines("/* one\ntwo\nthree */\nlet a = 1;"), 1);
    assert_eq!(body_lines("/* nested /* inside */ still */\nlet a = 1;"), 1);
}

#[test]
fn a_line_of_code_with_a_trailing_comment_counts() {
    assert_eq!(body_lines("let a = 1; // why"), 1);
    assert_eq!(body_lines("let a = 1; /* why */"), 1);
}

#[test]
fn a_comment_marker_inside_a_string_does_not_hide_the_line() {
    assert_eq!(body_lines("let url = \"http://example.org\";"), 1);
    assert_eq!(body_lines("let a = \"/* not a comment\";\nlet b = 1;"), 2);
}

#[test]
fn every_line_of_a_multi_line_string_counts_even_a_blank_or_comment_looking_one() {
    let body = "let text = \"first\n\n// looks like a comment\nlast\";";
    assert_eq!(body_lines(body), 4);
    assert_eq!(body_lines("let text = r#\"\n\n//x\n\"#;"), 4);
}

#[test]
fn the_signature_and_the_brace_lines_are_not_counted() {
    let source = "fn long(\n    a: u8,\n    b: u8,\n) -> u8\nwhere\n    u8: Copy,\n{\n    a + b\n}\n";
    let facts = facts_of(source);
    assert_eq!(function(&facts, "fn long").body_lines, 1);
}

#[test]
fn a_body_on_one_line_has_no_lines_between_its_braces() {
    let facts = facts_of("fn short() -> u8 { 1 }\nfn empty() {}\n");
    assert_eq!(function(&facts, "fn short").body_lines, 0);
    assert_eq!(function(&facts, "fn empty").body_lines, 0);
}

#[test]
fn a_nested_function_counts_in_its_parent_and_on_its_own() {
    let source = "fn outer() {\n    let a = 1;\n    fn inner() {\n        let b = 2;\n    }\n}\n";
    let facts = facts_of(source);
    assert_eq!(function(&facts, "fn outer").body_lines, 4);
    assert_eq!(function(&facts, "fn outer::fn inner").body_lines, 1);
}

#[test]
fn a_function_is_as_long_as_its_code_lines_whatever_its_name_and_place() {
    let source = format!("mod m {{\n{}}}\n", function_of_lines("f", 7));
    assert_eq!(function(&facts_of(&source), "mod m::fn f").body_lines, 7);
}

#[test]
fn a_file_is_as_long_as_its_lines_with_or_without_a_last_newline() {
    assert_eq!(facts_of("fn a() {}\n\n// c\n").lines, 3);
    assert_eq!(facts_of("fn a() {}\n\n// c").lines, 3);
    assert_eq!(facts_of("").lines, 0);
}
