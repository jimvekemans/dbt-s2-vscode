//! The rules to decide: where the other spelling may mean something else. They find,
//! and offer a fix where it is one edit; *Refactor File* never applies one.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    JoinConstraint, JoinOperator, Select, SetExpr, Spanned, Statement, TableFactor,
    TableWithJoins, Visit, Visitor,
};
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{SqlText, TextSpan, locate_span, parse_statements};

use super::StyleRule;
use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::house_expressions::{LONGEST_FOLD, TOO_LONG};
use super::messages::plain_line;
use super::options::UnionPreference;
use super::sql::{At, Sql};

fn finding(
    rule: StyleRule,
    shown_at: TextSpan,
    what: &str,
    fixes: Vec<FixOffer>,
) -> Candidate {
    Candidate {
        rule: rule.into(),
        shown_at,
        what: what.to_string(),
        fixes,
        change: None,
        refused: None,
        needs_engine: None,
    }
}

pub(crate) const LENGTH_BYTES: &str =
    "`length()` counts bytes; `char_length()` counts characters";

pub(crate) fn find_length_bytes(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        if !sql.is_word(at, "length") || call.arguments.len() != 1 {
            continue;
        }
        let name = sql.span(at);
        let fix = FixOffer {
            title: "Use char_length (counts characters)".to_string(),
            edits: vec![Rewrite::replace(
                name,
                find.function_words().write("char_length"),
            )],
        };
        found.push(finding(
            StyleRule::LengthBytes,
            name,
            LENGTH_BYTES,
            vec![fix],
        ));
    }
    found
}

pub(crate) const PIPES_CONCAT: &str =
    "`||` joins text only when `sql_mode` holds `PIPES_AS_CONCAT`; otherwise it is OR";

/// Tokens that bind tighter than `||` where the fix would put a call.
fn is_tight_operator(token: &Token) -> bool {
    matches!(
        token,
        Token::Plus
            | Token::Minus
            | Token::Mul
            | Token::Div
            | Token::Mod
            | Token::ColonGt
            | Token::BangColonGt
            | Token::DoubleColon
            | Token::Period
    )
}

/// The last token of the operand that starts at `start`, when it is a name, a
/// literal, a call or a parenthesis.
fn find_operand_end(sql: &Sql, start: At) -> Option<At> {
    if start >= sql.len() {
        return None;
    }
    match sql.token(start) {
        Token::LParen => sql.find_close(start),
        Token::Number(..)
        | Token::SingleQuotedString(_)
        | Token::NationalStringLiteral(_)
        | Token::HexStringLiteral(_) => Some(start),
        Token::Word(word) if !is_clause_word(&word.value) => {
            let mut end = start;
            while sql.is_token(end + 1, &Token::Period) && sql.word(end + 2).is_some() {
                end += 2;
            }
            match sql.is_token(end + 1, &Token::LParen) {
                true => sql.find_close(end + 1),
                false => Some(end),
            }
        }
        _ => None,
    }
}

/// Words that start or end something that is not one operand.
fn is_clause_word(word: &str) -> bool {
    matches!(
        word.to_lowercase().as_str(),
        "case"
            | "not"
            | "interval"
            | "select"
            | "exists"
            | "distinct"
            | "end"
            | "then"
            | "else"
            | "when"
            | "and"
            | "or"
            | "in"
            | "like"
            | "between"
            | "is"
            | "from"
            | "where"
            | "on"
            | "by"
            | "as"
            | "all"
            | "any"
            | "union"
            | "set"
            | "using"
    )
}

pub(crate) fn find_pipes_concat(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    let mut at = 0;
    while at < sql.len() {
        if !sql.is_token(at, &Token::StringConcat) {
            at += 1;
            continue;
        }
        let (candidate, next) = describe_pipes_chain(sql, at, find);
        found.push(candidate);
        at = next;
    }
    found
}

/// The `||` at `first`, and the chain it starts when its operands are plain; the
/// token to go on from.
fn describe_pipes_chain(sql: &Sql, first: At, find: &Find) -> (Candidate, At) {
    let operator = sql.span(first);
    let alone = |next: At| {
        (
            finding(StyleRule::PipesConcat, operator, PIPES_CONCAT, Vec::new()),
            next,
        )
    };
    let Some(start) = find_left_operand_start(sql, first) else {
        return alone(first + 1);
    };
    let Some(mut end) = find_operand_end(sql, first + 1) else {
        return alone(first + 1);
    };
    let mut operators = vec![first];
    while sql.is_token(end + 1, &Token::StringConcat) {
        let Some(next_end) = find_operand_end(sql, end + 2) else {
            return alone(end + 2);
        };
        operators.push(end + 1);
        end = next_end;
    }
    let tight_before = start > 0 && is_tight_operator(sql.token(start - 1));
    let tight_after = end + 1 < sql.len() && is_tight_operator(sql.token(end + 1));
    if tight_before || tight_after {
        return alone(end + 1);
    }
    let span = sql.span_between(start, end);
    if operators.len() >= LONGEST_FOLD {
        let mut too_long =
            finding(StyleRule::PipesConcat, span, PIPES_CONCAT, Vec::new());
        too_long.refused = Some(TOO_LONG.to_string());
        return (too_long, end + 1);
    }
    let mut edits = vec![Rewrite::insert(
        span.start,
        format!("{}(", find.function_words().write("concat")),
    )];
    for operator in &operators {
        let before = sql.span(*operator - 1).end;
        let after = sql.span(*operator + 1).start;
        edits.push(Rewrite::replace(TextSpan::new(before, after), ", "));
    }
    edits.push(Rewrite::insert(span.end, ")"));
    let fix = FixOffer {
        title: "Write concat(a, b)".to_string(),
        edits,
    };
    (
        finding(StyleRule::PipesConcat, span, PIPES_CONCAT, vec![fix]),
        end + 1,
    )
}

/// The first token of the operand left of the `||` at `operator`, when it is plain.
fn find_left_operand_start(sql: &Sql, operator: At) -> Option<At> {
    let last = operator.checked_sub(1)?;
    let mut start = last;
    if sql.is_token(last, &Token::RParen) {
        let mut depth = 0usize;
        for at in (0..=last).rev() {
            match sql.token(at) {
                Token::RParen => depth += 1,
                Token::LParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        start = at;
                        break;
                    }
                }
                _ => {}
            }
        }
        if sql.is_token(start, &Token::LParen)
            && start > 0
            && sql.word(start - 1).is_some()
        {
            start -= 1;
        }
    }
    while start >= 2
        && sql.is_token(start - 1, &Token::Period)
        && sql.word(start - 2).is_some()
    {
        start -= 2;
    }
    let end = find_operand_end(sql, start)?;
    (end == last && !is_a_left_operand_of_another_pipe(sql, start)).then_some(start)
}

/// Whether the operand is the right of a `||` that the chain before it has taken.
fn is_a_left_operand_of_another_pipe(sql: &Sql, start: At) -> bool {
    start > 0 && sql.is_token(start - 1, &Token::StringConcat)
}

pub(crate) const COMMA_JOIN: &str = "tables separated by a comma are a cross join: \
     write `cross join`, or join them with `on`";

/// Words that end the tables of a `from`.
const FROM_ENDS: [&str; 14] = [
    "where",
    "group",
    "having",
    "order",
    "limit",
    "union",
    "intersect",
    "except",
    "minus",
    "window",
    "qualify",
    "for",
    "into",
    "offset",
];

pub(crate) fn find_comma_join(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for from in 0..sql.len() {
        if !sql.is_word(from, "from") || (from > 0 && sql.is_word(from - 1, "distinct"))
        {
            continue;
        }
        let clause = find_clause_of_from(sql, from);
        if clause.commas.is_empty() {
            continue;
        }
        let regrouped = match read_tables_of_from(sql, from, &clause) {
            Some(tables) => find_regrouping_join(&tables).map(|words| {
                format!(
                    "a `{words}` follows this comma: `cross join` would group the \
                     tables another way and return other rows"
                )
            }),
            None => Some(
                "dbt S2 could not read the tables that follow this comma: `cross join` \
                 could group them another way and return other rows"
                    .to_string(),
            ),
        };
        for comma in clause.commas {
            let span = sql.span(comma);
            let candidate = match &regrouped {
                None => {
                    let fix = FixOffer {
                        title: "Write cross join".to_string(),
                        edits: vec![Rewrite::replace(
                            span,
                            format!(" {}", find.words.write("cross join")),
                        )],
                    };
                    finding(StyleRule::CommaJoin, span, COMMA_JOIN, vec![fix])
                }
                Some(reason) => Candidate {
                    refused: Some(reason.clone()),
                    ..finding(StyleRule::CommaJoin, span, reason, Vec::new())
                },
            };
            found.push(candidate);
        }
    }
    found
}

/// What stands between the `from` and the end of its tables.
struct FromClause {
    /// The commas that separate the tables.
    commas: Vec<At>,
    /// The last token of the tables.
    last: At,
}

fn find_clause_of_from(sql: &Sql, from: At) -> FromClause {
    let mut commas = Vec::new();
    let mut depth = 0usize;
    let mut last = from;
    for at in from + 1..sql.len() {
        match sql.token(at) {
            Token::LParen => depth += 1,
            Token::RParen if depth == 0 => break,
            Token::RParen => depth = depth.saturating_sub(1),
            Token::SemiColon => break,
            Token::Comma if depth == 0 => commas.push(at),
            _ if depth == 0 && FROM_ENDS.iter().any(|word| sql.is_word(at, word)) => {
                break;
            }
            _ => {}
        }
        last = at;
    }
    FromClause { commas, last }
}

/// The tables of the `from` as the parser reads them: one entry for each table before
/// a comma, the joins of each in its `joins`.
fn read_tables_of_from(
    sql: &Sql,
    from: At,
    clause: &FromClause,
) -> Option<Vec<TableWithJoins>> {
    let tables = sql.slice(TextSpan::new(
        sql.span(from + 1).start,
        sql.span(clause.last).end,
    ));
    let parsed = parse_statements(&format!("select 1 from {tables}"));
    let [statement] = parsed.statements.as_slice() else {
        return None;
    };
    let Statement::Query(query) = &statement.statement else {
        return None;
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let read_right =
        parsed.problems.is_empty() && select.from.len() == clause.commas.len() + 1;
    read_right.then(|| select.from.clone())
}

/// The first join after a comma that `cross join` in its place would group another way: a
/// comma groups after the joins of the tables behind it, a `cross join` with them, so
/// before a `right join`, a `full join`, a `natural join` or a join with `using` the
/// rows differ. Its words, as the finding says them.
pub(super) fn find_regrouping_join(tables: &[TableWithJoins]) -> Option<&'static str> {
    let constraint_words = |constraint: &JoinConstraint| match constraint {
        JoinConstraint::On(_) | JoinConstraint::None => None,
        JoinConstraint::Natural => Some("natural join"),
        JoinConstraint::Using(_) | JoinConstraint::UsingAlias(..) => {
            Some("join … using")
        }
    };
    tables
        .iter()
        .skip(1)
        .flat_map(|table| &table.joins)
        .find_map(|join| match &join.join_operator {
            JoinOperator::Right(_) | JoinOperator::RightOuter(_) => Some("right join"),
            JoinOperator::FullOuter(_) => Some("full join"),
            JoinOperator::Join(constraint)
            | JoinOperator::Inner(constraint)
            | JoinOperator::Left(constraint)
            | JoinOperator::LeftOuter(constraint)
            | JoinOperator::CrossJoin(constraint) => constraint_words(constraint),
            _ => Some("join of another kind"),
        })
}

pub(crate) fn find_union_distinct(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        if !sql.is_word(at, "union") || sql.follows_a_period(at) {
            continue;
        }
        if sql.is_word(at + 1, "all") || sql.is_word(at + 1, "distinct") {
            continue;
        }
        let end = sql.span(at).end;
        let offer = |words: &str, title: &str| FixOffer {
            title: title.to_string(),
            edits: vec![Rewrite::insert(
                end,
                format!(" {}", find.words.write(words)),
            )],
        };
        let all = offer("all", "union all (keeps duplicate rows)");
        let distinct = offer("distinct", "union distinct (says what it does)");
        // A project that has said which one it wants is offered that one only.
        let fixes = match find.settings.union_distinct {
            None => vec![all, distinct],
            Some(UnionPreference::All) => vec![all],
            Some(UnionPreference::Distinct) => vec![distinct],
        };
        found.push(finding(
            StyleRule::UnionDistinct,
            sql.span(at),
            UNION_DISTINCT,
            fixes,
        ));
    }
    found
}

pub(crate) const UNION_DISTINCT: &str = "`union` removes duplicate rows: `union all` keeps them, `union distinct` says what \
     `union` does";

pub(crate) fn find_avoid_function(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        if sql.call_at(at).is_none() {
            continue;
        }
        let name = sql.written(at).to_lowercase();
        let Some(avoided) = find
            .settings
            .avoid_functions
            .iter()
            .find(|avoided| avoided.name.to_lowercase() == name)
        else {
            continue;
        };
        let use_instead = match &avoided.replacement {
            Some(replacement) => format!(": use `{}`", plain_line(replacement)),
            None => String::new(),
        };
        let because = match &avoided.reason {
            Some(reason) => format!(", because {}", plain_line(reason)),
            None => String::new(),
        };
        let what = format!(
            "`{}` is on this project's list of functions to avoid{use_instead}{because}",
            plain_line(&avoided.name)
        );
        found.push(finding(
            StyleRule::AvoidFunction,
            sql.span(at),
            &what,
            Vec::new(),
        ));
    }
    found
}

/// A join with `using`, as its place in the tree knows it.
struct UsingJoin {
    columns: Vec<String>,
    /// The names that qualify the two sides, when each is one input.
    sides: Option<(String, String)>,
    /// Where the joined input ends: its `using` is written right after.
    relation_ends: Option<usize>,
}

struct UsingFinder<'a> {
    text: &'a SqlText,
    joins: Vec<UsingJoin>,
}

impl Visitor for UsingFinder<'_> {
    type Break = ();

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        let only_one_from = select.from.len() == 1;
        for from in &select.from {
            for (position, join) in from.joins.iter().enumerate() {
                let constraint = match &join.join_operator {
                    JoinOperator::Join(constraint)
                    | JoinOperator::Inner(constraint)
                    | JoinOperator::Left(constraint)
                    | JoinOperator::LeftOuter(constraint)
                    | JoinOperator::Right(constraint)
                    | JoinOperator::RightOuter(constraint)
                    | JoinOperator::FullOuter(constraint) => constraint,
                    _ => continue,
                };
                let JoinConstraint::Using(columns) = constraint else {
                    continue;
                };
                let sides = match (only_one_from, position) {
                    (true, 0) => {
                        qualifier(&from.relation).zip(qualifier(&join.relation))
                    }
                    _ => None,
                };
                self.joins.push(UsingJoin {
                    columns: columns.iter().map(ToString::to_string).collect(),
                    sides,
                    relation_ends: locate_span(self.text, join.relation.span())
                        .map(|at| at.end),
                });
            }
        }
        ControlFlow::Continue(())
    }
}

/// How a column is qualified by the table: its alias, or its own name.
fn qualifier(factor: &TableFactor) -> Option<String> {
    match factor {
        TableFactor::Table {
            alias: Some(alias), ..
        }
        | TableFactor::Derived {
            alias: Some(alias), ..
        } => Some(alias.name.to_string()),
        TableFactor::Table { name, .. } => name.0.last().map(ToString::to_string),
        _ => None,
    }
}

pub(crate) fn find_join_using(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut tree = UsingFinder {
        text: &find.compiled.parsed.text,
        joins: Vec::new(),
    };
    for statement in &find.compiled.parsed.statements {
        let _ = statement.statement.visit(&mut tree);
    }
    // The tree gives a select before the selects inside it; the words come in the order
    // they are written, where each join ends with its input.
    let ends: Option<Vec<usize>> =
        tree.joins.iter().map(|join| join.relation_ends).collect();
    match ends {
        Some(_) => tree.joins.sort_by_key(|join| join.relation_ends),
        None => tree.joins.clear(),
    }
    let places: Vec<At> = (0..sql.len())
        .filter(|at| sql.is_word(*at, "using") && sql.is_token(at + 1, &Token::LParen))
        .collect();
    let written_as_the_tree_has_it = places.len() == tree.joins.len();
    let mut found = Vec::new();
    for (position, at) in places.iter().enumerate() {
        let join = written_as_the_tree_has_it.then(|| &tree.joins[position]);
        let what = join_using_message(join.map(|join| join.columns.as_slice()));
        let fixes = match (join, sql.find_close(at + 1)) {
            (
                Some(UsingJoin {
                    columns,
                    sides: Some((left, right)),
                    ..
                }),
                Some(close),
            ) if columns.len() <= LONGEST_FOLD => {
                vec![write_on(sql, find, (*at, close), (left, right), columns)]
            }
            _ => Vec::new(),
        };
        let mut candidate = finding(StyleRule::JoinUsing, sql.span(*at), &what, fixes);
        if join.is_some_and(|join| join.columns.len() > LONGEST_FOLD) {
            candidate.refused = Some(TOO_LONG.to_string());
        }
        found.push(candidate);
    }
    found
}

fn join_using_message(columns: Option<&[String]>) -> String {
    let list = columns.map(|columns| columns.join(", "));
    match list {
        Some(list) => format!(
            "`using ({list})` returns {} once, and `select *` shows {} once; `on` names \
             both sides",
            if columns.is_some_and(|columns| columns.len() == 1) {
                "that column"
            } else {
                "those columns"
            },
            if columns.is_some_and(|columns| columns.len() == 1) {
                "it"
            } else {
                "them"
            },
        ),
        None => {
            "`using (…)` returns the joined columns once, and `select *` shows them \
                 once; `on` names both sides"
                .to_string()
        }
    }
}

fn write_on(
    sql: &Sql,
    find: &Find,
    (using, close): (At, At),
    (left, right): (&String, &String),
    columns: &[String],
) -> FixOffer {
    let and = format!(" {} ", find.words.write("and"));
    let condition = columns
        .iter()
        .map(|column| format!("{left}.{column} = {right}.{column}"))
        .collect::<Vec<_>>()
        .join(&and);
    FixOffer {
        title: "Write `on`".to_string(),
        edits: vec![Rewrite::replace(
            sql.span_between(using, close),
            format!("{} {condition}", find.words.write("on")),
        )],
    }
}
