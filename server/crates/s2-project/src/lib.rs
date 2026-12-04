//! The `ProjectSource` port, snapshot types and the dbt artifact reader.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use s2_catalog::{Catalog, Column, DatabaseName, RelationKey};
use s2_sourcemap::SourceMap;

/// A dbt `unique_id`, e.g. `model.mini_vault.hub_customer`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Model,
    Seed,
    Snapshot,
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Materialization {
    Table,
    View,
    Incremental,
    Ephemeral,
    Other,
}

#[derive(Debug, Clone)]
pub struct ProjectNode {
    pub id: NodeId,
    pub kind: NodeKind,
    pub materialization: Materialization,
    pub relation: RelationKey,
    /// Project-relative; `None` for sources.
    pub template_path: Option<PathBuf>,
    pub template_sql: Option<String>,
    pub compiled_sql: Option<String>,
    pub source_map: Option<SourceMap>,
    pub declared_columns: Vec<Column>,
    pub depends_on: Vec<NodeId>,
}

#[derive(Debug, Clone)]
pub struct ProjectSnapshot {
    pub project_root: PathBuf,
    pub default_database: DatabaseName,
    pub nodes: BTreeMap<NodeId, ProjectNode>,
}

#[derive(Debug, Clone)]
pub struct SnapshotUpdate {
    pub snapshot: ProjectSnapshot,
    pub changed_nodes: Vec<NodeId>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("cannot read {path}: {reason}")]
    Read { path: PathBuf, reason: String },
    #[error("node {node} is invalid: {reason}")]
    InvalidNode { node: String, reason: String },
}

/// Where snapshots come from: the in-process engine, or artifacts on disk.
pub trait ProjectSource {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError>;
    fn refresh_changed_files(
        &mut self,
        changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError>;
}

/// Reads `manifest.json`, `target/compiled` and `*.macro_spans.json`.
#[derive(Debug, Clone)]
pub struct ArtifactReader {
    pub target_directory: PathBuf,
}

impl ArtifactReader {
    pub fn new(target_directory: &Path) -> ArtifactReader {
        ArtifactReader {
            target_directory: target_directory.to_path_buf(),
        }
    }
}

impl ProjectSource for ArtifactReader {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError> {
        Ok(ProjectSnapshot {
            project_root: self.target_directory.clone(),
            default_database: DatabaseName(String::new()),
            nodes: BTreeMap::new(),
        }) // dummy
    }

    fn refresh_changed_files(
        &mut self,
        changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError> {
        let _ = changed_files;
        Ok(SnapshotUpdate {
            snapshot: self.load_project()?,
            changed_nodes: Vec::new(),
        }) // dummy
    }
}

/// Schemas declared in YAML for every node, open where nothing is declared.
pub fn gather_declared_schemas(snapshot: &ProjectSnapshot) -> Catalog {
    let _ = snapshot;
    Catalog::new() // dummy
}
