//! Column references inside one expression, with their roles.

use std::collections::HashMap;
use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    Expr, Function, FunctionArg, FunctionArgExpr, FunctionArgumentClause,
    FunctionArguments, Ident, InTarget, NamedWindowDefinition, NamedWindowExpr, Query,
    Spanned, Visit, Visitor, WindowSpec, WindowType,
};

use s2_sql::sqlparser::tokenizer::Span;

use crate::query::Tracer;
use crate::scope::{ColumnMatch, Frame, Lineage, ScopeColumn};
use crate::shape::Subquery;
use crate::{
    ColumnInput, ColumnLookup, Confidence, InputRole, IssueKind, LookupOutcome,
    SymbolKind, SymbolTarget, Transform,
};

/// Named windows can refer to each other; this bounds a cycle.
const MAX_WINDOW_CHAIN: usize = 8;

/// Functions whose first argument is a bare unit word, as in `timestampdiff(second, ...)`.
const UNIT_FIRST_FUNCTIONS: &[&str] = &["timestampdiff", "timestampadd"];

pub(crate) const AGGREGATE_FUNCTIONS: &[&str] = &[
    "count",
    "sum",
    "avg",
    "min",
    "max",
    "group_concat",
    "any_value",
    "std",
    "stddev",
    "stddev_pop",
    "stddev_samp",
    "variance",
    "var_pop",
    "var_samp",
    "median",
    "approx_count_distinct",
    "approx_percentile",
    "percentile_cont",
    "percentile_disc",
    "json_agg",
    "bit_and",
    "bit_or",
    "bit_xor",
    "first",
    "last",
];

/// What names an expression can see.
pub(crate) struct ExprScope<'s> {
    pub frame: &'s Frame<'s>,
    /// Select aliases that win over input columns of the same name.
    pub aliases: &'s [ScopeColumn],
    /// Select aliases used only when no input column has the name.
    pub earlier_aliases: &'s [ScopeColumn],
    pub windows: &'s [NamedWindowDefinition],
}

impl<'s> ExprScope<'s> {
    pub fn of(frame: &'s Frame<'s>) -> ExprScope<'s> {
        ExprScope {
            frame,
            aliases: &[],
            earlier_aliases: &[],
            windows: &[],
        }
    }
}

#[derive(Default)]
pub(crate) struct ExprTrace {
    pub inputs: Vec<ColumnInput>,
    pub aggregated: bool,
    pub windowed: bool,
}

impl ExprTrace {
    /// A condition context makes every input a condition.
    pub fn add(&mut self, inputs: Vec<ColumnInput>, role: InputRole) {
        for mut input in inputs {
            input.role = input.role.max(role);
            self.inputs.push(input);
        }
    }

    pub fn transform(&self) -> Transform {
        match (self.windowed, self.aggregated, self.inputs.is_empty()) {
            (true, _, _) => Transform::Windowed,
            (false, true, _) => Transform::Aggregated,
            (false, false, true) => Transform::Constant,
            (false, false, false) => Transform::Computed,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubqueryOutputs {
    FeedTheValue,
    Ignore,
}

/// One input per column and role; the most certain path wins.
pub(crate) fn dedup_inputs(inputs: Vec<ColumnInput>) -> Vec<ColumnInput> {
    let mut kept: Vec<ColumnInput> = Vec::with_capacity(inputs.len());
    let mut positions = HashMap::new();
    for input in inputs {
        let key = (input.column.clone(), input.role);
        match positions.get(&key) {
            Some(&position) => {
                let existing: &mut ColumnInput = &mut kept[position];
                existing.confidence = existing.confidence.min(input.confidence);
            }
            None => {
                positions.insert(key, kept.len());
                kept.push(input);
            }
        }
    }
    kept
}

pub(crate) fn strip_nested(expr: &Expr) -> &Expr {
    match expr {
        Expr::Nested(inner) => strip_nested(inner),
        other => other,
    }
}

pub(crate) fn is_column_reference(expr: &Expr) -> bool {
    matches!(expr, Expr::Identifier(_) | Expr::CompoundIdentifier(_))
}

pub(crate) fn function_name(function: &Function) -> String {
    function
        .name
        .0
        .last()
        .and_then(|part| part.as_ident())
        .map(|ident| ident.value.to_lowercase())
        .unwrap_or_default()
}

/// `decode(x, s1, r1, …[, d])` compares `x` with each search value and returns a result:
/// `x` and the search values are conditions, as in `case x when s1 then r1 … end`.
fn is_decode_comparison(position: usize, arguments: usize) -> bool {
    let pairs = arguments.saturating_sub(1) / 2;
    pairs > 0 && (position == 0 || (position % 2 == 1 && position < 2 * pairs))
}

fn argument_expr(argument: &FunctionArg) -> Option<&Expr> {
    let argument = match argument {
        FunctionArg::Named { arg, .. } => arg,
        FunctionArg::ExprNamed { arg, .. } => arg,
        FunctionArg::Unnamed(arg) => arg,
    };
    match argument {
        FunctionArgExpr::Expr(expr) => Some(expr),
        _ => None,
    }
}

pub(crate) fn find_alias<'a>(
    aliases: &'a [ScopeColumn],
    name: &str,
) -> Option<&'a ScopeColumn> {
    aliases
        .iter()
        .find(|alias| alias.name.eq_ignore_ascii_case(name))
}

pub(crate) fn find_window<'w>(
    name: &Ident,
    windows: &'w [NamedWindowDefinition],
) -> Option<&'w WindowSpec> {
    let mut name = name;
    for _ in 0..MAX_WINDOW_CHAIN {
        let definition = windows
            .iter()
            .find(|definition| definition.0.value.eq_ignore_ascii_case(&name.value))?;
        match &definition.1 {
            NamedWindowExpr::WindowSpec(spec) => return Some(spec),
            NamedWindowExpr::NamedWindow(other) => name = other,
        }
    }
    None
}

impl Tracer<'_> {
    pub fn trace_expr(
        &mut self,
        expr: &Expr,
        role: InputRole,
        scope: &ExprScope,
        out: &mut ExprTrace,
    ) {
        use InputRole::Condition;
        match expr {
            Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
                let lineage = self.reference_column(expr, scope);
                out.add(lineage.inputs, role);
            }
            Expr::Value(_) | Expr::TypedString(_) => {}
            Expr::Nested(inner)
            | Expr::UnaryOp { expr: inner, .. }
            | Expr::Cast { expr: inner, .. }
            | Expr::Convert { expr: inner, .. }
            | Expr::JsonKeyAccess { value: inner, .. }
            | Expr::JsonAccess { value: inner, .. }
            | Expr::Collate { expr: inner, .. }
            | Expr::IsNull(inner)
            | Expr::IsNotNull(inner)
            | Expr::IsTrue(inner)
            | Expr::IsNotTrue(inner)
            | Expr::IsFalse(inner)
            | Expr::IsNotFalse(inner) => self.trace_expr(inner, role, scope, out),
            Expr::BinaryOp { left, right, .. }
            | Expr::IsDistinctFrom(left, right)
            | Expr::IsNotDistinctFrom(left, right)
            | Expr::Like {
                expr: left,
                pattern: right,
                ..
            }
            | Expr::ILike {
                expr: left,
                pattern: right,
                ..
            }
            | Expr::RLike {
                expr: left,
                pattern: right,
                ..
            } => {
                self.trace_expr(left, role, scope, out);
                self.trace_expr(right, role, scope, out);
            }
            Expr::Between {
                expr: tested,
                low,
                high,
                ..
            } => {
                for part in [tested, low, high] {
                    self.trace_expr(part, role, scope, out);
                }
            }
            Expr::Tuple(items) => {
                for item in items {
                    self.trace_expr(item, role, scope, out);
                }
            }
            Expr::In {
                expr: tested,
                target: InTarget::List(items),
                ..
            } => {
                self.trace_expr(tested, role, scope, out);
                for item in items {
                    self.trace_expr(item, role, scope, out);
                }
            }
            Expr::In {
                expr: tested,
                target: InTarget::Subquery(subquery),
                ..
            } => {
                self.trace_expr(tested, role, scope, out);
                let feed = SubqueryOutputs::FeedTheValue;
                self.trace_expr_subquery(subquery, role, scope, out, feed);
            }
            Expr::Case {
                operand,
                conditions,
                else_result,
                ..
            } => {
                if let Some(operand) = operand {
                    self.trace_expr(operand, Condition, scope, out);
                }
                for when in conditions {
                    self.trace_expr(&when.condition, Condition, scope, out);
                    self.trace_expr(&when.result, role, scope, out);
                }
                if let Some(else_result) = else_result {
                    self.trace_expr(else_result, role, scope, out);
                }
            }
            Expr::Function(function) => self.trace_function(function, role, scope, out),
            Expr::Subquery(subquery) => {
                let feed = SubqueryOutputs::FeedTheValue;
                self.trace_expr_subquery(subquery, role, scope, out, feed);
            }
            Expr::Exists { subquery, .. } => {
                let ignore = SubqueryOutputs::Ignore;
                self.trace_expr_subquery(subquery, Condition, scope, out, ignore);
            }
            other => self.trace_any_expr(other, role, scope, out),
        }
    }

    /// Columns of the subquery's result feed the value; its row dependencies become
    /// conditions of this expression.
    pub fn trace_expr_subquery(
        &mut self,
        subquery: &Query,
        role: InputRole,
        scope: &ExprScope,
        out: &mut ExprTrace,
        outputs: SubqueryOutputs,
    ) {
        let traced = self.trace_query(subquery, Some(scope.frame));
        self.shape.add_subquery(Subquery {
            block: traced.block,
            at: subquery.span(),
        });
        if outputs == SubqueryOutputs::FeedTheValue {
            for column in traced.columns {
                out.add(column.lineage.inputs, role);
            }
        }
        let conditions = traced
            .row_dependencies
            .into_iter()
            .map(|usage| ColumnInput {
                column: usage.column,
                role: InputRole::Condition,
                confidence: usage.confidence,
            })
            .collect();
        out.add(conditions, InputRole::Condition);
    }

    fn trace_function(
        &mut self,
        function: &Function,
        role: InputRole,
        scope: &ExprScope,
        out: &mut ExprTrace,
    ) {
        let name = function_name(function);
        match &function.over {
            Some(window) => {
                out.windowed = true;
                self.trace_window(window, scope, out);
            }
            None if AGGREGATE_FUNCTIONS.contains(&name.as_str()) => {
                out.aggregated = true
            }
            None => {}
        }
        match &function.args {
            FunctionArguments::List(list) => {
                let skips_unit = UNIT_FIRST_FUNCTIONS.contains(&name.as_str());
                let count = list.args.len();
                for (position, argument) in list.args.iter().enumerate() {
                    if position == 0 && skips_unit {
                        continue;
                    }
                    let is_if_condition =
                        position == 0 && (name == "if" || name == "iff");
                    let is_compared_by_decode =
                        name == "decode" && is_decode_comparison(position, count);
                    let argument_role = match is_if_condition || is_compared_by_decode {
                        true => InputRole::Condition,
                        false => role,
                    };
                    if let Some(expr) = argument_expr(argument) {
                        self.trace_expr(expr, argument_role, scope, out);
                    }
                }
                for clause in &list.clauses {
                    self.trace_argument_clause(clause, scope, out);
                }
            }
            FunctionArguments::Subquery(subquery) => {
                let feed = SubqueryOutputs::FeedTheValue;
                self.trace_expr_subquery(subquery, role, scope, out, feed);
            }
            FunctionArguments::None => {}
        }
        if let Some(filter) = &function.filter {
            self.trace_expr(filter, InputRole::Condition, scope, out);
        }
        for item in &function.within_group {
            self.trace_expr(&item.expr, InputRole::Condition, scope, out);
        }
    }

    fn trace_argument_clause(
        &mut self,
        clause: &FunctionArgumentClause,
        scope: &ExprScope,
        out: &mut ExprTrace,
    ) {
        match clause {
            FunctionArgumentClause::OrderBy(items) => {
                for item in items {
                    self.trace_expr(&item.expr, InputRole::Condition, scope, out);
                }
            }
            FunctionArgumentClause::Where(expr) => {
                self.trace_expr(expr, InputRole::Condition, scope, out);
            }
            _ => {}
        }
    }

    fn trace_window(
        &mut self,
        window: &WindowType,
        scope: &ExprScope,
        out: &mut ExprTrace,
    ) {
        let spec = match window {
            WindowType::WindowSpec(spec) => spec,
            WindowType::NamedWindow(name) => match find_window(name, scope.windows) {
                Some(spec) => spec,
                None => {
                    let message =
                        format!("window `{}` is not defined here", name.value);
                    self.add_issue(IssueKind::UnsupportedSyntax, message, name.span);
                    return;
                }
            },
        };
        self.trace_window_spec(spec, scope, out);
        let base = spec
            .window_name
            .as_ref()
            .and_then(|name| find_window(name, scope.windows));
        if let Some(base) = base {
            self.trace_window_spec(base, scope, out);
        }
    }

    fn trace_window_spec(
        &mut self,
        spec: &WindowSpec,
        scope: &ExprScope,
        out: &mut ExprTrace,
    ) {
        for expr in &spec.partition_by {
            self.trace_expr(expr, InputRole::Condition, scope, out);
        }
        for item in &spec.order_by {
            self.trace_expr(&item.expr, InputRole::Condition, scope, out);
        }
    }

    /// The long tail of expression kinds: every column inside counts with `role`.
    fn trace_any_expr(
        &mut self,
        expr: &Expr,
        role: InputRole,
        scope: &ExprScope,
        out: &mut ExprTrace,
    ) {
        let mut visitor = AnyExprVisitor {
            tracer: self,
            scope,
            out,
            role,
            query_depth: 0,
        };
        let _ = expr.visit(&mut visitor);
    }

    /// A bare or qualified column name; select aliases first when the scope has them.
    pub fn reference_column(&mut self, expr: &Expr, scope: &ExprScope) -> Lineage {
        let name = match expr {
            Expr::Identifier(ident) => Some(ident),
            Expr::CompoundIdentifier(parts) => parts.last(),
            _ => None,
        };
        if name.is_some_and(|name| self.is_probe(&name.value)) {
            self.capture(scope);
        }
        match expr {
            Expr::Identifier(ident) => self.reference_unqualified(ident, scope),
            Expr::CompoundIdentifier(parts) => match parts.as_slice() {
                [qualifier @ .., column] if (1..=2).contains(&qualifier.len()) => {
                    self.reference_qualified(qualifier, column, scope)
                }
                _ => {
                    let message =
                        format!("`{expr}`: column names have at most three parts");
                    let at = parts.first().map_or(Span::empty(), |part| part.span);
                    self.add_issue(IssueKind::UnsupportedSyntax, message, at);
                    Lineage::unknown()
                }
            },
            _ => Lineage::unknown(),
        }
    }

    fn reference_unqualified(&mut self, ident: &Ident, scope: &ExprScope) -> Lineage {
        let name = ident.value.as_str();
        if let Some(alias) = find_alias(scope.aliases, name) {
            return self.reference_alias(ident, alias);
        }
        let known = scope.frame.resolve_known_here(name);
        if known.is_none()
            && let Some(alias) = find_alias(scope.earlier_aliases, name)
        {
            return self.reference_alias(ident, alias);
        }
        let found = known
            .or_else(|| scope.frame.resolve_unqualified(name))
            .unwrap_or_else(|| {
                ColumnMatch::unresolved(format!(
                    "`{name}` is not a column of any relation in scope"
                ))
            });
        let lookup = match &found.issue {
            Some((IssueKind::UnknownColumn, _)) => {
                Some((LookupOutcome::Unknown, scope.frame.visible_relations()))
            }
            Some((IssueKind::AmbiguousColumn, _)) => {
                let holders = scope.frame.find_known_holders(name);
                (holders.len() > 1).then_some((LookupOutcome::Ambiguous, holders))
            }
            _ => None,
        };
        if let Some((outcome, inputs)) = lookup {
            self.column_lookups.push(ColumnLookup {
                name: name.to_string(),
                at: ident.span,
                qualifier: None,
                outcome,
                inputs: inputs.iter().map(|input| input.describe_input()).collect(),
            });
        }
        self.record_match(ident, found)
    }

    fn reference_alias(&mut self, ident: &Ident, alias: &ScopeColumn) -> Lineage {
        let targets = vec![alias.target.clone()];
        self.add_symbol(&ident.value, SymbolKind::ColumnAlias, ident.span, targets);
        alias.lineage.clone()
    }

    fn reference_qualified(
        &mut self,
        qualifier: &[Ident],
        column: &Ident,
        scope: &ExprScope,
    ) -> Lineage {
        let names: Vec<&str> =
            qualifier.iter().map(|part| part.value.as_str()).collect();
        let written = names.join(".");
        let found = match scope.frame.find_relation(&names) {
            Some(relation) => {
                let qualifier_at =
                    qualifier.last().map_or(Span::empty(), |part| part.span);
                let targets = vec![SymbolTarget::Definition(relation.defined_at)];
                self.add_symbol(
                    &written,
                    SymbolKind::TableAlias,
                    qualifier_at,
                    targets,
                );
                relation.column_match(&column.value).unwrap_or_else(|| {
                    self.column_lookups.push(ColumnLookup {
                        name: column.value.clone(),
                        at: column.span,
                        qualifier: Some(written.clone()),
                        outcome: LookupOutcome::Unknown,
                        inputs: vec![relation.describe_input()],
                    });
                    ColumnMatch::unresolved(format!(
                        "`{written}.{}` is not a column of {}",
                        column.value, relation.name
                    ))
                })
            }
            None => ColumnMatch::unresolved(format!(
                "no relation `{written}` in scope for `{written}.{}`",
                column.value
            )),
        };
        self.record_match(column, found)
    }

    fn record_match(&mut self, column: &Ident, found: ColumnMatch) -> Lineage {
        if let Some((kind, message)) = found.issue {
            self.add_issue(kind, message, column.span);
        }
        let unknown_reads = found
            .lineage
            .inputs
            .iter()
            .filter(|input| input.confidence == Confidence::ThroughUnknownColumns)
            .map(|input| input.column.clone());
        self.unknown_column_reads.extend(unknown_reads);
        self.add_symbol(
            &column.value,
            SymbolKind::Column,
            column.span,
            found.targets,
        );
        found.lineage
    }
}

/// Walks one expression; subqueries inside are traced as child scopes, not walked.
struct AnyExprVisitor<'t, 'c, 's> {
    tracer: &'t mut Tracer<'c>,
    scope: &'t ExprScope<'s>,
    out: &'t mut ExprTrace,
    role: InputRole,
    query_depth: usize,
}

impl Visitor for AnyExprVisitor<'_, '_, '_> {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if self.query_depth == 0 {
            let feed = SubqueryOutputs::FeedTheValue;
            self.tracer
                .trace_expr_subquery(query, self.role, self.scope, self.out, feed);
        }
        self.query_depth += 1;
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<()> {
        self.query_depth = self.query_depth.saturating_sub(1);
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if self.query_depth > 0 {
            return ControlFlow::Continue(());
        }
        match expr {
            Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
                let lineage = self.tracer.reference_column(expr, self.scope);
                self.out.add(lineage.inputs, self.role);
            }
            Expr::Function(function) if function.over.is_some() => {
                self.out.windowed = true
            }
            Expr::Function(function) => {
                let name = function_name(function);
                if AGGREGATE_FUNCTIONS.contains(&name.as_str()) {
                    self.out.aggregated = true;
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}
