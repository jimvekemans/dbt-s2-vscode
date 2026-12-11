//! Walks `Query → SetExpr → Select → TableFactor`, `from` before the select list.

use s2_catalog::{ColumnOrder, RelationKey, RelationSchema, standardize_relation_name};
use s2_sql::SqlText;
use s2_sql::sqlparser::ast::{
    Cte, Distinct, Expr, GroupByExpr, Ident, JoinConstraint, JoinOperator, ObjectName,
    OrderBy, OrderByKind, Query, Select, SelectItem, SelectItemQualifiedWildcardKind,
    SetExpr, SetOperator, Setting, Spanned, TableAlias, TableFactor, TableWithJoins,
    Value, With,
};
use s2_sql::sqlparser::tokenizer::Span;
use s2_types::WhyNot;

use crate::expr::{
    ExprScope, ExprTrace, dedup_inputs, find_window, is_column_reference, strip_nested,
};
use crate::naming::{SourceText, name_unaliased};
use crate::scope::{
    Frame, JoinSide, Lineage, MergedColumn, Relation, ScopeColumn, Sight, StarPart,
    UnknownColumns,
};
use crate::shape::{
    Block, BlockId, BlockInput, BlockOutput, ColumnRef, Condition, GroupKey, Grouping,
    InputSource, Join, JoinKind, OutputSource, SelectBlock, SetChain, ShapeBuilder,
    Window, gather_calls, locate_column, prepare_conditions, standardize_set_kind,
};
use crate::typing::{agree_on_type, infer_item_type};
use crate::visible::{MarkerScope, capture_marker_scope};
use crate::{
    BaseColumn, ColumnInput, ColumnLookup, ColumnUsage, InputRole, IssueKind, JoinPair,
    LineageContext, LineageIssue, ReadKind, RelationLookup, RelationRead, Symbol,
    SymbolKind, SymbolTarget, Transform, UsageRole,
};

/// A recursive CTE's lineage stops growing within a few passes; this bounds it.
const MAX_RECURSIVE_PASSES: usize = 10;

/// The result of one query or select, as the enclosing scope sees it.
#[derive(Debug, Clone)]
pub(crate) struct TracedQuery {
    pub columns: Vec<ScopeColumn>,
    pub unknown: Option<UnknownColumns>,
    pub order: ColumnOrder,
    pub row_dependencies: Vec<ColumnUsage>,
    pub block: BlockId,
}

impl TracedQuery {
    fn opaque(block: BlockId) -> TracedQuery {
        TracedQuery {
            columns: Vec::new(),
            unknown: Some(UnknownColumns::opaque()),
            order: ColumnOrder::Untrusted,
            row_dependencies: Vec::new(),
            block,
        }
    }
}

/// The query-level `order by`, and whether a `limit` makes it decide rows.
#[derive(Clone, Copy)]
struct Sorting<'q> {
    order_by: Option<&'q OrderBy>,
    limited: bool,
    /// The LIMIT or FETCH value.
    limit: Option<Span>,
}

impl Sorting<'_> {
    const NONE: Sorting<'static> = Sorting {
        order_by: None,
        limited: false,
        limit: None,
    };
}

fn locate_limit(query: &Query) -> Option<Span> {
    use s2_sql::sqlparser::ast::LimitClause;
    let limit = match &query.limit_clause {
        Some(LimitClause::LimitOffset { limit, .. }) => limit.as_ref(),
        Some(LimitClause::OffsetCommaLimit { limit, .. }) => Some(limit),
        None => None,
    };
    let fetch = query
        .fetch
        .as_ref()
        .and_then(|fetch| fetch.quantity.as_ref());
    limit.or(fetch).map(|expr| expr.span())
}

fn standardize_join_kind(operator: &JoinOperator) -> JoinKind {
    match operator {
        JoinOperator::Left(_) | JoinOperator::LeftOuter(_) => JoinKind::Left,
        JoinOperator::Right(_) | JoinOperator::RightOuter(_) => JoinKind::Right,
        JoinOperator::FullOuter(_) => JoinKind::Full,
        JoinOperator::OuterApply => JoinKind::Left,
        JoinOperator::CrossJoin(_) | JoinOperator::CrossApply => JoinKind::Cross,
        _ => JoinKind::Inner,
    }
}

/// The name a FROM item is known by: its alias, else the last part as written.
fn name_input(factor: &TableFactor, relation: &Relation) -> String {
    if let Some(alias) = factor_alias(factor) {
        return alias.name.value.clone();
    }
    match factor {
        TableFactor::Table { name, .. } => name
            .0
            .last()
            .and_then(|part| part.as_ident())
            .map_or_else(|| relation.name.clone(), |part| part.value.clone()),
        _ => relation.name.clone(),
    }
}

/// Plain column, else the expression; `outputs` and `sources` resolve ordinals and,
/// when no input has the name, aliases.
fn prepare_group_key(
    expr: &Expr,
    frame: &Frame,
    projection: &Projection,
    aliases: AliasUse,
) -> GroupKey {
    let output_source = |position: usize| match projection.sources.get(position) {
        Some(OutputSource::Copy(column)) => GroupKey::Column(column.clone()),
        _ => GroupKey::Expression(expr.span()),
    };
    if aliases == AliasUse::Allowed
        && let Some(position) = ordinal(expr)
        && position < projection.sources.len()
    {
        return output_source(position);
    }
    let core = strip_nested(expr);
    if let Some(column) = locate_column(core, frame) {
        return GroupKey::Column(column);
    }
    if aliases == AliasUse::Allowed
        && let Expr::Identifier(ident) = core
        && let Some(position) = projection
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(&ident.value))
    {
        return output_source(position);
    }
    GroupKey::Expression(expr.span())
}

/// GROUP BY may name a select item; PARTITION BY may not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AliasUse {
    Allowed,
    Refused,
}

/// Where `order by` items resolve names: a bare name and an expression differ.
#[derive(Clone, Copy)]
struct SortScopes<'s> {
    bare_name: &'s ExprScope<'s>,
    expression: &'s ExprScope<'s>,
}

struct Projection {
    columns: Vec<ScopeColumn>,
    /// What each of `columns` copies, if it copies one input column.
    sources: Vec<OutputSource>,
    outputs: Vec<BlockOutput>,
    /// Items named by an alias or a plain column reference, not by a star.
    named: Vec<ScopeColumn>,
    unknown: Option<UnknownColumns>,
    order: ColumnOrder,
}

/// Lengths of the accumulators, to undo a speculative pass.
struct Mark {
    symbols: usize,
    issues: usize,
    reads: usize,
    blocks: usize,
    column_lookups: usize,
    relation_lookups: usize,
    join_pairs: usize,
}

pub(crate) struct Tracer<'c> {
    context: &'c LineageContext<'c>,
    source: SourceText<'c>,
    pub symbols: Vec<Symbol>,
    pub issues: Vec<LineageIssue>,
    pub reads: Vec<RelationRead>,
    pub unknown_column_reads: Vec<BaseColumn>,
    pub shape: ShapeBuilder,
    pub column_lookups: Vec<ColumnLookup>,
    pub relation_lookups: Vec<RelationLookup>,
    pub join_pairs: Vec<JoinPair>,
    /// A name to watch for: where it is read, what is visible there is kept.
    probe: Option<&'c str>,
    pub captured: Option<MarkerScope>,
    /// For the next query traced: a derived table sees only its own inputs.
    next_sight: Sight,
}

/// End-to-end transform of a column that wraps `inner` in `outer`.
pub(crate) fn compose(
    outer: Transform,
    inner: &Lineage,
    output_name: &str,
) -> Transform {
    use Transform::*;
    let composed = match (outer, inner.transform) {
        (Copied, inner_transform) => inner_transform,
        (Renamed, Copied) => Renamed,
        (Renamed, inner_transform) => inner_transform,
        (Cast, Copied | Renamed | Cast) => Cast,
        (Cast, inner_transform) => inner_transform,
        (outer, _) => outer,
    };
    if !matches!(composed, Copied | Renamed) {
        return composed;
    }
    let values: Vec<&ColumnInput> = inner
        .inputs
        .iter()
        .filter(|input| input.role == InputRole::Value)
        .collect();
    match values.as_slice() {
        [single] if single.column.column.eq_ignore_ascii_case(output_name) => Copied,
        [_] => Renamed,
        _ => composed,
    }
}

fn rightmost_branch(body: &SetExpr) -> &SetExpr {
    match body {
        SetExpr::SetOperation { right, .. } => rightmost_branch(right),
        other => other,
    }
}

fn leftmost_branch(body: &SetExpr) -> &SetExpr {
    match body {
        SetExpr::SetOperation { left, .. } => leftmost_branch(left),
        other => other,
    }
}

fn ordinal(expr: &Expr) -> Option<usize> {
    match expr {
        Expr::Value(value) => match &value.value {
            Value::Number(number, _) => number.parse::<usize>().ok()?.checked_sub(1),
            _ => None,
        },
        _ => None,
    }
}

fn join_constraint(operator: &JoinOperator) -> Option<&JoinConstraint> {
    match operator {
        JoinOperator::Join(constraint)
        | JoinOperator::Inner(constraint)
        | JoinOperator::Left(constraint)
        | JoinOperator::LeftOuter(constraint)
        | JoinOperator::Right(constraint)
        | JoinOperator::RightOuter(constraint)
        | JoinOperator::FullOuter(constraint)
        | JoinOperator::CrossJoin(constraint)
        | JoinOperator::Semi(constraint)
        | JoinOperator::LeftSemi(constraint)
        | JoinOperator::RightSemi(constraint)
        | JoinOperator::Anti(constraint)
        | JoinOperator::LeftAnti(constraint)
        | JoinOperator::RightAnti(constraint)
        | JoinOperator::StraightJoin(constraint)
        | JoinOperator::AsOf { constraint, .. } => Some(constraint),
        _ => None,
    }
}

fn factor_alias(factor: &TableFactor) -> Option<&TableAlias> {
    match factor {
        TableFactor::Table { alias, .. }
        | TableFactor::Derived { alias, .. }
        | TableFactor::TableFunction { alias, .. }
        | TableFactor::Function { alias, .. }
        | TableFactor::UNNEST { alias, .. }
        | TableFactor::JsonTable { alias, .. }
        | TableFactor::OpenJsonTable { alias, .. }
        | TableFactor::NestedJoin { alias, .. }
        | TableFactor::Pivot { alias, .. }
        | TableFactor::Unpivot { alias, .. }
        | TableFactor::MatchRecognize { alias, .. }
        | TableFactor::XmlTable { alias, .. }
        | TableFactor::SemanticView { alias, .. } => alias.as_ref(),
        TableFactor::UnpivotExpr { .. } => None,
    }
}

fn to_usages(inputs: Vec<ColumnInput>, role: UsageRole, at: Span) -> Vec<ColumnUsage> {
    inputs
        .into_iter()
        .map(|input| ColumnUsage {
            column: input.column,
            role,
            confidence: input.confidence,
            at,
        })
        .collect()
}

/// Renames columns positionally from `name (a, b)`; the relation keeps its own row
/// dependencies.
fn relation_from_query(
    name: &str,
    traced: TracedQuery,
    alias: Option<&TableAlias>,
    defined_at: Span,
) -> Relation {
    let mut columns = traced.columns;
    let alias_columns = alias.map(|alias| alias.columns.as_slice()).unwrap_or(&[]);
    for (column, alias_column) in columns.iter_mut().zip(alias_columns) {
        column.name = alias_column.name.value.clone();
        column.lineage.transform =
            compose(Transform::Copied, &column.lineage, &column.name);
        column.target = SymbolTarget::Definition(alias_column.name.span);
    }
    Relation {
        name: name.to_string(),
        key: None,
        columns,
        unknown: traced.unknown,
        order: traced.order,
        defined_at,
        // Each place that reads the relation copies these: once per column and role.
        row_dependencies: crate::standardize_usages(traced.row_dependencies),
        source: InputSource::Block(traced.block),
    }
}

fn same_lineage(left: &Relation, right: &Relation) -> bool {
    let shape = |relation: &Relation| -> Vec<(String, Transform, Vec<String>)> {
        relation
            .columns
            .iter()
            .map(|column| {
                let mut inputs: Vec<String> = column
                    .lineage
                    .inputs
                    .iter()
                    .map(|input| format!("{:?}", input))
                    .collect();
                inputs.sort();
                (column.name.clone(), column.lineage.transform, inputs)
            })
            .collect()
    };
    shape(left) == shape(right) && left.unknown == right.unknown
}

/// Union of two open results: every left alternative pairs with every right one.
fn union_unknown(
    left: Option<UnknownColumns>,
    right: Option<UnknownColumns>,
) -> Option<UnknownColumns> {
    match (left, right) {
        (None, None) => None,
        (Some(only), None) | (None, Some(only)) => Some(only),
        (Some(left), Some(right)) => {
            let mut alternatives = Vec::new();
            for left_keys in &left.alternatives {
                for right_keys in &right.alternatives {
                    let mut keys = left_keys.clone();
                    keys.extend(right_keys.iter().cloned());
                    keys.dedup();
                    alternatives.push(keys);
                }
            }
            Some(UnknownColumns {
                alternatives,
                star_at: left.star_at,
            })
        }
    }
}

impl Projection {
    fn add_item(&mut self, column: ScopeColumn, expr: &Expr, at: Span, frame: &Frame) {
        let from = match locate_column(strip_nested(expr), frame) {
            Some(copied) => OutputSource::Copy(copied),
            None => OutputSource::Computed,
        };
        self.outputs.push(BlockOutput::Column {
            name: column.name.clone(),
            from: from.clone(),
            at,
        });
        self.sources.push(from);
        self.columns.push(column);
    }
}

/// One equality per USING column: the nearest left input that has it with the first
/// joined input that has it, as `merge_using` pairs them.
fn prepare_using_equalities(
    columns: &[Ident],
    left_count: usize,
    frame: &Frame,
) -> Vec<Condition> {
    let mut conditions = Vec::new();
    for column in columns {
        let name = column.value.as_str();
        let (left, right) = frame.relations.split_at(left_count);
        let supplies = |relation: &Relation| relation.column_match(name).is_some();
        let left_position = left
            .iter()
            .rposition(|relation| relation.find_column(name).is_some())
            .or_else(|| left.iter().rposition(supplies));
        let right_position = right
            .iter()
            .position(supplies)
            .map(|position| position + left_count);
        let (Some(left_input), Some(right_input)) = (left_position, right_position)
        else {
            continue;
        };
        let reference = |input| ColumnRef {
            input,
            column: name.to_lowercase(),
            at: column.span,
        };
        conditions.push(Condition::Equality {
            left: reference(left_input),
            right: reference(right_input),
            at: column.span,
        });
    }
    conditions
}

impl<'c> Tracer<'c> {
    pub fn new(context: &'c LineageContext<'c>, text: &'c SqlText) -> Tracer<'c> {
        Tracer {
            context,
            source: SourceText::new(text),
            symbols: Vec::new(),
            issues: Vec::new(),
            reads: Vec::new(),
            unknown_column_reads: Vec::new(),
            shape: ShapeBuilder::default(),
            column_lookups: Vec::new(),
            relation_lookups: Vec::new(),
            join_pairs: Vec::new(),
            probe: None,
            captured: None,
            next_sight: Sight::Outer,
        }
    }

    pub fn watch_for(mut self, probe: &'c str) -> Tracer<'c> {
        self.probe = Some(probe);
        self
    }

    pub fn is_probe(&self, name: &str) -> bool {
        self.probe
            .is_some_and(|probe| probe.eq_ignore_ascii_case(name))
    }

    pub fn capture(&mut self, scope: &ExprScope) {
        self.captured = Some(capture_marker_scope(scope));
    }

    pub fn add_issue(&mut self, kind: IssueKind, message: String, at: Span) {
        self.issues.push(LineageIssue { kind, message, at });
    }

    pub fn add_symbol(
        &mut self,
        name: &str,
        kind: SymbolKind,
        at: Span,
        targets: Vec<SymbolTarget>,
    ) {
        let name = name.to_string();
        self.symbols.push(Symbol {
            name,
            kind,
            at,
            targets,
        });
    }

    fn mark(&self) -> Mark {
        Mark {
            symbols: self.symbols.len(),
            issues: self.issues.len(),
            reads: self.reads.len(),
            blocks: self.shape.blocks.len(),
            column_lookups: self.column_lookups.len(),
            relation_lookups: self.relation_lookups.len(),
            join_pairs: self.join_pairs.len(),
        }
    }

    fn rollback(&mut self, mark: &Mark) {
        self.symbols.truncate(mark.symbols);
        self.issues.truncate(mark.issues);
        self.reads.truncate(mark.reads);
        self.shape.rollback(mark.blocks);
        self.column_lookups.truncate(mark.column_lookups);
        self.relation_lookups.truncate(mark.relation_lookups);
        self.join_pairs.truncate(mark.join_pairs);
    }

    fn trace_opaque(&mut self, at: Span) -> TracedQuery {
        TracedQuery::opaque(self.shape.add_opaque(at))
    }

    pub fn trace_query(
        &mut self,
        query: &Query,
        parent: Option<&Frame>,
    ) -> TracedQuery {
        let mut frame = Frame::child_of(parent);
        frame.sight = std::mem::replace(&mut self.next_sight, Sight::Outer);
        if let Some(with) = &query.with {
            self.trace_ctes(with, &mut frame);
        }
        let sorting = Sorting {
            order_by: query.order_by.as_ref(),
            limited: query.limit_clause.is_some() || query.fetch.is_some(),
            limit: locate_limit(query),
        };
        match query.body.as_ref() {
            SetExpr::Select(select) => self.trace_select(select, &frame, sorting),
            // SingleStore binds a trailing `order by` / `limit` to the last select of a
            // set operation, not to its result.
            body => {
                let (last_select, result) = match rightmost_branch(body) {
                    SetExpr::Select(_) => (sorting, Sorting::NONE),
                    _ => (Sorting::NONE, sorting),
                };
                let mut traced = self.trace_set_expr(body, &frame, last_select);
                self.trace_result_sorting(result, &frame, &mut traced);
                if let Some(limit) = result.limit {
                    self.shape.update_limit(traced.block, limit);
                }
                traced
            }
        }
    }

    fn trace_ctes(&mut self, with: &With, frame: &mut Frame) {
        for cte in &with.cte_tables {
            if let Some(relation) = self.read_injected_model(cte) {
                frame.ctes.push(relation);
                continue;
            }
            let traced = match with.recursive {
                true => self.trace_recursive_cte(cte, frame),
                false => self.trace_query(&cte.query, Some(&*frame)),
            };
            let alias = &cte.alias;
            self.report_duplicate_names(&traced.columns);
            let relation = relation_from_query(
                &alias.name.value,
                traced,
                Some(alias),
                alias.name.span,
            );
            frame.ctes.push(relation);
        }
    }

    fn read_injected_model(&mut self, cte: &Cte) -> Option<Relation> {
        let name = &cte.alias.name;
        let injected = self
            .context
            .injected_models
            .iter()
            .find(|injected| injected.cte_name.eq_ignore_ascii_case(&name.value))?;
        let mut relation =
            self.read_relation(injected.relation.clone(), &name.value, name.span);
        relation.name = name.value.clone();
        relation.defined_at = name.span;
        Some(relation)
    }

    /// Seeded from the anchor, then retraced with its own lineage until it is stable.
    fn trace_recursive_cte(&mut self, cte: &Cte, frame: &mut Frame) -> TracedQuery {
        let alias = &cte.alias;
        let as_relation = |traced: TracedQuery| {
            relation_from_query(&alias.name.value, traced, Some(alias), alias.name.span)
        };
        let mark = self.mark();
        let anchor = self.trace_set_expr(
            leftmost_branch(&cte.query.body),
            &*frame,
            Sorting::NONE,
        );
        let mut current = as_relation(anchor);
        let mut pass = None;
        for _ in 0..MAX_RECURSIVE_PASSES {
            self.rollback(&mark);
            frame.ctes.push(current.clone());
            let traced = self.trace_query(&cte.query, Some(&*frame));
            frame.ctes.pop();
            let next = as_relation(traced.clone());
            pass = Some(traced);
            if same_lineage(&next, &current) {
                break;
            }
            current = next;
        }
        let opaque = self.shape.add_opaque(alias.name.span);
        match pass {
            Some(traced) => TracedQuery {
                block: opaque,
                ..traced
            },
            None => TracedQuery::opaque(opaque),
        }
    }

    fn trace_set_expr(
        &mut self,
        body: &SetExpr,
        frame: &Frame,
        sorting: Sorting,
    ) -> TracedQuery {
        match body {
            SetExpr::Select(select) => self.trace_select(select, frame, sorting),
            SetExpr::Query(query) => self.trace_query(query, Some(frame)),
            SetExpr::SetOperation {
                left,
                op,
                right,
                set_quantifier,
            } => {
                let left_traced = self.trace_set_expr(left, frame, Sorting::NONE);
                let right_traced = self.trace_set_expr(right, frame, sorting);
                let kind = standardize_set_kind(op, set_quantifier);
                let chain = match left.as_ref() {
                    SetExpr::SetOperation {
                        op: left_op,
                        set_quantifier: left_quantifier,
                        ..
                    } if standardize_set_kind(left_op, left_quantifier) == kind => {
                        SetChain::Continues
                    }
                    _ => SetChain::Starts,
                };
                let at = self
                    .source
                    .locate_set_operator(left.span())
                    .unwrap_or_else(|| body.span());
                let block = self.shape.add_set_operation(
                    kind,
                    left_traced.block,
                    right_traced.block,
                    at,
                    chain,
                );
                let traced = match op {
                    SetOperator::Union => {
                        self.align_union(left_traced, right_traced, body.span())
                    }
                    _ => Self::filter_by(left_traced, right_traced, body.span()),
                };
                TracedQuery { block, ..traced }
            }
            other => {
                let message = "this kind of query body is not traced".to_string();
                self.add_issue(IssueKind::UnsupportedSyntax, message, other.span());
                self.trace_opaque(other.span())
            }
        }
    }

    /// `except` / `intersect`: the right side only decides which rows remain; a column
    /// keeps its type when the right side's agrees.
    fn filter_by(mut left: TracedQuery, right: TracedQuery, at: Span) -> TracedQuery {
        for (position, column) in left.columns.iter_mut().enumerate() {
            let partner = right.columns.get(position).map(|other| &other.lineage);
            column.lineage.data_type = match partner {
                Some(partner) => {
                    agree_on_type(&column.lineage.data_type, &partner.data_type)
                }
                None => Err(WhyNot::BranchesDiffer),
            };
        }
        for column in right.columns {
            let usages = to_usages(column.lineage.inputs, UsageRole::Filter, at);
            left.row_dependencies.extend(usages);
        }
        left.row_dependencies.extend(right.row_dependencies);
        left
    }

    fn align_union(
        &mut self,
        left: TracedQuery,
        right: TracedQuery,
        at: Span,
    ) -> TracedQuery {
        let by_name = left.order == ColumnOrder::Untrusted
            || right.order == ColumnOrder::Untrusted;
        let both_closed = left.unknown.is_none() && right.unknown.is_none();
        if by_name {
            let message =
                "union branches aligned by name: a branch's column order is not \
                           trusted"
                    .to_string();
            self.add_issue(IssueKind::UnionAlignedByName, message, at);
        } else if both_closed && left.columns.len() != right.columns.len() {
            let message = format!(
                "union branches have {} and {} columns",
                left.columns.len(),
                right.columns.len()
            );
            self.add_issue(IssueKind::UnionWidthMismatch, message, at);
        }
        let mut columns = left.columns;
        for (position, column) in columns.iter_mut().enumerate() {
            let partner = match by_name {
                true => right
                    .columns
                    .iter()
                    .find(|other| other.name.eq_ignore_ascii_case(&column.name)),
                false => right.columns.get(position),
            };
            let Some(partner) = partner else {
                column.lineage.data_type = Err(WhyNot::BranchesDiffer);
                continue;
            };
            let lineage = &mut column.lineage;
            lineage
                .inputs
                .extend(partner.lineage.inputs.iter().cloned());
            lineage.inputs = dedup_inputs(std::mem::take(&mut lineage.inputs));
            lineage.transform = lineage.transform.max(partner.lineage.transform);
            lineage.data_type =
                agree_on_type(&lineage.data_type, &partner.lineage.data_type);
        }
        let mut row_dependencies = left.row_dependencies;
        row_dependencies.extend(right.row_dependencies);
        TracedQuery {
            columns,
            unknown: union_unknown(left.unknown, right.unknown),
            order: left.order,
            row_dependencies,
            block: left.block,
        }
    }

    /// `order by` after a set operation sees only the result's columns.
    fn trace_result_sorting(
        &mut self,
        sorting: Sorting,
        frame: &Frame,
        traced: &mut TracedQuery,
    ) {
        let Some(order_by) = sorting.order_by else {
            return;
        };
        let mut result_frame = Frame::child_of(Some(frame));
        let mut result = relation_from_query("", traced.clone(), None, Span::empty());
        result.row_dependencies.clear();
        result_frame.relations.push(result);
        let scope = ExprScope::of(&result_frame);
        let scopes = SortScopes {
            bare_name: &scope,
            expression: &scope,
        };
        let usages = self.trace_order_by(order_by, &traced.columns, scopes);
        if sorting.limited {
            traced.row_dependencies.extend(usages);
        }
    }

    fn trace_order_by(
        &mut self,
        order_by: &OrderBy,
        outputs: &[ScopeColumn],
        scopes: SortScopes,
    ) -> Vec<ColumnUsage> {
        let OrderByKind::Expressions(items) = &order_by.kind else {
            return Vec::new();
        };
        let mut usages = Vec::new();
        for item in items {
            let scope = match strip_nested(&item.expr) {
                Expr::Identifier(_) => scopes.bare_name,
                _ => scopes.expression,
            };
            let inputs = self.trace_grouping(&item.expr, outputs, scope);
            usages.extend(to_usages(inputs, UsageRole::SortKey, item.expr.span()));
        }
        usages
    }

    /// An ordinal first, else an expression in `scope`.
    fn trace_grouping(
        &mut self,
        expr: &Expr,
        outputs: &[ScopeColumn],
        scope: &ExprScope,
    ) -> Vec<ColumnInput> {
        if let Some(column) = ordinal(expr).and_then(|position| outputs.get(position)) {
            return column.lineage.inputs.clone();
        }
        let mut out = ExprTrace::default();
        self.trace_expr(expr, InputRole::Value, scope, &mut out);
        out.inputs
    }

    fn trace_usages(
        &mut self,
        expr: &Expr,
        role: UsageRole,
        scope: &ExprScope,
        row_dependencies: &mut Vec<ColumnUsage>,
    ) {
        let mut out = ExprTrace::default();
        self.trace_expr(expr, InputRole::Value, scope, &mut out);
        row_dependencies.extend(to_usages(out.inputs, role, expr.span()));
    }

    fn trace_select(
        &mut self,
        select: &Select,
        parent: &Frame,
        sorting: Sorting,
    ) -> TracedQuery {
        let mut frame = Frame::child_of(Some(parent));
        let mut row_dependencies = Vec::new();
        self.shape.open_select();
        for item in &select.from {
            let first = frame.relations.len();
            let parts = self.trace_from_item(item, &mut frame, &mut row_dependencies);
            frame.star_parts.extend(parts);
            if first > 0 {
                self.shape.add_join(Join {
                    kind: JoinKind::Cross,
                    input: first,
                    conditions: Vec::new(),
                    at: item.relation.span(),
                });
            }
        }
        self.report_unsupported_clauses(select);
        let projection = self.trace_projection(select, &frame);
        let plain = ExprScope {
            frame: &frame,
            aliases: &[],
            earlier_aliases: &[],
            windows: &select.named_window,
        };
        // Measured on SingleStore: `having` and a bare `order by` name prefer a select
        // alias over an input column; `where`, `group by` and `order by` expressions
        // prefer the column and fall back to the alias.
        let with_aliases = ExprScope {
            aliases: &projection.named,
            ..plain
        };
        let alias_fallback = ExprScope {
            earlier_aliases: &projection.named,
            ..plain
        };
        for filter in [&select.selection, &select.qualify].into_iter().flatten() {
            let role = UsageRole::Filter;
            self.trace_usages(filter, role, &alias_fallback, &mut row_dependencies);
        }
        if let GroupByExpr::Expressions(keys, _) = &select.group_by {
            for key in keys {
                let inputs =
                    self.trace_grouping(key, &projection.columns, &alias_fallback);
                row_dependencies.extend(to_usages(
                    inputs,
                    UsageRole::GroupKey,
                    key.span(),
                ));
            }
        }
        if let Some(having) = &select.having {
            let role = UsageRole::Having;
            self.trace_usages(having, role, &with_aliases, &mut row_dependencies);
        }
        if let Some(order_by) = sorting.order_by {
            let scopes = SortScopes {
                bare_name: &with_aliases,
                expression: &alias_fallback,
            };
            let usages = self.trace_order_by(order_by, &projection.columns, scopes);
            if sorting.limited {
                row_dependencies.extend(usages);
            }
        }
        if self.probe.is_some() {
            self.trace_named_windows(select, &plain);
        }
        let block = self.close_select_block(select, &frame, &projection, sorting);
        TracedQuery {
            columns: projection.columns,
            unknown: projection.unknown,
            order: projection.order,
            row_dependencies,
            block,
        }
    }

    /// For the probe only: a WINDOW clause no call uses yet is traced nowhere else.
    fn trace_named_windows(&mut self, select: &Select, scope: &ExprScope) {
        use s2_sql::sqlparser::ast::NamedWindowExpr;
        let mark = self.mark();
        let mut out = ExprTrace::default();
        for definition in &select.named_window {
            if let NamedWindowExpr::WindowSpec(spec) = &definition.1 {
                for expr in &spec.partition_by {
                    self.trace_expr(expr, InputRole::Condition, scope, &mut out);
                }
                for item in &spec.order_by {
                    self.trace_expr(&item.expr, InputRole::Condition, scope, &mut out);
                }
            }
        }
        self.rollback(&mark);
    }

    fn close_select_block(
        &mut self,
        select: &Select,
        frame: &Frame,
        projection: &Projection,
        sorting: Sorting,
    ) -> BlockId {
        let open = self.shape.close_select();
        let mut joins = open.joins;
        joins.sort_by_key(|join| join.input);
        let conditions = select
            .selection
            .as_ref()
            .map(|selection| prepare_conditions(selection, frame))
            .unwrap_or_default();
        let item_exprs = select.projection.iter().filter_map(|item| match item {
            SelectItem::UnnamedExpr(expr)
            | SelectItem::ExprWithAlias { expr, .. }
            | SelectItem::ExprWithAliases { expr, .. } => Some(expr),
            _ => None,
        });
        let calls = gather_calls(item_exprs.chain(select.having.as_ref()));
        let grouping = match &select.group_by {
            GroupByExpr::Expressions(keys, _) if !keys.is_empty() => Grouping::Keys {
                keys: keys
                    .iter()
                    .map(|key| {
                        prepare_group_key(key, frame, projection, AliasUse::Allowed)
                    })
                    .collect(),
                at: keys[0].span().union(&keys[keys.len() - 1].span()),
            },
            GroupByExpr::All(_) => Grouping::Keys {
                keys: Vec::new(),
                at: select.span(),
            },
            _ => match calls.first_aggregate {
                Some(at) => Grouping::WholeResult { at },
                None => Grouping::None,
            },
        };
        let windows = calls
            .windows
            .iter()
            .map(|function| Window {
                partition_by: self.prepare_partition(function, frame, select),
                at: function.span(),
            })
            .collect();
        let distinct = match &select.distinct {
            Some(Distinct::Distinct | Distinct::On(_)) => self
                .source
                .locate_distinct(select)
                .or(Some(select.select_token.0.span)),
            _ => None,
        };
        self.shape.add_block(Block::Select(Box::new(SelectBlock {
            at: select.select_token.0.span,
            inputs: open.inputs,
            joins,
            conditions,
            grouping,
            distinct,
            windows,
            limit: sorting.limit,
            outputs: projection.outputs.clone(),
            subqueries: open.subqueries,
        })))
    }

    /// From the window the call names, when it names one.
    fn prepare_partition(
        &self,
        function: &s2_sql::sqlparser::ast::Function,
        frame: &Frame,
        select: &Select,
    ) -> Vec<GroupKey> {
        use s2_sql::sqlparser::ast::WindowType;
        let windows = &select.named_window;
        let spec = match &function.over {
            Some(WindowType::WindowSpec(spec)) => Some(spec),
            Some(WindowType::NamedWindow(name)) => find_window(name, windows),
            None => None,
        };
        let Some(spec) = spec else {
            return Vec::new();
        };
        let partition_by = match (&spec.partition_by[..], &spec.window_name) {
            ([], Some(base)) => find_window(base, windows)
                .map(|base| base.partition_by.as_slice())
                .unwrap_or_default(),
            (own, _) => own,
        };
        let no_outputs = Projection {
            columns: Vec::new(),
            sources: Vec::new(),
            outputs: Vec::new(),
            named: Vec::new(),
            unknown: None,
            order: ColumnOrder::Trusted,
        };
        partition_by
            .iter()
            .map(|expr| prepare_group_key(expr, frame, &no_outputs, AliasUse::Refused))
            .collect()
    }

    fn report_unsupported_clauses(&mut self, select: &Select) {
        let unsupported = [
            (!select.lateral_views.is_empty(), "lateral view"),
            (!select.connect_by.is_empty(), "connect by"),
            (select.prewhere.is_some(), "prewhere"),
        ];
        for (present, clause) in unsupported {
            if present {
                let message = format!("`{clause}` is not traced");
                self.add_issue(IssueKind::UnsupportedSyntax, message, select.span());
            }
        }
    }

    fn trace_projection(&mut self, select: &Select, frame: &Frame) -> Projection {
        let mut projection = Projection {
            columns: Vec::new(),
            sources: Vec::new(),
            outputs: Vec::new(),
            named: Vec::new(),
            unknown: None,
            order: ColumnOrder::Trusted,
        };
        let item_texts = self.source.gather_item_texts(select);
        for (item, item_text) in select.projection.iter().zip(&item_texts) {
            let scope = ExprScope {
                frame,
                aliases: &[],
                earlier_aliases: &projection.named,
                windows: &select.named_window,
            };
            match item {
                SelectItem::Wildcard(_) => {
                    let parts = &frame.star_parts;
                    let merges = &frame.merged;
                    self.expand_star(
                        frame,
                        parts,
                        merges,
                        item.span(),
                        &mut projection,
                    );
                }
                SelectItem::QualifiedWildcard(kind, _) => {
                    self.expand_qualified_star(
                        kind,
                        frame,
                        item.span(),
                        &mut projection,
                    );
                }
                SelectItem::UnnamedExpr(expr) => {
                    let name = name_unaliased(expr, item_text.as_deref());
                    let column = self.trace_item(expr, &name, item, &scope);
                    if is_column_reference(strip_nested(expr)) {
                        projection.named.push(column.clone());
                    }
                    projection.add_item(column, expr, item.span(), frame);
                }
                SelectItem::ExprWithAlias { expr, alias } => {
                    let column = self.trace_item(expr, &alias.value, item, &scope);
                    projection.named.push(column.clone());
                    projection.add_item(column, expr, item.span(), frame);
                }
                SelectItem::ExprWithAliases { expr, aliases } => {
                    let name = aliases.first().map(|alias| alias.value.clone());
                    let name = name
                        .unwrap_or_else(|| name_unaliased(expr, item_text.as_deref()));
                    let column = self.trace_item(expr, &name, item, &scope);
                    projection.add_item(column, expr, item.span(), frame);
                }
            }
        }
        projection
    }

    pub fn report_duplicate_names(&mut self, columns: &[ScopeColumn]) {
        let mut seen: Vec<String> = Vec::new();
        let mut reported: Vec<String> = Vec::new();
        for column in columns {
            let folded = column.name.to_lowercase();
            if seen.contains(&folded) && !reported.contains(&folded) {
                let at = match column.target {
                    SymbolTarget::Definition(at) => at,
                    _ => Span::empty(),
                };
                let message =
                    format!("`{}` appears more than once in the output", column.name);
                self.add_issue(IssueKind::DuplicateOutputName, message, at);
                reported.push(folded.clone());
            }
            seen.push(folded);
        }
    }

    fn trace_item(
        &mut self,
        expr: &Expr,
        name: &str,
        item: &SelectItem,
        scope: &ExprScope,
    ) -> ScopeColumn {
        let core = strip_nested(expr);
        let lineage = match core {
            _ if is_column_reference(core) => {
                let found = self.reference_column(core, scope);
                let transform = compose(Transform::Copied, &found, name);
                Lineage { transform, ..found }
            }
            Expr::Cast { expr: inner, .. }
            | Expr::Convert {
                expr: inner,
                data_type: Some(_),
                charset: None,
                ..
            } if is_column_reference(strip_nested(inner)) => {
                let found = self.reference_column(strip_nested(inner), scope);
                Lineage {
                    transform: compose(Transform::Cast, &found, name),
                    data_type: infer_item_type(core, scope),
                    inputs: found.inputs,
                }
            }
            _ => {
                let mut out = ExprTrace::default();
                self.trace_expr(expr, InputRole::Value, scope, &mut out);
                Lineage {
                    transform: out.transform(),
                    data_type: infer_item_type(core, scope),
                    inputs: out.inputs,
                }
            }
        };
        ScopeColumn {
            name: name.to_string(),
            lineage: Lineage {
                inputs: dedup_inputs(lineage.inputs),
                ..lineage
            },
            target: SymbolTarget::Definition(item.span()),
            computed_at: item.span(),
            expression: expr.to_string(),
        }
    }

    fn expand_qualified_star(
        &mut self,
        kind: &SelectItemQualifiedWildcardKind,
        frame: &Frame,
        star_at: Span,
        projection: &mut Projection,
    ) {
        let SelectItemQualifiedWildcardKind::ObjectName(name) = kind else {
            let message = "a star qualified by an expression is not traced".to_string();
            self.add_issue(IssueKind::UnsupportedSyntax, message, star_at);
            return;
        };
        let parts: Vec<&Ident> =
            name.0.iter().filter_map(|part| part.as_ident()).collect();
        let names: Vec<&str> = parts.iter().map(|part| part.value.as_str()).collect();
        let written = names.join(".");
        let qualifier_at = parts.last().map_or(star_at, |part| part.span);
        let position =
            frame
                .relations
                .iter()
                .position(|relation| match names.as_slice() {
                    [alias] => relation.name.eq_ignore_ascii_case(alias),
                    [database, table] => relation.key.as_ref().is_some_and(|key| {
                        key.database.eq_ignore_ascii_case(database)
                            && key.table.eq_ignore_ascii_case(table)
                    }),
                    _ => false,
                });
        let Some(position) = position else {
            let message = format!("no relation `{written}` in scope for `{written}.*`");
            self.add_issue(IssueKind::UnknownColumn, message, qualifier_at);
            return;
        };
        let target = SymbolTarget::Definition(frame.relations[position].defined_at);
        self.add_symbol(&written, SymbolKind::TableAlias, qualifier_at, vec![target]);
        let parts = [StarPart::Relation(position)];
        self.expand_star(frame, &parts, &[], star_at, projection);
    }

    /// `merges` are the `using` columns a part leaves to the merged parts.
    fn expand_star(
        &mut self,
        frame: &Frame,
        parts: &[StarPart],
        merges: &[MergedColumn],
        star_at: Span,
        projection: &mut Projection,
    ) {
        for part in parts {
            match *part {
                StarPart::Merged(index) => {
                    let Some(merged_column) = merges.get(index) else {
                        continue;
                    };
                    if let Some(found) = frame.resolve_unqualified(&merged_column.name)
                    {
                        let from = match merged_column.relations.first() {
                            Some(&input) => OutputSource::Copy(ColumnRef {
                                input,
                                column: merged_column.name.to_lowercase(),
                                at: star_at,
                            }),
                            None => OutputSource::Computed,
                        };
                        projection.outputs.push(BlockOutput::Column {
                            name: merged_column.name.clone(),
                            from: from.clone(),
                            at: star_at,
                        });
                        projection.sources.push(from);
                        projection.columns.push(ScopeColumn {
                            name: merged_column.name.clone(),
                            lineage: found.lineage,
                            target: SymbolTarget::Definition(star_at),
                            computed_at: star_at,
                            expression: merged_column.name.clone(),
                        });
                    }
                }
                StarPart::Relation(position) => {
                    self.expand_relation(frame, position, merges, star_at, projection)
                }
            }
        }
    }

    fn expand_relation(
        &mut self,
        frame: &Frame,
        position: usize,
        merges: &[MergedColumn],
        star_at: Span,
        projection: &mut Projection,
    ) {
        let Some(relation) = frame.relations.get(position) else {
            return;
        };
        projection.outputs.push(BlockOutput::Star {
            input: position,
            at: star_at,
        });
        let is_merged = |name: &str| {
            merges.iter().any(|merged_column| {
                merged_column.relations.contains(&position)
                    && merged_column.name.eq_ignore_ascii_case(name)
            })
        };
        for column in relation
            .columns
            .iter()
            .filter(|column| !is_merged(&column.name))
        {
            let mut lineage = column.lineage.clone();
            lineage.transform =
                compose(Transform::Copied, &column.lineage, &column.name);
            projection.sources.push(OutputSource::Copy(ColumnRef {
                input: position,
                column: column.name.to_lowercase(),
                at: star_at,
            }));
            projection.columns.push(ScopeColumn {
                name: column.name.clone(),
                lineage,
                target: SymbolTarget::Definition(star_at),
                computed_at: match column.computed_at == Span::empty() {
                    true => star_at,
                    false => column.computed_at,
                },
                expression: format!("{}.{}", relation.name, column.name),
            });
        }
        if let Some(unknown) = &relation.unknown {
            let carried = projection.unknown.get_or_insert(UnknownColumns {
                alternatives: Vec::new(),
                star_at: Some(star_at),
            });
            carried
                .alternatives
                .extend(unknown.alternatives.iter().cloned());
        }
        if relation.order == ColumnOrder::Untrusted && relation.columns.len() >= 2 {
            projection.order = ColumnOrder::Untrusted;
        }
    }

    /// Returns what `*` gives for this item.
    fn trace_from_item(
        &mut self,
        item: &TableWithJoins,
        frame: &mut Frame,
        row_dependencies: &mut Vec<ColumnUsage>,
    ) -> Vec<StarPart> {
        let mut parts = self.add_relation(&item.relation, frame, row_dependencies);
        for join in &item.joins {
            let left_count = frame.relations.len();
            let right_parts =
                self.add_relation(&join.relation, frame, row_dependencies);
            let merged_sizes: Vec<usize> = frame
                .merged
                .iter()
                .map(|merged| merged.relations.len())
                .collect();
            if let Some(constraint) = join_constraint(&join.join_operator) {
                self.trace_join_constraint(
                    constraint,
                    left_count,
                    frame,
                    row_dependencies,
                );
            }
            let (conditions, at) = match join_constraint(&join.join_operator) {
                Some(JoinConstraint::On(condition)) => {
                    (prepare_conditions(condition, frame), condition.span())
                }
                Some(
                    JoinConstraint::Using(names) | JoinConstraint::UsingAlias(names, _),
                ) => {
                    let columns = names
                        .iter()
                        .filter_map(|name| {
                            name.0.last().and_then(|part| part.as_ident())
                        })
                        .cloned()
                        .collect::<Vec<Ident>>();
                    let conditions =
                        prepare_using_equalities(&columns, left_count, frame);
                    (conditions, join.relation.span())
                }
                Some(JoinConstraint::Natural) => {
                    let columns: Vec<Ident> = frame
                        .merged
                        .iter()
                        .filter(|merged| {
                            merged
                                .relations
                                .iter()
                                .any(|&position| position >= left_count)
                        })
                        .map(|merged| Ident::new(merged.name.clone()))
                        .collect();
                    let conditions =
                        prepare_using_equalities(&columns, left_count, frame);
                    (conditions, join.relation.span())
                }
                _ => (Vec::new(), join.relation.span()),
            };
            self.gather_join_pairs(&conditions, frame);
            self.shape.add_join(Join {
                kind: standardize_join_kind(&join.join_operator),
                input: left_count,
                conditions,
                at,
            });
            self.trace_join_hints(&join.with_hints, frame, row_dependencies);
            let merging: Vec<usize> = (0..frame.merged.len())
                .filter(|&index| {
                    merged_sizes
                        .get(index)
                        .is_none_or(|&size| frame.merged[index].relations.len() > size)
                })
                .collect();
            let first = match join.join_operator {
                JoinOperator::Right(_) | JoinOperator::RightOuter(_) => JoinSide::Right,
                _ => JoinSide::Left,
            };
            parts = frame.join_star_parts(parts, right_parts, &merging, first);
        }
        parts
    }

    /// Each `=` between two columns, both traced one step to the relation they are
    /// read from.
    fn gather_join_pairs(&mut self, conditions: &[Condition], frame: &Frame) {
        let trace = |column: &ColumnRef| {
            let relation = frame.relations.get(column.input)?;
            match relation.find_column(&column.column) {
                Some(found) => {
                    match (found.lineage.transform, &found.lineage.inputs[..]) {
                        (Transform::Copied | Transform::Renamed, [only])
                            if only.role == InputRole::Value =>
                        {
                            Some(only.column.clone())
                        }
                        _ => None,
                    }
                }
                None => relation.key.as_ref().map(|key| BaseColumn {
                    relation: key.clone(),
                    column: column.column.clone(),
                }),
            }
        };
        for condition in conditions {
            if let Condition::Equality { left, right, at } = condition
                && let (Some(left), Some(right)) = (trace(left), trace(right))
            {
                self.join_pairs.push(JoinPair {
                    left,
                    right,
                    at: *at,
                });
            }
        }
    }

    /// Returns what `*` gives for the relation, or for the joins it nests.
    fn add_relation(
        &mut self,
        factor: &TableFactor,
        frame: &mut Frame,
        row_dependencies: &mut Vec<ColumnUsage>,
    ) -> Vec<StarPart> {
        let alias = factor_alias(factor);
        let relation = match factor {
            TableFactor::Table { name, args, .. } => {
                if let Some(args) = args {
                    self.trace_arguments(args.args.iter(), frame);
                }
                self.relation_from_name(name, alias, frame)
            }
            TableFactor::Function { name, args, .. } => {
                self.trace_arguments(args.iter(), frame);
                self.relation_from_name(name, alias, frame)
            }
            TableFactor::Derived { subquery, .. } => {
                self.next_sight = Sight::Own;
                let traced = self.trace_query(subquery, Some(&*frame));
                self.report_duplicate_names(&traced.columns);
                let name = alias.map(|alias| alias.name.value.as_str()).unwrap_or("");
                let defined_at = alias.map_or(subquery.span(), |alias| alias.name.span);
                relation_from_query(name, traced, alias, defined_at)
            }
            TableFactor::TableFunction { expr, .. } => {
                self.relation_from_table_function(expr, alias, frame)
            }
            TableFactor::NestedJoin {
                table_with_joins, ..
            } => {
                return self.trace_from_item(table_with_joins, frame, row_dependencies);
            }
            other => {
                let message = "this kind of relation is not traced".to_string();
                self.add_issue(IssueKind::UnsupportedSyntax, message, other.span());
                let name = alias.map(|alias| alias.name.value.as_str()).unwrap_or("");
                Relation::opaque(name, other.span())
            }
        };
        row_dependencies.extend(relation.row_dependencies.iter().cloned());
        self.shape.add_input(BlockInput {
            name: name_input(factor, &relation),
            source: relation.source.clone(),
            at: factor.span(),
        });
        frame.relations.push(relation);
        vec![StarPart::Relation(frame.relations.len() - 1)]
    }

    /// For symbols only: what a table-valued function's arguments feed is unknown.
    fn trace_arguments<'a>(
        &mut self,
        arguments: impl Iterator<Item = &'a s2_sql::sqlparser::ast::FunctionArg>,
        frame: &Frame,
    ) {
        use s2_sql::sqlparser::ast::{FunctionArg, FunctionArgExpr};
        let scope = ExprScope::of(frame);
        for argument in arguments {
            let (FunctionArg::Unnamed(FunctionArgExpr::Expr(expr))
            | FunctionArg::Named {
                arg: FunctionArgExpr::Expr(expr),
                ..
            }) = argument
            else {
                continue;
            };
            self.trace_expr(expr, InputRole::Value, &scope, &mut ExprTrace::default());
        }
    }

    /// SingleStore's `table(<array>)` yields one column, `table_col`.
    fn relation_from_table_function(
        &mut self,
        expr: &Expr,
        alias: Option<&TableAlias>,
        frame: &Frame,
    ) -> Relation {
        let mut out = ExprTrace::default();
        self.trace_expr(expr, InputRole::Value, &ExprScope::of(frame), &mut out);
        let lineage = Lineage {
            inputs: dedup_inputs(out.inputs),
            transform: Transform::Computed,
            data_type: Err(WhyNot::ExpressionNotCovered),
        };
        let mut names: Vec<(String, Span)> = alias
            .map(|alias| alias.columns.as_slice())
            .unwrap_or(&[])
            .iter()
            .map(|column| (column.name.value.clone(), column.name.span))
            .collect();
        if names.is_empty() {
            names.push(("table_col".to_string(), expr.span()));
        }
        let columns = names
            .into_iter()
            .map(|(name, defined_at)| ScopeColumn {
                name,
                lineage: lineage.clone(),
                target: SymbolTarget::Definition(defined_at),
                computed_at: expr.span(),
                expression: expr.to_string(),
            })
            .collect();
        Relation {
            name: alias
                .map(|alias| alias.name.value.clone())
                .unwrap_or_default(),
            key: None,
            columns,
            unknown: None,
            order: ColumnOrder::Trusted,
            defined_at: alias.map_or(expr.span(), |alias| alias.name.span),
            row_dependencies: Vec::new(),
            source: InputSource::Opaque,
        }
    }

    /// A CTE when the name has one part and one is visible, else a base relation.
    fn relation_from_name(
        &mut self,
        name: &ObjectName,
        alias: Option<&TableAlias>,
        frame: &Frame,
    ) -> Relation {
        let parts: Vec<Ident> = name
            .0
            .iter()
            .filter_map(|part| part.as_ident().cloned())
            .collect();
        if parts.last().is_some_and(|part| self.is_probe(&part.value)) {
            self.capture(&ExprScope::of(frame));
        }
        let mut relation = match parts.as_slice() {
            [single] => match frame.find_cte(&single.value) {
                Some(cte) => {
                    let target = SymbolTarget::Definition(cte.defined_at);
                    self.add_symbol(
                        &single.value,
                        SymbolKind::Cte,
                        single.span,
                        vec![target],
                    );
                    cte.clone()
                }
                None => self.read_base_relation(&parts, name.span(), frame),
            },
            _ => self.read_base_relation(&parts, name.span(), frame),
        };
        if let Some(alias) = alias {
            relation.name = alias.name.value.clone();
            relation.defined_at = alias.name.span;
        }
        relation
    }

    /// A base relation; one the catalog lacks is recorded with the CTEs in sight.
    fn read_base_relation(
        &mut self,
        parts: &[Ident],
        name_at: Span,
        frame: &Frame,
    ) -> Relation {
        let issues_before = self.issues.len();
        let relation = self.base_relation(parts, name_at);
        let unknown = self.issues[issues_before..]
            .iter()
            .any(|issue| issue.kind == IssueKind::UnknownRelation);
        if unknown {
            let written: Vec<&str> =
                parts.iter().map(|part| part.value.as_str()).collect();
            self.relation_lookups.push(RelationLookup {
                written: written.join("."),
                at: name_at,
                visible_ctes: frame.visible_cte_names(),
            });
        }
        relation
    }

    fn base_relation(&mut self, parts: &[Ident], name_at: Span) -> Relation {
        let written: Vec<&str> = parts.iter().map(|part| part.value.as_str()).collect();
        let written = written.join(".");
        let default_database = &self.context.default_database;
        let Some(key) = standardize_relation_name(parts, default_database) else {
            let message = format!(
                "`{written}`: SingleStore relation names have one or two parts"
            );
            self.add_issue(IssueKind::UnsupportedSyntax, message, name_at);
            return Relation::opaque(&written, name_at);
        };
        self.read_relation(key, &written, name_at)
    }

    fn read_relation(
        &mut self,
        key: RelationKey,
        written: &str,
        name_at: Span,
    ) -> Relation {
        let (stored_key, relation) = match self.context.schemas.find_relation(&key) {
            Some((stored_key, schema)) => {
                let relation =
                    Relation::from_schema(stored_key.clone(), schema, name_at);
                (stored_key.clone(), relation)
            }
            None => {
                let message = format!(
                    "{}.{} is not in the catalog; its columns are unknown",
                    key.database, key.table
                );
                self.add_issue(IssueKind::UnknownRelation, message, name_at);
                let relation = Relation::from_schema(
                    key.clone(),
                    &RelationSchema::open(),
                    name_at,
                );
                (key, relation)
            }
        };
        let is_model = self.context.model.as_ref().is_some_and(|model| {
            model.database.eq_ignore_ascii_case(&stored_key.database)
                && model.table.eq_ignore_ascii_case(&stored_key.table)
        });
        let kind = match is_model {
            true => ReadKind::OwnRelation,
            false => ReadKind::Upstream,
        };
        let target = SymbolTarget::Relation(stored_key.clone());
        self.add_symbol(written, SymbolKind::Relation, name_at, vec![target]);
        self.reads.push(RelationRead {
            relation: stored_key,
            kind,
            at: name_at,
        });
        relation
    }

    fn trace_join_constraint(
        &mut self,
        constraint: &JoinConstraint,
        left_count: usize,
        frame: &mut Frame,
        row_dependencies: &mut Vec<ColumnUsage>,
    ) {
        match constraint {
            JoinConstraint::On(condition) => {
                let scope = ExprScope::of(frame);
                self.trace_usages(
                    condition,
                    UsageRole::JoinKey,
                    &scope,
                    row_dependencies,
                );
            }
            JoinConstraint::Using(names) | JoinConstraint::UsingAlias(names, _) => {
                for name in names {
                    let Some(column) = name.0.last().and_then(|part| part.as_ident())
                    else {
                        continue;
                    };
                    self.merge_using(column, left_count, frame, row_dependencies);
                }
            }
            JoinConstraint::Natural => {
                let shared: Vec<Ident> = frame.relations[left_count..]
                    .iter()
                    .flat_map(|relation| relation.columns.iter())
                    .filter(|column| {
                        frame.relations[..left_count]
                            .iter()
                            .any(|left| left.find_column(&column.name).is_some())
                    })
                    .map(|column| Ident::new(column.name.clone()))
                    .collect();
                for column in &shared {
                    self.merge_using(column, left_count, frame, row_dependencies);
                }
            }
            JoinConstraint::None => {}
        }
    }

    /// The nearest left relation and the first right relation that can supply it.
    fn merge_using(
        &mut self,
        column: &Ident,
        left_count: usize,
        frame: &mut Frame,
        row_dependencies: &mut Vec<ColumnUsage>,
    ) {
        let name = column.value.as_str();
        let (left, right) = frame.relations.split_at(left_count);
        let supplies = |relation: &Relation| relation.column_match(name).is_some();
        let left_position = left
            .iter()
            .rposition(|relation| relation.find_column(name).is_some());
        let left_position = left_position.or_else(|| left.iter().rposition(supplies));
        let right_position = right
            .iter()
            .position(supplies)
            .map(|position| position + left_count);
        let positions: Vec<usize> = [left_position, right_position]
            .into_iter()
            .flatten()
            .collect();

        let mut targets = Vec::new();
        for &position in &positions {
            let Some(found) = frame.relations[position].column_match(name) else {
                continue;
            };
            targets.extend(found.targets);
            let usages =
                to_usages(found.lineage.inputs, UsageRole::JoinKey, column.span);
            row_dependencies.extend(usages);
        }
        self.add_symbol(name, SymbolKind::Column, column.span, targets);

        let existing = frame
            .merged
            .iter_mut()
            .find(|merged| merged.name.eq_ignore_ascii_case(name));
        match existing {
            Some(merged) => merged.relations.extend(right_position),
            None => frame.merged.push(MergedColumn {
                name: name.to_string(),
                relations: positions,
            }),
        }
    }

    /// `partition_left = (a.x)` and the like name join keys; other hints are ignored.
    fn trace_join_hints(
        &mut self,
        hints: &[Setting],
        frame: &Frame,
        row_dependencies: &mut Vec<ColumnUsage>,
    ) {
        let scope = ExprScope::of(frame);
        for hint in hints {
            if matches!(hint.value, Expr::Tuple(_) | Expr::Nested(_)) {
                self.trace_usages(
                    &hint.value,
                    UsageRole::JoinKey,
                    &scope,
                    row_dependencies,
                );
            }
        }
    }
}
