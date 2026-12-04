//! Project-wide column lineage graph with trace, impact and coverage queries.

use s2_catalog::Catalog;
use s2_lineage::{QueryLineage, UsageRole};
use s2_project::{NodeId, ProjectSnapshot};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ColumnId {
    pub node: NodeId,
    pub column: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Hops(u32),
    Unlimited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceStep {
    pub from: ColumnId,
    pub to: ColumnId,
    pub hop: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnTrace {
    pub start: ColumnId,
    pub steps: Vec<TraceStep>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowUse {
    pub column: ColumnId,
    pub used_by: NodeId,
    pub role: UsageRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImpactReport {
    pub value_flow: Vec<ColumnId>,
    pub row_uses: Vec<RowUse>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntracedColumn {
    pub column: ColumnId,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverageReport {
    pub traced_columns: usize,
    pub untraced: Vec<UntracedColumn>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshReport {
    pub retraced: Vec<NodeId>,
    pub schema_changed: Vec<NodeId>,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectLineage {
    pub nodes: Vec<(NodeId, QueryLineage)>,
}

pub fn build_project_lineage(
    snapshot: &ProjectSnapshot,
    catalog: &mut Catalog,
) -> ProjectLineage {
    let _ = (snapshot, catalog);
    ProjectLineage::default() // dummy
}

impl ProjectLineage {
    pub fn refresh_nodes(
        &mut self,
        changed: &[NodeId],
        snapshot: &ProjectSnapshot,
        catalog: &mut Catalog,
    ) -> RefreshReport {
        let _ = (changed, snapshot, catalog);
        RefreshReport::default() // dummy
    }

    pub fn trace_upstream(&self, column: &ColumnId, depth: Depth) -> ColumnTrace {
        let _ = depth;
        ColumnTrace {
            start: column.clone(),
            steps: Vec::new(),
        } // dummy
    }

    pub fn trace_downstream(&self, column: &ColumnId, depth: Depth) -> ColumnTrace {
        let _ = depth;
        ColumnTrace {
            start: column.clone(),
            steps: Vec::new(),
        } // dummy
    }

    pub fn gather_impact(&self, columns: &[ColumnId]) -> ImpactReport {
        let _ = columns;
        ImpactReport::default() // dummy
    }

    pub fn summarize_coverage(&self) -> CoverageReport {
        CoverageReport::default() // dummy
    }
}
