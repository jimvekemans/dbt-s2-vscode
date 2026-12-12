//! The house forms of the steps that rewrite an expression: `case-over-if`,
//! `case-over-decode` and the fixes of the rules to decide. Each form writes the rule's two
//! spellings one way, so that a step is proven when the compiled SQL before and after is
//! one tree in it; a swapped branch, a lost argument or another condition is not.

use s2_sql::sqlparser::ast::helpers::attached_token::AttachedToken;
use s2_sql::sqlparser::ast::{
    BinaryOperator, CaseWhen, CastKind, DataType, Expr, Function, FunctionArg,
    FunctionArgExpr, FunctionArgumentClause, FunctionArguments, Ident, Join,
    JoinConstraint, JoinOperator, NamedWindowExpr, ObjectNamePart, OrderBy,
    OrderByExpr, OrderByKind, OrderBySort, Select, TableFactor, Value, WindowType,
};
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::parser::Parser;
use s2_sql::sqlparser::tokenizer::Token;

use super::StyleRule;
use super::casts::find_operator_type;
use super::decide::find_regrouping_join;
use super::house::{plain_name, rename, unwrap_parentheses};
use super::structure::is_literal_other_than_null;

/// The most operands of a `concat` or columns of a `using` that a house form folds into
/// a chain: the tree of a chain is as deep as the list is long, and what compares,
/// copies and drops it recurses as deep.
pub(crate) const LONGEST_FOLD: usize = 200;

/// Why a place that a longer fold would prove is left.
pub(crate) const TOO_LONG: &str =
    "the expression is too long for dbt S2 to prove the change";

/// The rules whose steps are proven on the tree before their columns are.
pub(crate) fn has_a_house_form(rule: StyleRule) -> bool {
    matches!(
        rule,
        StyleRule::CaseOverIf
            | StyleRule::CaseOverDecode
            | StyleRule::LengthBytes
            | StyleRule::PipesConcat
            | StyleRule::CastFunction
            | StyleRule::CommaJoin
            | StyleRule::JoinUsing
            | StyleRule::IsNullOperator
    )
}

pub(super) fn put_expression_in_form(rule: StyleRule, expr: &mut Expr) {
    match rule {
        StyleRule::RedundantElseNull => put_else_null_in_form(expr),
        StyleRule::OrderDirection => put_function_order_in_form(expr),
        StyleRule::CountStar => put_count_in_form(expr),
        StyleRule::IsNullOperator => put_null_comparison_in_form(expr),
        StyleRule::CaseOverIf => put_if_in_form(expr),
        StyleRule::CaseOverDecode => put_decode_in_form(expr),
        StyleRule::LengthBytes => put_length_in_form(expr),
        StyleRule::PipesConcat => put_concat_in_form(expr),
        StyleRule::CastFunction => put_cast_in_form(expr),
        _ => {}
    }
}

pub(super) fn put_select_in_form(rule: StyleRule, select: &mut Select) {
    match rule {
        StyleRule::OrderDirection => {
            put_order_in_form(&mut select.sort_by);
            for window in &mut select.named_window {
                if let NamedWindowExpr::WindowSpec(spec) = &mut window.1 {
                    put_order_in_form(&mut spec.order_by);
                }
            }
        }
        StyleRule::CommaJoin => put_comma_join_in_form(select),
        StyleRule::JoinUsing => put_using_in_form(select),
        _ => {}
    }
}

/// `else null` of a `case` is no `else`: the two spellings of one `case`.
fn put_else_null_in_form(expr: &mut Expr) {
    let Expr::Case { else_result, .. } = expr else {
        return;
    };
    let is_null = matches!(
        else_result.as_deref(),
        Some(Expr::Value(value)) if matches!(value.value, Value::Null)
    );
    if is_null {
        *else_result = None;
    }
}

/// `asc` is the direction an order has without it.
pub(super) fn put_order_in_form(items: &mut [OrderByExpr]) {
    for item in items {
        if item.options.sort == Some(OrderBySort::Asc) {
            item.options.sort = None;
        }
    }
}

/// The `order by` of a query, in the same form.
pub(super) fn put_query_order_in_form(order_by: &mut Option<OrderBy>) {
    if let Some(OrderBy {
        kind: OrderByKind::Expressions(items),
        ..
    }) = order_by
    {
        put_order_in_form(items);
    }
}

/// The orders a call holds: its window, its `within group`, and the one in its
/// arguments (`group_concat(x order by y)`).
fn put_function_order_in_form(expr: &mut Expr) {
    let Expr::Function(function) = expr else {
        return;
    };
    put_order_in_form(&mut function.within_group);
    if let Some(WindowType::WindowSpec(spec)) = &mut function.over {
        put_order_in_form(&mut spec.order_by);
    }
    if let FunctionArguments::List(list) = &mut function.args {
        for clause in &mut list.clauses {
            if let FunctionArgumentClause::OrderBy(items) = clause {
                put_order_in_form(items);
            }
        }
    }
}

/// `count(1)` is `count(*)`: a row counted either way.
fn put_count_in_form(expr: &mut Expr) {
    let Expr::Function(function) = expr else {
        return;
    };
    if plain_name(&function.name).as_deref() != Some("count") {
        return;
    }
    let FunctionArguments::List(list) = &mut function.args else {
        return;
    };
    if list.duplicate_treatment.is_some() || list.args.len() != 1 {
        return;
    }
    let is_one = matches!(
        &list.args[0],
        FunctionArg::Unnamed(FunctionArgExpr::Expr(value)) if value.to_string() == "1"
    );
    if is_one {
        list.args[0] = FunctionArg::Unnamed(FunctionArgExpr::Wildcard);
    }
}

/// `x = null` as `x is null`, and `x != null` as `x is not null`, the fix of
/// `is-null-operator`.
fn put_null_comparison_in_form(expr: &mut Expr) {
    let Expr::BinaryOp { left, op, right } = expr else {
        return;
    };
    let compares_to_null = matches!(
        right.as_ref(),
        Expr::Value(value) if matches!(value.value, Value::Null)
    );
    let is_null = match (compares_to_null, &*op) {
        (true, BinaryOperator::Eq) => true,
        (true, BinaryOperator::NotEq) => false,
        _ => return,
    };
    let operand = Box::new(std::mem::replace(
        left.as_mut(),
        Expr::Wildcard(AttachedToken::empty()),
    ));
    *expr = match is_null {
        true => Expr::IsNull(operand),
        false => Expr::IsNotNull(operand),
    };
}

/// The arguments of a call that has nothing but arguments.
fn read_plain_arguments(function: &Function) -> Option<Vec<Expr>> {
    let plain = function.filter.is_none()
        && function.over.is_none()
        && function.null_treatment.is_none()
        && function.within_group.is_empty()
        && matches!(function.parameters, FunctionArguments::None);
    let FunctionArguments::List(list) = &function.args else {
        return None;
    };
    if !plain || !list.clauses.is_empty() || list.duplicate_treatment.is_some() {
        return None;
    }
    list.args
        .iter()
        .map(|argument| match argument {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(expr)) => Some(expr.clone()),
            _ => None,
        })
        .collect()
}

/// The arguments of a call of `name`.
fn read_call(expr: &Expr, name: &str) -> Option<Vec<Expr>> {
    let Expr::Function(function) = expr else {
        return None;
    };
    (plain_name(&function.name).as_deref() == Some(name))
        .then(|| read_plain_arguments(function))
        .flatten()
}

fn write_case(
    operand: Option<Expr>,
    pairs: Vec<(Expr, Expr)>,
    otherwise: Option<Expr>,
) -> Expr {
    Expr::Case {
        case_token: AttachedToken::empty(),
        end_token: AttachedToken::empty(),
        operand: operand.map(Box::new),
        conditions: pairs
            .into_iter()
            .map(|(condition, result)| CaseWhen { condition, result })
            .collect(),
        else_result: otherwise.map(Box::new),
    }
}

/// `if(c, a, b)` as `case when c then a else b end`.
fn put_if_in_form(expr: &mut Expr) {
    let Some([test, then, otherwise]) =
        read_call(expr, "if").and_then(|a| <[Expr; 3]>::try_from(a).ok())
    else {
        return;
    };
    *expr = write_case(None, vec![(test, then)], Some(otherwise));
}

/// `decode(x, s1, r1, …[, d])` as `case x when s1 then r1 … [else d] end`, when every
/// search value is a literal other than NULL (else the two differ on NULL).
fn put_decode_in_form(expr: &mut Expr) {
    let Some(arguments) = read_call(expr, "decode").filter(|a| a.len() >= 3) else {
        return;
    };
    let (value, rest) = arguments.split_first().expect("three arguments or more");
    let pairs = rest.chunks_exact(2);
    let default = pairs.remainder().first().cloned();
    let pairs: Vec<(Expr, Expr)> = pairs
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect();
    let literals = pairs
        .iter()
        .all(|(search, _)| is_literal_other_than_null(&search.to_string()));
    if literals {
        *expr = write_case(Some(value.clone()), pairs, default);
    }
}

/// `length(x)` as `char_length(x)`, the fix a project decided.
fn put_length_in_form(expr: &mut Expr) {
    if read_call(expr, "length").is_some_and(|arguments| arguments.len() == 1)
        && let Expr::Function(function) = expr
    {
        rename(&mut function.name, "char_length");
    }
}

/// `concat(a, b, c)` as `a || b || c`, which the parser reads as `(a || b) || c`; a call of
/// more than [`LONGEST_FOLD`] arguments stays as it is, on both sides of a proof.
fn put_concat_in_form(expr: &mut Expr) {
    let Some(arguments) =
        read_call(expr, "concat").filter(|a| a.len() >= 2 && a.len() <= LONGEST_FOLD)
    else {
        return;
    };
    let mut operands = arguments.into_iter();
    let first = operands.next().expect("two arguments or more");
    *expr = operands.fold(first, |left, right| Expr::BinaryOp {
        left: Box::new(left),
        op: BinaryOperator::StringConcat,
        right: Box::new(right),
    });
}

/// A cast and `convert` as `x :> t'`, `t'` the type the fix of `cast-function` writes;
/// a cast it has no fix for stays a cast. The parentheses around `x` group nothing.
fn put_cast_in_form(expr: &mut Expr) {
    match expr {
        Expr::Cast {
            kind: kind @ CastKind::Cast,
            expr: inner,
            data_type,
            ..
        } => {
            unwrap_parentheses(inner);
            if let Some(partner) = find_partner(data_type) {
                *data_type = partner;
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
            let (kind, data_type) = match find_partner(data_type) {
                Some(partner) => (CastKind::ColonGt, partner),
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

fn find_partner(data_type: &DataType) -> Option<DataType> {
    let written = find_operator_type(&data_type.to_string())?;
    let dialect = SingleStoreDialect {};
    let mut parser = Parser::new(&dialect).try_with_sql(&written).ok()?;
    let partner = parser.parse_data_type().ok()?;
    (parser.peek_token().token == Token::EOF).then_some(partner)
}

/// `from a, b` as `from a cross join b`.
fn put_comma_join_in_form(select: &mut Select) {
    if select.from.len() < 2 || find_regrouping_join(&select.from).is_some() {
        return;
    }
    let later = select.from.split_off(1);
    let first = &mut select.from[0];
    for table in later {
        first.joins.push(Join {
            relation: table.relation,
            global: false,
            join_operator: JoinOperator::CrossJoin(JoinConstraint::None),
            with_hints: Vec::new(),
        });
        first.joins.extend(table.joins);
    }
}

/// `a join b using (c, d)` as `… on a.c = b.c and a.d = b.d`, where the fix writes it:
/// the first join of a select that reads one `from`, each side named.
fn put_using_in_form(select: &mut Select) {
    let [from] = select.from.as_mut_slice() else {
        return;
    };
    let Some(left) = find_qualifier(&from.relation) else {
        return;
    };
    let Some(join) = from.joins.first_mut() else {
        return;
    };
    let Some(right) = find_qualifier(&join.relation) else {
        return;
    };
    let constraint = match &mut join.join_operator {
        JoinOperator::Join(constraint)
        | JoinOperator::Inner(constraint)
        | JoinOperator::Left(constraint)
        | JoinOperator::LeftOuter(constraint)
        | JoinOperator::Right(constraint)
        | JoinOperator::RightOuter(constraint)
        | JoinOperator::FullOuter(constraint) => constraint,
        _ => return,
    };
    let JoinConstraint::Using(columns) = constraint else {
        return;
    };
    if columns.len() > LONGEST_FOLD {
        return;
    }
    let equals: Option<Vec<Expr>> = columns
        .iter()
        .map(|column| {
            let ObjectNamePart::Identifier(column) = column.0.last()? else {
                return None;
            };
            let side = |name: &Ident| {
                Box::new(Expr::CompoundIdentifier(vec![name.clone(), column.clone()]))
            };
            Some(Expr::BinaryOp {
                left: side(&left),
                op: BinaryOperator::Eq,
                right: side(&right),
            })
        })
        .collect();
    let Some(condition) = equals.and_then(|equals| {
        equals.into_iter().reduce(|all, next| Expr::BinaryOp {
            left: Box::new(all),
            op: BinaryOperator::And,
            right: Box::new(next),
        })
    }) else {
        return;
    };
    *constraint = JoinConstraint::On(condition);
}

/// How a column is qualified by the table: its alias, or the last part of its name.
fn find_qualifier(factor: &TableFactor) -> Option<Ident> {
    match factor {
        TableFactor::Table {
            alias: Some(alias), ..
        }
        | TableFactor::Derived {
            alias: Some(alias), ..
        } => Some(alias.name.clone()),
        TableFactor::Table { name, .. } => match name.0.last()? {
            ObjectNamePart::Identifier(ident) => Some(ident.clone()),
            _ => None,
        },
        _ => None,
    }
}
