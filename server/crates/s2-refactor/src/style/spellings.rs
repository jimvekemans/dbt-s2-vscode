//! The rules of the expanded house style that spell one thing two ways: `outer-join`,
//! `redundant-else-null`, `order-direction`, `count-star` and `keyword-case`, and the
//! finder of `is-null-operator`. Each finds the places that use the spelling the project
//! does not want, as edits of the compiled SQL; the house forms that prove them are in
//! `house.rs`.

use s2_sql::TextSpan;
use s2_sql::sqlparser::tokenizer::Token;

use super::StyleRule;
use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::options::{
    CountStarStyle, ElseNullStyle, OrderDirectionStyle, OuterJoinStyle,
};
use super::sql::{At, Sql};
use super::wording::{candidate, written};

/// The words before `join` that `outer` may stand between.
const OUTER_KINDS: [&str; 3] = ["left", "right", "full"];

/// `left join` and `left outer join`, as the project spells them.
pub(crate) fn find_outer_join(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 2..sql.len() {
        if !sql.is_word(at, "join") || sql.follows_a_period(at) {
            continue;
        }
        let names_outer = sql.is_word(at - 1, "outer")
            && OUTER_KINDS.iter().any(|kind| sql.is_word(at - 2, kind));
        let names_plain = OUTER_KINDS.iter().any(|kind| sql.is_word(at - 1, kind));
        match find.settings.outer_join {
            OuterJoinStyle::Implicit if names_outer => {
                if sql.has_comment_between(at - 2, at) {
                    continue;
                }
                let kind = sql.written(at - 2).to_lowercase();
                found.push(candidate(
                    StyleRule::OuterJoin,
                    sql.span(at - 1),
                    format!("`{kind} outer join` is written `{kind} join`"),
                    written(
                        &format!("write `{kind} join`"),
                        vec![Rewrite::delete(TextSpan::new(
                            sql.span(at - 1).start,
                            sql.span(at).start,
                        ))],
                    ),
                    None,
                ));
            }
            OuterJoinStyle::Explicit if names_plain => {
                let kind = sql.written(at - 1).to_lowercase();
                let outer = find.words.write("outer");
                found.push(candidate(
                    StyleRule::OuterJoin,
                    sql.span(at - 1),
                    format!("`{kind} join` is written `{kind} outer join`"),
                    written(
                        &format!("write `{kind} {outer} join`"),
                        vec![Rewrite::insert(sql.span(at).start, format!("{outer} "))],
                    ),
                    None,
                ));
            }
            _ => {}
        }
    }
    found
}

/// A `case` that is open, with what the scan has seen of it.
struct OpenCase {
    start: At,
    first_when: Option<At>,
    has_else: bool,
}

/// `else null` of a `case`: left out, or written where the `case` has no `else`.
pub(crate) fn find_redundant_else_null(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    match find.settings.else_null {
        ElseNullStyle::Implicit => (0..sql.len())
            .filter(|at| {
                sql.is_word(*at, "else")
                    && sql.is_word(at + 1, "null")
                    && sql.is_word(at + 2, "end")
                    && !sql.has_comment_between(*at, at + 2)
            })
            .map(|at| {
                candidate(
                    StyleRule::RedundantElseNull,
                    sql.span_between(at, at + 1),
                    "`else null` is what a `case` without `else` returns: it is left out"
                        .to_string(),
                    written(
                        "remove `else null`",
                        vec![Rewrite::delete(TextSpan::new(
                            sql.span(at).start,
                            sql.span(at + 2).start,
                        ))],
                    ),
                    None,
                )
            })
            .collect(),
        ElseNullStyle::Explicit => find_cases_without_else(find),
    }
}

fn find_cases_without_else(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut open: Vec<OpenCase> = Vec::new();
    let mut found = Vec::new();
    for at in 0..sql.len() {
        if sql.follows_a_period(at) {
            continue;
        }
        if sql.is_word(at, "case") {
            open.push(OpenCase {
                start: at,
                first_when: None,
                has_else: false,
            });
        } else if sql.is_word(at, "when")
            && let Some(case) = open.last_mut()
        {
            case.first_when.get_or_insert(at);
        } else if sql.is_word(at, "else")
            && let Some(case) = open.last_mut()
        {
            case.has_else = true;
        } else if sql.is_word(at, "end")
            && let Some(case) = open.pop()
            && !case.has_else
            && at > 0
            && !sql.has_comment_between(case.start, at)
        {
            found.push(write_else_null(find, &case, at));
        }
    }
    found
}

/// The edit that writes `else null` after the last token before the `end` at `end`.
fn write_else_null(find: &Find, case: &OpenCase, end: At) -> Candidate {
    let sql = &find.compiled.sql;
    let after = sql.span(end - 1).end;
    let between = sql.slice(TextSpan::new(after, sql.span(end).start));
    let text = format!("{} null", find.words.write("else"));
    // A `case` written over several lines gets its `else` on a line of its own, where
    // its `when`s stand.
    let on_its_own_line = case
        .first_when
        .and_then(|when| find_line_start_indent(sql, when));
    let edit = match (between.contains('\n'), on_its_own_line) {
        (true, Some(indent)) => format!("\n{indent}{text}"),
        _ => format!(" {text}"),
    };
    candidate(
        StyleRule::RedundantElseNull,
        sql.span(case.start),
        "a `case` without `else` returns null: `else null` is written".to_string(),
        written("write `else null`", vec![Rewrite::insert(after, edit)]),
        None,
    )
}

/// The indent of the line that starts with the token at `at`; `None` when the token
/// does not start its line.
fn find_line_start_indent(sql: &Sql, at: At) -> Option<String> {
    let before = sql.slice(TextSpan::new(0, sql.span(at).start));
    let line = &before[before.rfind('\n')? + 1..];
    line.chars()
        .all(|character| character == ' ' || character == '\t')
        .then(|| line.to_string())
}

/// Words that end the list of an `order by`.
const ENDS_ORDER_BY: &[&str] = &[
    "limit",
    "offset",
    "fetch",
    "for",
    "union",
    "intersect",
    "except",
    "minus",
    "window",
    "into",
    "rows",
    "range",
    "separator",
];

/// `asc` in an `order by`: left out, or written where an item has no direction.
pub(crate) fn find_order_direction(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    match find.settings.order_direction {
        OrderDirectionStyle::Implicit => (1..sql.len())
            .filter(|at| {
                sql.is_word(*at, "asc")
                    && !sql.follows_a_period(*at)
                    && !sql.has_comment_between(at - 1, *at)
            })
            .map(|at| {
                let gap = TextSpan::new(sql.span(at - 1).end, sql.span(at).end);
                candidate(
                    StyleRule::OrderDirection,
                    sql.span(at),
                    "`asc` is what an `order by` does without it: it is left out"
                        .to_string(),
                    written("remove `asc`", vec![Rewrite::delete(gap)]),
                    None,
                )
            })
            .collect(),
        OrderDirectionStyle::Explicit => find_items_without_direction(find),
    }
}

fn find_items_without_direction(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let starts = sql.is_word(at, "order")
            && sql.is_word(at + 1, "by")
            && !sql.follows_a_period(at);
        if !starts {
            continue;
        }
        for last in find_item_ends(sql, at + 2) {
            let has_direction = sql.is_word(last, "asc") || sql.is_word(last, "desc");
            if has_direction {
                continue;
            }
            let asc = find.words.write("asc");
            found.push(candidate(
                StyleRule::OrderDirection,
                sql.span(last),
                "an `order by` item without a direction is written with `asc`"
                    .to_string(),
                written(
                    &format!("write `{asc}`"),
                    vec![Rewrite::insert(sql.span(last).end, format!(" {asc}"))],
                ),
                None,
            ));
        }
    }
    found
}

/// The last token of each item of the `order by` whose list starts at `first`, not
/// counting a `nulls first` or `nulls last` that ends an item.
fn find_item_ends(sql: &Sql, first: At) -> Vec<At> {
    let mut ends = Vec::new();
    let mut depth = 0usize;
    let mut item_has_tokens = false;
    let mut at = first;
    let close_item = |ends: &mut Vec<At>, last: At, has_tokens: bool| {
        if has_tokens {
            ends.push(last);
        }
    };
    while at < sql.len() {
        match sql.token(at) {
            Token::LParen => depth += 1,
            Token::RParen if depth == 0 => break,
            Token::RParen => depth -= 1,
            Token::SemiColon if depth == 0 => break,
            Token::Comma if depth == 0 => {
                close_item(&mut ends, at.saturating_sub(1), item_has_tokens);
                item_has_tokens = false;
                at += 1;
                continue;
            }
            _ => {
                let ends_the_list = depth == 0
                    && ENDS_ORDER_BY.iter().any(|word| sql.is_word(at, word));
                if ends_the_list {
                    break;
                }
            }
        }
        item_has_tokens = true;
        at += 1;
    }
    close_item(&mut ends, at.saturating_sub(1), item_has_tokens);
    ends.into_iter()
        .map(|last| match sql.is_word(last.saturating_sub(1), "nulls") {
            // `x nulls first`: the direction would stand before `nulls`.
            true => last.saturating_sub(2),
            false => last,
        })
        .collect()
}

/// `count(1)` and `count(*)`, as the project spells them.
pub(crate) fn find_count_star(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let (old, new) = match find.settings.count_star {
        CountStarStyle::Star => ("1", "*"),
        CountStarStyle::One => ("*", "1"),
    };
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        let [argument] = call.arguments.as_slice() else {
            continue;
        };
        let is_the_old_one = argument.first == argument.last
            && match sql.token(argument.first) {
                Token::Number(digits, false) => old == "1" && digits == "1",
                Token::Mul => old == "*",
                _ => false,
            };
        if !sql.is_word(at, "count") || !is_the_old_one {
            continue;
        }
        found.push(candidate(
            StyleRule::CountStar,
            sql.span(at),
            format!("`count({old})` is written `count({new})`"),
            written(
                &format!("write `count({new})`"),
                vec![Rewrite::replace(sql.span(argument.first), new)],
            ),
            None,
        ));
    }
    found
}

/// Words that only ever mean the SQL keyword, in lower case: the ones SingleStore
/// reserves, so that none of them is a column or an alias.
pub(super) const KEYWORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "outer",
    "cross",
    "natural",
    "on",
    "using",
    "and",
    "or",
    "not",
    "as",
    "group",
    "by",
    "order",
    "having",
    "limit",
    "union",
    "all",
    "distinct",
    "intersect",
    "except",
    "case",
    "when",
    "then",
    "else",
    "end",
    "with",
    "in",
    "is",
    "null",
    "like",
    "between",
    "exists",
    "asc",
    "desc",
    "over",
    "partition",
    "true",
    "false",
    "any",
    "recursive",
    "window",
];

/// Keywords that are also the name of a function when a `(` follows.
const ALSO_FUNCTIONS: [&str; 2] = ["left", "right"];

/// SQL keywords in the case the project writes them in.
pub(crate) fn find_keyword_case(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let Some(word) = sql.word(at) else {
            continue;
        };
        let lower = word.value.to_lowercase();
        let is_a_name_here = sql.follows_a_period(at)
            || (at > 0 && sql.is_word(at - 1, "as"))
            || (ALSO_FUNCTIONS.contains(&lower.as_str())
                && sql.is_token(at + 1, &Token::LParen));
        if !KEYWORDS.contains(&lower.as_str())
            || is_a_name_here
            || !find.is_written_in_the_file(sql.span(at))
        {
            continue;
        }
        let new = find.words.write(&lower);
        let old = sql.written(at).to_string();
        if old == new {
            continue;
        }
        found.push(candidate(
            StyleRule::KeywordCase,
            sql.span(at),
            format!("`{}` is written `{new}`", super::messages::plain_line(&old)),
            written(
                &format!("write `{new}`"),
                vec![Rewrite::replace(sql.span(at), new.clone())],
            ),
            None,
        ));
    }
    found
}

/// `x = null` and `x != null`: never true. The fix is `x is null` where the `null`
/// stands on the right; with the `null` on the left the finding offers none.
pub(crate) fn find_is_null_operator(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let is_equal = sql.is_token(at, &Token::Eq);
        let is_not_equal = sql.is_token(at, &Token::Neq);
        if !is_equal && !is_not_equal {
            continue;
        }
        let right_is_null = sql.is_word(at + 1, "null");
        let left_is_null = at > 0 && sql.is_word(at - 1, "null");
        if !right_is_null && !left_is_null {
            continue;
        }
        let (operator, meant) = match is_equal {
            true => ("= null", "is null"),
            false => ("!= null", "is not null"),
        };
        let what = format!(
            "`{operator}` is never true, not even for a null: `{meant}` is meant"
        );
        let shown_at = match right_is_null {
            true => sql.span_between(at, at + 1),
            false => sql.span_between(at - 1, at),
        };
        let fixes: Vec<FixOffer> = match right_is_null {
            true => {
                let words = find.words.write(meant);
                vec![written(
                    &format!("write `{words}`"),
                    vec![Rewrite::replace(shown_at, words.clone())],
                )]
            }
            false => Vec::new(),
        };
        found.push(Candidate {
            rule: StyleRule::IsNullOperator.into(),
            shown_at,
            what,
            fixes,
            change: None,
            refused: None,
            needs_engine: None,
        });
    }
    found
}
