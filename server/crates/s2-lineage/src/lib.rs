//! Column lineage of one query, given the schemas of the relations it reads (pure, no
//! I/O).
//!
//! Positions are parser spans; convert them with `s2_sql::locate_span`.

use s2_catalog::{RelationKey, SchemaLookup};
use s2_sql::Query;
use s2_sql::sqlparser::tokenizer::Span;

/// A column of a relation outside the query (a table, view or model).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BaseColumn {
    pub relation: RelationKey,
    pub column: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRole {
    Value,
    Condition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transform {
    Copied,
    Renamed,
    Cast,
    Computed,
    Aggregated,
    Windowed,
    Constant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageRole {
    Filter,
    JoinKey,
    GroupKey,
    SortKey,
    WindowPartition,
    WindowOrder,
    Having,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    Certain,
    ThroughUnknownColumns,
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
    pub defined_at: Span,
    /// The expression as SQL text.
    pub expression: String,
    pub transform: Transform,
    pub inputs: Vec<ColumnInput>,
}

/// A column that decides which rows appear rather than what a value is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnUsage {
    pub column: BaseColumn,
    pub role: UsageRole,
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

/// A name in the query and what it resolved to, for hover and go-to-definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub at: Span,
    pub resolves_to: Vec<BaseColumn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    AmbiguousColumn,
    UnknownColumn,
    UnknownRelation,
    DuplicateOutputName,
    UnsupportedSyntax,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageIssue {
    pub kind: IssueKind,
    pub message: String,
    pub at: Span,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryLineage {
    pub outputs: Vec<OutputColumn>,
    pub row_dependencies: Vec<ColumnUsage>,
    pub symbols: Vec<Symbol>,
    pub issues: Vec<LineageIssue>,
}

pub fn trace_query(query: &Query, schemas: &dyn SchemaLookup) -> QueryLineage {
    let _ = (query, schemas);
    QueryLineage::default() // dummy
}
