//! What a function call returns, as far as the probes in `fixtures/result-types.json` and
//! `fixtures/result-types-more.json` show it. A rule covers the argument types that were
//! probed and nothing beyond; lengths stop at the largest probed.

use s2_sql::sqlparser::ast::{DateTimeField, Expr, Value};

use crate::infer::WhyNot;
use crate::types::{Fraction, IntegerSize, Sign, SqlType};

/// Digits `sum` adds to its argument's, up to the 65 a decimal holds.
const SUM_DIGITS: u32 = 22;
/// Digits `avg` and `/` add after the point (the default `div_precision_increment`).
pub(crate) const DIVISION_DIGITS: u32 = 4;
/// The longest `concat` result probed.
const LONGEST_CONCAT: u32 = 500;
/// The longest text probed with `substring`, `left`, `right` and `hex`.
const LONGEST_CUT_TEXT: u32 = 100;
/// The longest `lpad` and `rpad` length probed.
const LONGEST_PAD: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Argument<'e> {
    Expr(&'e Expr),
    /// `count(*)`
    Star,
}

/// `count(distinct x)`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Duplicates {
    Kept,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Window {
    Plain,
    Over,
}

/// A call without parentheses (`current_date`) has no arguments.
pub(crate) struct Call<'e> {
    pub arguments: Vec<Argument<'e>>,
    pub window: Window,
    pub duplicates: Duplicates,
}

impl<'e> Call<'e> {
    pub fn new(arguments: Vec<Argument<'e>>) -> Call<'e> {
        Call {
            arguments,
            window: Window::Plain,
            duplicates: Duplicates::Kept,
        }
    }
}

type InferArgument<'a> = &'a dyn Fn(&Expr) -> Result<SqlType, WhyNot>;

/// The forms a rule was measured in; `None`: no rule for the name.
fn find_rule_windows(name: &str) -> Option<&'static [Window]> {
    const PLAIN: &[Window] = &[Window::Plain];
    const OVER: &[Window] = &[Window::Over];
    const BOTH: &[Window] = &[Window::Plain, Window::Over];
    let windows = match name {
        "sum" | "avg" | "count" | "max" => BOTH,
        "lag" | "lead" | "first_value" | "last_value" | "row_number" | "rank"
        | "dense_rank" | "ntile" | "percent_rank" => OVER,
        "stddev"
        | "variance"
        | "median"
        | "min"
        | "any_value"
        | "approx_count_distinct"
        | "group_concat"
        | "coalesce"
        | "ifnull"
        | "nullif"
        | "if"
        | "greatest"
        | "least"
        | "abs"
        | "round"
        | "truncate"
        | "floor"
        | "ceil"
        | "length"
        | "char_length"
        | "concat"
        | "concat_ws"
        | "lower"
        | "upper"
        | "trim"
        | "substring"
        | "left"
        | "right"
        | "lpad"
        | "rpad"
        | "hex"
        | "replace"
        | "regexp_replace"
        | "md5"
        | "sha1"
        | "sha2"
        | "to_char"
        | "now"
        | "current_timestamp"
        | "utc_timestamp"
        | "localtime"
        | "localtimestamp"
        | "curtime"
        | "current_time"
        | "utc_time"
        | "current_date"
        | "curdate"
        | "unix_timestamp"
        | "uuid"
        | "rand"
        | "pi"
        | "date_add"
        | "date_sub"
        | "timestampadd"
        | "datediff"
        | "timestampdiff"
        | "year"
        | "month"
        | "day"
        | "hour"
        | "quarter"
        | "dayofweek"
        | "weekofyear"
        | "from_unixtime"
        | "to_date"
        | "date_trunc"
        | "time_bucket"
        | "last_day"
        | "date"
        | "isnull"
        | "json_extract_string"
        | "json_extract_double"
        | "json_extract_bigint"
        | "json_extract_json"
        | "to_json" => PLAIN,
        _ => return None,
    };
    Some(windows)
}

pub(crate) fn apply_rule(
    name: &str,
    call: &Call,
    infer_argument: InferArgument,
) -> Result<SqlType, WhyNot> {
    let windows = find_rule_windows(name).ok_or(WhyNot::NoRuleForFunction)?;
    if !windows.contains(&call.window) {
        return Err(WhyNot::WindowNotMeasured);
    }
    if call.duplicates == Duplicates::Removed && name != "count" {
        return Err(WhyNot::ArgumentsNotMeasured);
    }
    let count = call.arguments.len();
    let takes = |counts: &[usize]| match counts.contains(&count) {
        true => Ok(()),
        false => Err(WhyNot::ArgumentsNotMeasured),
    };
    let argument = |index: usize| match call.arguments.get(index) {
        Some(Argument::Expr(expr)) => {
            infer_argument(expr).map_err(|_| WhyNot::ArgumentNotKnown)
        }
        _ => Err(WhyNot::ArgumentsNotMeasured),
    };
    let literal = |index: usize| read_whole_literal(call.arguments.get(index));
    let measured = |answer: Option<SqlType>| answer.ok_or(WhyNot::ArgumentsNotMeasured);
    match name {
        "sum" => {
            takes(&[1])?;
            measured(sum_type(&argument(0)?))
        }
        "avg" => {
            takes(&[1])?;
            measured(average_type(&argument(0)?))
        }
        "stddev" | "variance" => {
            takes(&[1])?;
            let argument = argument(0)?;
            let numeric = matches!(argument, SqlType::Decimal { .. })
                || widen_integer(&argument).is_some()
                || is_approximate(&argument);
            measured(numeric.then_some(SqlType::Double))
        }
        "median" => {
            takes(&[1])?;
            measured(is_approximate(&argument(0)?).then_some(SqlType::Double))
        }
        "min" | "max" => {
            takes(&[1])?;
            let argument = argument(0)?;
            let keeps = !matches!(argument, SqlType::Bit(_) | SqlType::Other(_));
            measured(keeps.then_some(argument))
        }
        "any_value" => {
            takes(&[1])?;
            let argument = argument(0)?;
            measured((!matches!(argument, SqlType::Other(_))).then_some(argument))
        }
        "lag" => {
            takes(&[1, 2])?;
            let argument = argument(0)?;
            measured(is_common_kind(&argument).then_some(argument))
        }
        "lead" | "first_value" | "last_value" => {
            takes(&[1])?;
            let argument = argument(0)?;
            measured(is_common_kind(&argument).then_some(argument))
        }
        "count" | "approx_count_distinct" => {
            takes(&[1])?;
            Ok(SqlType::BIGINT)
        }
        "group_concat" => {
            takes(&[1])?;
            measured(is_common_kind(&argument(0)?).then_some(SqlType::LongText))
        }
        "row_number" | "rank" | "dense_rank" => {
            takes(&[0])?;
            Ok(SqlType::BIGINT)
        }
        "ntile" => {
            takes(&[1])?;
            Ok(SqlType::BIGINT)
        }
        "percent_rank" => {
            takes(&[0])?;
            Ok(SqlType::Double)
        }
        "coalesce" | "ifnull" | "nullif" | "greatest" | "least" => {
            takes(&[2])?;
            let common = same_type(argument(0)?, argument(1)?)?;
            measured(choose_common_type(name, &common))
        }
        "if" => {
            takes(&[3])?;
            let common = same_type(argument(1)?, argument(2)?)?;
            measured(choose_common_type(name, &common))
        }
        "abs" => {
            takes(&[1])?;
            measured(keep_or_widen(argument(0)?))
        }
        "round" if count == 1 => measured(match argument(0)? {
            SqlType::Decimal { precision, scale } => round_decimal(precision, scale, 0),
            other => keep_or_widen(other),
        }),
        "round" | "truncate" => {
            takes(&[2])?;
            measured(match (argument(0)?, literal(1)) {
                (SqlType::Decimal { precision, scale }, Some(digits)) => {
                    round_decimal(precision, scale, digits)
                }
                _ => None,
            })
        }
        "floor" | "ceil" => {
            takes(&[1])?;
            measured(round_to_whole(&argument(0)?))
        }
        "length" | "char_length" => {
            takes(&[1])?;
            Ok(SqlType::BIGINT)
        }
        "concat" => {
            let arguments = (0..count.max(1))
                .map(argument)
                .collect::<Result<Vec<_>, _>>()?;
            measured(concat_type(&arguments))
        }
        "concat_ws" => {
            takes(&[3])?;
            Ok(SqlType::LongText)
        }
        "lower" | "upper" | "trim" => {
            takes(&[1])?;
            measured(count_characters(&argument(0)?).map(SqlType::VarChar))
        }
        // Four times the characters, as the engine reports it.
        "substring" | "left" | "right" => {
            takes(&[2, 3])?;
            measured(match argument(0)? {
                SqlType::VarChar(length) if length <= LONGEST_CUT_TEXT => {
                    Some(SqlType::VarChar(4 * length))
                }
                _ => None,
            })
        }
        "lpad" | "rpad" => {
            takes(&[3])?;
            let text = matches!(argument(0)?, SqlType::VarChar(_));
            measured(
                literal(1)
                    .filter(|length| text && *length <= LONGEST_PAD)
                    .map(SqlType::VarChar),
            )
        }
        "hex" => {
            takes(&[1])?;
            measured(match argument(0)? {
                SqlType::VarChar(length) if length <= LONGEST_CUT_TEXT => {
                    Some(SqlType::VarChar(8 * length))
                }
                _ => None,
            })
        }
        "replace" | "regexp_replace" => {
            takes(&[3])?;
            Ok(SqlType::LongText)
        }
        "md5" => {
            takes(&[1])?;
            Ok(SqlType::VarChar(32))
        }
        "sha1" => {
            takes(&[1])?;
            Ok(SqlType::VarChar(40))
        }
        // The length of the longest hash, whatever the bits asked.
        "sha2" => {
            takes(&[2])?;
            Ok(SqlType::VarChar(128))
        }
        "to_char" => {
            takes(&[2])?;
            Ok(SqlType::LongText)
        }
        "now" | "current_timestamp" | "utc_timestamp" | "localtime"
        | "localtimestamp" => {
            let probed_without =
                matches!(name, "now" | "current_timestamp" | "utc_timestamp");
            match (count, literal(0)) {
                (0, _) if probed_without => Ok(SqlType::DateTime(Fraction::Seconds)),
                (1, Some(6)) => Ok(SqlType::DateTime(Fraction::Microseconds)),
                _ => Err(WhyNot::ArgumentsNotMeasured),
            }
        }
        "curtime" | "current_time" | "utc_time" => match (count, literal(0)) {
            (1, Some(6)) => Ok(SqlType::Time(Fraction::Microseconds)),
            _ => Err(WhyNot::ArgumentsNotMeasured),
        },
        "current_date" | "curdate" => {
            takes(&[0])?;
            Ok(SqlType::Date)
        }
        "unix_timestamp" if count == 0 => Ok(SqlType::BIGINT),
        "unix_timestamp" => {
            takes(&[1])?;
            let microseconds =
                argument(0)? == SqlType::DateTime(Fraction::Microseconds);
            measured(microseconds.then(|| SqlType::decimal(16, 6)).flatten())
        }
        "uuid" => {
            takes(&[0])?;
            Ok(SqlType::VarChar(36))
        }
        "rand" | "pi" => {
            takes(&[0])?;
            Ok(SqlType::Double)
        }
        "date_add" | "date_sub" => {
            takes(&[2])?;
            let unit = read_interval_unit(call.arguments[1])
                .ok_or(WhyNot::ArgumentsNotMeasured)?;
            measured(shift_date_type(name, &argument(0)?, unit))
        }
        "timestampadd" => {
            takes(&[3])?;
            let in_days = is_word(call.arguments[0], "day");
            let date = argument(2)?;
            let microseconds = date == SqlType::DateTime(Fraction::Microseconds);
            measured((in_days && microseconds).then_some(date))
        }
        "datediff" => {
            takes(&[2])?;
            Ok(SqlType::BIGINT)
        }
        "timestampdiff" => {
            takes(&[3])?;
            Ok(SqlType::BIGINT)
        }
        "year" | "month" | "day" | "hour" | "quarter" | "dayofweek" | "weekofyear" => {
            takes(&[1])?;
            let date_and_time = matches!(argument(0)?, SqlType::DateTime(_));
            measured(date_and_time.then_some(SqlType::BIGINT))
        }
        "from_unixtime" => {
            takes(&[1])?;
            let whole = matches!(argument(0)?, SqlType::Integer { .. });
            measured(whole.then_some(SqlType::DateTime(Fraction::Seconds)))
        }
        "to_date" => {
            takes(&[2])?;
            Ok(SqlType::Date)
        }
        "date_trunc" | "time_bucket" => {
            takes(&[2])?;
            let truncated = matches!(
                (name, argument(1)?),
                (_, SqlType::DateTime(Fraction::Microseconds))
                    | ("date_trunc", SqlType::Date)
            );
            measured(truncated.then_some(SqlType::DateTime(Fraction::Microseconds)))
        }
        "last_day" | "date" => {
            takes(&[1])?;
            let date_and_time = matches!(argument(0)?, SqlType::DateTime(_));
            measured(date_and_time.then_some(SqlType::Date))
        }
        "isnull" => {
            takes(&[1])?;
            Ok(SqlType::BIGINT)
        }
        "json_extract_string"
        | "json_extract_double"
        | "json_extract_bigint"
        | "json_extract_json" => {
            if count < 2 {
                return Err(WhyNot::ArgumentsNotMeasured);
            }
            Ok(match name {
                "json_extract_string" => SqlType::LongText,
                "json_extract_double" => SqlType::Double,
                "json_extract_bigint" => SqlType::BIGINT,
                _ => SqlType::Json,
            })
        }
        "to_json" => {
            takes(&[1])?;
            Ok(SqlType::Json)
        }
        _ => Err(WhyNot::NoRuleForFunction),
    }
}

/// The kinds `lag`, `lead`, `first_value`, `last_value` and `group_concat` were probed
/// with, each giving back its argument's type or `longtext`.
fn is_common_kind(sql_type: &SqlType) -> bool {
    matches!(
        sql_type,
        SqlType::Decimal { .. } | SqlType::VarChar(_) | SqlType::DateTime(_)
    )
}

/// What `case`, `coalesce`, `if`, `ifnull`, `nullif`, `greatest` and `least` give for
/// arguments of one type, each for the types it was probed with.
pub(crate) fn choose_common_type(name: &str, common: &SqlType) -> Option<SqlType> {
    let integer = match common {
        SqlType::Integer { size, sign } => Some((*size, *sign)),
        _ => None,
    };
    let widened_signed = matches!(
        integer,
        Some((
            IntegerSize::Small | IntegerSize::Int | IntegerSize::Big,
            Sign::Signed
        ))
    );
    let int_unsigned = integer == Some((IntegerSize::Int, Sign::Unsigned));
    let bigint_unsigned = SqlType::Integer {
        size: IntegerSize::Big,
        sign: Sign::Unsigned,
    };
    let answer = match (name, common) {
        (_, SqlType::Decimal { .. }) => common.clone(),
        ("nullif", SqlType::VarChar(length) | SqlType::Char(length)) => {
            SqlType::VarChar(4 * length)
        }
        ("nullif", _) if widened_signed => SqlType::BIGINT,
        ("nullif", _) if int_unsigned => bigint_unsigned,
        ("nullif", _) => return None,
        ("least", SqlType::VarChar(_) | SqlType::DateTime(Fraction::Microseconds)) => {
            common.clone()
        }
        ("least", _) => return None,
        ("coalesce", SqlType::VarChar(_) | SqlType::DateTime(_)) => return None,
        (
            _,
            SqlType::VarChar(_)
            | SqlType::DateTime(Fraction::Microseconds)
            | SqlType::Date,
        ) => common.clone(),
        (_, SqlType::Char(length)) => SqlType::VarChar(*length),
        ("coalesce", SqlType::Float | SqlType::Double) => SqlType::Double,
        ("coalesce", _) if integer == Some((IntegerSize::Tiny, Sign::Signed)) => {
            SqlType::BIGINT
        }
        ("coalesce", _) if integer == Some((IntegerSize::Big, Sign::Unsigned)) => {
            common.clone()
        }
        _ if widened_signed => SqlType::BIGINT,
        ("greatest", _) if int_unsigned => SqlType::BIGINT,
        _ if int_unsigned => bigint_unsigned,
        _ => return None,
    };
    Some(answer)
}

fn same_type(left: SqlType, right: SqlType) -> Result<SqlType, WhyNot> {
    match left == right {
        true => Ok(left),
        false => Err(WhyNot::ArgumentsNotMeasured),
    }
}

/// Digits each integer holds, for `sum` and `avg`, which were probed with all of these.
fn count_integer_digits(sql_type: &SqlType) -> Option<u32> {
    match sql_type {
        SqlType::Integer { size, sign } => match (size, sign) {
            (IntegerSize::Tiny, Sign::Signed) => Some(3),
            (IntegerSize::Small, Sign::Signed) => Some(5),
            (IntegerSize::Int, _) => Some(10),
            (IntegerSize::Big, Sign::Signed) => Some(19),
            (IntegerSize::Big, Sign::Unsigned) => Some(20),
            _ => None,
        },
        _ => None,
    }
}

fn is_approximate(sql_type: &SqlType) -> bool {
    matches!(sql_type, SqlType::Float | SqlType::Double)
}

/// `tinyint`, `int` and `bigint` become `bigint`; `bigint unsigned` stays. The integers
/// `abs`, `round`, `floor`, `ceil`, `stddev` and `variance` were probed with.
fn widen_integer(sql_type: &SqlType) -> Option<SqlType> {
    let SqlType::Integer { size, sign } = sql_type else {
        return None;
    };
    match (size, sign) {
        (IntegerSize::Tiny | IntegerSize::Int | IntegerSize::Big, Sign::Signed) => {
            Some(SqlType::BIGINT)
        }
        (IntegerSize::Big, Sign::Unsigned) => Some(sql_type.clone()),
        _ => None,
    }
}

/// What `abs` and `round` do: a decimal stays, an integer widens, float becomes double.
fn keep_or_widen(sql_type: SqlType) -> Option<SqlType> {
    match sql_type {
        SqlType::Decimal { .. } => Some(sql_type),
        SqlType::Float | SqlType::Double => Some(SqlType::Double),
        other => widen_integer(&other),
    }
}

fn sum_type(sql_type: &SqlType) -> Option<SqlType> {
    match sql_type {
        SqlType::Decimal { precision, scale } => {
            SqlType::decimal((precision + SUM_DIGITS).min(65), *scale)
        }
        SqlType::Float | SqlType::Double => Some(SqlType::Double),
        other => SqlType::decimal(count_integer_digits(other)? + SUM_DIGITS, 0),
    }
}

/// Past the probed sizes the cap is not known, so nothing is answered there.
fn average_type(sql_type: &SqlType) -> Option<SqlType> {
    match sql_type {
        SqlType::Decimal { precision, scale } => {
            SqlType::decimal(precision + DIVISION_DIGITS, scale + DIVISION_DIGITS)
        }
        SqlType::Float | SqlType::Double => Some(SqlType::Double),
        other => SqlType::decimal(
            count_integer_digits(other)? + DIVISION_DIGITS,
            DIVISION_DIGITS,
        ),
    }
}

/// `round` and `truncate` of a decimal to `digits` after the point: while digits are
/// dropped, one is kept for the carry. Probed up to one digit more than the decimal has.
fn round_decimal(precision: u32, scale: u32, digits: u32) -> Option<SqlType> {
    if digits > scale + 1 {
        return None;
    }
    match digits.cmp(&scale) {
        std::cmp::Ordering::Less => {
            SqlType::decimal(precision - scale + 1 + digits, digits)
        }
        std::cmp::Ordering::Equal => SqlType::decimal(precision, scale),
        std::cmp::Ordering::Greater => {
            SqlType::decimal(precision + digits - scale, digits)
        }
    }
}

/// `floor` and `ceil`. A decimal with up to 16 digits before the point gives `bigint`,
/// one with 18 to 28 a decimal two digits longer; 17 and past 28 were not answered alike.
fn round_to_whole(sql_type: &SqlType) -> Option<SqlType> {
    match sql_type {
        SqlType::Decimal { precision, scale } => match precision - scale {
            0..=16 => Some(SqlType::BIGINT),
            whole @ 18..=28 => SqlType::decimal(whole + 2, 0),
            _ => None,
        },
        SqlType::Float | SqlType::Double => Some(SqlType::Double),
        SqlType::Integer {
            size: IntegerSize::Big,
            ..
        } => {
            widen_integer(sql_type)?;
            SqlType::decimal(21, 0)
        }
        other => widen_integer(other),
    }
}

fn count_characters(sql_type: &SqlType) -> Option<u32> {
    match sql_type {
        SqlType::Char(length) | SqlType::VarChar(length) => Some(*length),
        _ => None,
    }
}

/// The characters a value takes as text, for the types probed in `concat` and
/// `cast(x as char)`: an `int` 11, a decimal its digits, sign and point.
pub(crate) fn count_text_length(sql_type: &SqlType) -> Option<u32> {
    match sql_type {
        SqlType::Char(length) | SqlType::VarChar(length) => Some(*length),
        SqlType::Integer {
            size: IntegerSize::Int,
            sign: Sign::Signed,
        } => Some(11),
        SqlType::Decimal { precision, scale } => {
            Some(precision + 1 + u32::from(*scale > 0))
        }
        _ => None,
    }
}

/// Texts and numbers give a `varchar` of all their lengths added; with a `longtext` among
/// them (a string literal is one) the result is `longtext`. Probed with one to seven
/// arguments.
fn concat_type(arguments: &[SqlType]) -> Option<SqlType> {
    let probed = |argument: &SqlType| {
        *argument == SqlType::LongText || count_text_length(argument).is_some()
    };
    if !arguments.iter().all(probed) {
        return None;
    }
    if arguments.contains(&SqlType::LongText) {
        return Some(SqlType::LongText);
    }
    let length: u32 = arguments.iter().filter_map(count_text_length).sum();
    (length <= LONGEST_CONCAT).then_some(SqlType::VarChar(length))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntervalUnit {
    Day,
    Month,
    Hour,
}

fn shift_date_type(name: &str, date: &SqlType, unit: IntervalUnit) -> Option<SqlType> {
    let microseconds = SqlType::DateTime(Fraction::Microseconds);
    match (name, date, unit) {
        ("date_add", SqlType::Date, IntervalUnit::Day | IntervalUnit::Month) => {
            Some(SqlType::Date)
        }
        ("date_add", SqlType::Date, IntervalUnit::Hour) => Some(microseconds),
        ("date_sub", SqlType::Date, IntervalUnit::Day) => Some(SqlType::Date),
        (_, SqlType::DateTime(Fraction::Microseconds), IntervalUnit::Day) => {
            Some(microseconds)
        }
        _ => None,
    }
}

fn read_interval_unit(argument: Argument) -> Option<IntervalUnit> {
    let Argument::Expr(Expr::Interval(interval)) = argument else {
        return None;
    };
    if interval.last_field.is_some() {
        return None;
    }
    match interval.leading_field {
        Some(DateTimeField::Day) => Some(IntervalUnit::Day),
        Some(DateTimeField::Month) => Some(IntervalUnit::Month),
        Some(DateTimeField::Hour) => Some(IntervalUnit::Hour),
        _ => None,
    }
}

fn is_word(argument: Argument, word: &str) -> bool {
    match argument {
        Argument::Expr(Expr::Identifier(ident)) => {
            ident.value.eq_ignore_ascii_case(word)
        }
        _ => false,
    }
}

/// A whole number written as such: `6` in `now(6)`.
fn read_whole_literal(argument: Option<&Argument>) -> Option<u32> {
    let Some(Argument::Expr(Expr::Value(value))) = argument else {
        return None;
    };
    match &value.value {
        Value::Number(digits, _) => digits.parse().ok(),
        _ => None,
    }
}
