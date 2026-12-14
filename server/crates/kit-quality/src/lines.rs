//! Which lines of a file carry code, from the tokens of the real lexer, so that a `//` or
//! a `/*` inside a string cannot be mistaken for a comment.

use proc_macro2::{Delimiter, Group, Span, TokenStream, TokenTree};

/// One flag per line, counted from 1.
pub struct CodeLines {
    code: Vec<bool>,
}

impl CodeLines {
    /// A line is code when a token starts, ends or runs through it. Blank lines, comments
    /// and doc comments are not.
    pub fn of(source: &str, tokens: &TokenStream) -> CodeLines {
        let source_lines: Vec<&str> = source.lines().collect();
        let mut code = vec![false; source_lines.len() + 2];
        mark_stream(tokens.clone(), &source_lines, &mut code);
        CodeLines { code }
    }

    /// The code lines strictly between two lines.
    pub fn between(&self, open_line: usize, close_line: usize) -> u32 {
        let first = open_line + 1;
        let is_code = |line: &usize| self.code.get(*line).copied().unwrap_or(false);
        (first..close_line).filter(is_code).count() as u32
    }
}

fn mark_stream(stream: TokenStream, source_lines: &[&str], code: &mut [bool]) {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let mut at = 0;
    while at < trees.len() {
        at += match doc_comment_length(&trees[at..], source_lines) {
            Some(skipped) => skipped,
            None => {
                mark_tree(&trees[at], source_lines, code);
                1
            }
        };
    }
}

fn mark_tree(tree: &TokenTree, source_lines: &[&str], code: &mut [bool]) {
    match tree {
        TokenTree::Group(group) => {
            mark_span(group.span_open(), code);
            mark_stream(group.stream(), source_lines, code);
            mark_span(group.span_close(), code);
        }
        other => mark_span(other.span(), code),
    }
}

fn mark_span(span: Span, code: &mut [bool]) {
    for line in span.start().line..=span.end().line {
        if let Some(flag) = code.get_mut(line) {
            *flag = true;
        }
    }
}

/// A `///` or `//!` comes out of the lexer as `#[doc = "..."]` (or `#![doc = "..."]`);
/// how many tokens that is, when the tokens at the front are one. Written as an
/// attribute by hand, `#[doc = "..."]` is code.
fn doc_comment_length(trees: &[TokenTree], source_lines: &[&str]) -> Option<usize> {
    let TokenTree::Punct(hash) = trees.first()? else {
        return None;
    };
    let bang = matches!(trees.get(1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
    let TokenTree::Group(attribute) = trees.get(1 + usize::from(bang))? else {
        return None;
    };
    let is_doc = hash.as_char() == '#' && is_doc_attribute(attribute);
    (is_doc && starts_a_comment(hash.span(), source_lines))
        .then_some(2 + usize::from(bang))
}

fn is_doc_attribute(attribute: &Group) -> bool {
    let first = attribute.stream().into_iter().next();
    attribute.delimiter() == Delimiter::Bracket
        && matches!(first, Some(TokenTree::Ident(name)) if name == "doc")
}

fn starts_a_comment(span: Span, source_lines: &[&str]) -> bool {
    let start = span.start();
    let Some(line) = source_lines.get(start.line.wrapping_sub(1)) else {
        return false;
    };
    let text: String = line.chars().skip(start.column).take(3).collect();
    text == "///" || text == "//!"
}
