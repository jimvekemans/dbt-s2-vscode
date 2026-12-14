//! A project built from files: the renderer renders every model, the properties are
//! read line by line, and the project is traced as the server would trace it.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use s2_catalog::{Catalog, DatabaseName, RelationKey};
use s2_graph::{IndexedProject, NodeLineage, index_project};
use s2_project::{
    DeclaredColumn, Materialization, NodeConfig, NodeId, NodeKind, ProjectError,
    ProjectNode, ProjectSnapshot, ProjectSource, SnapshotUpdate, SourceColumns,
};

use super::renderer::{ModelFacts, Override, Read, VaultRenderer, read_macros};
use crate::{OpenModel, ProjectFiles, RenderModel, World};

pub(crate) const PROJECT: &str = "rename_vault";
pub(crate) const MODEL_DATABASE: &str = "analytics";

pub(crate) fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub(crate) struct Vault {
    pub files: BTreeMap<PathBuf, String>,
    pub project: IndexedProject,
    pub renderer: VaultRenderer,
}

impl ProjectFiles for Vault {
    fn read_file(&self, path: &Path) -> Option<String> {
        self.files.get(path).cloned()
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.files
            .keys()
            .filter(|path| !path.starts_with(PACKAGES) && !is_script(path))
            .cloned()
            .collect()
    }

    fn list_script_files(&self) -> Vec<PathBuf> {
        self.files
            .keys()
            .filter(|path| is_script(path))
            .cloned()
            .collect()
    }
}

/// A file of the workspace that no folder of the project holds.
fn is_script(path: &Path) -> bool {
    path.starts_with("procedures") || path.starts_with("pipelines")
}

/// Where the files of a package stand: `dbt_packages/<package>/models/...`, read but not
/// listed, as the server lists the project's files.
const PACKAGES: &str = "dbt_packages";

/// The files of `rename_vault`, project-relative.
pub(crate) fn read_fixture_files(project: &str) -> BTreeMap<PathBuf, String> {
    let root = fixtures().join(project);
    let mut files = BTreeMap::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let entry = entry.unwrap().path();
            if entry.is_dir() {
                folders.push(entry);
                continue;
            }
            let wanted = ["sql", "yml"].map(std::ffi::OsStr::new);
            let extension = entry.extension();
            if wanted.iter().any(|ext| Some(*ext) == extension) {
                let relative = entry.strip_prefix(&root).unwrap().to_path_buf();
                files.insert(relative, std::fs::read_to_string(&entry).unwrap());
            }
        }
    }
    files
}

impl Vault {
    pub fn rename_vault() -> Vault {
        Vault::from_files(read_fixture_files(PROJECT))
    }

    pub fn from_files(files: BTreeMap<PathBuf, String>) -> Vault {
        Vault::from_files_with(files, BTreeMap::new())
    }

    /// With renders written by hand for some models.
    pub fn from_files_with(
        files: BTreeMap<PathBuf, String>,
        overrides: BTreeMap<String, (Override, Vec<Read>)>,
    ) -> Vault {
        let facts = read_properties(&files);
        let mut renderer = VaultRenderer {
            macros: BTreeMap::new(),
            models: BTreeMap::new(),
            sources: BTreeMap::new(),
            model_database: MODEL_DATABASE.to_string(),
            renders: Cell::new(0),
            reads: Default::default(),
            overrides,
            variables: Default::default(),
        };
        for (path, text) in &files {
            if path.starts_with("macros") {
                renderer.macros.extend(read_macros(text));
            }
        }
        for source in &facts.sources {
            for table in &source.tables {
                let key = (source.name.clone(), table.name.clone());
                renderer.sources.insert(key, source.database.clone());
            }
        }
        let mut model_paths = Vec::new();
        for path in files.keys() {
            let in_models = path.starts_with("models");
            if in_models && path.extension().is_some_and(|ext| ext == "sql") {
                let name = path.file_stem().unwrap().to_string_lossy().to_string();
                let yaml = facts.models.iter().find(|model| model.name == name);
                let incremental =
                    yaml.is_some_and(|model| model.materialized == "incremental");
                let chunks = yaml.and_then(|model| model.chunks);
                let id = model_id(&name);
                renderer.models.insert(
                    id,
                    ModelFacts {
                        name: name.clone(),
                        chunks,
                        incremental,
                    },
                );
                model_paths.push((name, path.clone()));
            }
        }
        let mut nodes = BTreeMap::new();
        for source in &facts.sources {
            for table in &source.tables {
                let node = source_node(source, table);
                nodes.insert(node.id.clone(), node);
            }
        }
        let mut package_models = Vec::new();
        for path in files.keys() {
            let Ok(inside) = path.strip_prefix(PACKAGES) else {
                continue;
            };
            let package = inside.iter().next().unwrap().to_string_lossy().to_string();
            let relative = inside.strip_prefix(&package).unwrap().to_path_buf();
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            let id = NodeId(format!("model.{package}.{name}"));
            let facts = ModelFacts {
                name: name.clone(),
                chunks: None,
                incremental: false,
            };
            renderer.models.insert(id.clone(), facts);
            package_models.push((id, relative, path.clone()));
        }
        for (name, path) in &model_paths {
            let node = build_model(&renderer, &facts, &files, name, path);
            nodes.insert(node.id.clone(), node);
        }
        for (id, relative, path) in package_models {
            let mut node = build_model(&renderer, &facts, &files, &id.0, &path);
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            node.relation = RelationKey::new(PACKAGES, &name);
            node.name = name;
            node.id = id;
            node.file_path = Some(relative);
            node.yaml_path = None;
            nodes.insert(node.id.clone(), node);
        }
        let snapshot = ProjectSnapshot {
            project_name: PROJECT.to_string(),
            project_root: None,
            default_database: DatabaseName(MODEL_DATABASE.to_string()),
            nodes,
            problems: Vec::new(),
            load_problems: Vec::new(),
        };
        let mut source = FixedSource { snapshot };
        let project = index_project(&mut source, SourceColumns::Complete).unwrap();
        renderer.renders.set(0);
        Vault {
            files,
            project,
            renderer,
        }
    }

    pub fn world(&self) -> World<'_> {
        World {
            project: &self.project,
            files: self,
            render: &self.renderer,
            open: None,
            unsaved: &[],
        }
    }

    pub fn lineage(&self, name: &str) -> &NodeLineage {
        self.project.lineage.find_node(&model_id(name)).unwrap()
    }

    pub fn text(&self, path: &str) -> &str {
        &self.files[Path::new(path)]
    }

    /// A project that differs in these files.
    pub fn with_files(&self, changes: &[(&str, &str)]) -> Vault {
        let mut files = self.files.clone();
        for (path, text) in changes {
            files.insert(PathBuf::from(path), text.to_string());
        }
        Vault::from_files(files)
    }

    /// The project once the warehouse has given these columns.
    pub fn with_warehouse(mut self, schemas: Catalog) -> Vault {
        let mut source = FixedSource {
            snapshot: self.project.snapshot.clone(),
        };
        self.project
            .apply_warehouse_schemas(&mut source, schemas)
            .unwrap();
        self
    }

    /// A project without these files.
    pub fn without_files(&self, removed: &[&str]) -> Vault {
        let mut files = self.files.clone();
        for path in removed {
            files.remove(Path::new(path));
        }
        Vault::from_files(files)
    }
}

pub(crate) fn model_id(name: &str) -> NodeId {
    NodeId(format!("model.{PROJECT}.{name}"))
}

/// A file that is open with text that is not saved: its model as that text renders.
pub(crate) struct Screen<'v> {
    pub vault: &'v Vault,
    pub files: BTreeMap<PathBuf, String>,
    pub node: ProjectNode,
    pub lineage: NodeLineage,
    pub unsaved: Vec<PathBuf>,
}

impl<'v> Screen<'v> {
    pub fn open(vault: &'v Vault, path: &str, text: &str) -> Screen<'v> {
        let saved = vault
            .project
            .snapshot
            .nodes
            .values()
            .find(|node| node.file_path.as_deref() == Some(Path::new(path)))
            .unwrap();
        let mut node = saved.clone();
        node.renders = vault.renderer.render_model(&saved.id, text).unwrap();
        let lineage = vault.project.trace_buffer(&node, &[]);
        let mut files = vault.files.clone();
        files.insert(PathBuf::from(path), text.to_string());
        let unsaved = match text == vault.text(path) {
            true => Vec::new(),
            false => vec![PathBuf::from(path)],
        };
        Screen {
            vault,
            files,
            node,
            lineage,
            unsaved,
        }
    }

    pub fn world(&self) -> World<'_> {
        World {
            project: &self.vault.project,
            files: self,
            render: &self.vault.renderer,
            open: Some(OpenModel {
                node: &self.node,
                lineage: &self.lineage,
            }),
            unsaved: &self.unsaved,
        }
    }
}

impl ProjectFiles for Screen<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        self.files.get(path).cloned()
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.files.keys().cloned().collect()
    }
}

struct FixedSource {
    snapshot: ProjectSnapshot,
}

impl ProjectSource for FixedSource {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError> {
        Ok(self.snapshot.clone())
    }

    fn refresh_changed_files(
        &mut self,
        _changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError> {
        Ok(SnapshotUpdate {
            snapshot: self.snapshot.clone(),
            changed_nodes: Vec::new(),
        })
    }

    fn refresh_introspection(
        &mut self,
        _catalog: &s2_catalog::Catalog,
    ) -> Result<Option<SnapshotUpdate>, ProjectError> {
        Ok(None)
    }
}

fn build_model(
    renderer: &VaultRenderer,
    facts: &Properties,
    files: &BTreeMap<PathBuf, String>,
    name: &str,
    path: &Path,
) -> ProjectNode {
    let id = match name.contains('.') {
        true => NodeId(name.to_string()),
        false => model_id(name),
    };
    renderer.reads.borrow_mut().clear();
    let renders = renderer.render_model(&id, &files[path]).unwrap();
    let depends_on = renderer
        .reads
        .borrow()
        .iter()
        .map(|read| match read {
            Read::Model(model) => model_id(model),
            Read::Source(source, table) => source_id(source, table),
        })
        .collect();
    let yaml = facts.models.iter().find(|model| model.name == name);
    let materialization = match yaml.map(|model| model.materialized.as_str()) {
        Some("incremental") => Materialization::Incremental,
        Some("table") => Materialization::Table,
        Some("ephemeral") => Materialization::Ephemeral,
        _ => Materialization::View,
    };
    ProjectNode {
        id,
        kind: NodeKind::Model,
        name: name.to_string(),
        relation: RelationKey::new(MODEL_DATABASE, name),
        file_path: Some(path.to_path_buf()),
        yaml_path: yaml.map(|model| model.file.clone()),
        depends_on,
        declared_columns: yaml.map(|model| model.columns.clone()).unwrap_or_default(),
        config: NodeConfig {
            materialization,
            chunks: yaml.and_then(|model| model.chunks).map(i64::from),
            ..NodeConfig::default()
        },
        renders,
        csv_header: None,
    }
}

fn source_id(source: &str, table: &str) -> NodeId {
    NodeId(format!("source.{PROJECT}.{source}.{table}"))
}

fn source_node(source: &SourceFacts, table: &TableFacts) -> ProjectNode {
    ProjectNode {
        id: source_id(&source.name, &table.name),
        kind: NodeKind::Source,
        name: table.name.clone(),
        relation: RelationKey::new(&source.database, &table.name),
        file_path: Some(source.file.clone()),
        yaml_path: Some(source.file.clone()),
        depends_on: Vec::new(),
        declared_columns: table.columns.clone(),
        config: NodeConfig::default(),
        renders: Vec::new(),
        csv_header: None,
    }
}

#[derive(Default)]
struct Properties {
    models: Vec<ModelYaml>,
    sources: Vec<SourceFacts>,
}

struct ModelYaml {
    name: String,
    file: PathBuf,
    materialized: String,
    chunks: Option<u32>,
    columns: Vec<DeclaredColumn>,
}

struct SourceFacts {
    name: String,
    database: String,
    file: PathBuf,
    tables: Vec<TableFacts>,
}

struct TableFacts {
    name: String,
    columns: Vec<DeclaredColumn>,
}

/// `key: value` of a line, after any `- `.
fn read_pair(content: &str) -> Option<(&str, &str)> {
    let content = content.strip_prefix("- ").unwrap_or(content);
    let (key, value) = content.split_once(':')?;
    Some((key.trim(), value.trim()))
}

fn read_properties(files: &BTreeMap<PathBuf, String>) -> Properties {
    let mut properties = Properties::default();
    for (path, text) in files {
        let yaml = path
            .extension()
            .is_some_and(|ext| ext == "yml" || ext == "yaml");
        if !yaml || path.starts_with("tests") || path.starts_with(PACKAGES) {
            continue;
        }
        let file_name = path.file_name().unwrap().to_string_lossy();
        if file_name == "dbt_project.yml" || file_name == "profiles.yml" {
            continue;
        }
        let mut section = "";
        let mut place = Place::None;
        for line in text.lines() {
            let content = line.trim_start();
            if content.is_empty() || content.starts_with('#') {
                continue;
            }
            let indent = line.len() - content.len();
            if indent == 0 {
                section = content.trim_end_matches(':');
                place = Place::None;
                continue;
            }
            let (key, value) = read_pair(content).unwrap_or((content, ""));
            let is_item = content.starts_with("- ");
            match section {
                "models" => read_model_line(
                    &mut properties,
                    path,
                    indent,
                    is_item,
                    key,
                    value,
                    &mut place,
                ),
                "sources" => read_source_line(
                    &mut properties,
                    path,
                    indent,
                    is_item,
                    key,
                    value,
                    &mut place,
                ),
                _ => {}
            }
        }
    }
    properties
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    None,
    Config,
    Columns,
}

fn read_model_line(
    properties: &mut Properties,
    path: &Path,
    indent: usize,
    is_item: bool,
    key: &str,
    value: &str,
    place: &mut Place,
) {
    if indent == 2 && is_item && key == "name" {
        properties.models.push(ModelYaml {
            name: value.to_string(),
            file: path.to_path_buf(),
            materialized: String::new(),
            chunks: None,
            columns: Vec::new(),
        });
        *place = Place::None;
        return;
    }
    let Some(model) = properties.models.last_mut() else {
        return;
    };
    match (indent, key) {
        (4, "config") => *place = Place::Config,
        (4, "columns") => *place = Place::Columns,
        (4, _) => *place = Place::None,
        (6, "materialized") if *place == Place::Config => {
            model.materialized = value.to_string()
        }
        (6, "chunks") if *place == Place::Config => model.chunks = value.parse().ok(),
        (6, "name") if is_item && *place == Place::Columns => {
            model.columns.push(declared(value));
        }
        (8, "description") if *place == Place::Columns => {
            if let Some(column) = model.columns.last_mut() {
                column.description = value.to_string();
            }
        }
        (8, "data_type") if *place == Place::Columns => {
            if let Some(column) = model.columns.last_mut() {
                column.data_type = Some(value.to_string());
            }
        }
        _ => {}
    }
}

fn read_source_line(
    properties: &mut Properties,
    path: &Path,
    indent: usize,
    is_item: bool,
    key: &str,
    value: &str,
    place: &mut Place,
) {
    if indent == 2 && is_item && key == "name" {
        properties.sources.push(SourceFacts {
            name: value.to_string(),
            database: String::new(),
            file: path.to_path_buf(),
            tables: Vec::new(),
        });
        return;
    }
    let Some(source) = properties.sources.last_mut() else {
        return;
    };
    match (indent, key) {
        (4, "database") => source.database = value.to_string(),
        (6, "name") if is_item => {
            source.tables.push(TableFacts {
                name: value.to_string(),
                columns: Vec::new(),
            });
            *place = Place::None;
        }
        (8, "columns") => *place = Place::Columns,
        (10, "name") if is_item && *place == Place::Columns => {
            if let Some(table) = source.tables.last_mut() {
                table.columns.push(declared(value));
            }
        }
        (12, "data_type") => {
            let column = source
                .tables
                .last_mut()
                .and_then(|table| table.columns.last_mut());
            if let Some(column) = column {
                column.data_type = Some(value.to_string());
            }
        }
        _ => {}
    }
}

fn declared(name: &str) -> DeclaredColumn {
    DeclaredColumn {
        name: name.to_string(),
        data_type: None,
        description: String::new(),
    }
}
