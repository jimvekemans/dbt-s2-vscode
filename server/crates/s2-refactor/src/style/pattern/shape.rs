//! The tree of a pattern, and how it is matched: a node of the pattern is its
//! expression with the direct sub-expressions taken out (its shell) and the shapes of
//! those. A target node matches when its shell is the pattern's shell and its
//! sub-expressions match the pattern's one by one; a variable matches any expression.
//! Parentheses and the case of names do not count, as for the SQL itself.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    CeilFloorKind, DateTimeField, Expr, Function, FunctionArg, FunctionArgExpr,
    FunctionArgumentList, FunctionArguments, Ident, ObjectName, ObjectNamePart,
    UnaryOperator, Value, VisitMut, VisitorMut,
};

use super::scan::{Scanned, VariableKind};
use crate::style::options::CaptureGuard;

/// How deep a pattern may nest, and how deep a target is matched.
pub(super) const MOST_DEPTH: usize = 64;

/// A stand-in for an expression that was taken out of a node.
fn hole() -> Expr {
    Expr::Identifier(Ident::new("__s2ph_hole"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Shape {
    Variable(usize),
    Node(Box<Node>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Node {
    /// The expression with its sub-expressions taken out, names in lower case.
    shell: Expr,
    /// For a call whose last argument is a variadic variable: the arguments before it.
    fixed_arguments: Option<usize>,
    /// The variadic variable of that last argument.
    tail: Option<usize>,
    kids: Vec<Shape>,
}

impl Node {
    pub fn is_a_plain_call(&self) -> bool {
        matches!(self.shell, Expr::Function(_))
    }
}

/// What each variable captured: one expression, or a list for a variadic variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bindings {
    slots: Vec<Option<Vec<Expr>>>,
}

impl Bindings {
    pub fn of(&self, variable: usize) -> Option<&[Expr]> {
        self.slots.get(variable)?.as_deref()
    }
}

/// The atom word an expression is, as the number of its placeholder.
pub(super) fn read_atom(expr: &Expr, scanned: &Scanned) -> Option<usize> {
    match expr {
        Expr::Identifier(ident) if ident.quote_style.is_none() => {
            scanned.read_atom(&ident.value)
        }
        _ => None,
    }
}

/// Why a pattern has no shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ShapeFault {
    TooDeep,
    /// A variable stands where only a name may stand.
    NotAnExpression(usize),
}

pub(super) fn build_shape(
    expr: &Expr,
    scanned: &Scanned,
    depth: usize,
) -> Result<Shape, ShapeFault> {
    if depth > MOST_DEPTH {
        return Err(ShapeFault::TooDeep);
    }
    if let Some(occurrence) = read_atom(expr, scanned) {
        return Ok(Shape::Variable(scanned.occurrences[occurrence]));
    }
    let (mut shell, fixed_arguments, tail) = cut_variadic_tail(expr, scanned);
    let kids = take_children(&mut shell);
    fold_names(&mut shell);
    if let Some(atom) = find_atom_in_a_name(&shell, scanned) {
        return Err(ShapeFault::NotAnExpression(atom));
    }
    let kids = kids
        .iter()
        .map(|kid| build_shape(kid, scanned, depth + 1))
        .collect::<Result<Vec<Shape>, ShapeFault>>()?;
    Ok(Shape::Node(Box::new(Node {
        shell,
        fixed_arguments,
        tail,
        kids,
    })))
}

/// The call without its last argument when that is a variadic variable.
fn cut_variadic_tail(
    expr: &Expr,
    scanned: &Scanned,
) -> (Expr, Option<usize>, Option<usize>) {
    let mut shell = expr.clone();
    if let Expr::Function(function) = &mut shell
        && let FunctionArguments::List(list) = &mut function.args
        && let Some(FunctionArg::Unnamed(FunctionArgExpr::Expr(last))) =
            list.args.last()
        && let Some(occurrence) = read_atom(last, scanned)
    {
        let variable = scanned.occurrences[occurrence];
        if scanned.variables[variable].kind == VariableKind::Variadic {
            list.args.pop();
            let fixed = list.args.len();
            return (shell, Some(fixed), Some(variable));
        }
    }
    (shell, None, None)
}

/// An atom word left in the shell stands in a name, where no expression may go.
pub(super) fn find_atom_in_a_name(shell: &Expr, scanned: &Scanned) -> Option<usize> {
    struct Finder<'s> {
        scanned: &'s Scanned,
        found: Option<usize>,
    }
    impl VisitorMut for Finder<'_> {
        type Break = ();
        fn pre_visit_ident(&mut self, ident: &mut Ident) -> ControlFlow<()> {
            if let Some(occurrence) = self.scanned.read_atom(&ident.value) {
                self.found = Some(self.scanned.occurrences[occurrence]);
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        }
    }
    let mut finder = Finder {
        scanned,
        found: None,
    };
    let _ = shell.clone().visit(&mut finder);
    finder.found
}

/// Takes each direct sub-expression out of `expr`, in the order of the tree.
pub(super) fn take_children(expr: &mut Expr) -> Vec<Expr> {
    struct Taker {
        depth: usize,
        taken: Vec<Expr>,
    }
    impl VisitorMut for Taker {
        type Break = ();
        fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
            self.depth += 1;
            if self.depth == 2 {
                self.taken.push(std::mem::replace(expr, hole()));
            }
            ControlFlow::Continue(())
        }
        fn post_visit_expr(&mut self, _expr: &mut Expr) -> ControlFlow<()> {
            self.depth -= 1;
            ControlFlow::Continue(())
        }
    }
    let mut taker = Taker {
        depth: 0,
        taken: Vec::new(),
    };
    let _ = expr.visit(&mut taker);
    taker.taken
}

/// A call that the parser reads as an expression of its own (`substr(a, 1, 2)`,
/// `trim(a)`, `ceil(a)`) as the plain call it is written as, so that a pattern for
/// `name(...)` finds it whatever the number of arguments. `None` for anything else,
/// and for the forms with words of their own (`substring(a from 1)`, `trim(both from a)`).
pub(super) fn read_as_call(expr: &Expr) -> Option<Expr> {
    let (name, arguments): (&str, Vec<Expr>) = match expr {
        Expr::Substring {
            expr,
            substring_from,
            substring_for,
            special,
            shorthand,
        } => {
            let one_argument = substring_from.is_none() && substring_for.is_none();
            if !(*special || one_argument)
                || (substring_from.is_none() && substring_for.is_some())
            {
                return None;
            }
            let name = if *shorthand { "substr" } else { "substring" };
            let arguments = std::iter::once(expr)
                .chain(substring_from)
                .chain(substring_for)
                .map(|argument| argument.as_ref().clone())
                .collect();
            (name, arguments)
        }
        Expr::Trim {
            trim_where: None,
            trim_what: None,
            expr,
            trim_characters,
        } => {
            let arguments = std::iter::once(expr.as_ref().clone())
                .chain(trim_characters.iter().flatten().cloned())
                .collect();
            ("trim", arguments)
        }
        Expr::Ceil { expr, field } => ("ceil", read_scale(expr, field)?),
        Expr::Floor { expr, field } => ("floor", read_scale(expr, field)?),
        _ => return None,
    };
    Some(call_of(name, arguments))
}

/// The arguments of `ceil(a)` and `ceil(a, scale)`; `ceil(a to day)` is no call.
fn read_scale(expr: &Expr, field: &CeilFloorKind) -> Option<Vec<Expr>> {
    match field {
        CeilFloorKind::DateTimeField(DateTimeField::NoDateTime) => {
            Some(vec![expr.clone()])
        }
        CeilFloorKind::Scale(scale) => {
            Some(vec![expr.clone(), Expr::Value(scale.clone())])
        }
        CeilFloorKind::DateTimeField(_) => None,
    }
}

fn call_of(name: &str, arguments: Vec<Expr>) -> Expr {
    Expr::Function(Function {
        name: ObjectName(vec![ObjectNamePart::Identifier(Ident::new(name))]),
        uses_odbc_syntax: false,
        parameters: FunctionArguments::None,
        args: FunctionArguments::List(FunctionArgumentList {
            duplicate_treatment: None,
            args: arguments
                .into_iter()
                .map(|argument| FunctionArg::Unnamed(FunctionArgExpr::Expr(argument)))
                .collect(),
            clauses: Vec::new(),
        }),
        filter: None,
        null_treatment: None,
        over: None,
        within_group: Vec::new(),
    })
}

/// Names in lower case, the way SingleStore reads a name that is not quoted.
pub(super) fn fold_names(expr: &mut Expr) {
    struct Folder;
    impl VisitorMut for Folder {
        type Break = ();
        fn pre_visit_ident(&mut self, ident: &mut Ident) -> ControlFlow<()> {
            if ident.quote_style.is_none() {
                ident.value = ident.value.to_lowercase();
            }
            ControlFlow::Continue(())
        }
    }
    let _ = expr.visit(&mut Folder);
}

/// Parentheses taken away (they only group), names folded: two expressions that read
/// the same are equal.
pub(super) fn put_in_plain_form(expr: &mut Expr) {
    struct Plain;
    impl VisitorMut for Plain {
        type Break = ();
        fn pre_visit_ident(&mut self, ident: &mut Ident) -> ControlFlow<()> {
            if ident.quote_style.is_none() {
                ident.value = ident.value.to_lowercase();
            }
            ControlFlow::Continue(())
        }
        fn post_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
            while let Expr::Nested(inner) = expr {
                let inner = std::mem::replace(inner.as_mut(), hole());
                *expr = inner;
            }
            ControlFlow::Continue(())
        }
    }
    let _ = expr.visit(&mut Plain);
}

pub(super) fn is_same_expression(first: &Expr, second: &Expr) -> bool {
    let (mut first, mut second) = (first.clone(), second.clone());
    put_in_plain_form(&mut first);
    put_in_plain_form(&mut second);
    first == second
}

pub(super) fn peel(mut expr: &Expr) -> &Expr {
    while let Expr::Nested(inner) = expr {
        expr = inner;
    }
    expr
}

/// Where a pattern stands, and what guards its variables.
pub(super) struct Matcher<'p> {
    pub shape: &'p Shape,
    pub variables: &'p [(VariableKind, Option<CaptureGuard>)],
}

impl Matcher<'_> {
    /// What the pattern captures at `target`, when it matches there. A parenthesis
    /// is no place of a match: the expression inside it is.
    pub fn match_at(&self, target: &Expr) -> Option<Bindings> {
        if matches!(target, Expr::Nested(_)) {
            return None;
        }
        let mut bindings = Bindings {
            slots: vec![None; self.variables.len()],
        };
        if !self.match_shape(self.shape, target, &mut bindings, 0) {
            return None;
        }
        let guarded =
            self.variables
                .iter()
                .enumerate()
                .all(
                    |(variable, (_, guard))| match (guard, bindings.of(variable)) {
                        (Some(guard), Some(captured)) => {
                            captured.iter().all(|expr| passes(*guard, expr))
                        }
                        _ => true,
                    },
                );
        guarded.then_some(bindings)
    }

    fn match_shape(
        &self,
        shape: &Shape,
        target: &Expr,
        bindings: &mut Bindings,
        depth: usize,
    ) -> bool {
        if depth > MOST_DEPTH {
            return false;
        }
        let target = peel(target);
        let node = match shape {
            Shape::Variable(variable) => {
                return self.bind(*variable, vec![target.clone()], bindings);
            }
            Shape::Node(node) => node,
        };
        // A call the parser has a node for is matched as the call it is written as.
        let viewed = read_as_call(target);
        let target = viewed.as_ref().unwrap_or(target);
        if is_too_cheap_to_match(shape, target) {
            return false;
        }
        let Some((mut shell, kids, tail)) = split_target(target, node.fixed_arguments)
        else {
            return false;
        };
        fold_names(&mut shell);
        if shell != node.shell || kids.len() != node.kids.len() {
            return false;
        }
        let kids_match = node
            .kids
            .iter()
            .zip(&kids)
            .all(|(shape, kid)| self.match_shape(shape, kid, bindings, depth + 1));
        if !kids_match {
            return false;
        }
        match node.tail {
            Some(variable) => self.bind(variable, tail, bindings),
            None => true,
        }
    }

    fn bind(&self, variable: usize, found: Vec<Expr>, bindings: &mut Bindings) -> bool {
        match self.variables[variable].0 {
            VariableKind::Anonymous => true,
            VariableKind::Variadic => {
                bindings.slots[variable] = Some(found);
                true
            }
            VariableKind::Named => match &bindings.slots[variable] {
                Some(before) => before
                    .first()
                    .zip(found.first())
                    .is_some_and(|(before, now)| is_same_expression(before, now)),
                None => {
                    bindings.slots[variable] = Some(found);
                    true
                }
            },
        }
    }
}

/// The cheap part of a mismatch, found before anything is cloned: another kind of
/// expression, another call, another operator.
fn is_too_cheap_to_match(shape: &Shape, target: &Expr) -> bool {
    let Shape::Node(node) = shape else {
        return false;
    };
    let (pattern, target) = (&node.shell, peel(target));
    if std::mem::discriminant(pattern) != std::mem::discriminant(target) {
        return true;
    }
    match (pattern, target) {
        (Expr::Function(wanted), Expr::Function(found)) => {
            last_name_of(&wanted.name.0) != last_name_of(&found.name.0)
        }
        (Expr::BinaryOp { op: wanted, .. }, Expr::BinaryOp { op: found, .. }) => {
            wanted != found
        }
        (Expr::UnaryOp { op: wanted, .. }, Expr::UnaryOp { op: found, .. }) => {
            wanted != found
        }
        _ => false,
    }
}

fn last_name_of(parts: &[ObjectNamePart]) -> Option<String> {
    match parts.last()? {
        ObjectNamePart::Identifier(ident) if ident.quote_style.is_none() => {
            Some(ident.value.to_lowercase())
        }
        ObjectNamePart::Identifier(ident) => Some(ident.value.clone()),
        ObjectNamePart::Function(_) => None,
    }
}

/// The target with the sub-expressions taken out, and those; for a call that a
/// pattern ends with a variadic variable, the arguments after the fixed ones apart.
fn split_target(
    target: &Expr,
    fixed_arguments: Option<usize>,
) -> Option<(Expr, Vec<Expr>, Vec<Expr>)> {
    let mut shell = target.clone();
    let mut tail = Vec::new();
    if let Some(fixed) = fixed_arguments {
        let Expr::Function(function) = &mut shell else {
            return None;
        };
        let FunctionArguments::List(list) = &mut function.args else {
            return None;
        };
        if list.args.len() < fixed {
            return None;
        }
        for argument in list.args.split_off(fixed) {
            let FunctionArg::Unnamed(FunctionArgExpr::Expr(expr)) = argument else {
                return None;
            };
            tail.push(expr);
        }
    }
    let kids = take_children(&mut shell);
    Some((shell, kids, tail))
}

fn passes(guard: CaptureGuard, expr: &Expr) -> bool {
    match guard {
        CaptureGuard::Literal => is_literal(expr),
        CaptureGuard::NonNullLiteral => is_literal(expr) && !is_null(expr),
        CaptureGuard::Identifier => {
            matches!(expr, Expr::Identifier(_) | Expr::CompoundIdentifier(_))
        }
        CaptureGuard::NotLiteral => !is_literal(expr),
    }
}

pub(super) fn is_literal(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::Value(_) | Expr::TypedString(_) => true,
        Expr::UnaryOp {
            op: UnaryOperator::Minus | UnaryOperator::Plus,
            expr,
        } => {
            matches!(peel(expr), Expr::Value(value) if matches!(value.value, Value::Number(..)))
        }
        _ => false,
    }
}

fn is_null(expr: &Expr) -> bool {
    matches!(peel(expr), Expr::Value(value) if matches!(value.value, Value::Null))
}

/// A name, a literal, a call, a `case`: nothing around it changes how it reads.
pub(super) fn is_single_term(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::Identifier(_)
        | Expr::CompoundIdentifier(_)
        | Expr::Function(_)
        | Expr::Substring { .. }
        | Expr::Trim { .. }
        | Expr::Ceil { .. }
        | Expr::Floor { .. }
        | Expr::Extract { .. }
        | Expr::Position { .. }
        | Expr::Case { .. }
        | Expr::Subquery(_)
        | Expr::Exists { .. }
        | Expr::Tuple(_)
        | Expr::Array(_)
        | Expr::Value(_) => true,
        Expr::Cast { kind, .. } => {
            matches!(kind, s2_sql::sqlparser::ast::CastKind::Cast)
        }
        _ => false,
    }
}

/// Whether the sub-expressions of the expression stand in operand places: another
/// operator may bind to them.
pub(super) fn has_operand_places(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::BinaryOp { .. }
            | Expr::UnaryOp { .. }
            | Expr::IsNull(_)
            | Expr::IsNotNull(_)
            | Expr::IsTrue(_)
            | Expr::IsNotTrue(_)
            | Expr::IsFalse(_)
            | Expr::IsNotFalse(_)
            | Expr::IsUnknown(_)
            | Expr::IsNotUnknown(_)
            | Expr::IsDistinctFrom(..)
            | Expr::IsNotDistinctFrom(..)
            | Expr::In { .. }
            | Expr::Between { .. }
            | Expr::Like { .. }
            | Expr::ILike { .. }
            | Expr::RLike { .. }
            | Expr::SimilarTo { .. }
            | Expr::Cast { .. }
            | Expr::Collate { .. }
            | Expr::AtTimeZone { .. }
            | Expr::JsonAccess { .. }
            | Expr::AnyOp { .. }
            | Expr::AllOp { .. }
            | Expr::CompoundFieldAccess { .. }
    )
}
