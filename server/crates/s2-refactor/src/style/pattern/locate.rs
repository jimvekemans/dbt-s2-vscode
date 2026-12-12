//! Where an expression of a parsed statement stands in the text. The parser's spans
//! are partial (a call has no closing parenthesis, a cast no type, a parenthesis no
//! parentheses), so a span is taken as a hint and grown a token at a time until the
//! text it holds parses to that very expression: a span that is returned is exact.

use s2_sql::sqlparser::ast::{Expr, Spanned};
use s2_sql::{SqlText, TextSpan, locate_span};

use crate::style::sql::{Sql, parse_expression};

/// The most tokens a hint may grow by, in all.
const MOST_GROWTH: usize = 12;

/// The exact span of `expr` in the text, or `None` when the parser kept no position of
/// it or it cannot be found in a few tokens.
pub(super) fn locate_expression(
    sql: &Sql,
    text: &SqlText,
    expr: &Expr,
) -> Option<TextSpan> {
    let hint = locate_span(text, expr.span())?;
    let start = first_not(sql.len(), |at| sql.span(at).start < hint.start);
    let end = first_not(sql.len(), |at| sql.span(at).end < hint.end);
    if start >= sql.len() || end >= sql.len() || sql.span(start).start != hint.start {
        return None;
    }
    if sql.span(end).end != hint.end || end < start {
        return None;
    }
    for growth in 0..=MOST_GROWTH {
        for left in 0..=growth {
            let right = growth - left;
            if left > start || end + right >= sql.len() {
                continue;
            }
            let span = sql.span_between(start - left, end + right);
            if parse_expression(sql.slice(span)).as_ref() == Some(expr) {
                return Some(span);
            }
        }
    }
    None
}

/// The first token for which `before` does not hold, when it holds for the tokens up to
/// there and for none after.
fn first_not(len: usize, before: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, len);
    while low < high {
        let middle = low + (high - low) / 2;
        match before(middle) {
            true => low = middle + 1,
            false => high = middle,
        }
    }
    low
}
