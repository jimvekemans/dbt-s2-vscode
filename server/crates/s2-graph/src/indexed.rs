//! Load, trace and re-render until introspection answers settle; then refresh.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use s2_catalog::{Catalog, Completeness, RelationKey, SchemaLookup, SchemaOrigin};
use s2_lineage::{BaseColumn, IssueKind};
use s2_project::{
    NodeId, NodeKind, ProjectError, ProjectSnapshot, ProjectSource, SourceColumns,
    gather_declared_schemas,
};

use crate::build::{build_unindexed, fold_key};
use crate::partial::gather_partial_sources;
use crate::{CoverageReport, PartialSource, ProjectLineage, RefreshReport};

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
    partial_sources: Vec<PartialSource>,
    /// Columns read from the warehouse; they outrank YAML in `catalog`.
    warehouse: Catalog,
}

/// Loads, traces every node, then lets the source re-render the nodes whose
/// introspection answers changed, until they settle.
pub fn index_project(
    source: &mut dyn ProjectSource,
    source_columns: SourceColumns,
) -> Result<IndexedProject, ProjectError> {
    let snapshot = source.load_project()?;
    let mut catalog = gather_declared_schemas(&snapshot, source_columns);
    let lineage = build_unindexed(&snapshot, &mut catalog);
    let mut project = IndexedProject {
        snapshot,
        catalog,
        lineage,
        introspection: IntrospectionReport::default(),
        source_columns,
        partial_sources: Vec::new(),
        warehouse: Catalog::new(),
    };
    project.introspection = project.settle_introspection(source)?;
    if source_columns == SourceColumns::Auto {
        project.update_partial_sources();
    }
    project.lineage.rebuild_index();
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
        self.snapshot = update.snapshot;
        if update.changed_nodes.is_empty() {
            return Ok(RefreshReport::default());
        }
        self.update_declared_schemas();
        let unlisted_before = self.gather_unlisted_reads();
        let mut report = self.lineage.retrace_nodes(
            &update.changed_nodes,
            &self.snapshot,
            &mut self.catalog,
        );
        self.introspection = self.settle_introspection(source)?;
        report
            .retraced
            .extend(self.introspection.re_rendered.iter().cloned());
        if self.may_prove_other_sources_partial(&report.retraced, &unlisted_before) {
            report.retraced.extend(self.update_partial_sources());
        }
        self.lineage.rebuild_index();
        Ok(report)
    }

    /// Puts these warehouse columns in place of the previous ones (a relation no longer
    /// among them falls back to its YAML), re-traces the sources that changed and the
    /// models reading them, then settles introspection again.
    pub fn apply_warehouse_schemas(
        &mut self,
        source: &mut dyn ProjectSource,
        schemas: Catalog,
    ) -> Result<RefreshReport, ProjectError> {
        let changed = self.replace_warehouse_schemas(schemas);
        let retrace = self.gather_readers_of(&changed);
        let mut report =
            self.lineage
                .retrace_nodes(&retrace, &self.snapshot, &mut self.catalog);
        self.introspection = self.settle_introspection(source)?;
        report
            .retraced
            .extend(self.introspection.re_rendered.iter().cloned());
        if self.source_columns == SourceColumns::Auto {
            report.retraced.extend(self.update_partial_sources());
        }
        self.lineage.rebuild_index();
        Ok(report)
    }

    /// The columns last read from the warehouse.
    pub fn warehouse_schemas(&self) -> &Catalog {
        &self.warehouse
    }

    /// Returns the relations whose schema differs now, types included.
    fn replace_warehouse_schemas(&mut self, schemas: Catalog) -> Vec<RelationKey> {
        let previous = std::mem::replace(&mut self.warehouse, schemas);
        let declared = gather_declared_schemas(&self.snapshot, self.source_columns);
        let mut changed = Vec::new();
        for (key, _) in previous.relations() {
            if self.warehouse.find_relation(key).is_some() {
                continue;
            }
            match declared.find_relation(key) {
                Some((_, schema)) => {
                    self.catalog.replace_relation(key.clone(), schema.clone());
                }
                None => {
                    self.catalog.remove_relation(key);
                }
            }
            changed.push(key.clone());
        }
        for (key, schema) in self.warehouse.relations() {
            let before = self
                .catalog
                .find_relation(key)
                .map(|(_, found)| found.clone());
            self.catalog
                .update_or_create_relation(key.clone(), schema.clone());
            let after = self
                .catalog
                .find_relation(key)
                .map(|(_, found)| found.clone());
            if before != after {
                changed.push(key.clone());
            }
        }
        changed
    }

    /// The sources and seeds writing these relations, and the nodes that read them.
    fn gather_readers_of(&self, relations: &[RelationKey]) -> Vec<NodeId> {
        let folded: BTreeSet<RelationKey> = relations.iter().map(fold_key).collect();
        let mut nodes = Vec::new();
        for node in self.snapshot.enabled_nodes() {
            if !folded.contains(&fold_key(&node.relation)) {
                continue;
            }
            nodes.push(node.id.clone());
            nodes.extend(self.lineage.children_of(&node.id).iter().cloned());
        }
        nodes.sort();
        nodes.dedup();
        nodes
    }

    /// Coverage, with the sources the project proves partial.
    pub fn summarize_coverage(&self) -> CoverageReport {
        let mut report = self.lineage.summarize_coverage(&self.snapshot);
        report.partial_sources = self.partial_sources.clone();
        report
    }

    /// Which sources are partial can only change when a retraced node now reads other
    /// unlisted columns than before, or a source changed.
    fn may_prove_other_sources_partial(
        &self,
        retraced: &[NodeId],
        unlisted_before: &BTreeMap<NodeId, UnlistedReads>,
    ) -> bool {
        if self.source_columns != SourceColumns::Auto {
            return false;
        }
        let unlisted_now = self.gather_unlisted_reads();
        let reads_changed =
            |id: &NodeId| unlisted_before.get(id) != unlisted_now.get(id);
        let is_source = |id: &NodeId| {
            self.snapshot.nodes.get(id).is_some_and(|node| {
                matches!(node.kind, NodeKind::Source | NodeKind::Seed)
            })
        };
        retraced.iter().any(|id| reads_changed(id) || is_source(id))
    }

    /// Per node that has any: the columns it reads through a relation's unknown
    /// columns, and the references nothing resolves.
    fn gather_unlisted_reads(&self) -> BTreeMap<NodeId, UnlistedReads> {
        let mut unlisted = BTreeMap::new();
        for node in self.lineage.nodes() {
            let mut reads = UnlistedReads::default();
            for variant in &node.variants {
                let lineage = &variant.lineage;
                reads
                    .through_unknown
                    .extend(lineage.unknown_column_reads.iter().cloned());
                let unresolved = lineage
                    .issues
                    .iter()
                    .filter(|issue| issue.kind == IssueKind::UnknownColumn)
                    .map(|issue| issue.message.clone());
                reads.unresolved.extend(unresolved);
            }
            if reads != UnlistedReads::default() {
                unlisted.insert(node.summary.id.clone(), reads);
            }
        }
        unlisted
    }

    /// Opens the sources the project proves partial and closes those it no longer
    /// does; returns the nodes retraced because of it.
    fn update_partial_sources(&mut self) -> Vec<NodeId> {
        let found = gather_partial_sources(&self.snapshot, &self.warehouse);
        let was_partial: Vec<NodeId> = gather_partial_ids(&self.partial_sources);
        let now_partial: Vec<NodeId> = gather_partial_ids(&found);
        let closed_again = was_partial.iter().filter(|id| !now_partial.contains(id));
        let opened = now_partial.iter().filter(|id| !was_partial.contains(id));
        let flipped: Vec<NodeId> = closed_again.chain(opened).cloned().collect();
        self.partial_sources = found;
        for id in &flipped {
            let completeness = match now_partial.contains(id) {
                true => Completeness::Open,
                false => Completeness::Closed,
            };
            self.update_source_completeness(id, completeness);
        }
        if flipped.is_empty() {
            return Vec::new();
        }
        let refreshed =
            self.lineage
                .retrace_nodes(&flipped, &self.snapshot, &mut self.catalog);
        refreshed.retraced
    }

    /// Warehouse columns are complete by fact and stay closed.
    fn update_source_completeness(&mut self, id: &NodeId, completeness: Completeness) {
        let Some(node) = self.snapshot.nodes.get(id) else {
            return;
        };
        let Some((key, schema)) = self.catalog.find_relation(&node.relation) else {
            return;
        };
        if schema.origin == SchemaOrigin::Warehouse {
            return;
        }
        let mut schema = schema.clone();
        schema.completeness = completeness;
        self.catalog.update_or_create_relation(key.clone(), schema);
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
            self.lineage.retrace_nodes(
                &update.changed_nodes,
                &self.snapshot,
                &mut self.catalog,
            );
        }
        report.settled = Settled::PassLimitReached;
        Ok(report)
    }

    /// Sources and seeds are read from the catalog, so their declarations go in first;
    /// warehouse columns outrank them there.
    fn update_declared_schemas(&mut self) {
        let declared = gather_declared_schemas(&self.snapshot, self.source_columns);
        for (key, schema) in declared.relations() {
            self.catalog
                .update_or_create_relation(key.clone(), schema.clone());
        }
        for id in gather_partial_ids(&self.partial_sources) {
            self.update_source_completeness(&id, Completeness::Open);
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct UnlistedReads {
    through_unknown: BTreeSet<BaseColumn>,
    unresolved: BTreeSet<String>,
}

fn gather_partial_ids(partial_sources: &[PartialSource]) -> Vec<NodeId> {
    partial_sources
        .iter()
        .map(|partial| partial.node.clone())
        .collect()
}
