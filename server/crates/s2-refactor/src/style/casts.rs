//! The casts: which `cast(x as t)` and `convert(x, t)` return what `x :> t'` returns
//! (`cast-operator` writes them so), and for which no type after the operator does
//! (`cast-function` finds them and says what differs). What each target does is what
//! the live matrix measured in `s2-live/tests/style_spellings.rs`.

use s2_catalog::ConversionLevel;
use s2_sql::TextSpan;
use s2_sql::sqlparser::ast::Expr;
use s2_sql::sqlparser::tokenizer::Token;
use s2_types::{SqlType, TypeAnswer};

use super::StyleRule;
use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::file_style::WordCase;
use super::messages::plain_line;
use super::options::CastPreference;
use super::spellings::KEYWORDS;
use super::sql::{Argument, At, Call, Sql, parse_expression};

/// Words that make the type of a cast something `:>` may not take.
const TYPE_ATTRIBUTES: [&str; 3] = ["character", "charset", "collate"];

/// The largest length SingleStore takes in `cast(… as char(n))`.
pub(super) const LARGEST_CAST_CHAR: u64 = 8192;

/// The types SingleStore refuses in a cast and takes after `:>`, written alone.
const REFUSED_IN_A_CAST: [&str; 14] = [
    "double",
    "float",
    "json",
    "int",
    "integer",
    "bigint",
    "smallint",
    "tinyint",
    "text",
    "tinytext",
    "mediumtext",
    "longtext",
    "blob",
    "year",
];

/// From this conversion level on, `cast(x as date)` and `x :> date` read a value that is
/// no date alike; below it `cast` gives NULL where `:>` gives the zero date.
const DATE_ALIKE_FROM: ConversionLevel = ConversionLevel::new(7, 0);

/// As [`DATE_ALIKE_FROM`], for a time: at 7.0 and 7.5 `cast` is an error where `:>` gives
/// `00:00:00`.
const TIME_ALIKE_FROM: ConversionLevel = ConversionLevel::new(8, 0);

/// What the matrix says of a target.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CastTarget {
    /// `x :> t` returns the same type and the same value, for every value.
    Alike,
    /// `x :> <written>` returns the same type and the same value for this operand.
    AlikeAs(String),
    /// No type after the operator returns the same.
    Differs(Difference),
    /// A type the matrix did not measure.
    NotMeasured,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Difference {
    /// For the finding, with the target as written.
    what: String,
    /// The one edit worth offering, when there is one.
    fix: Option<TypeFix>,
}

/// The type to write after the operator, and what changes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TypeFix {
    written: String,
    changes: String,
}

/// A type as written, in lower case: its words and what stands after them.
struct TypeWords {
    first: String,
    second: Option<String>,
    /// `(10, 2)` as written, or empty.
    size: String,
}

fn read_type_words(type_text: &str) -> TypeWords {
    let lower = type_text.trim().to_lowercase();
    let word_end = |text: &str| {
        text.find(|c: char| !(c.is_alphabetic() || c == '_'))
            .unwrap_or(text.len())
    };
    let first_end = word_end(&lower);
    let rest = lower[first_end..].trim_start();
    let (second, rest) = match rest.chars().next() {
        Some(letter) if letter.is_alphabetic() => {
            let end = word_end(rest);
            (Some(rest[..end].to_string()), rest[end..].trim_start())
        }
        _ => (None, rest),
    };
    TypeWords {
        first: lower[..first_end].to_string(),
        second,
        size: rest.to_string(),
    }
}

impl TypeWords {
    fn has_size(&self) -> bool {
        !self.size.is_empty()
    }

    /// The number of `(n)`, when that is all the size says.
    fn read_length(&self) -> Option<u64> {
        let inner = self.size.strip_prefix('(')?.strip_suffix(')')?.trim();
        match !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
            true => inner.parse().ok(),
            false => None,
        }
    }
}

fn differs(what: String, fix: Option<(String, String)>) -> CastTarget {
    CastTarget::Differs(Difference {
        what,
        fix: fix.map(|(written, changes)| TypeFix { written, changes }),
    })
}

/// A target that SingleStore refuses in a cast: the model does not run as it is.
fn refused(shown: &str, written: String, above: &str) -> CastTarget {
    differs(
        format!(
            "SingleStore refuses `cast(… as {shown})`{above}, so the model does not run \
             as it is; `… :> {written}` is what it takes"
        ),
        Some((
            written,
            format!("SingleStore refuses `cast(… as {shown})`{above}"),
        )),
    )
}

/// What the matrix says of `cast(… as <type_text>)` of a value of type `operand`, at the
/// warehouse's conversion `level`, against `… :> t'` for every t'.
fn read_cast_target(
    type_text: &str,
    operand: &TypeAnswer,
    level: Option<ConversionLevel>,
    words: WordCase,
) -> CastTarget {
    let shown = plain_line(type_text);
    let wanted = read_type_words(type_text);
    let first = wanted.first.as_str();
    let second = wanted.second.as_deref();
    let integer = matches!(second, None | Some("integer"));
    match first {
        "date" if second.is_none() && !wanted.has_size() => {
            read_temporal_target(Temporal::Date, type_text, &shown, operand, level)
        }
        "datetime" | "time"
            if second.is_none()
                && (!wanted.has_size() || wanted.read_length().is_some()) =>
        {
            let kind = match first {
                "time" => Temporal::Time,
                _ => Temporal::Date,
            };
            read_temporal_target(kind, type_text, &shown, operand, level)
        }
        "char" if second.is_none() => read_char_target(&wanted, &shown, operand, words),
        "binary" if second.is_none() => differs(
            match wanted.read_length() {
                Some(n) => format!(
                    "`cast(… as {shown})` returns a varbinary padded with zero bytes to \
                     {n} bytes; `… :> varbinary{}` is not padded, and `… :> {shown}` \
                     returns a binary",
                    wanted.size
                ),
                None => format!(
                    "`cast(… as {shown})` returns a longblob; `… :> {shown}` returns one \
                     byte of a binary"
                ),
            },
            None,
        ),
        "signed" if integer => {
            let written = words.write("bigint");
            differs(
                format!(
                    "`cast(… as {shown})` wraps a text or an unsigned number of 2^63 or \
                     more around to a negative number; `… :> {written}` gives the \
                     largest bigint"
                ),
                Some((
                    written,
                    "a value of 2^63 or more gives the largest bigint".to_string(),
                )),
            )
        }
        "unsigned" if integer => {
            let written = words.write("bigint unsigned");
            differs(
                format!(
                    "`cast(… as {shown})` wraps a negative number around to a huge one \
                     and cuts a float or a double of 2^63 or more off at 2^63 - 1; \
                     `… :> {written}` gives 0 for a negative number and keeps a float or \
                     a double of 2^63 or more"
                ),
                Some((
                    written,
                    "a negative number gives 0, and a float or a double of 2^63 or more \
                     is no longer cut off at 2^63 - 1"
                        .to_string(),
                )),
            )
        }
        "decimal" | "dec" if second.is_none() => {
            let written = format!("{}{}", words.write("decimal"), wanted.size);
            differs(
                format!(
                    "`cast(… as {shown})` keeps the largest value that fits when a value \
                     is too large; `… :> {written}` does the same below conversion level \
                     8.0 and is an error (SingleStore 2312) from 8.0 on"
                ),
                Some((
                    written,
                    "from conversion level 8.0 on, a value that is too large is an error"
                        .to_string(),
                )),
            )
        }
        "numeric" | "fixed" if second.is_none() => {
            let written = format!("{}{}", words.write("decimal"), wanted.size);
            refused(&shown, written, "")
        }
        "real" if second.is_none() && !wanted.has_size() => {
            refused(&shown, words.write("double"), "")
        }
        "varchar" | "varbinary"
            if second.is_none() && wanted.read_length().is_some() =>
        {
            refused(&shown, format!("{}{}", words.write(first), wanted.size), "")
        }
        name if second.is_none()
            && !wanted.has_size()
            && REFUSED_IN_A_CAST.contains(&name) =>
        {
            refused(&shown, words.write(name), "")
        }
        "bool" | "boolean" if second.is_none() && !wanted.has_size() => {
            refused(&shown, words.write(first), "")
        }
        _ => CastTarget::NotMeasured,
    }
}

/// What a target reads: the words of a finding follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Temporal {
    /// `date`, `datetime`, `datetime(n)`.
    Date,
    /// `time`, `time(n)`.
    Time,
}

impl Temporal {
    fn read_from(self) -> ConversionLevel {
        match self {
            Temporal::Date => DATE_ALIKE_FROM,
            Temporal::Time => TIME_ALIKE_FROM,
        }
    }

    /// What a value that cannot be read as one is.
    fn name(self) -> &'static str {
        match self {
            Temporal::Date => "date",
            Temporal::Time => "time",
        }
    }
}

/// `cast(… as date)` and its likes against `… :> date`: alike at a conversion level the
/// warehouse is known to have reached, for the values of the types the matrix measured.
fn read_temporal_target(
    kind: Temporal,
    type_text: &str,
    shown: &str,
    operand: &TypeAnswer,
    level: Option<ConversionLevel>,
) -> CastTarget {
    let name = kind.name();
    let cut_off = || {
        Some((
            type_text.to_string(),
            "a number with a fraction is cut off, not rounded".to_string(),
        ))
    };
    let Some(level) = level else {
        return differs(
            format!(
                "whether `cast(… as {shown})` and `… :> {shown}` are the same thing \
                 depends on how the warehouse converts a value that is no {name}, and \
                 dbt S2 has not read that from the warehouse yet: go live once"
            ),
            None,
        );
    };
    if level < kind.read_from() {
        let (cast_gives, operator_gives, change) = match (kind, level < DATE_ALIKE_FROM)
        {
            (Temporal::Date, _) => (
                "gives NULL",
                "gives the zero date",
                "the zero date, not NULL",
            ),
            (Temporal::Time, true) => {
                ("gives NULL", "gives `00:00:00`", "`00:00:00`, not NULL")
            }
            (Temporal::Time, false) => (
                "is an error",
                "gives `00:00:00`",
                "`00:00:00`, not an error",
            ),
        };
        let level = plain_line(&level.to_string());
        return differs(
            format!(
                "at this warehouse's conversion level ({level}) `cast(… as {shown})` \
                 {cast_gives} for a value that is no {name}, and `… :> {shown}` \
                 {operator_gives}"
            ),
            Some((
                type_text.to_string(),
                format!("a value that is no {name} gives {change}"),
            )),
        );
    }
    match read_temporal_operand(operand) {
        TemporalOperand::Alike => CastTarget::Alike,
        TemporalOperand::Rounded => differs(
            format!(
                "`cast(… as {shown})` rounds a number with a fraction before it reads \
                 it as a {name}; `… :> {shown}` cuts the fraction off"
            ),
            cut_off(),
        ),
        TemporalOperand::NotCompared(kind) => differs(
            format!(
                "`cast(… as {shown})` and `… :> {shown}` were not compared for a value \
                 of type {kind}"
            ),
            None,
        ),
        TemporalOperand::NotKnown => differs(
            format!(
                "`cast(… as {shown})` is `… :> {shown}` but for a decimal with a \
                 fraction, a float, a double or a bit, and the type of this value is \
                 not known offline"
            ),
            cut_off(),
        ),
    }
}

/// What the matrix says of the value of `cast(… as date)`, `datetime` and `time`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TemporalOperand {
    Alike,
    /// A decimal with a scale, a float or a double.
    Rounded,
    /// A type the matrix did not measure, as it is shown.
    NotCompared(String),
    NotKnown,
}

/// The operand types of the date, datetime and time matrices in
/// `s2-live/tests/style_spellings.rs` that answered alike at levels 8.0 and 8.1.
fn read_temporal_operand(operand: &TypeAnswer) -> TemporalOperand {
    let TypeAnswer::Known(sql_type) = operand else {
        return TemporalOperand::NotKnown;
    };
    match sql_type {
        SqlType::Decimal { scale: 0, .. }
        | SqlType::Integer { .. }
        | SqlType::Char(_)
        | SqlType::VarChar(_)
        | SqlType::Text
        | SqlType::LongText
        | SqlType::Binary(_)
        | SqlType::VarBinary(_)
        | SqlType::Blob
        | SqlType::Json
        | SqlType::Date
        | SqlType::Time(_)
        | SqlType::DateTime(_)
        | SqlType::Timestamp(_)
        | SqlType::Year => TemporalOperand::Alike,
        SqlType::Decimal { .. } | SqlType::Float | SqlType::Double => {
            TemporalOperand::Rounded
        }
        SqlType::Bit(_) => TemporalOperand::NotCompared("bit".to_string()),
        SqlType::Other(text) => TemporalOperand::NotCompared(plain_line(text)),
    }
}

/// `cast(… as char(n))`, which `:> varchar(n)` matches for every operand the matrix
/// measured but a float or a double.
fn read_char_target(
    wanted: &TypeWords,
    shown: &str,
    operand: &TypeAnswer,
    words: WordCase,
) -> CastTarget {
    let varchar = format!("{}{}", words.write("varchar"), wanted.size);
    let fix = || {
        Some((
            varchar.clone(),
            "a float or a double is written as another text".to_string(),
        ))
    };
    match wanted.read_length() {
        Some(n) if n <= LARGEST_CAST_CHAR => match read_char_operand(operand) {
            CharOperand::Alike => CastTarget::AlikeAs(varchar),
            CharOperand::Floating(kind) => differs(
                format!(
                    "`cast(… as {shown})` and `… :> {varchar}` write a {kind} as two \
                     different texts"
                ),
                fix(),
            ),
            CharOperand::NotMeasured(kind) => differs(
                format!(
                    "`cast(… as {shown})` and `… :> {varchar}` were not compared for a \
                     value of type {kind}"
                ),
                fix(),
            ),
            CharOperand::NotKnown => differs(
                format!(
                    "`cast(… as {shown})` is `… :> {varchar}` but for a float or a \
                     double, and the type of this value is not known offline"
                ),
                fix(),
            ),
        },
        Some(_) => refused(
            shown,
            varchar,
            &format!(" above {LARGEST_CAST_CHAR} characters"),
        ),
        None if wanted.has_size() => CastTarget::NotMeasured,
        None => differs(
            format!(
                "`cast(… as {shown})` returns a longtext for a text and a varchar for \
                 any other value; no type after `:>` does the same"
            ),
            None,
        ),
    }
}

/// The type after `:>` that the fix of a cast writes, or the cast's own where the two are
/// alike; `None` where no fix is offered. The value is taken to be no float or double.
pub(super) fn find_operator_type(type_text: &str) -> Option<String> {
    let operand = TypeAnswer::Known(SqlType::LongText);
    let level = Some(TIME_ALIKE_FROM);
    match read_cast_target(type_text, &operand, level, WordCase::Lower) {
        CastTarget::Alike => Some(type_text.to_string()),
        CastTarget::AlikeAs(written) => Some(written),
        CastTarget::Differs(Difference { fix: Some(fix), .. }) => Some(fix.written),
        CastTarget::Differs(_) | CastTarget::NotMeasured => None,
    }
}

/// What the matrix says of the value of `cast(… as char(n))`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CharOperand {
    Alike,
    /// A float or a double, as the type is written.
    Floating(String),
    NotMeasured(String),
    NotKnown,
}

/// The operand types of `cast_as_char_n_and_the_cast_operator_to_varchar_n_…` in
/// `s2-live/tests/style_spellings.rs`: every one but a float and a double answered alike.
fn read_char_operand(operand: &TypeAnswer) -> CharOperand {
    let TypeAnswer::Known(sql_type) = operand else {
        return CharOperand::NotKnown;
    };
    match sql_type {
        SqlType::Float | SqlType::Double => CharOperand::Floating(sql_type.to_string()),
        SqlType::Integer { .. }
        | SqlType::Decimal { .. }
        | SqlType::Char(_)
        | SqlType::VarChar(_)
        | SqlType::Text
        | SqlType::LongText
        | SqlType::Binary(_)
        | SqlType::Blob
        | SqlType::Json
        | SqlType::Date
        | SqlType::Time(_)
        | SqlType::DateTime(_)
        | SqlType::Year => CharOperand::Alike,
        SqlType::Timestamp(_)
        | SqlType::VarBinary(_)
        | SqlType::Bit(_)
        | SqlType::Other(_) => {
            CharOperand::NotMeasured(plain_line(&sql_type.to_string()))
        }
    }
}

/// A `cast` or `convert` call, taken apart.
struct CastCall {
    name: At,
    call: Call,
    value: Argument,
    type_first: At,
    type_last: At,
}

/// Every cast and convert of the SQL that can be written with the operator at all: not
/// `convert(x using …)`, not a type with a character set, not one with a comment in it.
fn find_casts(sql: &Sql) -> Vec<CastCall> {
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
        found.push(CastCall {
            name: at,
            call,
            value,
            type_first,
            type_last,
        });
    }
    found
}

/// `cast(value as type)`: the value, and the first and last token of the type.
fn split_cast(sql: &Sql, call: &Call) -> Option<(Argument, At, At)> {
    let keyword = sql.find_word_at_first_level(call.open + 1, call.close, "as")?;
    let value = Argument {
        first: call.open + 1,
        last: keyword.checked_sub(1).filter(|last| *last > call.open)?,
    };
    (keyword + 1 < call.close).then_some((value, keyword + 1, call.close - 1))
}

/// `convert(value, type)`; not `convert(value using charset)`.
fn split_convert(sql: &Sql, call: &Call) -> Option<(Argument, At, At)> {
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

/// The edits that write `x :> type` for the call: the type the call names, or `written`.
fn write_with_operator(
    sql: &Sql,
    cast: &CastCall,
    written: Option<&str>,
) -> Vec<Rewrite> {
    let call = &cast.call;
    let value_text = sql.slice(sql.span_between(cast.value.first, cast.value.last));
    let (open, close) = match needs_parentheses(value_text) {
        true => ("(", ")"),
        false => ("", ""),
    };
    let start = sql.span(cast.name).start;
    let mut edits = vec![
        Rewrite::replace(TextSpan::new(start, sql.span(cast.value.first).start), open),
        Rewrite::replace(
            TextSpan::new(
                sql.span(cast.value.last).end,
                sql.span(cast.type_first).start,
            ),
            format!("{close} :> "),
        ),
        Rewrite::delete(TextSpan::new(
            sql.span(cast.type_last).end,
            sql.span(call.close).end,
        )),
    ];
    if let Some(written) = written.filter(|written| *written != type_text(sql, cast)) {
        let type_span = TextSpan::new(
            sql.span(cast.type_first).start,
            sql.span(cast.type_last).end,
        );
        edits.push(Rewrite::replace(type_span, written));
    }
    edits
}

fn type_text<'s>(sql: &'s Sql, cast: &CastCall) -> &'s str {
    sql.slice(sql.span_between(cast.type_first, cast.type_last))
}

/// The offline type of the value a cast converts; not known without a traced render.
fn infer_operand(find: &Find, sql: &Sql, cast: &CastCall) -> TypeAnswer {
    match &find.types {
        Some(types) => {
            types.infer_at(sql.span_between(cast.value.first, cast.value.last))
        }
        None => TypeAnswer::NotKnown(s2_types::WhyNot::ColumnTypeNotKnown),
    }
}

/// Why a cast whose type Jinja writes is left: its type is not the file's to judge.
const TYPE_BY_JINJA: &str = "Jinja writes the type of this cast, and can write another";

fn has_its_type_written_in_the_file(find: &Find, sql: &Sql, cast: &CastCall) -> bool {
    find.is_written_in_the_file(sql.span_between(cast.type_first, cast.type_last))
}

pub(crate) fn find_cast_operator(find: &Find) -> Vec<Candidate> {
    if find.settings.cast_style == CastPreference::Function {
        return find_operator_casts(find);
    }
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for cast in find_casts(sql) {
        if !has_its_type_written_in_the_file(find, sql, &cast) {
            found.push(Candidate {
                rule: StyleRule::CastOperator.into(),
                shown_at: sql.span(cast.name),
                what: "`cast(…)` is written with `:>`".to_string(),
                fixes: Vec::new(),
                change: None,
                refused: Some(TYPE_BY_JINJA.to_string()),
                needs_engine: None,
            });
            continue;
        }
        let type_text = type_text(sql, &cast).to_string();
        let name = sql.written(cast.name).to_lowercase();
        let operand = infer_operand(find, sql, &cast);
        let target = read_cast_target(
            &type_text,
            &operand,
            find.conversion_level,
            find.type_words(),
        );
        let written = match &target {
            CastTarget::AlikeAs(written) => Some(written.as_str()),
            _ => None,
        };
        let shown = plain_line(written.unwrap_or(&type_text));
        let mut place = Candidate {
            rule: StyleRule::CastOperator.into(),
            shown_at: sql.span(cast.name),
            what: format!("`{name}(…)` is written `… :> {shown}`"),
            fixes: vec![FixOffer {
                title: format!("write `:> {shown}`"),
                edits: write_with_operator(sql, &cast, written),
            }],
            change: None,
            refused: None,
            needs_engine: None,
        };
        match target {
            CastTarget::Alike | CastTarget::AlikeAs(_) => {}
            CastTarget::Differs(_) => continue,
            CastTarget::NotMeasured => {
                place.fixes.clear();
                place.refused = Some(format!(
                    "`cast(… as {shown})` is not known to be the same thing as \
                     `… :> {shown}`"
                ));
            }
        }
        found.push(place);
    }
    found
}

pub(crate) fn find_cast_function(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for cast in find_casts(sql) {
        if !has_its_type_written_in_the_file(find, sql, &cast) {
            continue;
        }
        let type_text = type_text(sql, &cast).to_string();
        let operand = infer_operand(find, sql, &cast);
        let CastTarget::Differs(difference) = read_cast_target(
            &type_text,
            &operand,
            find.conversion_level,
            find.type_words(),
        ) else {
            continue;
        };
        let change = difference
            .fix
            .as_ref()
            .map(|fix| (fix.written.clone(), fix.changes.clone()));
        let fixes = difference
            .fix
            .map(|fix| FixOffer {
                title: format!("Write `:> {}` ({})", fix.written, fix.changes),
                edits: write_with_operator(sql, &cast, Some(&fix.written)),
            })
            .into_iter()
            .collect();
        found.push(Candidate {
            rule: StyleRule::CastFunction.into(),
            shown_at: sql.span(cast.name),
            what: difference.what,
            fixes,
            change,
            refused: None,
            needs_engine: None,
        });
    }
    found
}

/// A cast written with the operator, taken apart: the operand and the type after `:>`.
struct OperatorCast {
    operand_first: At,
    operand_last: At,
    type_first: At,
    type_last: At,
}

/// Every `x :> t` of the SQL whose operand starts where a name, a literal or a call can,
/// and that a cast function can write: a `date`, a `datetime` or a `time`, or a
/// `varchar(n)`.
fn find_operator_casts_in(sql: &Sql) -> Vec<OperatorCast> {
    let mut found = Vec::new();
    for at in 1..sql.len() {
        if !sql.is_token(at, &Token::ColonGt) {
            continue;
        }
        let type_first = at + 1;
        let Some(word) = sql.word(type_first) else {
            continue;
        };
        let type_last = match sql.is_token(type_first + 1, &Token::LParen) {
            true => match sql.find_close(type_first + 1) {
                Some(close) => close,
                None => continue,
            },
            false => type_first,
        };
        let has_size = type_last > type_first;
        let fits = match word.value.to_lowercase().as_str() {
            "date" => !has_size,
            "datetime" | "time" => true,
            "varchar" => has_size,
            _ => false,
        };
        let Some(operand_first) = find_operand_start(sql, at - 1) else {
            continue;
        };
        if fits && !sql.has_comment_between(operand_first, type_last) {
            found.push(OperatorCast {
                operand_first,
                operand_last: at - 1,
                type_first,
                type_last,
            });
        }
    }
    found
}

/// Where the operand that ends at `end` starts: a name, a literal, or a call. `None`
/// when it is more than that, or when it stands in a longer chain of operators.
fn find_operand_start(sql: &Sql, end: At) -> Option<At> {
    let mut start = end;
    if sql.is_token(end, &Token::RParen) {
        start = (0..end)
            .rev()
            .find(|open| sql.find_close(*open) == Some(end))?;
        let name = start.checked_sub(1);
        if let Some(name) = name.filter(|name| {
            sql.word(*name).is_some_and(|word| {
                !KEYWORDS.contains(&word.value.to_lowercase().as_str())
            })
        }) {
            start = name;
        }
    } else if !matches!(
        sql.token(end),
        Token::Word(_)
            | Token::Number(..)
            | Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
    ) {
        return None;
    }
    while start >= 2
        && sql.is_token(start - 1, &Token::Period)
        && sql.word(start - 2).is_some()
    {
        start -= 2;
    }
    let chained = start > 0
        && matches!(
            sql.token(start - 1),
            Token::ColonGt
                | Token::BangColonGt
                | Token::DoubleColon
                | Token::Period
                | Token::Arrow
                | Token::LongArrow
        );
    (!chained).then_some(start)
}

/// `x :> t` is written `cast(x as t)` where SingleStore returns the same for both: the
/// pairs of the matrix, for the values it measured.
fn find_operator_casts(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for cast in find_operator_casts_in(sql) {
        let whole = sql.span_between(cast.operand_first, cast.type_last);
        if !find.is_written_in_the_file(whole) {
            continue;
        }
        let type_text = sql
            .slice(sql.span_between(cast.type_first, cast.type_last))
            .to_string();
        let shape = read_type_words(&type_text);
        let value = sql.span_between(cast.operand_first, cast.operand_last);
        let operand = match &find.types {
            Some(types) => types.infer_at(value),
            None => TypeAnswer::NotKnown(s2_types::WhyNot::ColumnTypeNotKnown),
        };
        let written = match shape.first.as_str() {
            "varchar" => {
                // `x :> varchar(n)` is `cast(x as char(n))` for every value but a float
                // or a double.
                let cast_type = format!("char{}", shape.size);
                match read_cast_target(
                    &cast_type,
                    &operand,
                    find.conversion_level,
                    WordCase::Lower,
                ) {
                    CastTarget::AlikeAs(_) => {
                        format!("{}{}", find.type_words().write("char"), shape.size)
                    }
                    _ => continue,
                }
            }
            _ => match read_cast_target(
                &type_text,
                &operand,
                find.conversion_level,
                find.type_words(),
            ) {
                CastTarget::Alike => type_text.clone(),
                _ => continue,
            },
        };
        let value_text = sql.slice(value);
        let call = find.function_words().write("cast");
        let as_word = find.words.write("as");
        let unwrapped = strip_parentheses(sql, &cast);
        let operand_text = unwrapped.unwrap_or(value_text);
        let shown = plain_line(&written);
        found.push(Candidate {
            rule: StyleRule::CastOperator.into(),
            shown_at: sql.span(cast.type_first - 1),
            what: format!(
                "`… :> {}` is written `{call}(… {as_word} {shown})`",
                plain_line(&type_text)
            ),
            fixes: vec![FixOffer {
                title: format!("write `{call}(… {as_word} {shown})`"),
                edits: vec![Rewrite::replace(
                    whole,
                    format!("{call}({operand_text} {as_word} {written})"),
                )],
            }],
            change: None,
            refused: None,
            needs_engine: None,
        });
    }
    found
}

/// The operand without the parentheses around all of it, when they group nothing: not
/// a subquery.
fn strip_parentheses<'s>(sql: &'s Sql, cast: &OperatorCast) -> Option<&'s str> {
    let (first, last) = (cast.operand_first, cast.operand_last);
    let wrapped = sql.is_token(first, &Token::LParen)
        && sql.find_close(first) == Some(last)
        && !sql.is_word(first + 1, "select")
        && !sql.is_word(first + 1, "with")
        && last > first + 1;
    wrapped.then(|| sql.slice(sql.span_between(first + 1, last - 1)))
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
