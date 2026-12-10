//! The wording rules: two spellings of one thing, found as the places that use the
//! other spelling.

use s2_sql::TextSpan;
use s2_sql::locate_span;
use s2_sql::sqlparser::ast::{
    Expr, Ident, Select, SelectItem, TableAlias, TableFactor, Visit, Visitor,
};
use s2_sql::sqlparser::tokenizer::Token;
use std::ops::ControlFlow;

use super::StyleRule;
use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::messages::plain_line;
use super::sql::{At, Call, Sql, parse_expression};

fn candidate(
    rule: StyleRule,
    shown_at: TextSpan,
    what: String,
    fix: FixOffer,
    change: Option<(String, String)>,
) -> Candidate {
    Candidate {
        rule,
        shown_at,
        what,
        fixes: vec![fix],
        change,
        refused: None,
    }
}

fn written(title: &str, edits: Vec<Rewrite>) -> FixOffer {
    FixOffer {
        title: title.to_string(),
        edits,
    }
}

pub(crate) fn find_not_equal(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    (0..sql.len())
        .filter(|at| sql.is_token(*at, &Token::Neq) && sql.written(*at) == "<>")
        .map(|at| {
            let span = sql.span(at);
            candidate(
                StyleRule::NotEqual,
                span,
                "`<>` is written `!=`".to_string(),
                written("write `!=`", vec![Rewrite::replace(span, "!=")]),
                None,
            )
        })
        .collect()
}

/// An alias, and where its name is written.
struct Alias {
    name: String,
    at: TextSpan,
}

/// Every alias of a column or a table, as the tree has it.
#[derive(Default)]
struct AliasFinder {
    found: Vec<Ident>,
}

impl Visitor for AliasFinder {
    type Break = ();

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        for item in &select.projection {
            if let SelectItem::ExprWithAlias { alias, .. } = item {
                self.found.push(alias.clone());
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        let alias: Option<&TableAlias> = match factor {
            TableFactor::Table { alias, .. }
            | TableFactor::Derived { alias, .. }
            | TableFactor::TableFunction { alias, .. }
            | TableFactor::Function { alias, .. }
            | TableFactor::UNNEST { alias, .. }
            | TableFactor::NestedJoin { alias, .. } => alias.as_ref(),
            _ => None,
        };
        if let Some(alias) = alias {
            self.found.push(alias.name.clone());
        }
        ControlFlow::Continue(())
    }
}

fn find_aliases(find: &Find) -> Vec<Alias> {
    let mut finder = AliasFinder::default();
    for statement in &find.compiled.parsed.statements {
        let _ = statement.statement.visit(&mut finder);
    }
    let text = &find.compiled.parsed.text;
    finder
        .found
        .into_iter()
        .filter_map(|ident| {
            let at = locate_span(text, ident.span)?;
            (!at.is_empty()).then_some(Alias {
                name: ident.value,
                at,
            })
        })
        .collect()
}

pub(crate) fn find_alias_as(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for alias in find_aliases(find) {
        let Some(at) = (0..sql.len()).find(|at| sql.span(*at).start == alias.at.start)
        else {
            continue;
        };
        let after_as = at > 0 && sql.is_word(at - 1, "as");
        if after_as || at == 0 {
            continue;
        }
        let word = find.words.write("as");
        found.push(candidate(
            StyleRule::AliasAs,
            alias.at,
            format!("`{}` is introduced with `as`", alias.name),
            written(
                &format!("write `{word} {}`", alias.name),
                vec![Rewrite::insert(alias.at.start, format!("{word} "))],
            ),
            None,
        ));
    }
    found
}

/// Words that stand before `join` and make it another kind of join.
const JOIN_KINDS: [&str; 11] = [
    "inner",
    "left",
    "right",
    "full",
    "cross",
    "outer",
    "natural",
    "semi",
    "anti",
    "straight_join",
    "asof",
];

pub(crate) fn find_join_type(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    (1..sql.len())
        .filter(|at| sql.is_word(*at, "join") && !sql.follows_a_period(*at))
        .filter(|at| !JOIN_KINDS.iter().any(|kind| sql.is_word(at - 1, kind)))
        .map(|at| {
            let span = sql.span(at);
            let inner = find.words.write("inner");
            candidate(
                StyleRule::JoinType,
                span,
                "`join` is written `inner join`".to_string(),
                written(
                    &format!("write `{inner} join`"),
                    vec![Rewrite::insert(span.start, format!("{inner} "))],
                ),
                None,
            )
        })
        .collect()
}

pub(crate) fn find_coalesce(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        let name = sql.written(at).to_string();
        let is_null_default = sql.is_word(at, "nvl") || sql.is_word(at, "ifnull");
        if !is_null_default || call.arguments.len() != 2 {
            continue;
        }
        let new = find.words.write("coalesce");
        found.push(candidate(
            StyleRule::Coalesce,
            sql.span(at),
            format!("`{name}` is written `{new}`"),
            written(
                &format!("write `{new}`"),
                vec![Rewrite::replace(sql.span(at), new.clone())],
            ),
            None,
        ));
    }
    found
}

/// The names SingleStore documents first, for the ones it also takes under another.
const RENAMED_FUNCTIONS: [(&str, &str); 6] = [
    ("lcase", "lower"),
    ("ucase", "upper"),
    ("character_length", "char_length"),
    ("now", "current_timestamp"),
    ("curdate", "current_date"),
    ("curtime", "current_time"),
];

/// Written without parentheses, and meant as the call.
const BARE_FUNCTIONS: [&str; 3] = ["current_timestamp", "current_date", "current_time"];

pub(crate) fn find_function_names(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        if sql.word(at).is_none() || sql.follows_a_period(at) {
            continue;
        }
        let name = sql.written(at).to_lowercase();
        let called = sql.is_token(at + 1, &Token::LParen);
        if let Some((_, new)) = RENAMED_FUNCTIONS.iter().find(|(old, _)| *old == name) {
            if !called {
                continue;
            }
            let new = find.words.write(new);
            let shown = match name.as_str() {
                "now" | "curdate" | "curtime" => {
                    (format!("{name}()"), format!("{new}()"))
                }
                _ => (name.clone(), new.clone()),
            };
            found.push(candidate(
                StyleRule::FunctionNames,
                sql.span(at),
                format!("`{}` is written `{}`", shown.0, shown.1),
                written(
                    &format!("write `{}`", shown.1),
                    vec![Rewrite::replace(sql.span(at), new)],
                ),
                Some(shown),
            ));
        } else if BARE_FUNCTIONS.contains(&name.as_str())
            && !called
            && !is_a_name_here(sql, at)
        {
            let end = sql.span(at).end;
            found.push(candidate(
                StyleRule::FunctionNames,
                sql.span(at),
                format!("`{name}` is written `{name}()`"),
                written(
                    &format!("write `{}()`", sql.written(at)),
                    vec![Rewrite::insert(end, "()")],
                ),
                Some((name.clone(), format!("{name}()"))),
            ));
        }
    }
    found
}

/// Whether the word names a column or an alias where it stands.
fn is_a_name_here(sql: &Sql, at: At) -> bool {
    let after_as = at > 0 && sql.is_word(at - 1, "as");
    let before_period = sql.is_token(at + 1, &Token::Period);
    after_as || before_period
}

/// Types a cast writes under another name.
const RENAMED_TYPES: [(&str, &str); 4] = [
    ("dec", "decimal"),
    ("fixed", "decimal"),
    ("numeric", "decimal"),
    ("real", "double"),
];

/// How a cast is written: as a call, or with the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CastForm {
    Call,
    Operator,
}

/// The type that each cast of the SQL names: the first token of it.
fn find_cast_types(sql: &Sql) -> Vec<(At, CastForm)> {
    let mut types = Vec::new();
    for at in 0..sql.len() {
        if sql.is_token(at, &Token::ColonGt) || sql.is_token(at, &Token::BangColonGt) {
            types.push((at + 1, CastForm::Operator));
        }
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        if sql.is_word(at, "cast")
            && let Some(keyword) =
                sql.find_word_at_first_level(call.open + 1, call.close, "as")
        {
            types.push((keyword + 1, CastForm::Call));
        }
        if sql.is_word(at, "convert") && call.arguments.len() == 2 {
            types.push((call.arguments[1].first, CastForm::Call));
        }
    }
    types
}

/// `numeric` and `fixed` are `decimal` after `:>`; in `cast` and `convert` SingleStore
/// refuses them (the live matrix shows it), so there they are no spelling of anything.
fn is_refused_in_a_cast(name: &str, form: CastForm) -> bool {
    form == CastForm::Call && matches!(name, "numeric" | "fixed")
}

pub(crate) fn find_type_names(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for (at, form) in find_cast_types(sql) {
        if at >= sql.len() || sql.word(at).is_none() {
            continue;
        }
        let name = sql.written(at).to_lowercase();
        let Some((_, new)) = RENAMED_TYPES.iter().find(|(old, _)| *old == name) else {
            continue;
        };
        let new = find.words.write(new);
        let mut place = candidate(
            StyleRule::TypeNames,
            sql.span(at),
            format!("`{name}` is written `{new}`"),
            written(
                &format!("write `{new}`"),
                vec![Rewrite::replace(sql.span(at), new.clone())],
            ),
            Some((name.clone(), new.clone())),
        );
        if is_refused_in_a_cast(&name, form) {
            place.fixes.clear();
            place.change = None;
            place.refused = Some(format!(
                "SingleStore refuses `{name}` in a cast, so it is no spelling of `{new}` \
                 there: the model does not run as it is"
            ));
        }
        found.push(place);
    }
    found
}

/// Words that make the type of a cast something `:>` may not take.
const TYPE_ATTRIBUTES: [&str; 3] = ["character", "charset", "collate"];

pub(crate) fn find_cast_operator(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        let parts = match sql.written(at).to_lowercase().as_str() {
            "cast" => split_cast(sql, &call),
            "convert" => split_convert(sql, &call),
            _ => None,
        };
        let Some((value, type_first, type_last)) = parts else {
            continue;
        };
        let has_attribute = (type_first..=type_last)
            .any(|t| TYPE_ATTRIBUTES.iter().any(|word| sql.is_word(t, word)));
        if has_attribute || sql.has_comment_between(at, call.close) {
            continue;
        }
        found.push(cast_candidate(sql, &call, (value, type_first, type_last)));
    }
    found
}

/// What the live matrix shows of `x :> type` against `cast(x as type)`: the same type
/// and the same value for `date`, `datetime` and `time` only.
fn judge_cast_target(type_text: &str) -> Result<(), String> {
    let lower = type_text.to_lowercase();
    let word: String = lower
        .chars()
        .take_while(|character| character.is_alphabetic() || *character == '_')
        .collect();
    let size = lower[word.len()..].trim();
    let has_size = size.starts_with('(')
        && size.ends_with(')')
        && size[1..size.len() - 1]
            .trim()
            .chars()
            .all(|c| c.is_ascii_digit());
    let shown = plain_line(type_text);
    match word.as_str() {
        "date" if size.is_empty() => Ok(()),
        "datetime" | "time" if size.is_empty() || has_size => Ok(()),
        "decimal" | "dec" | "numeric" | "fixed" => Err(format!(
            "`cast(… as {shown})` keeps a value that is too big at the most the type \
             holds, and `… :> {shown}` stops with an out-of-range error"
        )),
        "char" | "character" | "nchar" => Err(format!(
            "`cast(… as {shown})` returns a varchar, and `… :> {shown}` returns a char"
        )),
        "binary" | "varbinary" => Err(format!(
            "`cast(… as {shown})` returns a varbinary, and `… :> {shown}` returns a binary"
        )),
        "signed" | "unsigned" => Err(format!(
            "SingleStore does not take `{shown}` after `:>`, so `cast(… as {shown})` has no \
             spelling with the operator"
        )),
        "double" | "float" | "real" | "json" => Err(format!(
            "SingleStore refuses `cast(… as {shown})` and takes `… :> {shown}`: they are \
             not the same thing"
        )),
        _ => Err(format!(
            "`cast(… as {shown})` is not known to be the same thing as `… :> {shown}`"
        )),
    }
}

/// `cast(value as type)`: the value, and the first and last token of the type.
fn split_cast(sql: &Sql, call: &Call) -> Option<(super::sql::Argument, At, At)> {
    let keyword = sql.find_word_at_first_level(call.open + 1, call.close, "as")?;
    let value = super::sql::Argument {
        first: call.open + 1,
        last: keyword.checked_sub(1).filter(|last| *last > call.open)?,
    };
    (keyword + 1 < call.close).then_some((value, keyword + 1, call.close - 1))
}

/// `convert(value, type)`; not `convert(value using charset)`.
fn split_convert(sql: &Sql, call: &Call) -> Option<(super::sql::Argument, At, At)> {
    if sql
        .find_word_at_first_level(call.open + 1, call.close, "using")
        .is_some()
    {
        return None;
    }
    let [value, kind] = call.arguments.as_slice() else {
        return None;
    };
    Some((*value, kind.first, kind.last))
}

fn cast_candidate(
    sql: &Sql,
    call: &Call,
    (value, type_first, type_last): (super::sql::Argument, At, At),
) -> Candidate {
    let value_text = sql.slice(sql.span_between(value.first, value.last));
    let open_with = match needs_parentheses(value_text) {
        true => ("(", ")"),
        false => ("", ""),
    };
    let type_text = sql
        .slice(sql.span_between(type_first, type_last))
        .to_string();
    let cast = TextSpan::new(sql.span(call.name).start, sql.span(call.open).end);
    let edits = vec![
        Rewrite::replace(
            TextSpan::new(cast.start, sql.span(value.first).start),
            open_with.0,
        ),
        Rewrite::replace(
            TextSpan::new(sql.span(value.last).end, sql.span(type_first).start),
            format!("{} :> ", open_with.1),
        ),
        Rewrite::delete(TextSpan::new(
            sql.span(type_last).end,
            sql.span(call.close).end,
        )),
    ];
    let name = sql.written(call.name).to_lowercase();
    let mut place = candidate(
        StyleRule::CastOperator,
        sql.span(call.name),
        format!("`{name}(…)` is written `… :> {}`", plain_line(&type_text)),
        written(&format!("write `:> {}`", plain_line(&type_text)), edits),
        None,
    );
    if let Err(reason) = judge_cast_target(&type_text) {
        place.fixes.clear();
        place.refused = Some(reason);
    }
    place
}

/// A value that stands before `:>` as it is: a name, a literal, a call, or an
/// expression in parentheses already.
fn needs_parentheses(value: &str) -> bool {
    !matches!(
        parse_expression(value),
        Some(
            Expr::Identifier(_)
                | Expr::CompoundIdentifier(_)
                | Expr::Value(_)
                | Expr::Function(_)
                | Expr::Nested(_)
        )
    )
}
