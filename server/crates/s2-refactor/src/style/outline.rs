//! The shape of the model's query in the compiled SQL: its `with`, its CTEs, where its
//! last select starts and ends. Read from the tokens, which keep their text.

use s2_sql::sqlparser::ast::Statement;
use s2_sql::sqlparser::tokenizer::Token;

use super::sql::{At, Compiled, Sql};

/// One CTE of the `with` of the model's query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cte {
    pub name: At,
    /// As written, without quotes.
    pub called: String,
    pub open: At,
    pub close: At,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outline {
    /// The first token of the model's query: `with`, `select` or `(`.
    pub start: At,
    pub with: Option<At>,
    pub recursive: bool,
    pub ctes: Vec<Cte>,
    /// The first token of what follows the CTEs.
    pub body: At,
    /// The last token of the query.
    pub end: At,
}

/// The first and the last relation name of `select * from <name>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Relation {
    pub first: At,
    pub last: At,
}

impl Outline {
    /// The outline of the last query statement; `None` when there is none, or when its
    /// CTEs are not written as `name [(columns)] as [materialized] (query)`.
    pub fn read(compiled: &Compiled) -> Option<Outline> {
        let sql = &compiled.sql;
        let statement = compiled
            .parsed
            .statements
            .iter()
            .rev()
            .find(|parsed| matches!(parsed.statement, Statement::Query(_)))?;
        let start =
            (0..sql.len()).find(|at| sql.span(*at).start == statement.span.start)?;
        let end =
            (start..sql.len()).rfind(|at| sql.span(*at).end == statement.span.end)?;
        let mut outline = Outline {
            start,
            with: None,
            recursive: false,
            ctes: Vec::new(),
            body: start,
            end,
        };
        if !sql.is_word(start, "with") {
            return Some(outline);
        }
        outline.with = Some(start);
        let mut at = start + 1;
        if sql.is_word(at, "recursive") {
            outline.recursive = true;
            at += 1;
        }
        loop {
            let (cte, next) = read_cte(sql, at)?;
            outline.ctes.push(cte);
            at = next;
            if sql.is_token(at, &Token::Comma) {
                at += 1;
                continue;
            }
            break;
        }
        outline.body = at;
        (at <= end).then_some(outline)
    }
}

/// `name [(columns)] as [[not] materialized] ( … )` at `at`, and the token after it.
fn read_cte(sql: &Sql, at: At) -> Option<(Cte, At)> {
    let called = name_of(sql, at)?;
    let mut next = at + 1;
    if sql.is_token(next, &Token::LParen) {
        next = sql.find_close(next)? + 1;
    }
    if !sql.is_word(next, "as") {
        return None;
    }
    next += 1;
    if sql.is_word(next, "not") {
        next += 1;
    }
    if sql.is_word(next, "materialized") {
        next += 1;
    }
    let open = next;
    let close = sql.find_close(open)?;
    let cte = Cte {
        name: at,
        called,
        open,
        close,
    };
    Some((cte, close + 1))
}

/// The word at `at`, quoted or not, without its quotes.
pub(crate) fn name_of(sql: &Sql, at: At) -> Option<String> {
    match sql.token(at) {
        Token::Word(word) => Some(word.value.clone()),
        _ => None,
    }
}

/// `select * from name` between the parentheses of a CTE, and nothing else: the
/// relation it reads. The option `with (materialize = off)` after `select` is no
/// difference: it only says the CTE is not kept.
pub(crate) fn find_import_relation(sql: &Sql, cte: &Cte) -> Option<Relation> {
    let first = cte.open + 1;
    let last = cte.close.checked_sub(1)?;
    if !sql.is_word(first, "select") {
        return None;
    }
    let star = skip_materialize_off(sql, first + 1).unwrap_or(first + 1);
    if !(sql.is_token(star, &Token::Mul) && sql.is_word(star + 1, "from")) {
        return None;
    }
    let name = star + 2;
    let mut at = name;
    name_of(sql, at)?;
    while sql.is_token(at + 1, &Token::Period) {
        at += 2;
        name_of(sql, at)?;
    }
    (at == last).then_some(Relation {
        first: name,
        last: at,
    })
}

/// The token after `with (materialize = off)` at `at`.
fn skip_materialize_off(sql: &Sql, at: At) -> Option<At> {
    (sql.is_word(at, "with")
        && sql.is_token(at + 1, &Token::LParen)
        && sql.is_word(at + 2, "materialize")
        && sql.is_token(at + 3, &Token::Eq)
        && sql.is_word(at + 4, "off")
        && sql.is_token(at + 5, &Token::RParen))
    .then_some(at + 6)
}

/// A relation's name in one lower-case text: `analytics.stg_orders`.
pub(crate) fn describe_relation(sql: &Sql, relation: Relation) -> String {
    (relation.first..=relation.last)
        .filter_map(|at| name_of(sql, at))
        .map(|part| part.to_lowercase())
        .collect::<Vec<_>>()
        .join(".")
}

/// `select * from name` as the whole of the query after the CTEs: the one name.
pub(crate) fn find_star_from_name(
    sql: &Sql,
    outline: &Outline,
) -> Option<(At, String)> {
    let body = outline.body;
    if !(sql.is_word(body, "select")
        && sql.is_token(body + 1, &Token::Mul)
        && sql.is_word(body + 2, "from"))
    {
        return None;
    }
    let name = body + 3;
    let called = name_of(sql, name)?;
    (outline.end == name).then_some((name, called))
}
