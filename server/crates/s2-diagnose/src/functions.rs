//! A function SingleStore refuses in a query, and a call with a number of arguments the
//! function never takes. Only calls the catalogue measured are counted: every form the
//! parser reads differently is left alone.

use std::ops::ControlFlow;

use s2_functions::{
    CallCheck, check_call, describe_how_many, describe_refusal, find_function,
};
use s2_sql::sqlparser::ast::{
    Expr, Function, FunctionArg, FunctionArgExpr, FunctionArguments, Query, Visit,
    Visitor,
};
use s2_sql::{SqlText, TextSpan, locate_span};

use crate::{Problem, ProblemCode, World};

pub(crate) fn check_functions(
    text: &SqlText,
    query: &Query,
    world: &World,
) -> Vec<Problem> {
    let mut calls = Calls {
        text,
        world,
        problems: Vec::new(),
    };
    let _ = query.visit(&mut calls);
    calls.problems
}

struct Calls<'a> {
    text: &'a SqlText,
    world: &'a World<'a>,
    problems: Vec<Problem>,
}

impl Visitor for Calls<'_> {
    type Break = ();

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if let Expr::Function(call) = expr {
            self.check(call);
        }
        ControlFlow::Continue(())
    }
}

impl Calls<'_> {
    fn check(&mut self, call: &Function) {
        let [part] = call.name.0.as_slice() else {
            return;
        };
        let Some(name) = part.as_ident() else {
            return;
        };
        if name.quote_style.is_some() {
            return;
        }
        let Some(function) = find_function(&name.value) else {
            return;
        };
        let Some(at) = locate_span(self.text, name.span) else {
            return;
        };
        if self.world.is_produced(at) {
            return;
        }
        if let Some(message) = describe_refusal(function) {
            self.problems
                .push(problem(ProblemCode::UnsupportedFunction, at, message));
            return;
        }
        let Some(count) = count_plain_arguments(call) else {
            return;
        };
        let how_many = describe_how_many(function);
        let wrong = !matches!(check_call(function, count), CallCheck::Fits);
        if wrong && !how_many.is_empty() {
            let message = format!("`{}` takes {how_many}, not {count}.", function.name);
            self.problems
                .push(problem(ProblemCode::ArgumentCount, at, message));
        }
    }
}

pub(crate) fn problem(code: ProblemCode, at: TextSpan, message: String) -> Problem {
    Problem {
        code,
        severity: code.severity(),
        message,
        at,
        related: Vec::new(),
        fixes: Vec::new(),
    }
}

/// How many arguments a call has, when it is the plain `name(a, b, …)` the
/// measurement asked: no `distinct`, no clause inside the brackets (`separator`,
/// `order by`), no `within group` or `filter`, no named argument, no ODBC braces.
/// `count(*)` is one argument. `over (…)` is fine: the catalogue measured it.
fn count_plain_arguments(call: &Function) -> Option<usize> {
    if call.uses_odbc_syntax
        || !matches!(call.parameters, FunctionArguments::None)
        || !call.within_group.is_empty()
        || call.filter.is_some()
        || call.null_treatment.is_some()
    {
        return None;
    }
    let list = match &call.args {
        FunctionArguments::None => return Some(0),
        FunctionArguments::Subquery(_) => return None,
        FunctionArguments::List(list) => list,
    };
    if list.duplicate_treatment.is_some() || !list.clauses.is_empty() {
        return None;
    }
    let plain = list.args.iter().all(|argument| {
        matches!(
            argument,
            FunctionArg::Unnamed(FunctionArgExpr::Expr(_) | FunctionArgExpr::Wildcard)
        )
    });
    let wildcards = list
        .args
        .iter()
        .filter(|argument| {
            matches!(argument, FunctionArg::Unnamed(FunctionArgExpr::Wildcard))
        })
        .count();
    (plain && (wildcards == 0 || list.args.len() == 1)).then_some(list.args.len())
}
