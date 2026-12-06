//! Column lineage of one query, given the schemas of the relations it reads (pure, no
//! I/O).
//!
//! Positions are parser spans; convert them with `s2_sql::locate_span`.

mod expr;
mod naming;
mod query;
mod scope;
mod shape;
mod typing;
mod visible;

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use s2_catalog::{
    Column, ColumnOrder, Completeness, DatabaseName, RelationKey, RelationSchema,
    SchemaLookup, SchemaOrigin,
};
use s2_sql::sqlparser::tokenizer::Span;
use s2_sql::{Query, SqlText};
use s2_types::WhyNot;

use crate::query::{TracedQuery, Tracer};
use crate::scope::ScopeColumn;

pub use visible::{
    InputOrigin, JoinUnderCursor, Reading, SelectAlias, VisibleColumn, VisibleCte,
    VisibleInput, VisibleNames, gather_visible_names,
};

pub use shape::{
    Block, BlockId, BlockInput, BlockOutput, ColumnRef, Condition, GroupKey, Grouping,
    InputSource, Join, JoinKind, NullHandling, OutputSource, QueryShape, SelectBlock,
    SetKind, SetOperationBlock, Subquery, Window,
};

/// What the resolver needs besides the query.
pub struct LineageContext<'a> {
    pub schemas: &'a dyn SchemaLookup,
    /// Applied to one-part table names that are not CTEs.
    pub default_database: DatabaseName,
    /// The relation this query writes to, so that reading it is recognised.
    pub model: Option<RelationKey>,
    /// CTEs that stand for another model (dbt's ephemeral models): their bodies are
    /// skipped and they read as that model's relation, so lineage stops there.
    pub injected_models: &'a [InjectedModel],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectedModel {
    /// Case-insensitive, e.g. `__dbt__cte__customer_names`.
    pub cte_name: String,
    pub relation: RelationKey,
}

/// A column of a relation outside the query (a table, view or model).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BaseColumn {
    pub relation: RelationKey,
    pub column: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InputRole {
    Value,
    Condition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Transform {
    Constant,
    Copied,
    Renamed,
    Cast,
    Computed,
    Aggregated,
    Windowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UsageRole {
    Filter,
    JoinKey,
    GroupKey,
    SortKey,
    Having,
}

/// Ordered from most to least certain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Confidence {
    Certain,
    /// Attributed to a relation whose columns are not all known.
    ThroughUnknownColumns,
    /// Several relations could supply the column; all candidates are listed.
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInput {
    pub column: BaseColumn,
    pub role: InputRole,
    pub confidence: Confidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputColumn {
    pub name: String,
    /// The select item, or the star that produced the column.
    pub defined_at: Span,
    /// The select item that computes the value, behind any stars.
    pub computed_at: Span,
    /// The expression as SQL text.
    pub expression: String,
    /// End to end, from the base columns to this output.
    pub transform: Transform,
    /// As `s2-types` proves it, in SingleStore's spelling; a copy keeps the spelling it
    /// was declared with.
    pub data_type: Option<String>,
    /// Why `data_type` is `None`.
    pub type_not_known: Option<WhyNot>,
    pub inputs: Vec<ColumnInput>,
}

/// The query's result as a relation, ready to register in the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputSchema {
    pub columns: Vec<Column>,
    pub completeness: Completeness,
    pub order: ColumnOrder,
    /// Relations whose unknown columns a star carries into the result.
    pub unknown_columns_from: Vec<RelationKey>,
}

impl OutputSchema {
    pub fn to_relation_schema(&self) -> RelationSchema {
        RelationSchema {
            columns: self.columns.clone(),
            completeness: self.completeness,
            order: self.order,
            origin: SchemaOrigin::Inferred,
        }
    }
}

/// A column that decides which rows appear rather than what a value is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnUsage {
    pub column: BaseColumn,
    pub role: UsageRole,
    pub confidence: Confidence,
    pub at: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadKind {
    Upstream,
    /// The model reads the relation it writes (incremental models).
    OwnRelation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationRead {
    pub relation: RelationKey,
    pub kind: ReadKind,
    pub at: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Relation,
    Cte,
    TableAlias,
    Column,
    ColumnAlias,
}

/// One hop from a name: a definition in this query, or something outside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolTarget {
    Definition(Span),
    Column(BaseColumn),
    Relation(RelationKey),
}

/// A name in the query and what it resolves to; no targets means unresolved, several
/// mean ambiguous.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub at: Span,
    pub targets: Vec<SymbolTarget>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IssueKind {
    AmbiguousColumn,
    UnknownColumn,
    UnknownRelation,
    DuplicateOutputName,
    UnionAlignedByName,
    UnionWidthMismatch,
    UnsupportedSyntax,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageIssue {
    pub kind: IssueKind,
    pub message: String,
    pub at: Span,
}

/// Whether a column reference names no input's column, or a column of several.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupOutcome {
    Unknown,
    Ambiguous,
}

/// An input a column reference was looked up in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookupInput {
    /// The alias, else the table or CTE name.
    pub name: String,
    pub columns: Vec<String>,
    /// `Open` when the input may have columns beyond `columns`.
    pub completeness: Completeness,
}

/// A column reference that names no column, or a column of more than one input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnLookup {
    /// As written, without its qualifier.
    pub name: String,
    pub at: Span,
    /// `a` or `db.a` when written.
    pub qualifier: Option<String>,
    pub outcome: LookupOutcome,
    /// `Unknown`: every input the column could come from, nearest select first.
    /// `Ambiguous`: the inputs that have it.
    pub inputs: Vec<LookupInput>,
}

/// A relation name that is no CTE and not in the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationLookup {
    /// The name as written, parts joined by `.`.
    pub written: String,
    pub at: Span,
    /// The CTEs visible where it is read, nearest query first.
    pub visible_ctes: Vec<String>,
}

/// Two columns compared with `=` in a join condition, each traced to the relation it
/// is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinPair {
    pub left: BaseColumn,
    pub right: BaseColumn,
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryLineage {
    pub outputs: Vec<OutputColumn>,
    pub schema: OutputSchema,
    /// Of every scope that feeds the result, deduplicated by column and role.
    pub row_dependencies: Vec<ColumnUsage>,
    pub relations_read: Vec<RelationRead>,
    /// In source order.
    pub symbols: Vec<Symbol>,
    pub issues: Vec<LineageIssue>,
    /// References in any scope that only a relation's unknown columns can supply,
    /// whether or not they reach the result; sorted, deduplicated.
    pub unknown_column_reads: Vec<BaseColumn>,
    pub shape: QueryShape,
    /// The column references behind `UnknownColumn` and `AmbiguousColumn` issues
    /// that are certain: every input involved has all its columns known, or several
    /// inputs know the column.
    pub column_lookups: Vec<ColumnLookup>,
    /// The names behind `UnknownRelation` issues.
    pub relation_lookups: Vec<RelationLookup>,
    /// Of every join condition, in the order they are traced.
    pub join_pairs: Vec<JoinPair>,
}

/// `text` is what the query was parsed from: unaliased select items are named by it.
pub fn trace_query(
    query: &Query,
    text: &SqlText,
    context: &LineageContext,
) -> QueryLineage {
    let mut tracer = Tracer::new(context, text);
    let traced = tracer.trace_query(query, None);
    tracer.report_duplicate_names(&traced.columns);
    let outputs = traced.columns.iter().map(prepare_output).collect();
    let schema = prepare_schema(&traced);
    let mut symbols = tracer.symbols;
    symbols.sort_by_key(|symbol| (symbol.at.start.line, symbol.at.start.column));
    QueryLineage {
        outputs,
        schema,
        row_dependencies: standardize_usages(traced.row_dependencies),
        relations_read: standardize_reads(tracer.reads),
        symbols,
        issues: tracer.issues,
        unknown_column_reads: standardize_unknown_reads(tracer.unknown_column_reads),
        shape: QueryShape {
            blocks: tracer.shape.blocks,
            root: traced.block,
        },
        column_lookups: tracer.column_lookups,
        relation_lookups: tracer.relation_lookups,
        join_pairs: tracer.join_pairs,
    }
}

fn standardize_unknown_reads(mut reads: Vec<BaseColumn>) -> Vec<BaseColumn> {
    reads.sort();
    reads.dedup();
    reads
}

fn prepare_output(column: &ScopeColumn) -> OutputColumn {
    let defined_at = match column.target {
        SymbolTarget::Definition(at) => at,
        _ => Span::empty(),
    };
    OutputColumn {
        name: column.name.clone(),
        defined_at,
        computed_at: column.computed_at,
        expression: column.expression.clone(),
        transform: column.lineage.transform,
        data_type: column.lineage.data_type.clone().ok(),
        type_not_known: column.lineage.data_type.clone().err(),
        inputs: column.lineage.inputs.clone(),
    }
}

fn prepare_schema(traced: &TracedQuery) -> OutputSchema {
    let columns = traced
        .columns
        .iter()
        .map(|column| Column {
            name: column.name.clone(),
            data_type: column.lineage.data_type.clone().ok(),
        })
        .collect();
    let mut unknown_columns_from: Vec<RelationKey> = Vec::new();
    for key in traced.unknown.iter().flat_map(|unknown| unknown.keys()) {
        if !unknown_columns_from.contains(key) {
            unknown_columns_from.push(key.clone());
        }
    }
    let completeness = match traced.unknown {
        Some(_) => Completeness::Open,
        None => Completeness::Closed,
    };
    OutputSchema {
        columns,
        completeness,
        order: traced.order,
        unknown_columns_from,
    }
}

/// One usage per column and role, the first occurrence kept.
pub(crate) fn standardize_usages(usages: Vec<ColumnUsage>) -> Vec<ColumnUsage> {
    let mut seen = HashSet::new();
    usages
        .into_iter()
        .filter(|usage| seen.insert((usage.column.clone(), usage.role)))
        .collect()
}

fn standardize_reads(reads: Vec<RelationRead>) -> Vec<RelationRead> {
    let mut seen = HashSet::new();
    reads
        .into_iter()
        .filter(|read| seen.insert(read.relation.clone()))
        .collect()
}
