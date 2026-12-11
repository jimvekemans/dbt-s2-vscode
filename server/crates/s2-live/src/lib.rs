//! Live mode over the read-only port: catalog sync, the file that keeps its result,
//! the report of what the warehouse knows that the YAML does not, and previews:
//! statement resolution, result pages and their header.
//!
//! Nothing here connects: every statement goes through a [`s2_warehouse::Warehouse`]
//! the caller hands in.

mod apply;
mod check;
mod drift;
mod explain;
mod file;
mod header;
mod page;
mod relations;
mod report;
mod shape;
mod statement;
mod sync;
mod upstream;

#[cfg(test)]
mod preview_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

use s2_catalog::{ConversionLevel, RelationKey};
use s2_project::NodeId;

pub use apply::{
    CertainShare, SnapshotChanges, apply_snapshot_to_project, apply_warehouse_snapshot,
    measure_certain_share,
};
pub use check::{
    CheckOutcome, ColumnDifference, EngineColumn, ErrorTarget, check_against_warehouse,
    compare_engine_columns, find_near_text, locate_warehouse_error,
};
pub use drift::{
    AbsentColumn, DriftReport, MissingRelation, OutsideRelation, UndeclaredColumn,
    compare_declared_with_warehouse,
};
pub use explain::{
    PlanFailure, ReadPlan, explain_resolved, explain_select, profile_resolved,
    profile_select, render_profile_prompt,
};
pub use file::{
    SnapshotFileError, WarehouseAddress, prepare_snapshot_path,
    read_warehouse_snapshot, write_warehouse_snapshot,
};
pub use header::{
    HeaderFacts, MoreRows, PreviewEnd, SavedState, describe_rejection, describe_rows,
    describe_size, group_thousands, render_result_header,
};
pub use page::{
    CELL_TEXT_LIMIT, CellKind, ResultCell, ResultColumn, ResultPage, read_cell_text,
    render_page_json, shape_result_page,
};
pub use relations::{
    describe_relation_without_columns, gather_relations_to_sync,
    gather_relations_without_columns,
};
pub use report::{ReportContext, render_sync_report};
pub use shape::{
    PreviewShape, ShapedPreview, shape_preview, shape_preview_statement,
    shape_statement,
};
pub use statement::{
    CannotResolve, MainQueryCte, MissingTables, ResolvedStatement, StatementRequest,
    StatementScope, TableLookup, TableReads, TemplateSpot, VariantChoice,
    WarehouseTables, gather_main_query_ctes, gather_table_reads, resolve_statement,
};
pub use sync::sync_catalog;
pub use upstream::{
    INLINE_LIMIT, OnTheFly, SharedBuild, Substitution, UpstreamPolicy,
    describe_substitutions,
};

/// A relation sync reads, and why: a source declares it, a macro asked about it, or
/// both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationToSync {
    pub relation: RelationKey,
    pub source: Option<DeclaringSource>,
    /// Models whose render asked for its columns.
    pub asked_by: Vec<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaringSource {
    pub node: NodeId,
    /// The `name:` of the source in YAML, e.g. `shop`.
    pub source_name: String,
    /// The `name:` of the table under it, e.g. `raw_orders`.
    pub table_name: String,
    /// Project-relative.
    pub yaml_path: Option<PathBuf>,
}

impl DeclaringSource {
    /// As users write it in `source()`: `shop.raw_orders`.
    pub fn display(&self) -> String {
        format!("{}.{}", self.source_name, self.table_name)
    }
}

/// One column as `information_schema.columns` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarehouseColumn {
    pub name: String,
    /// `column_type`, e.g. `bigint(20) unsigned`, `decimal(18,2)`.
    pub column_type: String,
    pub nullable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotFoundReason {
    /// No columns came back: the table does not exist, or the user may not read it.
    NoColumns,
    /// The name holds a control character, so it was not sent.
    NameNotSent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WarehouseRelation {
    /// In table order.
    Found(Vec<WarehouseColumn>),
    NotFound(NotFoundReason),
}

/// What one sync read: every relation asked for, found or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarehouseSnapshot {
    pub read_at: SystemTime,
    pub relations: BTreeMap<RelationKey, WarehouseRelation>,
    /// How the warehouse converted values when this was read; `None` when it was not
    /// known, or the file that kept it did not say.
    pub conversion_level: Option<ConversionLevel>,
}

impl WarehouseSnapshot {
    pub fn count_found(&self) -> usize {
        self.relations
            .values()
            .filter(|relation| matches!(relation, WarehouseRelation::Found(_)))
            .count()
    }
}
