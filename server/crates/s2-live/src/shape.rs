//! The preview statement: the resolved one with a row limit. The limit is appended
//! only to a plain SELECT, because a derived table loses its `ORDER BY`; every other
//! body is wrapped. SingleStore binds a limit after a set operation to its last
//! branch, and refuses one after a parenthesised query or inside a derived table
//! before an `OPTION (…)`.

use s2_sql::locate_tokens;
use s2_sql::sqlparser::ast::{Expr, LimitClause, Query, SetExpr, Statement, Value};
use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::Token;
use s2_warehouse::{ReadOnlySql, prepare_read_only_statement};

use crate::ResolvedStatement;

/// How the row limit was put on the statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PreviewShape {
    LimitAppended,
    /// `select * from (…) as s2_preview limit N`, any `OPTION (…)` after it.
    Wrapped,
    /// It has a limit of its own; the fetch stops at the row cap.
    OwnLimit,
    /// No limit could be put on it safely; the fetch stops at the row cap.
    AsWritten,
}

impl PreviewShape {
    pub fn name(self) -> &'static str {
        match self {
            PreviewShape::LimitAppended => "limit appended",
            PreviewShape::Wrapped => "wrapped",
            PreviewShape::OwnLimit => "own limit, sent as written",
            PreviewShape::AsWritten => "no limit, sent as written",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapedPreview {
    pub statement: ReadOnlySql,
    pub shape: PreviewShape,
}

/// One row more than shown, so the page knows whether more exist.
pub fn shape_preview_statement(
    resolved: &ResolvedStatement,
    max_rows: usize,
) -> ReadOnlySql {
    shape_preview(resolved, max_rows).statement
}

pub fn shape_preview(resolved: &ResolvedStatement, max_rows: usize) -> ShapedPreview {
    shape_statement(&resolved.statement, max_rows)
}

/// Any guarded SELECT, e.g. one of a scratch file, limited as a preview is.
pub fn shape_statement(statement: &ReadOnlySql, max_rows: usize) -> ShapedPreview {
    let wanted = max_rows.saturating_add(1);
    let (limited, shape) = limit_text(statement.as_str(), wanted, find_trailing_option);
    ShapedPreview {
        statement: limited.unwrap_or_else(|| statement.clone()),
        shape,
    }
}

/// The limited statement, or `None` when it is sent as written.
fn limit_text(
    sql: &str,
    wanted: usize,
    locate_option: fn(&str) -> Option<usize>,
) -> (Option<ReadOnlySql>, PreviewShape) {
    let Some(query) = parse_query(sql) else {
        return (None, PreviewShape::AsWritten);
    };
    if query.limit_clause.is_some() || query.fetch.is_some() {
        return (None, PreviewShape::OwnLimit);
    }
    let option_start = match query.options.is_empty() {
        true => Some(sql.len()),
        false => locate_option(sql),
    };
    let Some(option_start) = option_start else {
        return (None, PreviewShape::AsWritten);
    };
    let (body, options) = sql.split_at(option_start);
    if let SetExpr::Select(_) = query.body.as_ref() {
        let appended =
            join_option(format!("{} limit {wanted}", body.trim_end()), options);
        if let Some(statement) = accept_limited(&appended, &query, wanted) {
            return (Some(statement), PreviewShape::LimitAppended);
        }
    }
    let wrapped = join_option(
        format!(
            "select * from (\n{}\n) as s2_preview limit {wanted}",
            body.trim_end()
        ),
        options,
    );
    match accept_limited(&wrapped, &query, wanted) {
        Some(statement) => (Some(statement), PreviewShape::Wrapped),
        None => (None, PreviewShape::AsWritten),
    }
}

fn join_option(limited: String, options: &str) -> String {
    match options.is_empty() {
        true => limited,
        false => format!("{limited} {options}"),
    }
}

fn parse_query(sql: &str) -> Option<Query> {
    let parsed = s2_sql::parse_statements(sql);
    match parsed.statements.as_slice() {
        [only] => match &only.statement {
            Statement::Query(query) => Some(query.as_ref().clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Where the last `OPTION` keyword starts, when only its parenthesised list follows.
fn find_trailing_option(sql: &str) -> Option<usize> {
    let tokens = locate_tokens(sql)?;
    let significant: Vec<_> = tokens
        .iter()
        .filter(|located| !matches!(located.token, Token::Whitespace(_) | Token::EOF))
        .collect();
    let option = significant.iter().rposition(|located| {
        matches!(&located.token, Token::Word(word) if word.keyword == Keyword::OPTION
            && word.quote_style.is_none())
    })?;
    let rest = &significant[option + 1..];
    let mut depth = 0i32;
    for (index, located) in rest.iter().enumerate() {
        match located.token {
            Token::LParen => depth += 1,
            Token::RParen => {
                depth -= 1;
                if depth == 0 && index + 1 != rest.len() {
                    return None;
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    (depth == 0 && !rest.is_empty()).then_some(significant[option].span.start)
}

/// Guarded, and read again: the outermost query's limit is exactly `wanted` and it
/// carries the same options as before.
fn accept_limited(text: &str, before: &Query, wanted: usize) -> Option<ReadOnlySql> {
    let statement = prepare_read_only_statement(text).ok()?;
    let query = parse_query(statement.as_str())?;
    let limit_is_wanted = match &query.limit_clause {
        Some(LimitClause::LimitOffset {
            limit: Some(Expr::Value(value)),
            offset: None,
            limit_by,
        }) => {
            limit_by.is_empty()
                && matches!(&value.value, Value::Number(number, false)
                    if *number == wanted.to_string())
        }
        _ => false,
    };
    let same_options = query.options == before.options && query.fetch.is_none();
    (limit_is_wanted && same_options).then_some(statement)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_that_cannot_be_located_send_the_statement_as_written() {
        let sql = "select 1 as a union all select 2 option (materialize_ctes = 'off')";
        let (limited, shape) = limit_text(sql, 5, |_| None);
        assert_eq!((limited, shape), (None, PreviewShape::AsWritten));
        assert_eq!(find_trailing_option("select 1 option (a = 1), 2"), None);
        assert_eq!(find_trailing_option("select 1 option (a = 1)"), Some(9));
    }
}
