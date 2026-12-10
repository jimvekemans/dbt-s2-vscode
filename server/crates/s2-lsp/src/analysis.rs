//! The immutable snapshot the main thread answers from: the indexed project plus
//! per-file position indexes, built lazily on first use.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use s2_diagnose::{KnownModel, KnownSource};
use s2_engine::{MacroFact, ProjectFolders};
use s2_graph::{ColumnEdge, ColumnId, IndexedProject, NodeLineage};
use s2_lineage::{BaseColumn, QueryLineage, SymbolKind, SymbolTarget};
use s2_project::{
    NodeId, NodeKind, ProjectNode, ProjectSnapshot, RenderProblem, RenderVariant,
};
use s2_sourcemap::{SourceMap, TemplateLocation, TextSpan, UNKNOWN_TAG};
use s2_sql::{SqlText, Utf16Position, locate_span};

use crate::completion::CompletionIndex;
use crate::lint::prepare_chunk_plans;
use crate::navigate::{name_of_item, split_alias};
use crate::paths::uri_from_path;
use crate::protocol::{
    ChunkPlanView, ColumnRef, FileLocation, TextPosition, TextRange,
};
use crate::symbols::{ProjectSymbols, gather_project_symbols};

/// Lineage older than the files it was traced from, and why.
#[derive(Debug, Clone, Default)]
pub struct Staleness {
    pub message: Option<String>,
    /// Project-relative.
    pub files: Vec<String>,
}

impl Staleness {
    pub fn is_stale(&self) -> bool {
        self.message.is_some()
    }
}

/// What the main thread serves: a project index and whether it is stale, and for
/// requests on an open file, that file as the text on screen has it. Cheap to clone;
/// the index is shared.
#[derive(Clone)]
pub struct Analysis {
    index: Arc<ProjectIndex>,
    pub stale: Staleness,
    buffer: Option<Arc<BufferIndex>>,
    engine: Arc<EngineTypes>,
}

/// SingleStore's columns of each checked model, for the compiled SQL they were
/// checked for.
pub type EngineTypes = BTreeMap<NodeId, CheckedColumns>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedColumns {
    pub sql_hash: u64,
    /// Name and type, in the engine's order.
    pub columns: Vec<(String, String)>,
    /// The connection and target checked on, as `describe_checked_connection` says.
    pub connection: String,
    /// The models computed on the fly for the check, with the hash of their SQL then.
    pub upstream: Vec<(NodeId, u64)>,
}

/// Of every render of the node, in order: what a check is tied to.
pub fn hash_compiled_sql(node: &ProjectNode) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for render in &node.renders {
        render.sql.hash(&mut hasher);
    }
    hasher.finish()
}

/// One model as the text on screen has it: what the project index has for a saved
/// file, built from the render of that text.
pub struct BufferIndex {
    /// With the renders of the text on screen.
    pub node: ProjectNode,
    pub lineage: NodeLineage,
    pub file: FileIndex,
    pub column_edges: Vec<ColumnEdge>,
    pub problems: Vec<RenderProblem>,
    pub chunk_plan: Option<ChunkPlanView>,
    /// The places *Refactor File* would change; what the style lens says.
    pub style_changes: usize,
}

impl std::ops::Deref for Analysis {
    type Target = ProjectIndex;

    fn deref(&self) -> &ProjectIndex {
        &self.index
    }
}

impl Analysis {
    /// `macro_names` are the macros the engine knows, dbt's own included.
    pub fn build(
        project: IndexedProject,
        root: PathBuf,
        stale: Staleness,
        facts: EngineFacts,
    ) -> Analysis {
        let mut index = ProjectIndex::build(project, root);
        index.engine_macros = facts.macro_names;
        index.folders = facts.folders;
        let packages = index
            .folders
            .as_ref()
            .map(|folders| folders.packages.clone());
        index.symbols = gather_project_symbols(&index, packages.as_deref());
        index.completion = Arc::new(CompletionIndex::build(
            &index,
            &facts.macros,
            facts.previous.as_deref(),
        ));
        Analysis {
            index: Arc::new(index),
            stale,
            buffer: None,
            engine: Arc::default(),
        }
    }

    pub fn marked_stale(&self, stale: Staleness) -> Analysis {
        Analysis {
            index: self.index.clone(),
            stale,
            buffer: self.buffer.clone(),
            engine: self.engine.clone(),
        }
    }

    /// This analysis, with one file as the text on screen has it.
    pub fn with_buffer(&self, buffer: Arc<BufferIndex>) -> Analysis {
        Analysis {
            index: self.index.clone(),
            stale: self.stale.clone(),
            buffer: Some(buffer),
            engine: self.engine.clone(),
        }
    }

    pub fn with_engine_types(&self, engine: Arc<EngineTypes>) -> Analysis {
        Analysis {
            engine,
            ..self.clone()
        }
    }

    /// SingleStore's type of a model's column, when a check of the SQL the model
    /// has now returned it.
    pub fn find_engine_type(&self, node: &NodeId, column: &str) -> Option<&str> {
        let checked = self.engine.get(node)?;
        let project_node = self.find_project_node(node)?;
        if hash_compiled_sql(project_node) != checked.sql_hash {
            return None;
        }
        let upstream_changed = checked.upstream.iter().any(|(upstream, sql_hash)| {
            self.find_project_node(upstream).map(hash_compiled_sql) != Some(*sql_hash)
        });
        if upstream_changed {
            return None;
        }
        checked
            .columns
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(column))
            .map(|(_, engine_type)| engine_type.as_str())
    }

    pub fn is_stale(&self) -> bool {
        self.stale.is_stale()
    }

    pub fn project_index(&self) -> &ProjectIndex {
        &self.index
    }

    fn buffer_of(&self, node: &NodeId) -> Option<&BufferIndex> {
        self.buffer
            .as_deref()
            .filter(|buffer| buffer.node.id == *node)
    }

    pub fn file_index(&self, node: &NodeId) -> Option<&FileIndex> {
        match self.buffer_of(node) {
            Some(buffer) => Some(&buffer.file),
            None => self.index.file_index(node),
        }
    }

    pub fn file_index_of_path(&self, path: &Path) -> Option<&FileIndex> {
        let node = self.node_of_file(path)?.clone();
        self.file_index(&node)
    }

    pub fn find_lineage(&self, node: &NodeId) -> Option<&NodeLineage> {
        match self.buffer_of(node) {
            Some(buffer) => Some(&buffer.lineage),
            None => self.index.find_lineage(node),
        }
    }

    pub fn query_lineage(
        &self,
        node: &NodeId,
        variant: RenderVariant,
    ) -> Option<&QueryLineage> {
        let lineage = self.find_lineage(node)?;
        let found = lineage
            .variants
            .iter()
            .find(|item| item.variant == variant)?;
        Some(&found.lineage)
    }

    pub fn find_project_node(&self, node: &NodeId) -> Option<&ProjectNode> {
        match self.buffer_of(node) {
            Some(buffer) => Some(&buffer.node),
            None => self.index.find_project_node(node),
        }
    }

    pub fn chunk_plan(&self, node: &NodeId) -> Option<&ChunkPlanView> {
        match self.buffer_of(node) {
            Some(buffer) => buffer.chunk_plan.as_ref(),
            None => self.index.chunk_plan(node),
        }
    }

    /// Only a model that is open has its style read.
    pub fn style_changes(&self, node: &NodeId) -> usize {
        self.buffer_of(node)
            .map_or(0, |buffer| buffer.style_changes)
    }

    /// Why renders of the node failed.
    pub fn render_problems(&self, node: &NodeId) -> Vec<&RenderProblem> {
        let problems = match self.buffer_of(node) {
            Some(buffer) => &buffer.problems,
            None => &self.index.project.snapshot.problems,
        };
        problems
            .iter()
            .filter(|problem| problem.node == *node)
            .collect()
    }

    /// One hop up: the edges into `column`.
    pub fn upstream_edges(&self, column: &ColumnId) -> Vec<&ColumnEdge> {
        match self.buffer_of(&column.node) {
            Some(buffer) => buffer
                .column_edges
                .iter()
                .filter(|edge| edge.to == *column)
                .collect(),
            None => self.index.project.lineage.upstream_edges(column),
        }
    }

    /// One hop upstream of a read: the select item computing it in the model's file,
    /// or the column's line in the source YAML.
    pub fn column_location(&self, column: &ColumnId) -> Option<FileLocation> {
        let found = self.find_project_node(&column.node)?;
        match found.kind {
            NodeKind::Source | NodeKind::Seed => self
                .yaml_location(found, Some(&column.column))
                .or_else(|| self.node_location(&column.node)),
            NodeKind::Model | NodeKind::Snapshot => self
                .output_location(column)
                .or_else(|| self.node_location(&column.node)),
        }
    }

    pub fn output_location(&self, column: &ColumnId) -> Option<FileLocation> {
        let file = self.file_index(&column.node)?;
        file.renders.iter().find_map(|render| {
            let output = render
                .outputs
                .iter()
                .find(|output| output.name.eq_ignore_ascii_case(&column.column))?;
            let span = match output.computed.is_empty() {
                true => output.defined,
                false => render.follow_copies(output.computed),
            };
            self.location_in_file(file, render, span)
        })
    }

    /// Like `column_location`, but on the column's name inside the select item (its
    /// alias, or the column it reads) when the name is written there, so a link lands
    /// where hover and Column Trace recognise the column.
    pub fn column_name_location(&self, column: &ColumnId) -> Option<FileLocation> {
        let found = self.find_project_node(&column.node)?;
        if !matches!(found.kind, NodeKind::Model | NodeKind::Snapshot) {
            return self.column_location(column);
        }
        let named = || {
            let file = self.file_index(&column.node)?;
            file.renders.iter().find_map(|render| {
                let output = render
                    .outputs
                    .iter()
                    .find(|output| output.name.eq_ignore_ascii_case(&column.column))?;
                let item = match output.computed.is_empty() {
                    true => output.defined,
                    false => render.follow_copies(output.computed),
                };
                let TemplateLocation::Exact(span) = render.template_location(item)
                else {
                    return None;
                };
                let text = file.template.as_str().get(span.start..span.end)?;
                let at = find_last_word(text, &column.column)?;
                let name = TextSpan {
                    start: span.start + at,
                    end: span.start + at + column.column.len(),
                };
                Some(FileLocation {
                    uri: self.file_uri(&file.path),
                    range: range_of(&file.template, name),
                })
            })
        };
        named().or_else(|| self.column_location(column))
    }
}

pub struct ProjectIndex {
    pub project: IndexedProject,
    pub root: PathBuf,
    /// Project-relative template path to its model or snapshot.
    files: HashMap<PathBuf, NodeId>,
    templates: HashMap<NodeId, String>,
    indexes: HashMap<NodeId, OnceLock<Option<FileIndex>>>,
    children: HashMap<NodeId, Vec<NodeId>>,
    macros: HashMap<String, MacroDefinition>,
    /// `.sql` files under `models/` that are no enabled model and that dbt reported no
    /// error for: disabled.
    orphans: Vec<PathBuf>,
    chunk_plans: HashMap<NodeId, ChunkPlanView>,
    known_models: Vec<KnownModel>,
    known_sources: Vec<KnownSource>,
    engine_macros: Vec<String>,
    folders: Option<ProjectFolders>,
    symbols: ProjectSymbols,
    completion: Arc<CompletionIndex>,
    /// The `vars:` that dbt_project.yml defines from `env_var`.
    environment_variables: OnceLock<BTreeSet<String>>,
}

/// What only the engine knows about the project.
#[derive(Debug, Clone, Default)]
pub struct EngineFacts {
    /// Every macro the project can call, dbt's own included.
    pub macro_names: Vec<String>,
    /// The same, with their packages and parameters.
    pub macros: Vec<MacroFact>,
    pub folders: Option<ProjectFolders>,
    /// What completion knew before this read: models that did not change are not
    /// counted again.
    pub previous: Option<Arc<CompletionIndex>>,
}

#[derive(Debug, Clone)]
struct MacroDefinition {
    path: PathBuf,
    line: u32,
}

/// One model file: its template and each render, in compiled coordinates.
pub struct FileIndex {
    pub node: NodeId,
    pub path: PathBuf,
    pub template: SqlText,
    /// The normal render first.
    pub renders: Vec<RenderIndex>,
}

pub struct RenderIndex {
    pub variant: RenderVariant,
    pub compiled: SqlText,
    source_map: Option<SourceMap>,
    identical_to_template: bool,
    /// Sorted by start.
    pub symbols: Vec<LocatedSymbol>,
    pub outputs: Vec<LocatedOutput>,
    /// Select items that define a column: sorted, without repeats.
    pub items: Vec<TextSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub at: TextSpan,
    pub targets: Vec<LocatedTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocatedTarget {
    /// A select item, star, CTE or relation alias in the same compiled SQL.
    Definition(TextSpan),
    Column(ColumnId),
    Node(NodeId),
}

#[derive(Debug, Clone)]
pub struct LocatedOutput {
    pub name: String,
    pub defined: TextSpan,
    pub computed: TextSpan,
}

/// Where a template position renders to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompiledHit {
    Exact(usize),
    /// The whole output of the `{{ ... }}` call the position is in.
    MacroOutput(TextSpan),
}

impl ProjectIndex {
    fn build(project: IndexedProject, root: PathBuf) -> ProjectIndex {
        let mut files = HashMap::new();
        let mut templates = HashMap::new();
        let mut indexes = HashMap::new();
        for node in project.snapshot.enabled_nodes() {
            if !matches!(node.kind, NodeKind::Model | NodeKind::Snapshot) {
                continue;
            }
            let Some(file_path) = &node.file_path else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(root.join(file_path)) else {
                continue;
            };
            files.insert(file_path.clone(), node.id.clone());
            templates.insert(node.id.clone(), text);
            indexes.insert(node.id.clone(), OnceLock::new());
        }
        let mut children: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for node in project.lineage.nodes() {
            for parent in &node.summary.depends_on {
                children
                    .entry(parent.clone())
                    .or_default()
                    .push(node.summary.id.clone());
            }
        }
        let macros = gather_macro_definitions(&root);
        let broken: Vec<&PathBuf> = project
            .snapshot
            .load_problems
            .iter()
            .map(|problem| &problem.file)
            .collect();
        let orphans = gather_orphan_files(&root, &files)
            .into_iter()
            .filter(|path| !broken.contains(&path))
            .collect();
        let mut index = ProjectIndex {
            project,
            root,
            files,
            templates,
            indexes,
            children,
            macros,
            orphans,
            chunk_plans: HashMap::new(),
            known_models: Vec::new(),
            known_sources: Vec::new(),
            engine_macros: Vec::new(),
            folders: None,
            symbols: ProjectSymbols::default(),
            completion: Arc::new(CompletionIndex::default()),
            environment_variables: OnceLock::new(),
        };
        (index.known_models, index.known_sources) =
            gather_known_names(&index.project.snapshot);
        index.chunk_plans = prepare_chunk_plans(&index);
        index
    }

    /// Every model's template path with its text as it was read for this index.
    pub fn indexed_templates(&self) -> impl Iterator<Item = (&PathBuf, &str)> {
        self.files
            .iter()
            .filter_map(|(path, node)| Some((path, self.templates.get(node)?.as_str())))
    }

    /// The text of a model's template as it was read for this index.
    pub fn indexed_template(&self, relative: &Path) -> Option<&str> {
        let node = self.files.get(relative)?;
        self.templates.get(node).map(String::as_str)
    }

    pub fn chunk_plan(&self, node: &NodeId) -> Option<&ChunkPlanView> {
        self.chunk_plans.get(node)
    }

    /// Whether a text of the project reads the environment: `env_var`, or a `var` defined
    /// from it.
    pub fn reads_environment(&self, text: &str) -> bool {
        let variables = self.environment_variables.get_or_init(|| {
            let packages = self.folders.as_ref().map_or_else(
                || PathBuf::from("dbt_packages"),
                |found| found.packages.clone(),
            );
            s2_engine::read_environment_variables(&self.root, &self.root.join(packages))
        });
        s2_engine::reads_environment(text, variables)
    }

    /// The enabled models, by name, as `ref` names them.
    pub fn known_models(&self) -> &[KnownModel] {
        &self.known_models
    }

    pub fn known_sources(&self) -> &[KnownSource] {
        &self.known_sources
    }

    /// The project's folders, once the engine has read the project.
    pub fn project_folders(&self) -> Option<&ProjectFolders> {
        self.folders.as_ref()
    }

    /// A node of the project that is turned off, defined by this file.
    pub fn is_turned_off_node(&self, path: &Path) -> bool {
        let Some(relative) = self.relative_path(path) else {
            return false;
        };
        self.project.snapshot.nodes.values().any(|node| {
            !node.config.enabled
                && node.file_path.as_deref() == Some(relative.as_path())
        })
    }

    /// Every macro the project can call: the engine's, and those found in the
    /// project's and its packages' files.
    pub fn macro_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.macros.keys().cloned().collect();
        names.extend(self.engine_macros.iter().cloned());
        names.sort();
        names.dedup();
        names
    }

    pub fn relative_path(&self, path: &Path) -> Option<PathBuf> {
        if let Ok(relative) = path.strip_prefix(&self.root) {
            return Some(relative.to_path_buf());
        }
        let canonical = path.canonicalize().ok()?;
        canonical
            .strip_prefix(&self.root)
            .ok()
            .map(Path::to_path_buf)
    }

    pub fn node_of_file(&self, path: &Path) -> Option<&NodeId> {
        self.files.get(&self.relative_path(path)?)
    }

    /// Any enabled node's file: a model or snapshot template, a seed's CSV.
    pub fn node_of_any_file(&self, path: &Path) -> Option<NodeId> {
        let relative = self.relative_path(path)?;
        if let Some(node) = self.files.get(&relative) {
            return Some(node.clone());
        }
        self.project
            .snapshot
            .enabled_nodes()
            .find(|node| node.file_path.as_ref() == Some(&relative))
            .map(|node| node.id.clone())
    }

    pub fn file_index(&self, node: &NodeId) -> Option<&FileIndex> {
        let slot = self.indexes.get(node)?;
        slot.get_or_init(|| self.prepare_file_index(node)).as_ref()
    }

    pub fn children_of(&self, node: &NodeId) -> &[NodeId] {
        self.children
            .get(node)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn find_lineage(&self, node: &NodeId) -> Option<&NodeLineage> {
        self.project.lineage.find_node(node)
    }

    pub fn find_project_node(&self, node: &NodeId) -> Option<&ProjectNode> {
        self.project.snapshot.nodes.get(node)
    }

    pub fn model_files(&self) -> impl Iterator<Item = (&PathBuf, &NodeId)> {
        self.files.iter()
    }

    /// Models by name; sources as `source_name.table`; seeds by name; relations
    /// outside the project as `database.table`.
    pub fn display_node(&self, node: &NodeId) -> String {
        match self.find_project_node(node) {
            Some(found) if found.kind == NodeKind::Source => {
                let parts: Vec<&str> = node.0.splitn(3, '.').collect();
                parts
                    .get(2)
                    .map_or(found.name.clone(), |rest| rest.to_string())
            }
            Some(found) => found.name.clone(),
            None => node
                .0
                .strip_prefix("relation.")
                .unwrap_or(&node.0)
                .to_string(),
        }
    }

    pub fn display_column(&self, column: &ColumnId) -> String {
        format!("{}.{}", self.display_node(&column.node), column.column)
    }

    pub fn column_ref(&self, column: &ColumnId) -> ColumnRef {
        ColumnRef {
            node: column.node.0.clone(),
            display: self.display_node(&column.node),
            column: column.column.clone(),
        }
    }

    pub fn column_id(&self, column: &ColumnRef) -> ColumnId {
        ColumnId::new(&NodeId(column.node.clone()), &column.column)
    }

    /// By unique id, else by name.
    pub fn find_node_named(&self, id_or_name: &str) -> Option<NodeId> {
        let found = self.project.snapshot.find_node(id_or_name)?;
        Some(found.id.clone())
    }

    /// A source named `source_name.table`.
    pub fn find_source(&self, source_name: &str, table: &str) -> Option<NodeId> {
        self.project
            .snapshot
            .enabled_nodes()
            .filter(|node| node.kind == NodeKind::Source)
            .find(|node| {
                let parts: Vec<&str> = node.id.0.splitn(4, '.').collect();
                parts.len() == 4
                    && parts[2].eq_ignore_ascii_case(source_name)
                    && parts[3].eq_ignore_ascii_case(table)
            })
            .map(|node| node.id.clone())
    }

    pub fn file_uri(&self, relative: &Path) -> String {
        uri_from_path(&self.root.join(relative))
    }

    pub fn location_in_file(
        &self,
        file: &FileIndex,
        render: &RenderIndex,
        compiled: TextSpan,
    ) -> Option<FileLocation> {
        let span = match render.template_location(compiled) {
            TemplateLocation::Exact(span) => span,
            TemplateLocation::InsideMacroCall { call } => {
                narrow_to_expression(file.template.as_str(), call)
            }
            TemplateLocation::Injected => return None,
        };
        Some(FileLocation {
            uri: self.file_uri(&file.path),
            range: range_of(&file.template, span),
        })
    }

    /// The node's file: a model's template, a source's YAML entry, a seed's CSV.
    pub fn node_location(&self, node: &NodeId) -> Option<FileLocation> {
        let found = self.find_project_node(node)?;
        if found.kind == NodeKind::Source {
            return self.yaml_location(found, None);
        }
        let path = found.file_path.as_ref()?;
        Some(FileLocation {
            uri: self.file_uri(path),
            range: TextRange::default(),
        })
    }

    pub(crate) fn yaml_location(
        &self,
        node: &ProjectNode,
        column: Option<&str>,
    ) -> Option<FileLocation> {
        let path = node.yaml_path.as_ref()?;
        let text = std::fs::read_to_string(self.root.join(path)).ok()?;
        let line = find_yaml_line(&text, &node.name, column).unwrap_or(0);
        let position = TextPosition { line, character: 0 };
        Some(FileLocation {
            uri: self.file_uri(path),
            range: TextRange {
                start: position,
                end: position,
            },
        })
    }

    pub fn macro_location(&self, name: &str) -> Option<FileLocation> {
        let definition = self.macros.get(&name.to_lowercase())?;
        let position = TextPosition {
            line: definition.line,
            character: 0,
        };
        Some(FileLocation {
            uri: uri_from_path(&definition.path),
            range: TextRange {
                start: position,
                end: position,
            },
        })
    }

    pub fn orphan_files(&self) -> &[PathBuf] {
        &self.orphans
    }

    pub fn is_orphan(&self, path: &Path) -> bool {
        self.relative_path(path)
            .is_some_and(|relative| self.orphans.contains(&relative))
    }

    /// The macros of the project's and its packages' files: name (lower case), file,
    /// 0-based line.
    pub fn macro_definitions(&self) -> impl Iterator<Item = (&str, &Path, u32)> {
        self.macros.iter().map(|(name, definition)| {
            (name.as_str(), definition.path.as_path(), definition.line)
        })
    }

    pub fn project_symbols(&self) -> &ProjectSymbols {
        &self.symbols
    }

    pub fn completion(&self) -> &CompletionIndex {
        &self.completion
    }

    pub fn completion_arc(&self) -> Arc<CompletionIndex> {
        self.completion.clone()
    }

    /// The text of a model's template as it was read for this index.
    pub fn find_template(&self, node: &NodeId) -> Option<&str> {
        self.templates.get(node).map(String::as_str)
    }

    /// Where packages are installed, project-relative.
    pub fn packages_folder(&self) -> Option<&Path> {
        self.folders
            .as_ref()
            .map(|folders| folders.packages.as_path())
    }

    pub fn has_macro(&self, name: &str) -> bool {
        self.macros.contains_key(&name.to_lowercase())
    }

    /// The file of a macro of the project or a package, and the 0-based line it starts.
    pub fn find_macro_definition(&self, name: &str) -> Option<(&Path, u32)> {
        let found = self.macros.get(&name.to_lowercase())?;
        Some((found.path.as_path(), found.line))
    }

    /// A macro the fork ships inside itself: only its name is known.
    pub fn has_engine_macro(&self, name: &str) -> bool {
        self.engine_macros
            .iter()
            .any(|known| known.eq_ignore_ascii_case(name))
    }

    fn prepare_file_index(&self, node: &NodeId) -> Option<FileIndex> {
        let project_node = self.find_project_node(node)?;
        let template = self.templates.get(node)?;
        self.build_file_index(project_node, template, self.find_lineage(node))
    }

    /// The index of a model file: `node`'s renders over `template`, located with
    /// `lineage`.
    pub fn build_file_index(
        &self,
        node: &ProjectNode,
        template: &str,
        lineage: Option<&NodeLineage>,
    ) -> Option<FileIndex> {
        let template = SqlText::new(template);
        let query_lineage = |variant: RenderVariant| {
            let found = lineage?
                .variants
                .iter()
                .find(|item| item.variant == variant)?;
            Some(&found.lineage)
        };
        let mut renders: Vec<RenderIndex> = node
            .renders
            .iter()
            .map(|render| {
                let compiled = SqlText::new(&render.sql);
                let lineage = query_lineage(render.variant);
                RenderIndex {
                    variant: render.variant,
                    identical_to_template: render.sql == template.as_str(),
                    source_map: render.source_map.clone(),
                    symbols: lineage
                        .map(|lineage| self.locate_symbols(lineage, &compiled))
                        .unwrap_or_default(),
                    outputs: lineage
                        .map(|lineage| locate_outputs(lineage, &compiled))
                        .unwrap_or_default(),
                    items: Vec::new(),
                    compiled,
                }
            })
            .collect();
        renders.sort_by_key(|render| render.variant);
        for render in &mut renders {
            render.items = gather_items(render);
        }
        Some(FileIndex {
            node: node.id.clone(),
            path: node.file_path.clone()?,
            template,
            renders,
        })
    }

    fn locate_symbols(
        &self,
        lineage: &QueryLineage,
        compiled: &SqlText,
    ) -> Vec<LocatedSymbol> {
        let mut symbols: Vec<LocatedSymbol> = lineage
            .symbols
            .iter()
            .filter_map(|symbol| {
                Some(LocatedSymbol {
                    name: symbol.name.clone(),
                    kind: symbol.kind,
                    at: locate_span(compiled, symbol.at)?,
                    targets: symbol
                        .targets
                        .iter()
                        .filter_map(|target| self.locate_target(target, compiled))
                        .collect(),
                })
            })
            .collect();
        symbols.sort_by_key(|symbol| (symbol.at.start, symbol.at.end));
        symbols
    }

    fn locate_target(
        &self,
        target: &SymbolTarget,
        compiled: &SqlText,
    ) -> Option<LocatedTarget> {
        let lineage = &self.project.lineage;
        match target {
            SymbolTarget::Definition(span) => {
                locate_span(compiled, *span).map(LocatedTarget::Definition)
            }
            SymbolTarget::Column(column) => {
                Some(LocatedTarget::Column(lineage.resolve_column(column)))
            }
            SymbolTarget::Relation(relation) => {
                let probe = BaseColumn {
                    relation: relation.clone(),
                    column: String::new(),
                };
                Some(LocatedTarget::Node(lineage.resolve_column(&probe).node))
            }
        }
    }
}

impl FileIndex {
    pub fn render(&self, variant: RenderVariant) -> Option<&RenderIndex> {
        self.renders.iter().find(|render| render.variant == variant)
    }

    pub fn template_offset(&self, position: TextPosition) -> Option<usize> {
        self.template.byte_offset_of_utf16(Utf16Position {
            line: position.line,
            character: position.character,
        })
    }
}

impl RenderIndex {
    /// What a card quotes of the compiled SQL at `span`, in place of `compiled.slice`:
    /// from the first read of the environment on, what Jinja wrote is shown as the tags
    /// that wrote it. A render with no source map reads from its start.
    pub fn show_compiled(&self, template: &SqlText, span: TextSpan) -> String {
        match &self.source_map {
            Some(source_map) => source_map.show_compiled(
                template.as_str(),
                self.compiled.as_str(),
                span,
            ),
            None if self.identical_to_template => self.compiled.slice(span).to_string(),
            None => UNKNOWN_TAG.to_string(),
        }
    }

    /// Whether the environment was read at or before what Jinja wrote at `output`.
    pub fn is_read_before(&self, output: TextSpan) -> bool {
        match &self.source_map {
            Some(source_map) => source_map.is_read_before(output),
            None => !self.identical_to_template,
        }
    }

    /// The variable the first read of the environment asked for, when it asked for one.
    pub fn find_environment_variable(&self) -> Option<&str> {
        self.source_map
            .as_ref()
            .and_then(|source_map| source_map.environment_variable())
    }

    /// What Jinja wrote that no problem may quote, with the tags that wrote it: from the
    /// first read of the environment on, and where it holds the value of a variable the
    /// project names. A render nobody recorded counts as read from its start.
    pub fn gather_hidden(&self, template: &SqlText) -> Vec<(TextSpan, String)> {
        let length = self.compiled.as_str().len();
        match &self.source_map {
            Some(source_map) => source_map.gather_hidden(template.as_str(), length),
            None if self.identical_to_template => Vec::new(),
            None => vec![(TextSpan::new(0, length), UNKNOWN_TAG.to_string())],
        }
    }

    /// The parts of the compiled SQL that Jinja wrote.
    pub fn produced_spans(&self) -> Vec<TextSpan> {
        let length = self.compiled.as_str().len();
        match &self.source_map {
            Some(source_map) => source_map.gather_produced_spans(length),
            None if self.identical_to_template => Vec::new(),
            None => vec![TextSpan::new(0, length)],
        }
    }

    pub fn compiled_hits(&self, template_offset: usize) -> Vec<CompiledHit> {
        let point = TextSpan::new(template_offset, template_offset);
        let Some(source_map) = &self.source_map else {
            return match self.identical_to_template {
                true => vec![CompiledHit::Exact(template_offset)],
                false => Vec::new(),
            };
        };
        source_map
            .locate_in_compiled(point)
            .into_iter()
            .map(|span| match span.is_empty() {
                true => CompiledHit::Exact(span.start),
                false => CompiledHit::MacroOutput(span),
            })
            .collect()
    }

    pub fn compiled_spans(&self, template: TextSpan) -> Vec<TextSpan> {
        match &self.source_map {
            Some(source_map) => source_map.locate_in_compiled(template),
            None if self.identical_to_template => vec![template],
            None => Vec::new(),
        }
    }

    pub fn template_location(&self, compiled: TextSpan) -> TemplateLocation {
        match &self.source_map {
            Some(source_map) => source_map.locate_in_template(compiled),
            None if self.identical_to_template => TemplateLocation::Exact(compiled),
            None => TemplateLocation::Injected,
        }
    }

    /// The narrowest symbol at the offset; a cursor just after a name still counts.
    pub fn symbol_at(&self, offset: usize) -> Option<&LocatedSymbol> {
        self.symbols
            .iter()
            .filter(|symbol| symbol.at.start <= offset && offset <= symbol.at.end)
            .min_by_key(|symbol| symbol.at.len())
    }

    /// The narrowest select item holding the span.
    pub fn item_holding(&self, span: TextSpan) -> Option<TextSpan> {
        self.items
            .iter()
            .filter(|item| item.contains(span))
            .min_by_key(|item| item.len())
            .copied()
    }

    pub fn symbols_within(
        &self,
        span: TextSpan,
    ) -> impl Iterator<Item = &LocatedSymbol> {
        let first = self
            .symbols
            .partition_point(|symbol| symbol.at.start < span.start);
        self.symbols[first..]
            .iter()
            .take_while(move |symbol| symbol.at.start < span.end)
            .filter(move |symbol| symbol.at.end <= span.end)
    }

    /// From a select item that only passes a column on (`x`, `t.x as y`, `t.x :> int`)
    /// to the item in a CTE or union branch that computes it.
    pub fn follow_copies(&self, item: TextSpan) -> TextSpan {
        let mut current = item;
        for _ in 0..32 {
            let (expression, _) = split_alias(self.compiled.slice(current).trim());
            let is_name = strip_cast(expression)
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '`');
            let column_kinds = [SymbolKind::Column, SymbolKind::ColumnAlias];
            let columns: Vec<&LocatedSymbol> = self
                .symbols_within(current)
                .filter(|symbol| column_kinds.contains(&symbol.kind))
                .collect();
            let (name, next) = match columns.as_slice() {
                [symbol] if is_name => match symbol.targets.as_slice() {
                    [LocatedTarget::Definition(next)] => (&symbol.name, *next),
                    _ => return current,
                },
                _ => return current,
            };
            let next = match self.is_star(next) {
                true => match self.find_item_behind_star(next, name) {
                    Some(item) => item,
                    None => return current,
                },
                false => next,
            };
            if next == current {
                return current;
            }
            current = next;
        }
        current
    }

    pub fn is_star(&self, span: TextSpan) -> bool {
        self.compiled.slice(span).trim_end().ends_with('*')
    }

    /// The select item named `column` in the CTE a star reads, if it reads a CTE.
    pub fn find_item_behind_star(
        &self,
        star: TextSpan,
        column: &str,
    ) -> Option<TextSpan> {
        let cte = self.find_cte_read_by_star(star)?;
        let body = self.find_cte_body(cte)?;
        self.items.iter().copied().find(|item| {
            body.contains(*item)
                && name_of_item(self, *item).eq_ignore_ascii_case(column)
        })
    }

    /// The name span of the CTE: through the alias of `t.*`, else the first relation
    /// named after a bare `*`.
    fn find_cte_read_by_star(&self, star: TextSpan) -> Option<TextSpan> {
        let alias_definition = self.symbols_within(star).find_map(|symbol| {
            match (symbol.kind, symbol.targets.as_slice()) {
                (SymbolKind::TableAlias, [LocatedTarget::Definition(alias)]) => {
                    Some(*alias)
                }
                _ => None,
            }
        });
        let is_relation = |symbol: &&LocatedSymbol| {
            matches!(symbol.kind, SymbolKind::Cte | SymbolKind::Relation)
        };
        let relation = match alias_definition {
            Some(alias) => self
                .symbols
                .iter()
                .filter(|symbol| symbol.at.end <= alias.start)
                .rfind(is_relation),
            None => self
                .symbols
                .iter()
                .filter(|symbol| symbol.at.start >= star.end)
                .find(is_relation),
        }?;
        match relation.targets.as_slice() {
            [LocatedTarget::Definition(cte)] if relation.kind == SymbolKind::Cte => {
                Some(*cte)
            }
            _ => None,
        }
    }

    /// `name as ( ... )`: the text inside the parentheses.
    pub fn find_cte_body(&self, name: TextSpan) -> Option<TextSpan> {
        let text = self.compiled.as_str();
        let open = name.end + text.get(name.end..)?.find('(')?;
        let mut depth = 0;
        for (offset, character) in text[open..].char_indices() {
            match character {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(TextSpan::new(open + 1, open + offset));
                    }
                }
                _ => {}
            }
        }
        None
    }

    pub fn find_output(&self, item: TextSpan) -> Option<&LocatedOutput> {
        self.outputs
            .iter()
            .find(|output| output.defined == item || output.computed == item)
    }
}

/// `x` of `x :> type` and `cast(x as type)`.
fn strip_cast(expression: &str) -> &str {
    if let Some((value, _)) = expression.split_once(":>") {
        return value.trim();
    }
    let lowered = expression.to_ascii_lowercase();
    if lowered.starts_with("cast(")
        && let Some(position) = lowered.rfind(" as ")
    {
        return expression["cast(".len()..position].trim();
    }
    expression
}

/// `{{ name(...) }}` without the braces and the space around them, so a jump lands
/// on the macro's name.
/// The byte offset of the last whole-word, case-insensitive `word` in `text`.
fn find_last_word(text: &str, word: &str) -> Option<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let lowered = text.to_ascii_lowercase();
    let wanted = word.to_ascii_lowercase();
    lowered
        .rmatch_indices(&wanted)
        .map(|(at, _)| at)
        .find(|&at| {
            let before = lowered[..at].chars().next_back();
            let after = lowered[at + wanted.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
}

pub fn narrow_to_expression(template: &str, call: TextSpan) -> TextSpan {
    let text = template.get(call.start..call.end).unwrap_or_default();
    let open = ["{{-", "{{", "{%-", "{%"]
        .into_iter()
        .find(|open| text.starts_with(open))
        .map_or(0, str::len);
    let inner = &text[open..];
    let leading = inner.len() - inner.trim_start().len();
    let close = ["-}}", "}}", "-%}", "%}"]
        .into_iter()
        .find(|close| inner.ends_with(close))
        .map_or(0, str::len);
    let trailing = inner[..inner.len() - close].len()
        - inner[..inner.len() - close].trim_end().len();
    let start = call.start + open + leading;
    let end = call.end - close - trailing;
    match start < end {
        true => TextSpan::new(start, end),
        false => call,
    }
}

pub fn range_of(text: &SqlText, span: TextSpan) -> TextRange {
    let start = text.utf16_position(span.start);
    let end = text.utf16_position(span.end);
    TextRange {
        start: TextPosition {
            line: start.line,
            character: start.character,
        },
        end: TextPosition {
            line: end.line,
            character: end.character,
        },
    }
}

fn locate_outputs(lineage: &QueryLineage, compiled: &SqlText) -> Vec<LocatedOutput> {
    lineage
        .outputs
        .iter()
        .filter_map(|output| {
            let defined = locate_span(compiled, output.defined_at)?;
            let computed = locate_span(compiled, output.computed_at).unwrap_or(defined);
            Some(LocatedOutput {
                name: output.name.clone(),
                defined,
                computed,
            })
        })
        .collect()
}

fn gather_items(render: &RenderIndex) -> Vec<TextSpan> {
    let column_kinds = [SymbolKind::Column, SymbolKind::ColumnAlias];
    let mut items: Vec<TextSpan> = render
        .symbols
        .iter()
        .filter(|symbol| column_kinds.contains(&symbol.kind))
        .flat_map(|symbol| &symbol.targets)
        .filter_map(|target| match target {
            LocatedTarget::Definition(span) => Some(*span),
            _ => None,
        })
        .chain(
            render
                .outputs
                .iter()
                .flat_map(|output| [output.defined, output.computed]),
        )
        .filter(|span| !span.is_empty())
        .collect();
    items.sort_by_key(|span| (span.start, span.end));
    items.dedup();
    items
}

/// The line of `- name: <column>` under the `- name: <table>` entry, 0-based; the
/// table's own line without a column.
pub fn find_yaml_line(yaml: &str, table: &str, column: Option<&str>) -> Option<u32> {
    let lines: Vec<&str> = yaml.lines().collect();
    let is_name_line = |line: &str, name: &str| {
        let trimmed = line.trim_start().trim_start_matches("- ").trim_start();
        let Some(value) = trimmed.strip_prefix("name:") else {
            return false;
        };
        let value = value.split('#').next().unwrap_or_default().trim();
        value
            .trim_matches(|quote| quote == '"' || quote == '\'')
            .eq_ignore_ascii_case(name)
    };
    let indent = |line: &str| line.len() - line.trim_start().len();
    let table_line = lines.iter().position(|line| {
        line.trim_start().starts_with("- ") && is_name_line(line, table)
    })?;
    let Some(column) = column else {
        return Some(table_line as u32);
    };
    let table_indent = indent(lines[table_line]);
    for (offset, line) in lines[table_line + 1..].iter().enumerate() {
        let entry = line.trim_start().starts_with("- ");
        if entry && indent(line) <= table_indent {
            break;
        }
        if is_name_line(line, column) {
            return Some((table_line + 1 + offset) as u32);
        }
    }
    None
}

/// Models by their dbt name, and source tables by source and table name.
fn gather_known_names(
    snapshot: &ProjectSnapshot,
) -> (Vec<KnownModel>, Vec<KnownSource>) {
    let mut models = Vec::new();
    let mut sources = Vec::new();
    for node in snapshot.enabled_nodes() {
        match node.kind {
            NodeKind::Model => models.push(KnownModel {
                name: node.name.clone(),
                relation: node.relation.clone(),
            }),
            NodeKind::Source => {
                let parts: Vec<&str> = node.id.0.splitn(4, '.').collect();
                let [_, _, source, table] = parts.as_slice() else {
                    continue;
                };
                sources.push(KnownSource {
                    source: source.to_string(),
                    table: table.to_string(),
                    relation: node.relation.clone(),
                });
            }
            _ => {}
        }
    }
    (models, sources)
}

fn gather_orphan_files(root: &Path, files: &HashMap<PathBuf, NodeId>) -> Vec<PathBuf> {
    let mut orphans = Vec::new();
    let mut folders = vec![root.join("models")];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let is_sql = path.extension().is_some_and(|extension| extension == "sql");
            if is_sql && !files.contains_key(relative) {
                orphans.push(relative.to_path_buf());
            }
        }
    }
    orphans.sort();
    orphans
}

/// The names (lower case) of the macros in the project's and its packages' files, read
/// from the folder before the project is.
pub fn read_macro_names(root: &Path) -> BTreeSet<String> {
    gather_macro_definitions(root).into_keys().collect()
}

/// `{% macro name(` in the `macros` folders of the project and its packages.
fn gather_macro_definitions(root: &Path) -> HashMap<String, MacroDefinition> {
    let mut definitions = HashMap::new();
    let mut folders = vec![(root.to_path_buf(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let skipped = name.starts_with('.') || name == "target" || name == "logs";
            if is_dir && !skipped && depth < 5 {
                folders.push((path, depth + 1));
            } else if !is_dir && name.ends_with(".sql") && is_in_macros_folder(&path) {
                gather_macros_in_file(&path, &mut definitions);
            }
        }
    }
    definitions
}

fn is_in_macros_folder(path: &Path) -> bool {
    path.ancestors()
        .any(|folder| folder.file_name().is_some_and(|name| name == "macros"))
}

fn gather_macros_in_file(
    path: &Path,
    definitions: &mut HashMap<String, MacroDefinition>,
) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for (line_index, line) in text.lines().enumerate() {
        let Some(found) = line.find("macro ") else {
            continue;
        };
        let before = line[..found].trim_end().trim_end_matches('-');
        if !before.trim_end().ends_with("{%") {
            continue;
        }
        let rest = &line[found + "macro ".len()..];
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            definitions
                .entry(name.to_lowercase())
                .or_insert(MacroDefinition {
                    path: path.to_path_buf(),
                    line: line_index as u32,
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: &str = "sources:\n  - name: raw\n    tables:\n      - name: orders\n        columns:\n          - name: id\n      - name: customers\n        columns:\n          - name: id\n          - name: \"email\"\n";

    #[test]
    fn macro_call_locations_start_at_the_macro_name() {
        let template = "select {{\n    hash_key('a')\n}} as k";
        let call = TextSpan::new(7, template.find(" as").unwrap());
        let narrowed = narrow_to_expression(template, call);
        assert_eq!(&template[narrowed.start..narrowed.end], "hash_key('a')");
    }

    #[test]
    fn yaml_line_of_a_column_is_found_under_its_table() {
        assert_eq!(find_yaml_line(SOURCES, "customers", Some("id")), Some(8));
        assert_eq!(find_yaml_line(SOURCES, "customers", Some("EMAIL")), Some(9));
        assert_eq!(find_yaml_line(SOURCES, "orders", Some("email")), None);
        assert_eq!(find_yaml_line(SOURCES, "orders", None), Some(3));
    }
}
