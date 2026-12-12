//! The structure rules this stage builds: the shape of the expression changes, and the
//! model is rendered and traced again to prove that what it returns does not. `if` and
//! `decode` become `case` only where the type of the result is proven to stay.

use s2_sql::TextSpan;
use s2_sql::sqlparser::ast::{Expr, UnaryOperator, Value};
use s2_types::{Fraction, SqlType, TypeAnswer};

use super::StyleRule;
use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::sql::{Argument, Call, Sql, parse_expression};

/// Why a place waits for SingleStore's check of the types.
pub(crate) const TYPES_NOT_KNOWN: &str =
    "its result types are not known offline; go live and SingleStore checks it";

/// Whether a comment stands in the text between two tokens of a call, where the
/// rewrite would take it away.
fn is_comment_in_gap(sql: &Sql, from: usize, to: usize) -> bool {
    sql.has_comment_between(from, to)
}

/// Whether a comment stands between any two neighbours of the call's tokens.
fn has_comment_in_a_gap(sql: &Sql, call: &Call) -> bool {
    let mut marks = vec![call.name];
    for argument in &call.arguments {
        marks.extend([argument.first, argument.last]);
    }
    marks.push(call.close);
    marks
        .windows(2)
        .any(|pair| is_comment_in_gap(sql, pair[0], pair[1]))
}

pub(crate) fn find_case_over_if(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        if !sql.is_word(at, "if") {
            continue;
        }
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        let [test, then, otherwise] = call.arguments.as_slice() else {
            continue;
        };
        if has_comment_in_a_gap(sql, &call) {
            continue;
        }
        let mut place = case_candidate(sql, &call, [*test, *then, *otherwise], find);
        match prove_result_types(find, sql, &[*then, *otherwise], Spelling::If) {
            ResultTypes::Same => {}
            ResultTypes::NotKnown => place.needs_engine = Some(TYPES_NOT_KNOWN.into()),
            ResultTypes::Differ => {
                place.refused = Some(
                    "for a decimal beside an integer `case` returns a decimal of another \
                     precision than `if` does"
                        .into(),
                );
            }
        }
        found.push(place);
    }
    found
}

fn case_candidate(
    sql: &Sql,
    call: &Call,
    [test, then, otherwise]: [Argument; 3],
    find: &Find,
) -> Candidate {
    let word = |words: &str| find.words.write(words);
    let gap = |from_end: usize, to_start: usize| TextSpan::new(from_end, to_start);
    let edits = vec![
        Rewrite::replace(
            gap(sql.span(call.name).start, sql.span(test.first).start),
            format!("{} ", word("case when")),
        ),
        Rewrite::replace(
            gap(sql.span(test.last).end, sql.span(then.first).start),
            format!(" {} ", word("then")),
        ),
        Rewrite::replace(
            gap(sql.span(then.last).end, sql.span(otherwise.first).start),
            format!(" {} ", word("else")),
        ),
        Rewrite::replace(
            gap(sql.span(otherwise.last).end, sql.span(call.close).end),
            format!(" {}", word("end")),
        ),
    ];
    Candidate {
        rule: StyleRule::CaseOverIf.into(),
        shown_at: sql.span(call.name),
        what: "`if()` is written `case`".to_string(),
        fixes: vec![FixOffer {
            title: format!("write `{}`", word("case")),
            edits,
        }],
        change: None,
        refused: None,
        needs_engine: None,
    }
}

/// `decode(x, s1, r1, …[, d])`, written `case x when s1 then r1 … [else d] end` when every
/// search value is a literal other than NULL: `decode` matches NULL with NULL, `case`
/// does not.
pub(crate) fn find_case_over_decode(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        if !sql.is_word(at, "decode") {
            continue;
        }
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        if call.arguments.len() < 3 || has_comment_in_a_gap(sql, &call) {
            continue;
        }
        let parts = DecodeParts::of(&call.arguments);
        let mut place = decode_candidate(sql, &call, &parts, find);
        let literal = |search: &Argument| {
            is_literal_other_than_null(
                sql.slice(sql.span_between(search.first, search.last)),
            )
        };
        if !parts.searches.iter().all(literal) {
            place.fixes.clear();
            place.refused = Some(
                "a search value is no literal other than NULL: `decode` matches NULL with \
                 NULL, `case` does not"
                    .into(),
            );
        } else if prove_result_types(find, sql, &parts.results(), Spelling::Decode)
            != ResultTypes::Same
        {
            place.needs_engine = Some(TYPES_NOT_KNOWN.into());
        }
        found.push(place);
    }
    found
}

/// The arguments of `decode`, by role.
struct DecodeParts {
    value: Argument,
    searches: Vec<Argument>,
    /// The result of each search, in order.
    matched: Vec<Argument>,
    default: Option<Argument>,
}

impl DecodeParts {
    fn of(arguments: &[Argument]) -> DecodeParts {
        let (value, rest) = arguments.split_first().expect("three arguments or more");
        let pairs = rest.chunks_exact(2);
        let default = pairs.remainder().first().copied();
        let (searches, matched) = pairs.map(|pair| (pair[0], pair[1])).unzip();
        DecodeParts {
            value: *value,
            searches,
            matched,
            default,
        }
    }

    fn results(&self) -> Vec<Argument> {
        self.matched.iter().copied().chain(self.default).collect()
    }
}

fn decode_candidate(
    sql: &Sql,
    call: &Call,
    parts: &DecodeParts,
    find: &Find,
) -> Candidate {
    let word = |words: &str| format!(" {} ", find.words.write(words));
    let gap = |from: Argument, to: Argument| {
        TextSpan::new(sql.span(from.last).end, sql.span(to.first).start)
    };
    let mut edits = vec![Rewrite::replace(
        TextSpan::new(sql.span(call.name).start, sql.span(parts.value.first).start),
        format!("{} ", find.words.write("case")),
    )];
    let mut before = parts.value;
    for (search, result) in parts.searches.iter().zip(&parts.matched) {
        edits.push(Rewrite::replace(gap(before, *search), word("when")));
        edits.push(Rewrite::replace(gap(*search, *result), word("then")));
        before = *result;
    }
    if let Some(default) = parts.default {
        edits.push(Rewrite::replace(gap(before, default), word("else")));
        before = default;
    }
    edits.push(Rewrite::replace(
        TextSpan::new(sql.span(before.last).end, sql.span(call.close).end),
        format!(" {}", find.words.write("end")),
    ));
    Candidate {
        rule: StyleRule::CaseOverDecode.into(),
        shown_at: sql.span(call.name),
        what: "`decode()` is written `case`".to_string(),
        fixes: vec![FixOffer {
            title: format!("write `{}`", find.words.write("case")),
            edits,
        }],
        change: None,
        refused: None,
        needs_engine: None,
    }
}

/// A number, a text, `true` or `false`, or a number with a minus.
pub(super) fn is_literal_other_than_null(written: &str) -> bool {
    match parse_expression(written) {
        Some(Expr::Value(literal)) => !matches!(literal.value, Value::Null),
        Some(Expr::UnaryOp {
            op: UnaryOperator::Minus,
            expr,
        }) => {
            matches!(*expr, Expr::Value(ref literal) if matches!(literal.value, Value::Number(..)))
        }
        _ => false,
    }
}

/// The call `case` takes the place of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spelling {
    If,
    Decode,
}

/// What is proven offline of the type `case` returns against the call's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResultTypes {
    Same,
    NotKnown,
    /// The live matrix measured another type.
    Differ,
}

/// A result's type as the live matrix (`s2-live/tests/style_spellings.rs`) grouped it:
/// over every pair of its 22 types `case` returns what `if` and `decode` return, but for
/// a decimal beside an integer, where `if` and `case` differ in precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Measured {
    Decimal,
    Integer,
    Other,
}

fn prove_result_types(
    find: &Find,
    sql: &Sql,
    results: &[Argument],
    spelling: Spelling,
) -> ResultTypes {
    let Some(types) = &find.types else {
        return ResultTypes::NotKnown;
    };
    let mut kinds = Vec::new();
    for result in results {
        let span = sql.span_between(result.first, result.last);
        match read_measured(&types.infer_at(span), sql.slice(span)) {
            Some(kind) => kinds.push(kind),
            None => return ResultTypes::NotKnown,
        }
    }
    let mixed =
        kinds.contains(&Measured::Decimal) && kinds.contains(&Measured::Integer);
    match (spelling, mixed) {
        (Spelling::If, true) => ResultTypes::Differ,
        _ => ResultTypes::Same,
    }
}

/// `None` for a type the matrix did not measure or that is not known offline.
fn read_measured(answer: &TypeAnswer, written: &str) -> Option<Measured> {
    if written.trim().eq_ignore_ascii_case("null") {
        return Some(Measured::Other);
    }
    let TypeAnswer::Known(sql_type) = answer else {
        return None;
    };
    match sql_type {
        SqlType::Integer { .. } => Some(Measured::Integer),
        SqlType::Decimal { .. } => Some(Measured::Decimal),
        SqlType::Float
        | SqlType::Double
        | SqlType::Char(_)
        | SqlType::VarChar(_)
        | SqlType::Text
        | SqlType::LongText
        | SqlType::Binary(_)
        | SqlType::Blob
        | SqlType::Json
        | SqlType::Date
        | SqlType::Time(Fraction::Seconds)
        | SqlType::DateTime(_)
        | SqlType::Year => Some(Measured::Other),
        SqlType::Time(Fraction::Microseconds)
        | SqlType::Timestamp(_)
        | SqlType::VarBinary(_)
        | SqlType::Bit(_)
        | SqlType::Other(_) => None,
    }
}
