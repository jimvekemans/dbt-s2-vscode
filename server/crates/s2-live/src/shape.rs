//! The preview statement: the resolved one with a row limit, wrapped only when the
//! limit cannot be appended, because a derived table loses its `ORDER BY`. A set
//! operation is always wrapped: SingleStore binds a trailing `LIMIT` (and `ORDER BY`)
//! to its last branch, where the parser binds it to the whole.

use s2_sql::locate_tokens;
use s2_sql::sqlparser::ast::{Expr, LimitClause, Query, SetExpr, Statement, Value};
use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::Token;
use s2_warehouse::{ReadOnlySql, prepare_read_only_statement};

use crate::ResolvedStatement;

/// One row more than shown, so the page knows whether more exist. A statement with a
/// limit of its own is sent as written; the fetch stops at the row cap.
pub fn shape_preview_statement(
    resolved: &ResolvedStatement,
    max_rows: usize,
) -> ReadOnlySql {
    let sql = resolved.statement.as_str();
    let wanted = max_rows.saturating_add(1);
    let Some(query) = parse_query(sql) else {
        return resolved.statement.clone();
    };
    if query.limit_clause.is_some() || query.fetch.is_some() {
        return resolved.statement.clone();
    }
    let appended = match query.body.as_ref() {
        SetExpr::SetOperation { .. } => None,
        _ => append_limit(sql, &query, wanted),
    };
    if let Some(statement) =
        appended.and_then(|text| accept_limited(&text, &query, wanted))
    {
        return statement;
    }
    let wrapped = format!("select * from (\n{sql}\n) as s2_preview limit {wanted}");
    prepare_read_only_statement(&wrapped).unwrap_or_else(|_| resolved.statement.clone())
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

/// ` limit N` at the end, or before a trailing `OPTION (…)`.
fn append_limit(sql: &str, query: &Query, wanted: usize) -> Option<String> {
    if query.options.is_empty() {
        return Some(format!("{sql} limit {wanted}"));
    }
    let option_start = find_trailing_option(sql)?;
    Some(format!(
        "{}limit {wanted} {}",
        &sql[..option_start],
        &sql[option_start..]
    ))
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

/// Guarded, and read again: the outermost query's limit is exactly `wanted` and its
/// hints are unchanged.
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
    let same_hints = query.options == before.options && query.fetch.is_none();
    (limit_is_wanted && same_hints).then_some(statement)
}
