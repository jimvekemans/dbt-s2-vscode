//! Load, trace and re-render until introspection answers settle; then refresh.

use std::path::PathBuf;

use s2_catalog::Catalog;
use s2_project::{
    NodeId, ProjectError, ProjectSnapshot, ProjectSource, SourceColumns,
    gather_declared_schemas,
};

use crate::{ProjectLineage, RefreshReport, build_project_lineage};

/// Re-render passes after the first trace; a project that still changes after this
/// many is reported as unsettled rather than looped on.
pub const MAX_INTROSPECTION_PASSES: u32 = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Settled {
    #[default]
    Stable,
    PassLimitReached,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntrospectionReport {
    /// Re-render passes that changed something.
    pub passes: u32,
    pub re_rendered: Vec<NodeId>,
    pub settled: Settled,
}

/// One project, traced: what a language server or CLI command reads from.
#[derive(Debug, Clone)]
pub struct IndexedProject {
    pub snapshot: ProjectSnapshot,
    pub catalog: Catalog,
    pub lineage: ProjectLineage,
    pub introspection: IntrospectionReport,
    source_columns: SourceColumns,
}

/// Loads, traces every node, then lets the source re-render the nodes whose
/// introspection answers changed, until they settle.
pub fn index_project(
    source: &mut dyn ProjectSource,
    source_columns: SourceColumns,
) -> Result<IndexedProject, ProjectError> {
    let snapshot = source.load_project()?;
    let mut catalog = gather_declared_schemas(&snapshot, source_columns);
    let lineage = build_project_lineage(&snapshot, &mut catalog);
    let mut project = IndexedProject {
        snapshot,
        catalog,
        lineage,
        introspection: IntrospectionReport::default(),
        source_columns,
    };
    project.introspection = project.settle_introspection(source)?;
    Ok(project)
}

impl IndexedProject {
    /// Recompiles through the source, re-traces what changed, then settles
    /// introspection again.
    pub fn refresh_changed_files(
        &mut self,
        source: &mut dyn ProjectSource,
        changed_files: &[PathBuf],
    ) -> Result<RefreshReport, ProjectError> {
        let update = source.refresh_changed_files(changed_files)?;
        if update.changed_nodes.is_empty() {
            return Ok(RefreshReport::default());
        }
        self.snapshot = update.snapshot;
        self.update_declared_schemas();
        let mut report = self.lineage.refresh_nodes(
            &update.changed_nodes,
            &self.snapshot,
            &mut self.catalog,
        );
        self.introspection = self.settle_introspection(source)?;
        report
            .retraced
            .extend(self.introspection.re_rendered.iter().cloned());
        Ok(report)
    }

    fn settle_introspection(
        &mut self,
        source: &mut dyn ProjectSource,
    ) -> Result<IntrospectionReport, ProjectError> {
        let mut report = IntrospectionReport::default();
        while report.passes < MAX_INTROSPECTION_PASSES {
            let Some(update) = source.refresh_introspection(&self.catalog)? else {
                return Ok(report);
            };
            report.passes += 1;
            report
                .re_rendered
                .extend(update.changed_nodes.iter().cloned());
            self.snapshot = update.snapshot;
            self.lineage.refresh_nodes(
                &update.changed_nodes,
                &self.snapshot,
                &mut self.catalog,
            );
        }
        report.settled = Settled::PassLimitReached;
        Ok(report)
    }

    /// Sources and seeds are read from the catalog, so their declarations go in first.
    fn update_declared_schemas(&mut self) {
        let declared = gather_declared_schemas(&self.snapshot, self.source_columns);
        for (key, schema) in declared.relations() {
            self.catalog
                .update_or_create_relation(key.clone(), schema.clone());
        }
    }
}
