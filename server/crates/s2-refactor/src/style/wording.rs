//! The wording rules: two spellings of one thing, found as the places that use the
//! other spelling.

use s2_sql::TextSpan;
use s2_sql::locate_span;
use s2_sql::sqlparser::ast::{
    Ident, Select, SelectItem, TableAlias, TableFactor, Visit, Visitor,
};
use s2_sql::sqlparser::keywords::{
    RESERVED_FOR_COLUMN_ALIAS, RESERVED_FOR_TABLE_ALIAS,
};
use s2_sql::sqlparser::tokenizer::Token;
use std::ops::ControlFlow;

use super::StyleRule;
use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::messages::plain_line;
use super::options::{
    AliasStyle, JoinKeywordStyle, NotEqualSpelling, NullDefaultFunction,
};
use super::sql::{At, Sql};

pub(super) fn candidate(
    rule: StyleRule,
    shown_at: TextSpan,
    what: String,
    fix: FixOffer,
    change: Option<(String, String)>,
) -> Candidate {
    Candidate {
        rule: rule.into(),
        shown_at,
        what,
        fixes: vec![fix],
        change,
        refused: None,
        needs_engine: None,
    }
}

pub(super) fn written(title: &str, edits: Vec<Rewrite>) -> FixOffer {
    FixOffer {
        title: title.to_string(),
        edits,
    }
}

pub(crate) fn find_not_equal(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let (old, new) = match find.settings.not_equal {
        NotEqualSpelling::Bang => ("<>", "!="),
        NotEqualSpelling::AngleBrackets => ("!=", "<>"),
    };
    (0..sql.len())
        .filter(|at| sql.is_token(*at, &Token::Neq) && sql.written(*at) == old)
        .map(|at| {
            let span = sql.span(at);
            candidate(
                StyleRule::NotEqual,
                span,
                format!("`{old}` is written `{new}`"),
                written(&format!("write `{new}`"), vec![Rewrite::replace(span, new)]),
                None,
            )
        })
        .collect()
}

/// What an alias names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AliasOf {
    Column,
    Table,
}

/// An alias, and where its name is written.
struct Alias {
    name: String,
    at: TextSpan,
    of: AliasOf,
}

/// Every alias of a column or a table, as the tree has it.
#[derive(Default)]
struct AliasFinder {
    found: Vec<(Ident, AliasOf)>,
}

impl Visitor for AliasFinder {
    type Break = ();

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        for item in &select.projection {
            if let SelectItem::ExprWithAlias { alias, .. } = item {
                self.found.push((alias.clone(), AliasOf::Column));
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
            self.found.push((alias.name.clone(), AliasOf::Table));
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
        .filter_map(|(ident, of)| {
            let at = locate_span(text, ident.span)?;
            (!at.is_empty()).then_some(Alias {
                name: ident.value,
                at,
                of,
            })
        })
        .collect()
}

/// Whether the parser reads the word at `at` as the alias after `as` is left out: a name
/// that is quoted, or a word that no clause starts with.
fn is_alias_without_as(sql: &Sql, at: At, of: AliasOf) -> bool {
    let Token::Word(word) = sql.token(at) else {
        return false;
    };
    let reserved = match of {
        AliasOf::Column => RESERVED_FOR_COLUMN_ALIAS,
        AliasOf::Table => RESERVED_FOR_TABLE_ALIAS,
    };
    word.quote_style.is_some() || !reserved.contains(&word.keyword)
}

pub(crate) fn find_alias_as(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for alias in find_aliases(find) {
        let style = match alias.of {
            AliasOf::Column => find.settings.alias_as.columns,
            AliasOf::Table => find.settings.alias_as.tables,
        };
        let Some(at) = (0..sql.len()).find(|at| sql.span(*at).start == alias.at.start)
        else {
            continue;
        };
        let after_as = at > 0 && sql.is_word(at - 1, "as");
        match style {
            AliasStyle::Keep => {}
            AliasStyle::Explicit => {
                if after_as || at == 0 {
                    continue;
                }
                let word = find.words.write("as");
                found.push(candidate(
                    StyleRule::AliasAs,
                    alias.at,
                    format!("`{}` is introduced with `as`", plain_line(&alias.name)),
                    written(
                        &format!("write `{word} {}`", plain_line(&alias.name)),
                        vec![Rewrite::insert(alias.at.start, format!("{word} "))],
                    ),
                    None,
                ));
            }
            AliasStyle::Implicit => {
                let keeps_a_comment = after_as && sql.has_comment_between(at - 1, at);
                if !after_as
                    || keeps_a_comment
                    || !is_alias_without_as(sql, at, alias.of)
                {
                    continue;
                }
                let words = TextSpan::new(sql.span(at - 1).start, alias.at.start);
                found.push(candidate(
                    StyleRule::AliasAs,
                    alias.at,
                    format!("`{}` is written without `as`", plain_line(&alias.name)),
                    written(
                        &format!("write `{}` without `as`", plain_line(&alias.name)),
                        vec![Rewrite::delete(words)],
                    ),
                    None,
                ));
            }
        }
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
    match find.settings.join_type {
        JoinKeywordStyle::Explicit => find_bare_joins(find),
        JoinKeywordStyle::Implicit => find_inner_joins(find),
    }
}

fn find_bare_joins(find: &Find) -> Vec<Candidate> {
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

/// `inner join` is written `join`.
fn find_inner_joins(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    (1..sql.len())
        .filter(|at| sql.is_word(*at, "join") && !sql.follows_a_period(*at))
        .filter(|at| {
            sql.is_word(at - 1, "inner") && !sql.has_comment_between(at - 1, *at)
        })
        .map(|at| {
            let inner = sql.span(at - 1);
            candidate(
                StyleRule::JoinType,
                inner,
                "`inner join` is written `join`".to_string(),
                written(
                    &format!("write `{}`", find.words.write("join")),
                    vec![Rewrite::delete(TextSpan::new(
                        inner.start,
                        sql.span(at).start,
                    ))],
                ),
                None,
            )
        })
        .collect()
}

pub(crate) fn find_coalesce(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let wanted = match find.settings.coalesce {
        NullDefaultFunction::Coalesce => "coalesce",
        NullDefaultFunction::Ifnull => "ifnull",
        NullDefaultFunction::Nvl => "nvl",
    };
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        let name = sql.written(at).to_string();
        let is_a_null_default = ["coalesce", "ifnull", "nvl"]
            .iter()
            .any(|other| sql.is_word(at, other));
        // Only the two-argument call has the other names: `coalesce(a, b, c)` has none.
        if !is_a_null_default || sql.is_word(at, wanted) || call.arguments.len() != 2 {
            continue;
        }
        let new = find.function_words().write(wanted);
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
            let new = find.function_words().write(new);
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
        let new = find.type_words().write(new);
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
