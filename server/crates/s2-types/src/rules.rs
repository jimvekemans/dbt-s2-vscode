//! What a function call returns, as far as the probes in `fixtures/result-types.json`
//! show it. A rule covers the argument types that were probed and nothing beyond.

use s2_sql::sqlparser::ast::{DateTimeField, Expr, Value};

use crate::infer::WhyNot;
use crate::types::{Fraction, IntegerSize, Sign, SqlType};

/// Digits `sum` adds to its argument's, up to the 65 a decimal holds.
const SUM_DIGITS: u32 = 22;
/// Digits `avg` and `/` add after the point (the default `div_precision_increment`).
pub(crate) const DIVISION_DIGITS: u32 = 4;
/// The longest `concat` result answered: below any point where text could change kind.
const LONGEST_CONCAT: u32 = 255;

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

/// Which form a rule was measured in; `None`: no rule for the name.
fn find_rule_window(name: &str) -> Option<Window> {
    let window = match name {
        "lag" | "lead" | "first_value" | "last_value" | "row_number" | "rank"
        | "dense_rank" | "ntile" | "percent_rank" => Window::Over,
        "sum"
        | "avg"
        | "stddev"
        | "variance"
        | "median"
        | "min"
        | "max"
        | "any_value"
        | "count"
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
        | "floor"
        | "ceil"
        | "length"
        | "char_length"
        | "concat"
        | "concat_ws"
        | "lower"
        | "upper"
        | "trim"
        | "replace"
        | "md5"
        | "sha1"
        | "sha2"
        | "to_char"
        | "now"
        | "current_timestamp"
        | "utc_timestamp"
        | "current_date"
        | "curdate"
        | "date_add"
        | "date_sub"
        | "datediff"
        | "timestampdiff"
        | "year"
        | "month"
        | "day"
        | "hour"
        | "quarter"
        | "dayofweek"
        | "weekofyear"
        | "unix_timestamp"
        | "from_unixtime"
        | "to_date"
        | "date_trunc"
        | "last_day"
        | "date"
        | "isnull"
        | "json_extract_string"
        | "json_extract_double"
        | "json_extract_bigint"
        | "json_extract_json"
        | "to_json" => Window::Plain,
        _ => return None,
    };
    Some(window)
}

pub(crate) fn apply_rule(
    name: &str,
    call: &Call,
    infer_argument: InferArgument,
) -> Result<SqlType, WhyNot> {
    let window = find_rule_window(name).ok_or(WhyNot::NoRuleForFunction)?;
    if call.window != window {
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
            let numeric = is_probed_number(&argument(0)?);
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
        "lag" | "lead" | "first_value" | "last_value" => {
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
        "coalesce" => {
            takes(&[2])?;
            let common = same_type(argument(0)?, argument(1)?)?;
            measured(match common {
                SqlType::Decimal { .. } => Some(common),
                SqlType::Float | SqlType::Double => Some(SqlType::Double),
                _ => widen_integer(&common),
            })
        }
        "ifnull" | "greatest" | "least" => {
            takes(&[2])?;
            let common = same_type(argument(0)?, argument(1)?)?;
            measured(is_common_kind(&common).then_some(common))
        }
        "if" => {
            takes(&[3])?;
            let common = same_type(argument(1)?, argument(2)?)?;
            measured(is_common_kind(&common).then_some(common))
        }
        "nullif" => {
            takes(&[2])?;
            let common = same_type(argument(0)?, argument(1)?)?;
            measured(matches!(common, SqlType::Decimal { .. }).then_some(common))
        }
        "abs" => {
            takes(&[1])?;
            measured(keep_or_widen(argument(0)?))
        }
        "round" => {
            takes(&[1])?;
            measured(match argument(0)? {
                SqlType::Decimal { precision, scale } => {
                    SqlType::decimal(precision - scale + u32::from(scale > 0), 0)
                }
                other => keep_or_widen(other),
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
            takes(&[2])?;
            measured(
                text_length(&argument(0)?)
                    .zip(text_length(&argument(1)?))
                    .map(|(left, right)| left + right)
                    .filter(|length| *length <= LONGEST_CONCAT)
                    .map(SqlType::VarChar),
            )
        }
        "concat_ws" => {
            takes(&[3])?;
            Ok(SqlType::LongText)
        }
        "lower" | "upper" => {
            takes(&[1])?;
            measured(text_length(&argument(0)?).map(SqlType::VarChar))
        }
        "trim" => {
            takes(&[1])?;
            measured(match argument(0)? {
                SqlType::VarChar(length) => Some(SqlType::VarChar(length)),
                _ => None,
            })
        }
        "replace" => {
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
        "now" | "current_timestamp" | "utc_timestamp" => {
            let microseconds =
                name != "utc_timestamp" && is_literal(call.arguments.first(), "6");
            match (count, microseconds) {
                (0, _) => Ok(SqlType::DateTime(Fraction::Seconds)),
                (1, true) => Ok(SqlType::DateTime(Fraction::Microseconds)),
                _ => Err(WhyNot::ArgumentsNotMeasured),
            }
        }
        "current_date" | "curdate" => {
            takes(&[0])?;
            Ok(SqlType::Date)
        }
        "date_add" | "date_sub" => {
            takes(&[2])?;
            if !is_interval_of_days(call.arguments[1]) {
                return Err(WhyNot::ArgumentsNotMeasured);
            }
            measured(match (name, argument(0)?) {
                ("date_add", SqlType::DateTime(fraction)) => {
                    Some(SqlType::DateTime(fraction))
                }
                (_, SqlType::Date) => Some(SqlType::Date),
                _ => None,
            })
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
            measured(
                matches!(argument(0)?, SqlType::DateTime(_)).then_some(SqlType::BIGINT),
            )
        }
        "unix_timestamp" => {
            takes(&[1])?;
            let microseconds =
                argument(0)? == SqlType::DateTime(Fraction::Microseconds);
            measured(microseconds.then(|| SqlType::decimal(16, 6)).flatten())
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
        "date_trunc" => {
            takes(&[2])?;
            measured(match argument(1)? {
                SqlType::DateTime(fraction) => Some(SqlType::DateTime(fraction)),
                _ => None,
            })
        }
        "last_day" | "date" => {
            takes(&[1])?;
            measured(
                matches!(argument(0)?, SqlType::DateTime(_)).then_some(SqlType::Date),
            )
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

/// The kinds `case`, `if`, `ifnull`, `greatest`, `least`, `lag` and the like were probed
/// with, each giving back its argument's type.
pub(crate) fn is_common_kind(sql_type: &SqlType) -> bool {
    matches!(
        sql_type,
        SqlType::Decimal { .. } | SqlType::VarChar(_) | SqlType::DateTime(_)
    )
}

fn same_type(left: SqlType, right: SqlType) -> Result<SqlType, WhyNot> {
    match left == right {
        true => Ok(left),
        false => Err(WhyNot::ArgumentsNotMeasured),
    }
}

/// The integers the numeric functions were probed with, and the digits each holds.
fn count_integer_digits(sql_type: &SqlType) -> Option<u32> {
    match sql_type {
        SqlType::Integer { size, sign } => match (size, sign) {
            (IntegerSize::Tiny, Sign::Signed) => Some(3),
            (IntegerSize::Int, Sign::Signed) => Some(10),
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

fn is_probed_number(sql_type: &SqlType) -> bool {
    matches!(sql_type, SqlType::Decimal { .. })
        || count_integer_digits(sql_type).is_some()
        || is_approximate(sql_type)
}

/// `tinyint`, `int` and `bigint` become `bigint`; `bigint unsigned` stays.
fn widen_integer(sql_type: &SqlType) -> Option<SqlType> {
    count_integer_digits(sql_type)?;
    match sql_type {
        SqlType::Integer {
            sign: Sign::Unsigned,
            ..
        } => Some(sql_type.clone()),
        _ => Some(SqlType::BIGINT),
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

/// `floor` and `ceil`. A decimal with up to 16 digits before the point gives `bigint`;
/// past that the probes show no single rule.
fn round_to_whole(sql_type: &SqlType) -> Option<SqlType> {
    const DIGITS_IN_BIGINT_ANSWER: u32 = 16;
    match sql_type {
        SqlType::Decimal { precision, scale } => {
            (precision - scale <= DIGITS_IN_BIGINT_ANSWER).then_some(SqlType::BIGINT)
        }
        SqlType::Float | SqlType::Double => Some(SqlType::Double),
        SqlType::Integer {
            size: IntegerSize::Big,
            ..
        } => {
            count_integer_digits(sql_type)?;
            SqlType::decimal(21, 0)
        }
        other => {
            count_integer_digits(other)?;
            Some(SqlType::BIGINT)
        }
    }
}

fn text_length(sql_type: &SqlType) -> Option<u32> {
    match sql_type {
        SqlType::Char(length) | SqlType::VarChar(length) => Some(*length),
        _ => None,
    }
}

fn is_literal(argument: Option<&Argument>, digits: &str) -> bool {
    let Some(Argument::Expr(Expr::Value(value))) = argument else {
        return false;
    };
    matches!(&value.value, Value::Number(number, _) if number == digits)
}

fn is_interval_of_days(argument: Argument) -> bool {
    let Argument::Expr(Expr::Interval(interval)) = argument else {
        return false;
    };
    interval.leading_field == Some(DateTimeField::Day) && interval.last_field.is_none()
}
