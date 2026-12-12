//! The house form of a wording rule: its two spellings put on one tree. A rewrite is
//! proven when the SQL before and after parse to the same tree once both are put into
//! the form of that rule; the form is applied to the tree, never to text.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    CastKind, CharacterLength, DataType, ExactNumberInfo, Expr, FunctionArgumentList,
    FunctionArguments, Ident, Join, JoinOperator, ObjectName, ObjectNamePart, Query,
    Select, Statement, TableAlias, TableFactor, TypeModifier, VisitMut, VisitorMut,
};
use s2_sql::{ParsedSql, parse_statements};

use super::StyleRule;
use super::casts::LARGEST_CAST_CHAR;
use super::house_expressions::{
    put_expression_in_form, put_query_order_in_form, put_select_in_form,
};
use super::sql::Sql;

/// The statements of the SQL in the house form of the rule; `None` when the SQL does
/// not parse.
pub(crate) fn read_in_house_form(rule: StyleRule, sql: &str) -> Option<Vec<Statement>> {
    let ParsedSql {
        statements,
        problems,
        ..
    } = parse_statements(sql);
    if !problems.is_empty() {
        return None;
    }
    let mut trees: Vec<Statement> = statements
        .into_iter()
        .map(|parsed| parsed.statement)
        .collect();
    for tree in &mut trees {
        let _ = tree.visit(&mut HouseForm { rule });
    }
    Some(trees)
}

/// How two texts compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Likeness {
    Same,
    Differs,
    /// A text does not parse, or does not tokenize.
    Unreadable,
    /// The form of a text would be larger than the proof may write.
    TooLarge,
}

/// Whether the SQL before and after is one tree in the house form of `rule`.
pub(crate) fn compare_in_house_form(
    rule: StyleRule,
    before: &str,
    after: &str,
) -> Likeness {
    let (Some(before), Some(after)) = (
        read_in_house_form(rule, before),
        read_in_house_form(rule, after),
    ) else {
        return Likeness::Unreadable;
    };
    match before == after {
        true => Likeness::Same,
        false => Likeness::Differs,
    }
}

/// Whether the SQL before and after is the same apart from comments and layout.
pub(crate) fn compare_apart_from_comments(before: &str, after: &str) -> Likeness {
    let (Some(before), Some(after)) = (Sql::read(before), Sql::read(after)) else {
        return Likeness::Unreadable;
    };
    match before.significant_tokens() == after.significant_tokens() {
        true => Likeness::Same,
        false => Likeness::Differs,
    }
}

struct HouseForm {
    rule: StyleRule,
}

impl VisitorMut for HouseForm {
    type Break = ();

    fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
        match self.rule {
            StyleRule::CastOperator => put_cast_in_form(expr),
            StyleRule::Coalesce => put_coalesce_in_form(expr),
            StyleRule::FunctionNames => put_function_name_in_form(expr),
            StyleRule::TypeNames => put_type_name_in_form(expr),
            rule => put_expression_in_form(rule, expr),
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &mut Select) -> ControlFlow<()> {
        put_select_in_form(self.rule, select);
        for from in &mut select.from {
            put_joins_in_form(self.rule, &mut from.joins);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<()> {
        if self.rule == StyleRule::OrderDirection {
            put_query_order_in_form(&mut query.order_by);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &mut TableFactor) -> ControlFlow<()> {
        if let TableFactor::NestedJoin {
            table_with_joins, ..
        } = factor
        {
            put_joins_in_form(self.rule, &mut table_with_joins.joins);
        }
        if self.rule == StyleRule::AliasAs
            && let Some(Some(alias)) = alias_of(factor)
        {
            alias.explicit = true;
        }
        ControlFlow::Continue(())
    }
}

fn alias_of(factor: &mut TableFactor) -> Option<&mut Option<TableAlias>> {
    match factor {
        TableFactor::Table { alias, .. }
        | TableFactor::Derived { alias, .. }
        | TableFactor::TableFunction { alias, .. }
        | TableFactor::Function { alias, .. }
        | TableFactor::UNNEST { alias, .. }
        | TableFactor::NestedJoin { alias, .. } => Some(alias),
        _ => None,
    }
}

/// `join` as `inner join` (`join-type`), `left outer join` as `left join` and
/// `right outer join` as `right join` (`outer-join`).
fn put_joins_in_form(rule: StyleRule, joins: &mut [Join]) {
    for join in joins {
        let operator = &mut join.join_operator;
        match (rule, &*operator) {
            (StyleRule::JoinType, JoinOperator::Join(constraint)) => {
                *operator = JoinOperator::Inner(constraint.clone());
            }
            (StyleRule::OuterJoin, JoinOperator::LeftOuter(constraint)) => {
                *operator = JoinOperator::Left(constraint.clone());
            }
            (StyleRule::OuterJoin, JoinOperator::RightOuter(constraint)) => {
                *operator = JoinOperator::Right(constraint.clone());
            }
            _ => {}
        }
    }
}

/// `cast(x as t)`, `convert(x, t)` and `x :> t` where the live matrix says they are the
/// same thing (`date`, `datetime` and `time`; `char(n)` and `:> varchar(n)` for every
/// value but a float or a double, which the finder rules out by the value's offline
/// type); the parentheses around the `x` group nothing, so they are not part of the
/// form. Any other cast stays a cast, and so stays apart from the operator.
fn put_cast_in_form(expr: &mut Expr) {
    match expr {
        Expr::Cast {
            kind: kind @ CastKind::Cast,
            expr: inner,
            data_type,
            ..
        } => {
            unwrap_parentheses(inner);
            if let Some(varchar) = read_char_as_varchar(data_type) {
                *data_type = varchar;
                *kind = CastKind::ColonGt;
            } else if is_alike_after_the_operator(data_type) {
                *kind = CastKind::ColonGt;
            }
        }
        Expr::Cast {
            kind: CastKind::ColonGt,
            expr: inner,
            ..
        } => unwrap_parentheses(inner),
        Expr::Convert {
            is_try: false,
            expr: inner,
            data_type: Some(data_type),
            charset: None,
            target_before_value: false,
            styles,
        } if styles.is_empty() => {
            let mut value = inner.clone();
            unwrap_parentheses(&mut value);
            let (kind, data_type) = match read_char_as_varchar(data_type) {
                Some(varchar) => (CastKind::ColonGt, varchar),
                None if is_alike_after_the_operator(data_type) => {
                    (CastKind::ColonGt, data_type.clone())
                }
                None => (CastKind::Cast, data_type.clone()),
            };
            *expr = Expr::Cast {
                kind,
                expr: value,
                data_type,
                format: None,
            };
        }
        _ => {}
    }
}

/// `varchar(n)` for the `char(n)` of a cast, up to the length a cast takes.
fn read_char_as_varchar(data_type: &DataType) -> Option<DataType> {
    match data_type {
        DataType::Char(Some(CharacterLength::IntegerLength { length, unit: None }))
            if *length <= LARGEST_CAST_CHAR =>
        {
            Some(DataType::Varchar(Some(CharacterLength::IntegerLength {
                length: *length,
                unit: None,
            })))
        }
        _ => None,
    }
}

/// The types for which `cast(x as t)` returns what `x :> t` returns (the table of
/// `casts.rs`).
fn is_alike_after_the_operator(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Date | DataType::Datetime(_) | DataType::Time(..)
    )
}

pub(super) fn unwrap_parentheses(expr: &mut Box<Expr>) {
    while let Expr::Nested(inner) = expr.as_mut() {
        *expr = inner.clone();
    }
}

/// The one name of a call, in lower case.
pub(super) fn plain_name(name: &ObjectName) -> Option<String> {
    match name.0.as_slice() {
        [ObjectNamePart::Identifier(only)] if only.quote_style.is_none() => {
            Some(only.value.to_lowercase())
        }
        _ => None,
    }
}

pub(super) fn rename(name: &mut ObjectName, new: &str) {
    name.0 = vec![ObjectNamePart::Identifier(Ident::new(new))];
}

fn put_coalesce_in_form(expr: &mut Expr) {
    let Expr::Function(function) = expr else {
        return;
    };
    let has_two =
        matches!(&function.args, FunctionArguments::List(list) if list.args.len() == 2);
    let names_it = matches!(
        plain_name(&function.name).as_deref(),
        Some("nvl" | "ifnull" | "coalesce")
    );
    if has_two && names_it {
        rename(&mut function.name, "coalesce");
    }
}

fn put_function_name_in_form(expr: &mut Expr) {
    let Expr::Function(function) = expr else {
        return;
    };
    let Some(name) = plain_name(&function.name) else {
        return;
    };
    let new = match name.as_str() {
        "lcase" => "lower",
        "ucase" => "upper",
        "character_length" => "char_length",
        "now" => "current_timestamp",
        "curdate" => "current_date",
        "curtime" => "current_time",
        other => other,
    };
    let managed = [
        "lower",
        "upper",
        "char_length",
        "current_timestamp",
        "current_date",
        "current_time",
    ];
    if new != name || managed.contains(&new) {
        rename(&mut function.name, new);
    }
    let bare = matches!(new, "current_timestamp" | "current_date" | "current_time")
        && matches!(function.args, FunctionArguments::None);
    if bare {
        function.args = FunctionArguments::List(FunctionArgumentList {
            duplicate_treatment: None,
            args: Vec::new(),
            clauses: Vec::new(),
        });
    }
}

fn put_type_name_in_form(expr: &mut Expr) {
    match expr {
        Expr::Cast { data_type, .. } => put_type_in_form(data_type),
        Expr::Convert {
            data_type: Some(data_type),
            ..
        } => put_type_in_form(data_type),
        _ => {}
    }
}

fn put_type_in_form(data_type: &mut DataType) {
    match data_type {
        DataType::Dec(info) | DataType::Numeric(info) => {
            *data_type = DataType::Decimal(*info);
        }
        DataType::Real => *data_type = DataType::Double(ExactNumberInfo::None),
        DataType::Custom(name, modifiers)
            if plain_name(name).as_deref() == Some("fixed") =>
        {
            if let Some(info) = exact_number_info(modifiers) {
                *data_type = DataType::Decimal(info);
            }
        }
        _ => {}
    }
}

/// The precision and scale a `fixed(p, s)` carries.
fn exact_number_info(modifiers: &[TypeModifier]) -> Option<ExactNumberInfo> {
    let number = |modifier: &TypeModifier| match modifier {
        TypeModifier::Number(digits, _) => digits.parse::<i64>().ok(),
        _ => None,
    };
    match modifiers {
        [] => Some(ExactNumberInfo::None),
        [precision] => Some(ExactNumberInfo::Precision(
            number(precision)?.try_into().ok()?,
        )),
        [precision, scale] => Some(ExactNumberInfo::PrecisionAndScale(
            number(precision)?.try_into().ok()?,
            number(scale)?,
        )),
        _ => None,
    }
}
