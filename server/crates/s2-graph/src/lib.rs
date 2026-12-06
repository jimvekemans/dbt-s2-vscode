//! Project-wide column lineage graph with trace, impact and coverage queries.

mod buffer;
mod build;
mod coverage;
mod index;
mod indexed;
mod partial;
mod queries;
mod turns;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

use s2_catalog::{Completeness, RelationKey};
use s2_lineage::{
    Confidence, InputRole, IssueKind, QueryLineage, Transform, UsageRole,
};
use s2_project::{Materialization, NodeId, NodeKind, RenderVariant};

pub use build::build_project_lineage;
pub use indexed::{
    IndexedProject, IntrospectionReport, MAX_INTROSPECTION_PASSES, Settled,
    index_project,
};

/// A column of a node; the name is lowercased, as SingleStore compares them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ColumnId {
    pub node: NodeId,
    pub column: String,
}

impl ColumnId {
    pub fn new(node: &NodeId, column: &str) -> ColumnId {
        ColumnId {
            node: node.clone(),
            column: column.to_lowercase(),
        }
    }
}

/// How many edges (models crossed) a query follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Hops(u32),
    Unlimited,
}

impl Depth {
    fn allows(self, hop: u32) -> bool {
        match self {
            Depth::Hops(limit) => hop <= limit,
            Depth::Unlimited => true,
        }
    }
}

/// `from` feeds the value of `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnEdge {
    pub from: ColumnId,
    pub to: ColumnId,
    pub role: InputRole,
    pub transform: Transform,
    pub confidence: Confidence,
    /// The render variants this edge appears in.
    pub variants: Vec<RenderVariant>,
}

/// `column` decides which rows `node` has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowEdge {
    pub column: ColumnId,
    pub node: NodeId,
    pub role: UsageRole,
    pub confidence: Confidence,
    pub variants: Vec<RenderVariant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeStatus {
    /// A source or seed: columns come from YAML or the CSV header.
    Declared,
    Traced,
    NotCompiled,
    ParseFailed,
    NoModelQuery,
    /// The resolver panicked; caught so one model cannot stop the project.
    TraceFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UntracedReason {
    NodeNotCompiled,
    NodeNotParsed,
    NoModelQuery,
    TraceFailed,
    /// Not a constant, yet no input column resolved.
    InputsUnresolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnCoverage {
    /// A source or seed column: where lineage starts.
    Declared,
    /// The least certain input decides.
    Traced(Confidence),
    Untraced(UntracedReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeColumn {
    pub name: String,
    pub data_type: Option<String>,
    pub coverage: ColumnCoverage,
    /// Why it is untraced, when there is more to say than the reason.
    pub detail: Option<String>,
}

/// What a graph panel shows about a node without its lineage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSummary {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    pub relation: RelationKey,
    pub materialization: Materialization,
    pub node_color: Option<String>,
    pub tags: Vec<String>,
    pub depends_on: Vec<NodeId>,
    pub documented_columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariantLineage {
    pub variant: RenderVariant,
    pub lineage: QueryLineage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeLineage {
    pub summary: NodeSummary,
    pub status: NodeStatus,
    /// Render or parse problems, also for a variant that failed while another traced.
    pub problems: Vec<String>,
    pub columns: Vec<NodeColumn>,
    pub completeness: Completeness,
    pub variants: Vec<VariantLineage>,
}

impl NodeLineage {
    pub fn find_column(&self, name: &str) -> Option<&NodeColumn> {
        self.columns
            .iter()
            .find(|column| column.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceStep {
    pub edge: ColumnEdge,
    /// 1 for the start column's direct neighbours.
    pub hop: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnTrace {
    pub start: ColumnId,
    /// Breadth first: by hop, then in edge order.
    pub steps: Vec<TraceStep>,
    /// The depth limit cut off further edges; ask again from the last columns.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpactedColumn {
    pub column: ColumnId,
    pub hop: u32,
}

/// The rows of `node` depend on `column`, which a changed column flows into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowUse {
    pub column: ColumnId,
    pub node: NodeId,
    pub role: UsageRole,
}

/// The impact inside one database (a layer such as staging, vault or marts).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImpactLayer {
    pub database: String,
    pub value_flow: Vec<ImpactedColumn>,
    pub row_uses: Vec<RowUse>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImpactReport {
    pub changed: Vec<ColumnId>,
    /// In order of the nearest impact.
    pub layers: Vec<ImpactLayer>,
}

/// What an [`ImpactReport`] of one column adds up to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImpactCounts {
    /// The columns its value flows into.
    pub columns: usize,
    /// The models those columns are in.
    pub models: usize,
    /// The models whose rows depend on it or on one of those columns.
    pub row_use_models: usize,
}

/// How far around a node to look, in node hops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reach {
    pub upstream: Depth,
    pub downstream: Depth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeighbourNode {
    pub summary: NodeSummary,
    pub status: NodeStatus,
    pub columns: Vec<NodeColumn>,
    /// Negative upstream, positive downstream, 0 for the centre.
    pub distance: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Neighbourhood {
    pub nodes: Vec<NeighbourNode>,
    /// `(upstream, downstream)` pairs among `nodes`.
    pub node_edges: Vec<(NodeId, NodeId)>,
    pub column_edges: Vec<ColumnEdge>,
    pub row_edges: Vec<RowEdge>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColumnCounts {
    pub certain: usize,
    pub through_unknown_columns: usize,
    pub ambiguous: usize,
    pub untraced: usize,
}

impl ColumnCounts {
    pub fn total(&self) -> usize {
        self.certain + self.through_unknown_columns + self.ambiguous + self.untraced
    }
}

/// Whether the YAML-declared columns of a model all appear in its inferred output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentedCheck {
    Undocumented,
    NotTraced,
    AllInferred,
    Missing(Vec<MissingColumn>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingColumn {
    pub name: String,
    pub reason: MissingReason,
}

/// Why a documented column is not in the inferred output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MissingReason {
    /// The compiled SQL never names it: the YAML is stale.
    NotInSql,
    /// The SQL names it, yet the result does not carry it: renamed, only filtered or
    /// joined on, or left out of the outer select. The YAML is stale.
    DroppedBySql,
    /// The result is open: a star over a partial or unknown relation may carry it,
    /// which only the warehouse can confirm.
    ThroughOpenStar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeCoverage {
    pub node: NodeId,
    pub status: NodeStatus,
    pub columns: ColumnCounts,
    pub documented: DocumentedCheck,
    pub issues: BTreeMap<IssueKind, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntracedColumn {
    pub column: ColumnId,
    pub reason: UntracedReason,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoverageTotals {
    pub models: usize,
    pub compiled: usize,
    pub parsed: usize,
    pub traced: usize,
    pub columns: ColumnCounts,
    pub documented_models: usize,
    pub documented_all_inferred: usize,
    /// Models with documented columns missing from the inferred output.
    pub documented_missing: usize,
}

/// A source or seed that a model reads a column of that its YAML does not list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartialSource {
    pub node: NodeId,
    pub missing_columns: Vec<String>,
    /// The models that read the missing columns.
    pub read_by: Vec<NodeId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverageReport {
    /// Models and snapshots, in dependency order.
    pub nodes: Vec<NodeCoverage>,
    pub totals: CoverageTotals,
    pub untraced: Vec<UntracedColumn>,
    pub node_statuses: BTreeMap<NodeStatus, usize>,
    pub lineage_issues: BTreeMap<IssueKind, usize>,
    /// Documented columns missing from the inferred output, by reason.
    pub documented_missing_by_reason: BTreeMap<MissingReason, usize>,
    /// Under `SourceColumns::Auto`: the sources the project proves partial.
    pub partial_sources: Vec<PartialSource>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshReport {
    pub retraced: Vec<NodeId>,
    pub schema_changed: Vec<NodeId>,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectLineage {
    nodes: BTreeMap<NodeId, NodeLineage>,
    /// Dependency order: every node after the nodes it reads.
    order: Vec<NodeId>,
    children: HashMap<NodeId, Vec<NodeId>>,
    /// Lowercased relation key to the node that writes it.
    relations: HashMap<RelationKey, NodeId>,
    column_edges: Vec<ColumnEdge>,
    row_edges: Vec<RowEdge>,
    upstream: HashMap<ColumnId, Vec<usize>>,
    downstream: HashMap<ColumnId, Vec<usize>>,
    row_uses: HashMap<ColumnId, Vec<usize>>,
}

impl ProjectLineage {
    pub fn find_node(&self, id: &NodeId) -> Option<&NodeLineage> {
        self.nodes.get(id)
    }

    /// In dependency order.
    pub fn nodes(&self) -> impl Iterator<Item = &NodeLineage> {
        self.order.iter().filter_map(|id| self.nodes.get(id))
    }

    /// Every column edge, in dependency order of the downstream node.
    pub fn column_edges(&self) -> &[ColumnEdge] {
        &self.column_edges
    }

    /// Every row dependency, in dependency order of the node.
    pub fn row_edges(&self) -> &[RowEdge] {
        &self.row_edges
    }

    /// One hop up: the edges into `column`.
    pub fn upstream_edges(&self, column: &ColumnId) -> Vec<&ColumnEdge> {
        self.edges_at(&self.upstream, column)
    }

    /// One hop down: the edges out of `column`.
    pub fn downstream_edges(&self, column: &ColumnId) -> Vec<&ColumnEdge> {
        self.edges_at(&self.downstream, column)
    }

    /// The nodes that read `id` directly.
    pub fn children_of(&self, id: &NodeId) -> &[NodeId] {
        self.children.get(id).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn row_uses_of(&self, column: &ColumnId) -> Vec<&RowEdge> {
        let indexes = self.row_uses.get(column).map(Vec::as_slice);
        indexes
            .unwrap_or_default()
            .iter()
            .map(|index| &self.row_edges[*index])
            .collect()
    }

    fn edges_at(
        &self,
        index: &HashMap<ColumnId, Vec<usize>>,
        column: &ColumnId,
    ) -> Vec<&ColumnEdge> {
        let indexes = index.get(column).map(Vec::as_slice);
        indexes
            .unwrap_or_default()
            .iter()
            .map(|index| &self.column_edges[*index])
            .collect()
    }
}
