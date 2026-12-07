//! `ArtifactProject`: a snapshot from a dbt target directory (`manifest.json`,
//! `compiled/`, `*.macro_spans.json` sidecars).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use s2_catalog::{Catalog, DatabaseName, RelationKey};
use s2_sourcemap::{RenderSpans, SourceMap, SpanPair, TextSpan};

use crate::manifest::{
    Manifest, ManifestNode, standardize_flag, standardize_integer,
    standardize_string_list, standardize_text,
};
use crate::{
    CompiledRender, Contract, DeclaredColumn, IndexSetting, Materialization,
    NodeConfig, NodeId, NodeKind, ProblemKind, ProjectError, ProjectNode,
    ProjectSnapshot, ProjectSource, RenderProblem, RenderVariant, SnapshotUpdate,
    Storage, TableKind, Uniqueness,
};

#[derive(Debug, Clone)]
pub struct ArtifactProject {
    target_directory: PathBuf,
    /// Needed for templates (source maps) and seed CSV headers.
    project_directory: Option<PathBuf>,
    /// A second target directory compiled with `--full-refresh`.
    full_refresh_directory: Option<PathBuf>,
    last_snapshot: Option<ProjectSnapshot>,
}

impl ArtifactProject {
    pub fn open(target_directory: &Path) -> ArtifactProject {
        ArtifactProject {
            target_directory: target_directory.to_path_buf(),
            project_directory: None,
            full_refresh_directory: None,
            last_snapshot: None,
        }
    }

    pub fn with_project_directory(mut self, project_directory: &Path) -> Self {
        self.project_directory = Some(project_directory.to_path_buf());
        self
    }

    pub fn with_full_refresh_artifacts(mut self, target_directory: &Path) -> Self {
        self.full_refresh_directory = Some(target_directory.to_path_buf());
        self
    }

    fn read_snapshot(&self) -> Result<ProjectSnapshot, ProjectError> {
        let manifest = read_manifest(&self.target_directory.join("manifest.json"))?;
        let mut problems = Vec::new();
        let mut snapshot = prepare_snapshot(
            manifest,
            self.project_directory.as_deref(),
            |entry, node| self.update_node_renders(entry, node, &mut problems),
        );
        snapshot.problems = problems;
        Ok(snapshot)
    }

    fn update_node_renders(
        &self,
        entry: &ManifestNode,
        node: &mut ProjectNode,
        problems: &mut Vec<RenderProblem>,
    ) {
        if !matches!(node.kind, NodeKind::Model | NodeKind::Snapshot) {
            return;
        }
        let mut variants = vec![RenderVariant::Normal];
        let incremental = node.config.materialization == Materialization::Incremental;
        if incremental && self.full_refresh_directory.is_some() {
            variants.push(RenderVariant::FullRefresh);
        }
        for variant in variants {
            match self.read_render(entry, variant) {
                Ok(render) => node.renders.push(render),
                Err(problem) => problems.push(problem),
            }
        }
    }

    fn read_render(
        &self,
        entry: &ManifestNode,
        variant: RenderVariant,
    ) -> Result<CompiledRender, RenderProblem> {
        let target_directory = match variant {
            RenderVariant::Normal => &self.target_directory,
            RenderVariant::FullRefresh => self
                .full_refresh_directory
                .as_ref()
                .unwrap_or(&self.target_directory),
        };
        let compiled_path = prepare_compiled_path(target_directory, entry);
        let from_file = compiled_path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok());
        let from_manifest = match variant {
            RenderVariant::Normal => entry.compiled_code.clone(),
            RenderVariant::FullRefresh => None,
        };
        let Some(sql) = from_file.or(from_manifest) else {
            return Err(RenderProblem {
                node: NodeId(entry.unique_id.clone()),
                variant,
                kind: ProblemKind::NotCompiled,
                message: "no compiled SQL in the artifacts".to_string(),
            });
        };
        let source_map = self.prepare_source_map(entry, compiled_path.as_deref(), &sql);
        Ok(CompiledRender {
            variant,
            sql,
            compiled_path,
            source_map,
        })
    }

    fn prepare_source_map(
        &self,
        entry: &ManifestNode,
        compiled_path: Option<&Path>,
        compiled: &str,
    ) -> Option<SourceMap> {
        let template_path = self
            .project_directory
            .as_ref()?
            .join(entry.original_file_path.as_ref()?);
        let template = std::fs::read_to_string(template_path).ok()?;
        let spans = match compiled_path.and_then(read_macro_calls) {
            Some(macro_calls) => RenderSpans {
                literal_runs: prepare_literal_runs(&macro_calls, template.len()),
                macro_calls,
                ..RenderSpans::default()
            },
            None => RenderSpans::default(),
        };
        Some(SourceMap::from_render_spans(&spans, &template, compiled))
    }
}

impl ProjectSource for ArtifactProject {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError> {
        let snapshot = self.read_snapshot()?;
        self.last_snapshot = Some(snapshot.clone());
        Ok(snapshot)
    }

    /// `dbt compile` rewrites the artifacts as a whole, so this re-reads them and
    /// compares node by node; `changed_files` is not needed.
    fn refresh_changed_files(
        &mut self,
        changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError> {
        let _ = changed_files;
        let previous = self.last_snapshot.take();
        let snapshot = self.load_project()?;
        let changed_nodes = gather_changed_nodes(previous.as_ref(), &snapshot);
        Ok(SnapshotUpdate {
            snapshot,
            changed_nodes,
        })
    }

    /// Artifacts were rendered once, by someone else: nothing to re-render.
    fn refresh_introspection(
        &mut self,
        catalog: &Catalog,
    ) -> Result<Option<SnapshotUpdate>, ProjectError> {
        let _ = catalog;
        Ok(None)
    }
}

/// Nodes, configs, declared columns and seed headers from a `manifest.json` document;
/// no renders. The text is parsed as is, so column order survives.
pub fn prepare_snapshot_from_manifest(
    manifest_json: &str,
    project_directory: Option<&Path>,
) -> Result<ProjectSnapshot, ProjectError> {
    let manifest: Manifest = serde_json::from_str(manifest_json).map_err(|error| {
        ProjectError::Manifest {
            path: PathBuf::from("<manifest built in memory>"),
            reason: error.to_string(),
        }
    })?;
    Ok(prepare_snapshot(manifest, project_directory, |_, _| {}))
}

fn prepare_snapshot(
    manifest: Manifest,
    project_directory: Option<&Path>,
    mut add_renders: impl FnMut(&ManifestNode, &mut ProjectNode),
) -> ProjectSnapshot {
    let mut nodes = BTreeMap::new();
    for entry in manifest.nodes.values().chain(manifest.sources.values()) {
        let Some(kind) = standardize_kind(&entry.resource_type) else {
            continue;
        };
        let mut node = prepare_node(entry, kind);
        if node.config.enabled {
            if kind == NodeKind::Seed {
                node.csv_header = read_csv_header(project_directory, entry);
            }
            add_renders(entry, &mut node);
        }
        nodes.insert(node.id.clone(), node);
    }
    for entry in manifest.disabled.values().flatten() {
        let Some(kind) = standardize_kind(&entry.resource_type) else {
            continue;
        };
        let mut node = prepare_node(entry, kind);
        node.config.enabled = false;
        nodes.entry(node.id.clone()).or_insert(node);
    }
    ProjectSnapshot {
        project_name: manifest.metadata.project_name.unwrap_or_default(),
        project_root: project_directory.map(Path::to_path_buf),
        default_database: standardize_default_database(&nodes),
        nodes,
        problems: Vec::new(),
        load_problems: Vec::new(),
    }
}

fn read_csv_header(
    project_directory: Option<&Path>,
    entry: &ManifestNode,
) -> Option<Vec<String>> {
    let csv_path = project_directory?.join(entry.original_file_path.as_ref()?);
    let text = std::fs::read_to_string(csv_path).ok()?;
    let first_line = text.lines().next()?.trim_start_matches('\u{feff}');
    let delimiter = standardize_text(&entry.config.delimiter)
        .and_then(|delimiter| delimiter.chars().next())
        .unwrap_or(',');
    let header = first_line
        .split(delimiter)
        .map(|name| name.trim().trim_matches('"').to_string())
        .filter(|name| !name.is_empty())
        .collect();
    Some(header)
}

fn read_manifest(path: &Path) -> Result<Manifest, ProjectError> {
    let text = std::fs::read_to_string(path).map_err(|error| ProjectError::Read {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })?;
    serde_json::from_str(&text).map_err(|error| ProjectError::Manifest {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })
}

fn standardize_kind(resource_type: &str) -> Option<NodeKind> {
    match resource_type {
        "model" => Some(NodeKind::Model),
        "seed" => Some(NodeKind::Seed),
        "snapshot" => Some(NodeKind::Snapshot),
        "source" => Some(NodeKind::Source),
        _ => None,
    }
}

fn prepare_node(entry: &ManifestNode, kind: NodeKind) -> ProjectNode {
    let declared_columns = entry
        .columns
        .iter()
        .map(|column| DeclaredColumn {
            name: column.name.clone(),
            data_type: column.data_type.clone().filter(|text| !text.is_empty()),
            description: column.description.clone().unwrap_or_default(),
        })
        .collect();
    let yaml_path = match kind {
        NodeKind::Source => entry.original_file_path.clone(),
        _ => entry.patch_path.as_deref().map(standardize_patch_path),
    };
    ProjectNode {
        id: NodeId(entry.unique_id.clone()),
        kind,
        name: entry.name.clone(),
        relation: standardize_relation(entry),
        file_path: entry.original_file_path.as_ref().map(PathBuf::from),
        yaml_path: yaml_path.map(PathBuf::from),
        depends_on: entry.depends_on.nodes.iter().cloned().map(NodeId).collect(),
        declared_columns,
        config: prepare_config(entry, kind),
        renders: Vec::new(),
        csv_header: None,
    }
}

fn prepare_config(entry: &ManifestNode, kind: NodeKind) -> NodeConfig {
    let config = &entry.config;
    let materialization = match (kind, config.materialized.as_deref()) {
        (NodeKind::Seed, _) => Materialization::Seed,
        (_, Some("table")) => Materialization::Table,
        (_, Some("view")) => Materialization::View,
        (_, Some("incremental")) => Materialization::Incremental,
        (_, Some("ephemeral")) => Materialization::Ephemeral,
        _ => Materialization::Other,
    };
    let node_color = config
        .docs
        .get("node_color")
        .and_then(|color| color.as_str())
        .map(str::to_string);
    let table_kind = match standardize_flag(&config.reference) {
        Some(true) => TableKind::Reference,
        _ => TableKind::Sharded,
    };
    let storage = match standardize_text(&config.storage_type) {
        Some(text) if text.eq_ignore_ascii_case("rowstore") => Storage::Rowstore,
        _ => Storage::Columnstore,
    };
    let contract = match standardize_flag(&config.contract["enforced"]) {
        Some(true) => Contract::Enforced,
        _ => Contract::NotEnforced,
    };
    let mut allowed_rules = standardize_allowed_rules(&config.meta);
    for rule in standardize_allowed_rules(&entry.meta) {
        if !allowed_rules.contains(&rule) {
            allowed_rules.push(rule);
        }
    }
    NodeConfig {
        enabled: config.enabled.unwrap_or(true),
        materialization,
        shard_key: standardize_string_list(&config.shard_key),
        sort_key: standardize_string_list(&config.sort_key),
        chunks: standardize_integer(&config.chunks),
        full_refresh_strategy: standardize_text(&config.full_refresh_strategy),
        tags: standardize_string_list(&config.tags),
        node_color,
        primary_key: standardize_string_list(&config.primary_key),
        unique_table_key: standardize_string_list(&config.unique_table_key),
        fulltext_key: standardize_string_list(&config.fulltext_key),
        unique_key: standardize_string_list(&config.unique_key),
        indexes: standardize_indexes(&config.indexes),
        table_kind,
        storage,
        incremental_strategy: standardize_text(&config.incremental_strategy),
        chunk_output_by: standardize_text(&config.chunk_output_by),
        contract,
        allowed_rules,
        from_environment: Default::default(),
    }
}

/// `[{columns: [...], unique: true}, ...]`; entries of another shape are skipped.
fn standardize_indexes(value: &serde_json::Value) -> Vec<IndexSetting> {
    let entries = value.as_array().map(Vec::as_slice).unwrap_or_default();
    entries
        .iter()
        .filter(|entry| entry.get("columns").is_some())
        .map(|entry| IndexSetting {
            columns: standardize_string_list(&entry["columns"]),
            unique: match standardize_flag(&entry["unique"]) {
                Some(true) => Uniqueness::Unique,
                _ => Uniqueness::NotUnique,
            },
        })
        .collect()
}

/// `meta.dbt_s2.allow`, a rule or a list of them.
fn standardize_allowed_rules(meta: &serde_json::Value) -> Vec<String> {
    standardize_string_list(&meta["dbt_s2"]["allow"])
}

/// `relation_name` as rendered; `database` + alias when there is none (ephemeral).
fn standardize_relation(entry: &ManifestNode) -> RelationKey {
    if let Some(key) = entry.relation_name.as_deref().and_then(parse_relation_name) {
        return key;
    }
    let database = entry.database.clone().or(entry.schema.clone());
    let table = entry
        .alias
        .clone()
        .or(entry.identifier.clone())
        .unwrap_or(entry.name.clone());
    RelationKey::new(&database.unwrap_or_default(), &table)
}

/// The last two parts of a dotted name, backticks and double quotes removed.
pub(crate) fn parse_relation_name(rendered: &str) -> Option<RelationKey> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for character in rendered.trim().chars() {
        match (quote, character) {
            (None, '`' | '"') => quote = Some(character),
            (Some(open), _) if character == open => quote = None,
            (None, '.') => parts.push(std::mem::take(&mut current)),
            _ => current.push(character),
        }
    }
    parts.push(current);
    match parts.as_slice() {
        [.., database, table] if !table.is_empty() => {
            Some(RelationKey::new(database, table))
        }
        _ => None,
    }
}

/// `project://models/x.yml` to `models/x.yml`.
fn standardize_patch_path(patch_path: &str) -> String {
    match patch_path.split_once("://") {
        Some((_, path)) => path.to_string(),
        None => patch_path.to_string(),
    }
}

fn prepare_compiled_path(
    target_directory: &Path,
    entry: &ManifestNode,
) -> Option<PathBuf> {
    let package = entry.package_name.as_ref()?;
    let file = entry.original_file_path.as_ref()?;
    Some(target_directory.join("compiled").join(package).join(file))
}

/// The database most models are written to.
fn standardize_default_database(nodes: &BTreeMap<NodeId, ProjectNode>) -> DatabaseName {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for node in nodes.values() {
        if node.kind == NodeKind::Model && node.config.enabled {
            *counts.entry(node.relation.database.as_str()).or_default() += 1;
        }
    }
    let most_common = counts
        .into_iter()
        .max_by(|left, right| left.1.cmp(&right.1).then(right.0.cmp(left.0)))
        .map(|(database, _)| database.to_string());
    DatabaseName(most_common.unwrap_or_default())
}

/// Added, removed or changed in any field, sorted.
pub fn gather_changed_nodes(
    previous: Option<&ProjectSnapshot>,
    current: &ProjectSnapshot,
) -> Vec<NodeId> {
    let Some(previous) = previous else {
        return current.nodes.keys().cloned().collect();
    };
    let mut changed: Vec<NodeId> = current
        .nodes
        .values()
        .filter(|node| previous.nodes.get(&node.id) != Some(*node))
        .map(|node| node.id.clone())
        .collect();
    let removed = previous
        .nodes
        .keys()
        .filter(|id| !current.nodes.contains_key(*id));
    changed.extend(removed.cloned());
    changed.sort();
    changed
}

#[derive(Debug, Deserialize)]
struct SpansFile {
    #[serde(default)]
    macro_spans: Vec<MacroSpan>,
}

#[derive(Debug, Deserialize)]
struct MacroSpan {
    macro_span: FileSpan,
    expanded_span: FileSpan,
}

#[derive(Debug, Deserialize)]
struct FileSpan {
    start: FilePosition,
    stop: FilePosition,
}

#[derive(Debug, Deserialize)]
struct FilePosition {
    index: usize,
}

/// From the sidecar `<model>.macro_spans.json` next to the compiled file.
fn read_macro_calls(compiled_path: &Path) -> Option<Vec<SpanPair>> {
    let sidecar = compiled_path.with_extension("macro_spans.json");
    let text = std::fs::read_to_string(sidecar).ok()?;
    let spans_file: SpansFile = serde_json::from_str(&text).ok()?;
    let mut macro_calls: Vec<SpanPair> = spans_file
        .macro_spans
        .iter()
        .map(|span| SpanPair {
            template: TextSpan::new(
                span.macro_span.start.index,
                span.macro_span.stop.index,
            ),
            rendered: TextSpan::new(
                span.expanded_span.start.index,
                span.expanded_span.stop.index,
            ),
        })
        .collect();
    macro_calls.sort_by_key(|call| call.template.start);
    Some(macro_calls)
}

/// The fork records only macro spans; the text between them is copied literally, so
/// the gaps pair up. The source map verifies each pair against the text.
fn prepare_literal_runs(
    macro_calls: &[SpanPair],
    template_length: usize,
) -> Vec<SpanPair> {
    let mut runs = Vec::new();
    let mut template_from = 0;
    let mut rendered_from = 0;
    for call in macro_calls {
        if call.template.start > template_from && call.rendered.start >= rendered_from {
            runs.push(SpanPair {
                template: TextSpan::new(template_from, call.template.start),
                rendered: TextSpan::new(
                    rendered_from,
                    rendered_from + (call.template.start - template_from),
                ),
            });
        }
        template_from = call.template.end.max(template_from);
        rendered_from = call.rendered.end.max(rendered_from);
    }
    if template_length > template_from {
        let length = template_length - template_from;
        runs.push(SpanPair {
            template: TextSpan::new(template_from, template_length),
            rendered: TextSpan::new(rendered_from, rendered_from + length),
        });
    }
    runs
}
