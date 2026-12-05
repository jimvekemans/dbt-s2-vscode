//! The shape of a query: its selects, how their inputs are joined, filtered, grouped
//! and returned. Recorded by the tracer while it walks, so it rolls back with it.

use std::ops::ControlFlow;

use s2_catalog::RelationKey;
use s2_sql::sqlparser::ast::{
    BinaryOperator, Expr, Function, InTarget, Query, SetOperator, SetQuantifier,
    Spanned, Visit, Visitor,
};
use s2_sql::sqlparser::tokenizer::Span;

use crate::expr::{
    AGGREGATE_FUNCTIONS, function_name, is_column_reference, strip_nested,
};
use crate::scope::{Frame, Relation};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryShape {
    pub blocks: Vec<Block>,
    pub root: BlockId,
}

impl QueryShape {
    pub fn block(&self, id: BlockId) -> Option<&Block> {
        self.blocks.get(id.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub usize);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Select(Box<SelectBlock>),
    SetOperation(SetOperationBlock),
    /// VALUES, a table function, a recursive CTE: nothing is known about its rows.
    Opaque {
        at: Span,
    },
}

impl Block {
    /// Where the part starts: the first select's `select`.
    pub fn first_token(&self, shape: &QueryShape) -> Span {
        match self {
            Block::Select(select) => select.at,
            Block::SetOperation(operation) => {
                let first = operation.branches.first().and_then(|id| shape.block(*id));
                match first {
                    Some(block) => block.first_token(shape),
                    None => operation.at,
                }
            }
            Block::Opaque { at } => *at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectBlock {
    /// The `select` keyword.
    pub at: Span,
    /// FROM items in the order they are joined.
    pub inputs: Vec<BlockInput>,
    /// One per input after the first; a comma is a `Cross` join.
    pub joins: Vec<Join>,
    /// The top-level AND parts of WHERE.
    pub conditions: Vec<Condition>,
    pub grouping: Grouping,
    pub distinct: Option<Span>,
    pub windows: Vec<Window>,
    /// The LIMIT (or FETCH) value.
    pub limit: Option<Span>,
    pub outputs: Vec<BlockOutput>,
    /// IN, EXISTS and scalar subqueries anywhere in this select.
    pub subqueries: Vec<Subquery>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockInput {
    /// The alias, else the table or CTE name as written.
    pub name: String,
    pub source: InputSource,
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputSource {
    Relation(RelationKey),
    /// A CTE reference or a derived table.
    Block(BlockId),
    Opaque,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
    Cross,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join {
    pub kind: JoinKind,
    /// Index of the joined input.
    pub input: usize,
    /// The AND parts of ON; one `Equality` per USING column.
    pub conditions: Vec<Condition>,
    /// The ON expression, else the joined input.
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// `a.x = b.y` or `a.x <=> b.y`, both sides plain column references.
    Equality {
        left: ColumnRef,
        right: ColumnRef,
        at: Span,
    },
    Other {
        /// Every plain column reference in it that names a column of one input.
        columns: Vec<ColumnRef>,
        nulls: NullHandling,
        at: Span,
    },
}

impl Condition {
    pub fn at(&self) -> Span {
        match self {
            Condition::Equality { at, .. } | Condition::Other { at, .. } => *at,
        }
    }
}

/// Whether a row whose column is NULL can pass the condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NullHandling {
    Rejects,
    Keeps,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnRef {
    pub input: usize,
    /// The plain last part, lowercased.
    pub column: String,
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grouping {
    None,
    Keys {
        keys: Vec<GroupKey>,
        /// The first key through the last.
        at: Span,
    },
    /// An aggregate without GROUP BY.
    WholeResult {
        /// The first aggregate.
        at: Span,
    },
}

/// Aliases and ordinals are resolved to what they name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupKey {
    Column(ColumnRef),
    Expression(Span),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// From the named window when the call names one.
    pub partition_by: Vec<GroupKey>,
    /// The function call.
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockOutput {
    Column {
        name: String,
        from: OutputSource,
        at: Span,
    },
    /// `*` gives one per input.
    Star { input: usize, at: Span },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputSource {
    Copy(ColumnRef),
    Computed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SetKind {
    UnionAll,
    Union,
    Except,
    Intersect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetOperationBlock {
    pub kind: SetKind,
    /// A chain of the same operator is one operation with all its parts.
    pub branches: Vec<BlockId>,
    /// The (first) operator.
    pub at: Span,
    /// A LIMIT on the result of the operation.
    pub limit: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subquery {
    pub block: BlockId,
    pub at: Span,
}

/// What the tracer gathers for the select it is inside.
#[derive(Debug, Default)]
pub(crate) struct OpenSelect {
    pub inputs: Vec<BlockInput>,
    pub joins: Vec<Join>,
    pub subqueries: Vec<Subquery>,
}

#[derive(Debug, Default)]
pub(crate) struct ShapeBuilder {
    pub blocks: Vec<Block>,
    /// The selects being traced, innermost last.
    open: Vec<OpenSelect>,
}

impl ShapeBuilder {
    pub fn add_block(&mut self, block: Block) -> BlockId {
        self.blocks.push(block);
        BlockId(self.blocks.len() - 1)
    }

    pub fn add_opaque(&mut self, at: Span) -> BlockId {
        self.add_block(Block::Opaque { at })
    }

    pub fn open_select(&mut self) {
        self.open.push(OpenSelect::default());
    }

    pub fn close_select(&mut self) -> OpenSelect {
        self.open.pop().unwrap_or_default()
    }

    pub fn add_input(&mut self, input: BlockInput) {
        if let Some(open) = self.open.last_mut() {
            open.inputs.push(input);
        }
    }

    pub fn add_join(&mut self, join: Join) {
        if let Some(open) = self.open.last_mut() {
            open.joins.push(join);
        }
    }

    pub fn add_subquery(&mut self, subquery: Subquery) {
        if let Some(open) = self.open.last_mut() {
            open.subqueries.push(subquery);
        }
    }

    /// Joins `right` to the operation `left` when `left` continues the same chain.
    pub fn add_set_operation(
        &mut self,
        kind: SetKind,
        left: BlockId,
        right: BlockId,
        at: Span,
        chain: SetChain,
    ) -> BlockId {
        if chain == SetChain::Continues
            && let Some(Block::SetOperation(operation)) = self.blocks.get_mut(left.0)
            && operation.kind == kind
        {
            operation.branches.push(right);
            return left;
        }
        self.add_block(Block::SetOperation(SetOperationBlock {
            kind,
            branches: vec![left, right],
            at,
            limit: None,
        }))
    }

    pub fn update_limit(&mut self, block: BlockId, limit: Span) {
        match self.blocks.get_mut(block.0) {
            Some(Block::Select(select)) if select.limit.is_none() => {
                select.limit = Some(limit)
            }
            Some(Block::SetOperation(operation)) => operation.limit = Some(limit),
            _ => {}
        }
    }

    /// Undoes a speculative pass: blocks made since go, and so do references to them.
    pub fn rollback(&mut self, blocks: usize) {
        self.blocks.truncate(blocks);
        for open in &mut self.open {
            open.subqueries.retain(|subquery| subquery.block.0 < blocks);
        }
    }
}

/// Whether the left part of a set operation is the same operator, unparenthesised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetChain {
    Continues,
    Starts,
}

pub(crate) fn standardize_set_kind(
    operator: &SetOperator,
    quantifier: &SetQuantifier,
) -> SetKind {
    match operator {
        SetOperator::Union => match quantifier {
            SetQuantifier::All | SetQuantifier::AllByName => SetKind::UnionAll,
            _ => SetKind::Union,
        },
        SetOperator::Intersect => SetKind::Intersect,
        SetOperator::Except | SetOperator::Minus => SetKind::Except,
    }
}

/// The input of `frame` a plain column reference names; `None` for an outer
/// reference, an ambiguous or an unknown name.
pub(crate) fn locate_column(expr: &Expr, frame: &Frame) -> Option<ColumnRef> {
    match expr {
        Expr::Identifier(ident) => {
            let input = locate_unqualified(&ident.value, frame)?;
            Some(ColumnRef {
                input,
                column: ident.value.to_lowercase(),
                at: ident.span,
            })
        }
        Expr::CompoundIdentifier(parts) => {
            let (column, qualifier) = parts.split_last()?;
            let names: Vec<&str> =
                qualifier.iter().map(|part| part.value.as_str()).collect();
            let input = frame
                .relations
                .iter()
                .position(|relation| matches_qualifier(relation, &names))?;
            let relation = &frame.relations[input];
            let supplies = relation.find_column(&column.value).is_some()
                || relation.unknown.is_some();
            supplies.then(|| ColumnRef {
                input,
                column: column.value.to_lowercase(),
                at: column.span,
            })
        }
        _ => None,
    }
}

fn matches_qualifier(relation: &Relation, names: &[&str]) -> bool {
    match names {
        [alias] => relation.name.eq_ignore_ascii_case(alias),
        [database, table] => relation.key.as_ref().is_some_and(|key| {
            key.database.eq_ignore_ascii_case(database)
                && key.table.eq_ignore_ascii_case(table)
        }),
        _ => false,
    }
}

/// A USING column is read from its first relation.
fn locate_unqualified(name: &str, frame: &Frame) -> Option<usize> {
    let merged = frame
        .merged
        .iter()
        .find(|merged| merged.name.eq_ignore_ascii_case(name));
    if let Some(merged) = merged {
        return merged.relations.first().copied();
    }
    let known: Vec<usize> = (0..frame.relations.len())
        .filter(|&position| frame.relations[position].find_column(name).is_some())
        .collect();
    match known.as_slice() {
        [only] => return Some(*only),
        [] => {}
        _ => return None,
    }
    let open: Vec<usize> = (0..frame.relations.len())
        .filter(|&position| frame.relations[position].unknown.is_some())
        .collect();
    match open.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// The parts of an AND chain, through parentheses.
pub(crate) fn split_conjunction(expr: &Expr) -> Vec<&Expr> {
    match strip_nested(expr) {
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            let mut parts = split_conjunction(left);
            parts.extend(split_conjunction(right));
            parts
        }
        _ => vec![expr],
    }
}

pub(crate) fn prepare_condition(expr: &Expr, frame: &Frame) -> Condition {
    let at = expr.span();
    if let Expr::BinaryOp {
        left,
        op: BinaryOperator::Eq | BinaryOperator::Spaceship,
        right,
    } = strip_nested(expr)
    {
        let left = locate_column(strip_nested(left), frame);
        let right = locate_column(strip_nested(right), frame);
        if let (Some(left), Some(right)) = (left, right) {
            return Condition::Equality { left, right, at };
        }
    }
    Condition::Other {
        columns: gather_column_refs(expr, frame),
        nulls: standardize_null_handling(strip_nested(expr)),
        at,
    }
}

pub(crate) fn prepare_conditions(expr: &Expr, frame: &Frame) -> Vec<Condition> {
    split_conjunction(expr)
        .into_iter()
        .map(|part| prepare_condition(part, frame))
        .collect()
}

fn standardize_null_handling(core: &Expr) -> NullHandling {
    let is_column = |operand: &Expr| is_column_reference(strip_nested(operand));
    let rejects = match core {
        Expr::BinaryOp {
            left,
            op:
                BinaryOperator::Eq
                | BinaryOperator::NotEq
                | BinaryOperator::Lt
                | BinaryOperator::Gt
                | BinaryOperator::LtEq
                | BinaryOperator::GtEq,
            right,
        } => is_column(left) || is_column(right),
        Expr::Like { expr, .. } | Expr::ILike { expr, .. } => is_column(expr),
        Expr::In {
            expr,
            target: InTarget::List(_),
            ..
        } => is_column(expr),
        Expr::Between { expr, .. } => is_column(expr),
        Expr::IsNotNull(expr) => is_column(expr),
        _ => false,
    };
    match rejects {
        true => NullHandling::Rejects,
        false => NullHandling::Keeps,
    }
}

/// Plain column references outside subqueries that name a column of one input.
pub(crate) fn gather_column_refs(expr: &Expr, frame: &Frame) -> Vec<ColumnRef> {
    let mut visitor = ReferenceVisitor {
        frame,
        found: Vec::new(),
        query_depth: 0,
    };
    let _ = expr.visit(&mut visitor);
    visitor.found
}

struct ReferenceVisitor<'f, 'p> {
    frame: &'f Frame<'p>,
    found: Vec<ColumnRef>,
    query_depth: usize,
}

impl Visitor for ReferenceVisitor<'_, '_> {
    type Break = ();

    fn pre_visit_query(&mut self, _query: &Query) -> ControlFlow<()> {
        self.query_depth += 1;
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<()> {
        self.query_depth = self.query_depth.saturating_sub(1);
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if self.query_depth == 0
            && let Some(found) = locate_column(expr, self.frame)
        {
            self.found.push(found);
        }
        ControlFlow::Continue(())
    }
}

/// Window calls and the first aggregate outside them, outside subqueries.
#[derive(Default)]
pub(crate) struct CallSearch<'e> {
    pub windows: Vec<&'e Function>,
    pub first_aggregate: Option<Span>,
}

pub(crate) fn gather_calls<'e>(
    exprs: impl Iterator<Item = &'e Expr>,
) -> CallSearch<'e> {
    let mut search = CallSearch::default();
    for expr in exprs {
        gather_calls_in(expr, &mut search, Inside::Plain);
    }
    search
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    Plain,
    Window,
}

/// A hand walk: the visitor cannot hand out references that outlive it.
fn gather_calls_in<'e>(expr: &'e Expr, search: &mut CallSearch<'e>, inside: Inside) {
    use s2_sql::sqlparser::ast::{FunctionArg, FunctionArgExpr, FunctionArguments};
    match expr {
        Expr::Function(function) => {
            let inside = match &function.over {
                Some(_) => {
                    search.windows.push(function);
                    Inside::Window
                }
                None => {
                    let name = function_name(function);
                    if inside == Inside::Plain
                        && search.first_aggregate.is_none()
                        && AGGREGATE_FUNCTIONS.contains(&name.as_str())
                    {
                        search.first_aggregate = Some(function.span());
                    }
                    inside
                }
            };
            if let FunctionArguments::List(list) = &function.args {
                for argument in &list.args {
                    let (FunctionArg::Unnamed(FunctionArgExpr::Expr(inner))
                    | FunctionArg::Named {
                        arg: FunctionArgExpr::Expr(inner),
                        ..
                    }
                    | FunctionArg::ExprNamed {
                        arg: FunctionArgExpr::Expr(inner),
                        ..
                    }) = argument
                    else {
                        continue;
                    };
                    gather_calls_in(inner, search, inside);
                }
            }
        }
        Expr::Nested(inner)
        | Expr::UnaryOp { expr: inner, .. }
        | Expr::Cast { expr: inner, .. }
        | Expr::IsNull(inner)
        | Expr::IsNotNull(inner)
        | Expr::Collate { expr: inner, .. } => gather_calls_in(inner, search, inside),
        Expr::BinaryOp { left, right, .. } => {
            gather_calls_in(left, search, inside);
            gather_calls_in(right, search, inside);
        }
        Expr::Case {
            operand,
            conditions,
            else_result,
            ..
        } => {
            if let Some(operand) = operand {
                gather_calls_in(operand, search, inside);
            }
            for when in conditions {
                gather_calls_in(&when.condition, search, inside);
                gather_calls_in(&when.result, search, inside);
            }
            if let Some(else_result) = else_result {
                gather_calls_in(else_result, search, inside);
            }
        }
        _ => {}
    }
}
