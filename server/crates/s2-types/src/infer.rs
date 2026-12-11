//! The static type of an expression: a column's own type, a cast's type, or what a
//! measured rule says; everything else is not known, with the reason.

use s2_sql::sqlparser::ast::{
    BinaryOperator, CaseWhen, CastKind, CeilFloorKind, DateTimeField,
    DuplicateTreatment, Expr, Function, FunctionArg, FunctionArgExpr,
    FunctionArguments, Ident, JsonKeyAccessKind, ObjectNamePart, UnaryOperator, Value,
};

use crate::rules::{self, Argument, Call, Duplicates, Window};
use crate::types::{IntegerSize, Sign, SqlType, read_column_type};

/// Implemented by the caller: what it knows of the columns in scope.
pub trait ColumnTypes {
    /// `None` when the column's type is not known. The name as written, qualified or not.
    fn find_column_type(&self, name: &[Ident]) -> Option<SqlType>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeAnswer {
    Known(SqlType),
    NotKnown(WhyNot),
}

/// For tests and logs; the user reads "Type not known offline."
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyNot {
    ColumnTypeNotKnown,
    /// An argument the rule needs has no known type.
    ArgumentNotKnown,
    NotAFunction,
    NoRuleForFunction,
    /// A rule exists, but not for these argument types or this many arguments.
    ArgumentsNotMeasured,
    /// The rule was measured with `over (…)` and the call has none, or the reverse.
    WindowNotMeasured,
    BranchesDiffer,
    CastTargetNotMeasured,
    LiteralNotMeasured,
    OperatorNotMeasured,
    ExpressionNotCovered,
}

pub fn infer_expression_type(
    expression: &Expr,
    columns: &dyn ColumnTypes,
) -> TypeAnswer {
    match infer(expression, columns) {
        Ok(sql_type) => TypeAnswer::Known(sql_type),
        Err(why) => TypeAnswer::NotKnown(why),
    }
}

pub(crate) fn infer(
    expression: &Expr,
    columns: &dyn ColumnTypes,
) -> Result<SqlType, WhyNot> {
    let infer_argument = |argument: &Expr| infer(argument, columns);
    match expression {
        Expr::Nested(inner) => infer(inner, columns),
        Expr::Identifier(name) => find_column(std::slice::from_ref(name), columns),
        Expr::CompoundIdentifier(parts) => find_column(parts, columns),
        Expr::Value(value) => infer_literal(&value.value),
        Expr::UnaryOp {
            op: UnaryOperator::Minus,
            expr,
        } => match expr.as_ref() {
            Expr::Value(value) => infer_literal(&value.value)
                .ok()
                .filter(|sql_type| *sql_type == SqlType::BIGINT)
                .ok_or(WhyNot::LiteralNotMeasured),
            _ => Err(WhyNot::OperatorNotMeasured),
        },
        Expr::Cast {
            kind,
            expr,
            data_type,
            ..
        } => infer_cast(kind, &data_type.to_string(), &infer_argument(expr)),
        // The engine refused the signs after anything but a column: `('{}' :> json)::a`.
        Expr::JsonKeyAccess { value, .. }
            if !matches!(
                value.as_ref(),
                Expr::Identifier(_) | Expr::CompoundIdentifier(_)
            ) =>
        {
            Err(WhyNot::ExpressionNotCovered)
        }
        Expr::JsonKeyAccess { value, kind, .. } => match infer_argument(value) {
            Ok(SqlType::Json) => Ok(match kind {
                JsonKeyAccessKind::Json => SqlType::Json,
                JsonKeyAccessKind::Text => SqlType::LongText,
                JsonKeyAccessKind::Double => SqlType::Double,
            }),
            Ok(_) => Err(WhyNot::ArgumentsNotMeasured),
            Err(_) => Err(WhyNot::ArgumentNotKnown),
        },
        Expr::Function(function) => infer_call(function, &infer_argument),
        Expr::Case {
            conditions,
            else_result,
            ..
        } => infer_case(conditions, else_result.as_deref(), &infer_argument),
        Expr::Floor { expr, field } => {
            infer_rounding("floor", expr, field, &infer_argument)
        }
        Expr::Ceil { expr, field } => {
            infer_rounding("ceil", expr, field, &infer_argument)
        }
        Expr::Trim {
            expr,
            trim_where: None,
            trim_what: None,
            trim_characters: None,
        } => {
            let call = Call::new(vec![Argument::Expr(expr)]);
            rules::apply_rule("trim", &call, &infer_argument)
        }
        Expr::BinaryOp { left, op, right } => {
            infer_arithmetic(op, &infer_argument(left), &infer_argument(right))
        }
        Expr::Substring {
            expr,
            substring_from: Some(from),
            substring_for,
            ..
        } => {
            let mut arguments = vec![Argument::Expr(expr), Argument::Expr(from)];
            arguments.extend(substring_for.as_deref().map(Argument::Expr));
            rules::apply_rule("substring", &Call::new(arguments), &infer_argument)
        }
        Expr::Substring { .. } | Expr::Trim { .. } => Err(WhyNot::NoRuleForFunction),
        _ => Err(WhyNot::ExpressionNotCovered),
    }
}

fn find_column(name: &[Ident], columns: &dyn ColumnTypes) -> Result<SqlType, WhyNot> {
    columns
        .find_column_type(name)
        .ok_or(WhyNot::ColumnTypeNotKnown)
}

/// `1` and `true` are `bigint`, `1e0` is `double`, `'a'` is `longtext`; `1.5` and `null`
/// were answered with no type SingleStore can spell.
fn infer_literal(value: &Value) -> Result<SqlType, WhyNot> {
    match value {
        Value::Number(digits, _) if digits.parse::<i64>().is_ok() => {
            Ok(SqlType::BIGINT)
        }
        Value::Number(digits, _) if digits.contains(['e', 'E']) => Ok(SqlType::Double),
        Value::SingleQuotedString(_) => Ok(SqlType::LongText),
        Value::Boolean(_) => Ok(SqlType::BIGINT),
        _ => Err(WhyNot::LiteralNotMeasured),
    }
}

/// `:>` and `!:>` give the type as written. `cast` was measured for a few targets:
/// `cast(x as char(10))` gives `varchar(10)`, `cast(x as char)` a `varchar` as long as
/// `x` written out; `double` and `json` are refused.
fn infer_cast(
    kind: &CastKind,
    written: &str,
    value: &Result<SqlType, WhyNot>,
) -> Result<SqlType, WhyNot> {
    let target = read_column_type(written);
    match (kind, target) {
        (CastKind::Cast, SqlType::Other(_)) => match written.to_lowercase().as_str() {
            "signed" => Ok(SqlType::BIGINT),
            "unsigned" => Ok(SqlType::Integer {
                size: IntegerSize::Big,
                sign: Sign::Unsigned,
            }),
            "char" => {
                let value = value.as_ref().map_err(|_| WhyNot::ArgumentNotKnown)?;
                rules::count_text_length(value)
                    .filter(|_| {
                        !matches!(value, SqlType::Char(_) | SqlType::VarChar(_))
                    })
                    .map(SqlType::VarChar)
                    .ok_or(WhyNot::ArgumentsNotMeasured)
            }
            _ => Err(WhyNot::CastTargetNotMeasured),
        },
        (_, SqlType::Other(_)) => Err(WhyNot::CastTargetNotMeasured),
        (CastKind::ColonGt | CastKind::BangColonGt, target) => Ok(target),
        (CastKind::Cast, SqlType::Char(length)) => Ok(SqlType::VarChar(length)),
        (
            CastKind::Cast,
            target @ (SqlType::Decimal { .. } | SqlType::Date | SqlType::DateTime(_)),
        ) => Ok(target),
        _ => Err(WhyNot::CastTargetNotMeasured),
    }
}

fn infer_call(
    function: &Function,
    infer_argument: &dyn Fn(&Expr) -> Result<SqlType, WhyNot>,
) -> Result<SqlType, WhyNot> {
    let [ObjectNamePart::Identifier(name)] = function.name.0.as_slice() else {
        return Err(WhyNot::NotAFunction);
    };
    let name = name.value.to_lowercase();
    if s2_functions::find_function(&name).is_none() {
        return Err(WhyNot::NotAFunction);
    }
    if function.filter.is_some()
        || function.null_treatment.is_some()
        || !function.within_group.is_empty()
        || !matches!(function.parameters, FunctionArguments::None)
    {
        return Err(WhyNot::ExpressionNotCovered);
    }
    let mut call = match &function.args {
        FunctionArguments::None => Call::new(Vec::new()),
        FunctionArguments::List(list) => {
            if !list.clauses.is_empty() {
                return Err(WhyNot::ArgumentsNotMeasured);
            }
            let arguments = list
                .args
                .iter()
                .map(|argument| match argument {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(expr)) => {
                        Ok(Argument::Expr(expr))
                    }
                    FunctionArg::Unnamed(FunctionArgExpr::Wildcard) => {
                        Ok(Argument::Star)
                    }
                    _ => Err(WhyNot::ExpressionNotCovered),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut call = Call::new(arguments);
            if list.duplicate_treatment == Some(DuplicateTreatment::Distinct) {
                call.duplicates = Duplicates::Removed;
            }
            call
        }
        FunctionArguments::Subquery(_) => return Err(WhyNot::ExpressionNotCovered),
    };
    if function.over.is_some() {
        call.window = Window::Over;
    }
    rules::apply_rule(name_for_rules(&name), &call, infer_argument)
}

/// A synonym by the name its rule has: the live matrix of `s2-live` showed that each
/// returns the same type and value as that name.
fn name_for_rules(name: &str) -> &str {
    match name {
        "nvl" => "ifnull",
        "lcase" => "lower",
        "ucase" => "upper",
        "character_length" => "char_length",
        other => other,
    }
}

/// Every branch, the `else` included, has the same type, of a kind the probes covered.
/// Without `else` the missing branch is NULL and adds no type.
fn infer_case(
    conditions: &[CaseWhen],
    else_result: Option<&Expr>,
    infer_argument: &dyn Fn(&Expr) -> Result<SqlType, WhyNot>,
) -> Result<SqlType, WhyNot> {
    let branch_types = conditions
        .iter()
        .map(|branch| &branch.result)
        .chain(else_result)
        .map(|result| infer_argument(result).map_err(|_| WhyNot::ArgumentNotKnown))
        .collect::<Result<Vec<SqlType>, WhyNot>>()?;
    let Some((first, others)) = branch_types.split_first() else {
        return Err(WhyNot::ExpressionNotCovered);
    };
    if others.iter().any(|other| other != first) {
        return Err(WhyNot::BranchesDiffer);
    }
    rules::choose_common_type("case", first).ok_or(WhyNot::ArgumentsNotMeasured)
}

fn infer_rounding(
    name: &str,
    expr: &Expr,
    field: &CeilFloorKind,
    infer_argument: &dyn Fn(&Expr) -> Result<SqlType, WhyNot>,
) -> Result<SqlType, WhyNot> {
    match field {
        CeilFloorKind::DateTimeField(DateTimeField::NoDateTime) => {
            let call = Call::new(vec![Argument::Expr(expr)]);
            rules::apply_rule(name, &call, infer_argument)
        }
        _ => Err(WhyNot::ArgumentsNotMeasured),
    }
}

/// Each operator was probed with a few pairs of types; only those pairs are answered. An
/// `int` beside a decimal counts as `decimal(10,0)`.
fn infer_arithmetic(
    operator: &BinaryOperator,
    left: &Result<SqlType, WhyNot>,
    right: &Result<SqlType, WhyNot>,
) -> Result<SqlType, WhyNot> {
    use BinaryOperator::{Divide, Minus, Modulo, Multiply, MyIntegerDivide, Plus};
    if !matches!(
        operator,
        Plus | Minus | Multiply | Divide | Modulo | MyIntegerDivide
    ) {
        return Err(WhyNot::OperatorNotMeasured);
    }
    let (Ok(left), Ok(right)) = (left, right) else {
        return Err(WhyNot::ArgumentNotKnown);
    };
    const INT: SqlType = SqlType::Integer {
        size: IntegerSize::Int,
        sign: Sign::Signed,
    };
    let both = |sql_type: &SqlType| left == sql_type && right == sql_type;
    let either = |one: &SqlType, other: &SqlType| {
        (left == one && right == other) || (left == other && right == one)
    };
    let is_decimal = |sql_type: &SqlType| matches!(sql_type, SqlType::Decimal { .. });
    let as_decimal = |sql_type: &SqlType| match sql_type {
        SqlType::Decimal { precision, scale } => Some((*precision, *scale)),
        _ if *sql_type == INT => Some((10, 0)),
        _ => None,
    };
    let decimal = |precision: u32, scale: u32| {
        SqlType::decimal(precision, scale).ok_or(WhyNot::ArgumentsNotMeasured)
    };
    match operator {
        Plus if both(&INT) || both(&SqlType::BIGINT) => return Ok(SqlType::BIGINT),
        Minus | Multiply | Modulo | MyIntegerDivide if both(&INT) => {
            return Ok(SqlType::BIGINT);
        }
        Plus if either(&SqlType::BIGINT, &SqlType::Double) => {
            return Ok(SqlType::Double);
        }
        Divide if both(&INT) => {
            return decimal(10 + rules::DIVISION_DIGITS, rules::DIVISION_DIGITS);
        }
        _ => {}
    }
    let probed = match operator {
        Plus | Multiply => is_decimal(left) || is_decimal(right),
        Minus => is_decimal(left) && is_decimal(right),
        Divide => is_decimal(left),
        _ => false,
    };
    let (Some((p1, s1)), Some((p2, s2)), true) =
        (as_decimal(left), as_decimal(right), probed)
    else {
        return Err(WhyNot::ArgumentsNotMeasured);
    };
    match operator {
        Plus | Minus => {
            let scale = s1.max(s2);
            decimal((p1 - s1).max(p2 - s2) + scale + 1, scale)
        }
        Multiply => decimal(p1 + p2, s1 + s2),
        _ => decimal(
            p1 + s2 + rules::DIVISION_DIGITS,
            s1 + rules::DIVISION_DIGITS,
        ),
    }
}
