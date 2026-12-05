//! Expand Selection: the spans around an offset, innermost first.

use s2_sql::TextSpan;

pub fn gather_enclosing_spans(sql: &str, offset: usize) -> Vec<TextSpan> {
    let _ = (sql, offset);
    Vec::new()
}

pub fn gather_enclosing_spans_by_brackets(text: &str, offset: usize) -> Vec<TextSpan> {
    let _ = (text, offset);
    Vec::new()
}
