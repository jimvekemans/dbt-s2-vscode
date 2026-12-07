//! The `ProjectSource` port, snapshot types and the dbt artifact reader.

mod artifacts;
mod manifest;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;

use s2_catalog::{
    Catalog, Column, ColumnOrder, Completeness, DatabaseName, RelationKey,
    RelationSchema, SchemaOrigin,
};
use s2_sourcemap::SourceMap;

pub use artifacts::{
    ArtifactProject, gather_changed_nodes, prepare_snapshot_from_manifest,
};

/// A dbt `unique_id`, e.g. `model.mini_vault.hub_customer`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    Seed,
    Other,
}

/// Incremental models render differently on a normal run and on `--full-refresh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RenderVariant {
    Normal,
    FullRefresh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredColumn {
    pub name: String,
    pub data_type: Option<String>,
    pub description: String,
}

/// The dbt config keys the extension shows, including the SingleStore fork's. A key
/// written as a string is a one-item list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeConfig {
    pub enabled: bool,
    pub materialization: Materialization,
    pub shard_key: Vec<String>,
    pub sort_key: Vec<String>,
    pub chunks: Option<i64>,
    pub full_refresh_strategy: Option<String>,
    pub tags: Vec<String>,
    /// `docs.node_color`.
    pub node_color: Option<String>,
    pub primary_key: Vec<String>,
    pub unique_table_key: Vec<String>,
    pub fulltext_key: Vec<String>,
    pub unique_key: Vec<String>,
    pub indexes: Vec<IndexSetting>,
    /// From `reference`.
    pub table_kind: TableKind,
    /// From `storage_type`.
    pub storage: Storage,
    pub incremental_strategy: Option<String>,
    pub chunk_output_by: Option<String>,
    pub contract: Contract,
    /// `meta.dbt_s2.allow`: lint rules this model opts out of.
    pub allowed_rules: Vec<String>,
    /// The settings something that reads the environment set, whose values this config
    /// does not keep, with the text that set each when it is known.
    pub from_environment: BTreeMap<String, Option<String>>,
}

/// A setting that holds text from a render: its key, the key of `config()` or of a
/// properties file that sets it, and the texts it holds, none when it is not set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    pub config_key: &'static str,
    pub texts: Vec<String>,
}

impl NodeConfig {
    /// Every field of the config but the few that nothing decides. Naming each field here
    /// is what makes a new one a decision: it is a setting, or it is listed as not.
    pub fn settings(&self) -> Vec<Setting> {
        let NodeConfig {
            // A truth value, a kind from a closed list, and the record of what was dropped.
            enabled: _,
            materialization: _,
            contract: _,
            from_environment: _,
            shard_key,
            sort_key,
            chunks,
            full_refresh_strategy,
            tags,
            node_color,
            primary_key,
            unique_table_key,
            fulltext_key,
            unique_key,
            indexes,
            table_kind,
            storage,
            incremental_strategy,
            chunk_output_by,
            allowed_rules,
        } = self;
        let setting =
            |key: &'static str, config_key: &'static str, texts: Vec<String>| Setting {
                key,
                config_key,
                texts,
            };
        let one = |text: &Option<String>| text.iter().cloned().collect::<Vec<String>>();
        vec![
            setting("shard_key", "shard_key", shard_key.clone()),
            setting("sort_key", "sort_key", sort_key.clone()),
            setting("primary_key", "primary_key", primary_key.clone()),
            setting(
                "unique_table_key",
                "unique_table_key",
                unique_table_key.clone(),
            ),
            setting("fulltext_key", "fulltext_key", fulltext_key.clone()),
            setting("unique_key", "unique_key", unique_key.clone()),
            setting("tags", "tags", tags.clone()),
            setting(
                "full_refresh_strategy",
                "full_refresh_strategy",
                one(full_refresh_strategy),
            ),
            setting(
                "chunks",
                "chunks",
                chunks.iter().map(|chunks| chunks.to_string()).collect(),
            ),
            setting("chunk_output_by", "chunk_output_by", one(chunk_output_by)),
            setting(
                "incremental_strategy",
                "incremental_strategy",
                one(incremental_strategy),
            ),
            setting(
                "reference",
                "reference",
                (*table_kind == TableKind::Reference)
                    .then(|| "true".to_string())
                    .into_iter()
                    .collect(),
            ),
            setting(
                "storage_type",
                "storage_type",
                vec![
                    match storage {
                        Storage::Columnstore => "columnstore",
                        Storage::Rowstore => "rowstore",
                    }
                    .to_string(),
                ],
            ),
            setting(
                "indexes",
                "indexes",
                indexes
                    .iter()
                    .flat_map(|index| index.columns.iter().cloned())
                    .collect(),
            ),
            setting("node_color", "docs", one(node_color)),
            setting("allowed_rules", "meta", allowed_rules.clone()),
        ]
    }

    /// The value of a setting as a card words it; `None` when it has none.
    pub fn read_setting(&self, key: &str) -> Option<String> {
        let list = |names: &[String]| (!names.is_empty()).then(|| names.join(", "));
        match key {
            "materialized" => match self.materialization {
                Materialization::Table => Some("table".to_string()),
                Materialization::View => Some("view".to_string()),
                Materialization::Incremental => Some("incremental".to_string()),
                Materialization::Ephemeral => Some("ephemeral".to_string()),
                Materialization::Seed | Materialization::Other => None,
            },
            "shard_key" => list(&self.shard_key),
            "sort_key" => list(&self.sort_key),
            "primary_key" => list(&self.primary_key),
            "unique_table_key" => list(&self.unique_table_key),
            "fulltext_key" => list(&self.fulltext_key),
            "unique_key" => list(&self.unique_key),
            "tags" => list(&self.tags),
            "full_refresh_strategy" => self.full_refresh_strategy.clone(),
            "chunks" => self.chunks.map(|chunks| chunks.to_string()),
            "chunk_output_by" => self.chunk_output_by.clone(),
            "incremental_strategy" => self.incremental_strategy.clone(),
            "reference" => {
                (self.table_kind == TableKind::Reference).then(|| "true".to_string())
            }
            "storage_type" => Some(
                match self.storage {
                    Storage::Columnstore => "columnstore",
                    Storage::Rowstore => "rowstore",
                }
                .to_string(),
            ),
            _ => None,
        }
    }

    /// Whether the config does not keep the value of one of `keys`: something that reads
    /// the environment set it.
    pub fn has_dropped(&self, keys: &[&str]) -> bool {
        keys.iter()
            .any(|key| self.from_environment.contains_key(*key))
    }

    /// Forgets the value of a setting that read the environment, and notes `written`, the
    /// text that set it, when it is known.
    pub fn drop_setting(&mut self, key: &str, written: Option<String>) {
        match key {
            "materialized" => self.materialization = Materialization::Other,
            "shard_key" => self.shard_key.clear(),
            "sort_key" => self.sort_key.clear(),
            "primary_key" => self.primary_key.clear(),
            "unique_table_key" => self.unique_table_key.clear(),
            "fulltext_key" => self.fulltext_key.clear(),
            "unique_key" => self.unique_key.clear(),
            "tags" => self.tags.clear(),
            "full_refresh_strategy" => self.full_refresh_strategy = None,
            "chunks" => self.chunks = None,
            "chunk_output_by" => self.chunk_output_by = None,
            "incremental_strategy" => self.incremental_strategy = None,
            "reference" => self.table_kind = TableKind::Sharded,
            "storage_type" => self.storage = Storage::Columnstore,
            "indexes" => self.indexes.clear(),
            "node_color" => self.node_color = None,
            "allowed_rules" => self.allowed_rules.clear(),
            _ => return,
        }
        self.from_environment.insert(key.to_string(), written);
    }
}

impl Default for NodeConfig {
    fn default() -> NodeConfig {
        NodeConfig {
            enabled: true,
            materialization: Materialization::Other,
            shard_key: Vec::new(),
            sort_key: Vec::new(),
            chunks: None,
            full_refresh_strategy: None,
            tags: Vec::new(),
            node_color: None,
            primary_key: Vec::new(),
            unique_table_key: Vec::new(),
            fulltext_key: Vec::new(),
            unique_key: Vec::new(),
            indexes: Vec::new(),
            table_kind: TableKind::Sharded,
            storage: Storage::Columnstore,
            incremental_strategy: None,
            chunk_output_by: None,
            contract: Contract::NotEnforced,
            allowed_rules: Vec::new(),
            from_environment: BTreeMap::new(),
        }
    }
}

/// One entry of `indexes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSetting {
    pub columns: Vec<String>,
    pub unique: Uniqueness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uniqueness {
    Unique,
    NotUnique,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Sharded,
    Reference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Columnstore,
    Rowstore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contract {
    Enforced,
    NotEnforced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledRender {
    pub variant: RenderVariant,
    pub sql: String,
    pub compiled_path: Option<PathBuf>,
    /// Only when the template and the render spans were available.
    pub source_map: Option<SourceMap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectNode {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    /// As rendered; ephemeral models get `database` + alias, which nothing creates.
    pub relation: RelationKey,
    /// Project-relative: the template of a model, the CSV of a seed, the YAML of a source.
    pub file_path: Option<PathBuf>,
    /// The YAML file that declares the columns.
    pub yaml_path: Option<PathBuf>,
    pub depends_on: Vec<NodeId>,
    pub declared_columns: Vec<DeclaredColumn>,
    pub config: NodeConfig,
    pub renders: Vec<CompiledRender>,
    /// Seeds only, when the CSV file was reachable.
    pub csv_header: Option<Vec<String>>,
}

impl ProjectNode {
    pub fn is_ephemeral(&self) -> bool {
        self.config.materialization == Materialization::Ephemeral
    }

    pub fn find_render(&self, variant: RenderVariant) -> Option<&CompiledRender> {
        self.renders.iter().find(|render| render.variant == variant)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProblemKind {
    NotCompiled,
    Unreadable,
}

/// Why a node has no compiled SQL (for one variant), or why it could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderProblem {
    pub node: NodeId,
    pub variant: RenderVariant,
    pub kind: ProblemKind,
    pub message: String,
}

/// An error the engine reported against a file while loading the project: the file
/// adds nothing to the snapshot until it is fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadProblem {
    /// Project-relative when the file is inside the project.
    pub file: PathBuf,
    /// 1-based; 0 when the engine gave none.
    pub line: u32,
    pub column: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSnapshot {
    pub project_name: String,
    pub project_root: Option<PathBuf>,
    /// For one-part relation names in compiled SQL.
    pub default_database: DatabaseName,
    /// Disabled nodes included, with `config.enabled` false.
    pub nodes: BTreeMap<NodeId, ProjectNode>,
    pub problems: Vec<RenderProblem>,
    pub load_problems: Vec<LoadProblem>,
}

impl ProjectSnapshot {
    /// By unique id, else by name among enabled models, seeds and sources.
    pub fn find_node(&self, id_or_name: &str) -> Option<&ProjectNode> {
        if let Some(node) = self.nodes.get(&NodeId(id_or_name.to_string())) {
            return Some(node);
        }
        self.nodes
            .values()
            .filter(|node| node.config.enabled)
            .find(|node| node.name.eq_ignore_ascii_case(id_or_name))
    }

    pub fn enabled_nodes(&self) -> impl Iterator<Item = &ProjectNode> {
        self.nodes.values().filter(|node| node.config.enabled)
    }
}

#[derive(Debug, Clone)]
pub struct SnapshotUpdate {
    pub snapshot: ProjectSnapshot,
    /// Added, removed or changed in any field.
    pub changed_nodes: Vec<NodeId>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("cannot read {path}: {reason}")]
    Read { path: PathBuf, reason: String },
    #[error("{path} is not a dbt manifest this tool understands: {reason}")]
    Manifest { path: PathBuf, reason: String },
    /// From an adapter with its own error type (the in-process engine).
    #[error(transparent)]
    Source(Box<dyn std::error::Error + Send + Sync>),
}

/// A relation whose columns a macro asked for while rendering
/// (`adapter.get_columns_in_relation`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct IntrospectedRelation {
    pub relation: RelationKey,
    /// The nodes whose render asked; empty when asked outside any render.
    pub asked_by: Vec<NodeId>,
}

/// Where snapshots come from: the in-process engine, or artifacts on disk.
pub trait ProjectSource {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError>;
    fn refresh_changed_files(
        &mut self,
        changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError>;
    /// Re-renders the nodes whose introspection answers (`get_columns_in_relation`,
    /// ...) differ under `catalog`; `None` when no answer would change.
    fn refresh_introspection(
        &mut self,
        catalog: &Catalog,
    ) -> Result<Option<SnapshotUpdate>, ProjectError>;
    /// What macros asked about in the renders the snapshot holds; nothing for a
    /// source that does not render.
    fn gather_introspected_relations(&self) -> Vec<IntrospectedRelation> {
        Vec::new()
    }
}

/// How far to trust a source whose YAML lists columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceColumns {
    /// Complete until a model reads a column the YAML does not list; that source is
    /// then partial. Here it gathers as `Complete`; the lineage graph opens the rest.
    Auto,
    /// The listed columns are all the table has.
    Complete,
    /// The table may have more columns than listed.
    Partial,
}

/// Sources and seeds as their YAML (or CSV header) declares them; models are left to
/// lineage.
pub fn gather_declared_schemas(
    snapshot: &ProjectSnapshot,
    source_columns: SourceColumns,
) -> Catalog {
    let mut catalog = Catalog::new();
    for node in snapshot.enabled_nodes() {
        let schema = match node.kind {
            NodeKind::Source => prepare_source_schema(node, source_columns),
            NodeKind::Seed => prepare_seed_schema(node, source_columns),
            NodeKind::Model | NodeKind::Snapshot => continue,
        };
        catalog.update_or_create_relation(node.relation.clone(), schema);
    }
    catalog
}

fn prepare_source_schema(
    node: &ProjectNode,
    source_columns: SourceColumns,
) -> RelationSchema {
    let mut schema = RelationSchema::declared(standardize_columns(node));
    if source_columns == SourceColumns::Partial {
        schema.completeness = Completeness::Open;
    }
    schema
}

/// The CSV header is the table's column list, in order.
fn prepare_seed_schema(
    node: &ProjectNode,
    source_columns: SourceColumns,
) -> RelationSchema {
    let Some(header) = &node.csv_header else {
        return prepare_source_schema(node, source_columns);
    };
    let declared_type = |name: &str| {
        node.declared_columns
            .iter()
            .find(|declared| declared.name.eq_ignore_ascii_case(name))
            .and_then(|declared| declared.data_type.clone())
    };
    let columns = header
        .iter()
        .map(|name| Column {
            name: name.clone(),
            data_type: declared_type(name),
        })
        .collect();
    RelationSchema {
        columns,
        completeness: Completeness::Closed,
        order: ColumnOrder::Trusted,
        origin: SchemaOrigin::Declared,
    }
}

/// YAML-declared columns as catalog columns.
pub fn standardize_columns(node: &ProjectNode) -> Vec<Column> {
    node.declared_columns
        .iter()
        .map(|declared| Column {
            name: declared.name.clone(),
            data_type: declared.data_type.clone(),
        })
        .collect()
}
