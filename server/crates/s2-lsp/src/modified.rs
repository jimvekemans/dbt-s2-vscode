//! The nodes that changed files change, for the Modified tab (pure: files in, facts out).
//!
//! Git runs in the editor. It sends each changed file with the lines that changed;
//! [`prepare_modified_nodes`] says what that does to the project: a row per node, source
//! or test, upstream first, the nodes between two of them, and what has no row.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use s2_project::{NodeId, NodeKind};

use crate::analysis::Analysis;
use crate::protocol::{
    ChangeStatus, ChangedFile, ChangedLines, ModifiedKind, ModifiedNodesResult,
    ModifiedNote, ModifiedRow,
};

/// The project files whose change is a note, not a row.
const PROJECT_FILES: [&str; 4] = [
    "dbt_project.yml",
    "packages.yml",
    "dependencies.yml",
    "selectors.yml",
];

/// A node as the project index knows it.
#[derive(Debug, Clone)]
pub struct NodeFact<'a> {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    pub enabled: bool,
    /// Project-relative: the template, or the seed's CSV.
    pub file: Option<PathBuf>,
    /// Project-relative: the properties file.
    pub yaml: Option<PathBuf>,
    pub depends_on: Vec<NodeId>,
    pub template: Option<&'a str>,
}

/// Project-relative folders, as the project file names them.
#[derive(Debug, Clone)]
pub struct FolderFacts {
    pub models: Vec<PathBuf>,
    pub macros: Vec<PathBuf>,
    pub tests: Vec<PathBuf>,
    pub snapshots: Vec<PathBuf>,
}

impl Default for FolderFacts {
    fn default() -> FolderFacts {
        let folder = |name: &str| vec![PathBuf::from(name)];
        FolderFacts {
            models: folder("models"),
            macros: folder("macros"),
            tests: folder("tests"),
            snapshots: folder("snapshots"),
        }
    }
}

/// What the index holds that the changed files are read against.
#[derive(Debug, Clone, Default)]
pub struct ProjectFacts<'a> {
    pub nodes: Vec<NodeFact<'a>>,
    pub folders: FolderFacts,
    /// Project-relative: every file of the project's and its packages' macros.
    pub macro_files: Vec<PathBuf>,
    /// Project-relative: `.sql` files in the folders of models that are no model.
    pub turned_off_files: BTreeSet<PathBuf>,
}

pub fn gather_project_facts(analysis: &Analysis) -> ProjectFacts<'_> {
    let nodes = analysis
        .project
        .snapshot
        .nodes
        .values()
        .map(|node| NodeFact {
            id: node.id.clone(),
            kind: node.kind,
            name: node.name.clone(),
            enabled: node.config.enabled,
            file: node.file_path.clone(),
            yaml: node.yaml_path.clone(),
            depends_on: node.depends_on.clone(),
            template: analysis.find_template(&node.id),
        })
        .collect();
    let relative = |path: &PathBuf| {
        path.strip_prefix(&analysis.root)
            .unwrap_or(path)
            .to_path_buf()
    };
    let folders = analysis
        .project_folders()
        .map(|folders| FolderFacts {
            models: folders.models.iter().map(relative).collect(),
            macros: folders.macros.iter().map(relative).collect(),
            tests: folders.tests.iter().map(relative).collect(),
            snapshots: folders.snapshots.iter().map(relative).collect(),
        })
        .unwrap_or_default();
    let macro_files: BTreeSet<PathBuf> = analysis
        .macro_definitions()
        .filter_map(|(_, path, _)| analysis.relative_path(path))
        .collect();
    ProjectFacts {
        nodes,
        folders,
        macro_files: macro_files.into_iter().collect(),
        turned_off_files: analysis.orphan_files().iter().cloned().collect(),
    }
}

/// The rows, the chain, the notes and the files with no row. `read` gives the text of a
/// project-relative file as it is now.
pub fn prepare_modified_nodes(
    facts: &ProjectFacts<'_>,
    files: &[ChangedFile],
    read: &dyn Fn(&Path) -> Option<String>,
) -> ModifiedNodesResult {
    let mut found = Found::default();
    let mut macro_changes = MacroChanges::default();
    for file in files {
        let path = Path::new(&file.path);
        match file.status {
            ChangeStatus::Deleted => found.add_deleted(facts, path),
            _ => found.add_changed(facts, file, read, &mut macro_changes),
        }
    }
    for file in files
        .iter()
        .filter(|file| file.status == ChangeStatus::Renamed)
    {
        if let Some(old) = &file.old_path {
            found.add_left_behind(facts, Path::new(old));
        }
    }
    found.add_macro_callers(facts, &macro_changes, read);
    found.finish(facts)
}

enum RowKey {
    Node(NodeId),
    Named(ModifiedKind, String),
}

impl RowKey {
    fn is(&self, other: &RowKey) -> bool {
        match (self, other) {
            (RowKey::Node(left), RowKey::Node(right)) => left == right,
            (RowKey::Named(kind, name), RowKey::Named(other_kind, other_name)) => {
                kind == other_kind && name == other_name
            }
            _ => false,
        }
    }
}

struct Draft {
    key: RowKey,
    row: ModifiedRow,
}

#[derive(Default)]
struct Found {
    drafts: Vec<Draft>,
    notes: Vec<ModifiedNote>,
    other_files: Vec<String>,
}

/// What the changed macro files say about macros.
#[derive(Default)]
struct MacroChanges {
    /// The files read, so the others are not read again.
    files: BTreeSet<PathBuf>,
    /// Lower case name to the name as written.
    names: BTreeMap<String, String>,
}

impl Found {
    fn add_row(&mut self, key: RowKey, row: ModifiedRow) {
        match self.drafts.iter_mut().find(|draft| draft.key.is(&key)) {
            Some(draft) => {
                for reason in row.reasons {
                    if !draft.row.reasons.contains(&reason) {
                        draft.row.reasons.push(reason);
                    }
                }
            }
            None => self.drafts.push(Draft { key, row }),
        }
    }

    fn add_node_row(&mut self, node: &NodeFact<'_>, file: &Path, reasons: Vec<String>) {
        let row = write_node_row(node, file, reasons);
        self.add_row(RowKey::Node(node.id.clone()), row);
    }

    fn add_named_row(
        &mut self,
        kind: ModifiedKind,
        file: &Path,
        reason: String,
        buildable: bool,
    ) {
        let name = name_of(file);
        let row = ModifiedRow {
            kind,
            name: name.clone(),
            reasons: vec![reason],
            file: show_path(file),
            buildable,
            last_run: None,
        };
        self.add_row(RowKey::Named(kind, name), row);
    }

    fn add_other(&mut self, file: &Path) {
        self.other_files.push(show_path(file));
    }

    /// A row that cannot be built; a file that is no node's has none.
    fn add_deleted(&mut self, facts: &ProjectFacts<'_>, path: &Path) {
        match classify_by_place(facts, path) {
            Place::Template(kind) => self.add_deleted_as(kind, path),
            Place::Macro => self.add_deleted_as(ModifiedKind::Macro, path),
            Place::ProjectFile | Place::Properties | Place::Unknown => {
                self.add_other(path)
            }
        }
    }

    fn add_deleted_as(&mut self, kind: ModifiedKind, path: &Path) {
        self.add_named_row(kind, path, "deleted".to_string(), false);
    }

    /// The place a file was renamed from: a row, unless the new place has one by that name.
    fn add_left_behind(&mut self, facts: &ProjectFacts<'_>, path: &Path) {
        let kept_by_name = |found: &Found, kind: ModifiedKind| {
            let name = name_of(path);
            found
                .drafts
                .iter()
                .any(|draft| draft.row.kind == kind && draft.row.name == name)
        };
        match classify_by_place(facts, path) {
            Place::Template(kind) if !kept_by_name(self, kind) => {
                self.add_deleted_as(kind, path);
            }
            Place::Macro if !kept_by_name(self, ModifiedKind::Macro) => {
                self.add_deleted_as(ModifiedKind::Macro, path);
            }
            _ => {}
        }
    }

    fn add_changed(
        &mut self,
        facts: &ProjectFacts<'_>,
        file: &ChangedFile,
        read: &dyn Fn(&Path) -> Option<String>,
        macro_changes: &mut MacroChanges,
    ) {
        let path = Path::new(&file.path);
        // A source has no file of its own: the manifest gives the properties file that
        // declares it, which is read by its lines below.
        let node = facts
            .nodes
            .iter()
            .filter(|node| node.kind != NodeKind::Source)
            .find(|node| node.file.as_deref() == Some(path));
        if let Some(node) = node {
            let reasons = reasons_of_file(file, node.kind == NodeKind::Seed);
            self.add_node_row(node, path, reasons);
            return;
        }
        match classify_by_place(facts, path) {
            Place::ProjectFile => self.notes.push(write_project_note(path)),
            Place::Properties => self.add_properties(facts, file, read),
            Place::Macro => self.add_macros(file, read, macro_changes),
            Place::Template(kind) => {
                let is_off = facts.turned_off_files.contains(path);
                let buildable = kind == ModifiedKind::Test || !is_off;
                for reason in reasons_of_file(file, kind == ModifiedKind::Seed) {
                    self.add_named_row(kind, path, reason, buildable);
                }
            }
            Place::Unknown => self.add_other(path),
        }
    }

    /// The nodes and sources whose entry of the file has a changed line; every one of
    /// them when the entry cannot be found.
    fn add_properties(
        &mut self,
        facts: &ProjectFacts<'_>,
        file: &ChangedFile,
        read: &dyn Fn(&Path) -> Option<String>,
    ) {
        let path = Path::new(&file.path);
        let changed = Changed::of(file);
        let sections = read(path).map(|text| read_yaml_sections(&text));
        let touched: Vec<&NodeFact<'_>> = facts
            .nodes
            .iter()
            .filter(|node| node.yaml.as_deref() == Some(path))
            .filter(|node| {
                sections
                    .as_ref()
                    .and_then(|sections| find_entry_lines(sections, node))
                    .is_none_or(|spans| changed.touches_any(&spans))
            })
            .collect();
        if touched.is_empty() {
            self.add_other(path);
        }
        for node in touched {
            self.add_node_row(node, path, vec!["properties".to_string()]);
        }
    }

    /// The macros defined on the changed lines of a macro file.
    fn add_macros(
        &mut self,
        file: &ChangedFile,
        read: &dyn Fn(&Path) -> Option<String>,
        macro_changes: &mut MacroChanges,
    ) {
        let path = Path::new(&file.path);
        let changed = Changed::of(file);
        let defined = read(path)
            .map(|text| read_macros(&text))
            .unwrap_or_default();
        let hit: Vec<&MacroFact> = defined
            .iter()
            .filter(|found| changed.touches((found.first_line, found.last_line)))
            .collect();
        macro_changes.files.insert(path.to_path_buf());
        for found in &hit {
            // `adapter.dispatch('total')` calls `default__total` or `singlestore__total`
            // without writing either name: a change of one is a change of `total`.
            let dispatched = found.name.split_once("__").map(|(_, base)| base);
            for name in [Some(found.name.as_str()), dispatched]
                .into_iter()
                .flatten()
            {
                macro_changes
                    .names
                    .entry(name.to_lowercase())
                    .or_insert_with(|| name.to_string());
            }
        }
        if hit.is_empty() {
            self.add_other(path);
        }
    }

    /// The macros that call a changed macro, and the nodes that call any of them.
    fn add_macro_callers(
        &mut self,
        facts: &ProjectFacts<'_>,
        changes: &MacroChanges,
        read: &dyn Fn(&Path) -> Option<String>,
    ) {
        if changes.names.is_empty() {
            return;
        }
        let others = facts
            .macro_files
            .iter()
            .filter(|file| !changes.files.contains(*file));
        let macros: Vec<MacroFact> = changes
            .files
            .iter()
            .chain(others)
            .filter_map(|path| Some(read_macros(&read(path)?)))
            .flatten()
            .collect();
        let mut affected = changes.names.clone();
        loop {
            let callers: Vec<(String, String)> = macros
                .iter()
                .filter(|found| !affected.contains_key(&found.name.to_lowercase()))
                .filter(|found| {
                    found.calls.iter().any(|call| affected.contains_key(call))
                })
                .map(|found| (found.name.to_lowercase(), found.name.clone()))
                .collect();
            if callers.is_empty() {
                break;
            }
            affected.extend(callers);
        }
        for node in facts.nodes.iter().filter(|node| node.enabled) {
            let calls = node.template.map(find_calls).unwrap_or_default();
            let reasons: Vec<String> = affected
                .iter()
                .filter(|(lower, _)| calls.contains(*lower))
                .map(|(_, shown)| format!("macro {shown}"))
                .collect();
            if !reasons.is_empty() {
                let file = node.file.clone().unwrap_or_default();
                self.add_node_row(node, &file, reasons);
            }
        }
    }

    fn finish(self, facts: &ProjectFacts<'_>) -> ModifiedNodesResult {
        let graph = Graph::of(facts);
        let modified: BTreeSet<NodeId> = self
            .drafts
            .iter()
            .filter_map(|draft| match &draft.key {
                RowKey::Node(id) => Some(id.clone()),
                RowKey::Named(..) => None,
            })
            .collect();
        let mut chain: Vec<(usize, ModifiedRow)> = graph
            .find_between(&modified)
            .iter()
            .filter_map(|id| {
                let node = facts.nodes.iter().find(|node| node.id == *id)?;
                Some((
                    graph.depth_of(id),
                    write_node_row(node, Path::new(""), Vec::new()),
                ))
            })
            .collect();
        chain.sort_by(|left, right| {
            (left.0, &left.1.name).cmp(&(right.0, &right.1.name))
        });
        let mut ranked: Vec<(u8, usize, ModifiedRow)> = self
            .drafts
            .into_iter()
            .map(|draft| match &draft.key {
                RowKey::Node(id) => (0, graph.depth_of(id), draft.row),
                RowKey::Named(..) if draft.row.reasons == ["deleted"] => {
                    (2, 0, draft.row)
                }
                RowKey::Named(..) => (1, 0, draft.row),
            })
            .collect();
        ranked.sort_by(|left, right| {
            (left.0, left.1, &left.2.name).cmp(&(right.0, right.1, &right.2.name))
        });
        ModifiedNodesResult {
            rows: ranked.into_iter().map(|(.., row)| row).collect(),
            in_chain: chain.into_iter().map(|(_, row)| row).collect(),
            notes: self.notes,
            other_files: self.other_files,
        }
    }
}

fn write_node_row(
    node: &NodeFact<'_>,
    file: &Path,
    reasons: Vec<String>,
) -> ModifiedRow {
    let name = match node.kind {
        NodeKind::Source => display_source(&node.id, &node.name),
        _ => node.name.clone(),
    };
    ModifiedRow {
        kind: convert_kind(node.kind),
        name,
        reasons,
        file: show_path(node.file.as_deref().unwrap_or(file)),
        buildable: node.enabled && node.kind != NodeKind::Source,
        last_run: None,
    }
}

/// The reasons a file that is a node's or a test's gives, in the order found.
fn reasons_of_file(file: &ChangedFile, is_seed: bool) -> Vec<String> {
    let edited = match is_seed {
        true => "seedData",
        false => "template",
    };
    match file.status {
        ChangeStatus::Added => vec!["added".to_string()],
        ChangeStatus::Renamed if file.lines.is_empty() => vec!["renamed".to_string()],
        ChangeStatus::Renamed => vec!["renamed".to_string(), edited.to_string()],
        ChangeStatus::Modified | ChangeStatus::Deleted => vec![edited.to_string()],
    }
}

fn write_project_note(path: &Path) -> ModifiedNote {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string());
    let text = match name.as_deref() {
        Some("packages.yml" | "dependencies.yml") => {
            "The packages changed: run dbt deps, and the macros of a package may differ."
        }
        Some("selectors.yml") => "The selectors changed: no row depends on them.",
        _ => {
            "The project settings changed: configs, vars and hooks can change any node, and only dbt can tell which."
        }
    };
    ModifiedNote {
        file: show_path(path),
        text: text.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    ProjectFile,
    Properties,
    Macro,
    /// A model, snapshot, seed or singular test by the folder it is in.
    Template(ModifiedKind),
    Unknown,
}

/// What a file is by its name and its folder, for a file no node owns.
fn classify_by_place(facts: &ProjectFacts<'_>, path: &Path) -> Place {
    let extension = path.extension().and_then(|found| found.to_str());
    let is_in =
        |folders: &[PathBuf]| folders.iter().any(|folder| path.starts_with(folder));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let in_root = path.components().count() == 1;
    if in_root && PROJECT_FILES.contains(&name) {
        return Place::ProjectFile;
    }
    match extension {
        Some("yml" | "yaml") => Place::Properties,
        Some("sql") if facts.macro_files.iter().any(|file| file == path) => {
            Place::Macro
        }
        Some("sql") if is_in(&facts.folders.macros) => Place::Macro,
        Some("sql") if is_in(&facts.folders.tests) && !has_folder(path, "generic") => {
            Place::Template(ModifiedKind::Test)
        }
        Some("sql" | "py") if is_in(&facts.folders.snapshots) => {
            Place::Template(ModifiedKind::Snapshot)
        }
        Some("sql" | "py") if is_in(&facts.folders.models) => {
            Place::Template(ModifiedKind::Model)
        }
        Some("csv") if has_folder(path, "seeds") => Place::Template(ModifiedKind::Seed),
        _ => Place::Unknown,
    }
}

fn has_folder(path: &Path, folder: &str) -> bool {
    path.parent()
        .is_some_and(|parent| parent.iter().any(|part| part == folder))
}

fn name_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn show_path(path: &Path) -> String {
    path.display().to_string()
}

fn convert_kind(kind: NodeKind) -> ModifiedKind {
    match kind {
        NodeKind::Model => ModifiedKind::Model,
        NodeKind::Seed => ModifiedKind::Seed,
        NodeKind::Snapshot => ModifiedKind::Snapshot,
        NodeKind::Source => ModifiedKind::Source,
    }
}

/// `source.table`.
fn display_source(id: &NodeId, name: &str) -> String {
    let parts: Vec<&str> = id.0.splitn(4, '.').collect();
    match parts.as_slice() {
        [_, _, source, table] => format!("{source}.{table}"),
        _ => name.to_string(),
    }
}

/// The lines of a file that changed.
struct Changed<'a> {
    whole: bool,
    lines: &'a [ChangedLines],
}

impl<'a> Changed<'a> {
    fn of(file: &'a ChangedFile) -> Changed<'a> {
        Changed {
            whole: file.status == ChangeStatus::Added,
            lines: &file.lines,
        }
    }

    /// Whether a changed line is among `first..=last`, 1-based.
    fn touches(&self, (first, last): (u32, u32)) -> bool {
        self.whole
            || self
                .lines
                .iter()
                .any(|lines| lines.start <= last && first <= lines.end)
    }
}

impl Changed<'_> {
    fn touches_any(&self, spans: &[(u32, u32)]) -> bool {
        spans.iter().any(|span| self.touches(*span))
    }
}

/// The nodes by what they read, for the order and the chain.
struct Graph {
    parents: BTreeMap<NodeId, Vec<NodeId>>,
    children: BTreeMap<NodeId, Vec<NodeId>>,
}

impl Graph {
    fn of(facts: &ProjectFacts<'_>) -> Graph {
        let known: BTreeSet<&NodeId> =
            facts.nodes.iter().map(|node| &node.id).collect();
        let mut graph = Graph {
            parents: BTreeMap::new(),
            children: BTreeMap::new(),
        };
        for node in facts.nodes.iter().filter(|node| node.enabled) {
            for parent in node
                .depends_on
                .iter()
                .filter(|parent| known.contains(parent))
            {
                graph
                    .parents
                    .entry(node.id.clone())
                    .or_default()
                    .push(parent.clone());
                graph
                    .children
                    .entry(parent.clone())
                    .or_default()
                    .push(node.id.clone());
            }
        }
        graph
    }

    /// The longest way up to a node that reads nothing.
    fn depth_of(&self, node: &NodeId) -> usize {
        self.measure(node, &mut BTreeMap::new(), &mut BTreeSet::new())
    }

    fn measure(
        &self,
        node: &NodeId,
        depths: &mut BTreeMap<NodeId, usize>,
        walking: &mut BTreeSet<NodeId>,
    ) -> usize {
        if let Some(depth) = depths.get(node) {
            return *depth;
        }
        if !walking.insert(node.clone()) {
            return 0;
        }
        let depth = self
            .parents
            .get(node)
            .into_iter()
            .flatten()
            .map(|parent| self.measure(parent, depths, walking) + 1)
            .max()
            .unwrap_or(0);
        walking.remove(node);
        depths.insert(node.clone(), depth);
        depth
    }

    /// Everything reached from `from` along `edges`, `from` itself left out unless
    /// another of them reaches it.
    fn reach(
        from: &BTreeSet<NodeId>,
        edges: &BTreeMap<NodeId, Vec<NodeId>>,
    ) -> BTreeSet<NodeId> {
        let mut seen: BTreeSet<NodeId> = BTreeSet::new();
        let mut next: Vec<&NodeId> = from.iter().collect();
        while let Some(node) = next.pop() {
            for reached in edges.get(node).into_iter().flatten() {
                if seen.insert(reached.clone()) {
                    next.push(reached);
                }
            }
        }
        seen
    }

    /// Downstream of one of `modified` and upstream of another, and none of them.
    fn find_between(&self, modified: &BTreeSet<NodeId>) -> Vec<NodeId> {
        let below = Graph::reach(modified, &self.children);
        let above = Graph::reach(modified, &self.parents);
        below
            .intersection(&above)
            .filter(|node| !modified.contains(*node))
            .cloned()
            .collect()
    }
}

// --- properties files -------------------------------------------------------------

/// An entry of a properties file: 1-based lines, both ends included.
#[derive(Debug, Clone, PartialEq, Eq)]
struct YamlEntry {
    name: String,
    first: u32,
    last: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct YamlSource {
    entry: YamlEntry,
    tables: Vec<YamlEntry>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct YamlSections {
    models: Vec<YamlEntry>,
    seeds: Vec<YamlEntry>,
    snapshots: Vec<YamlEntry>,
    sources: Vec<YamlSource>,
}

/// The lines that hold a node's properties: its entry, and for a source table the lines
/// of the source that no table holds too. None when the file has no entry for it.
fn find_entry_lines(
    sections: &YamlSections,
    node: &NodeFact<'_>,
) -> Option<Vec<(u32, u32)>> {
    let named = |entries: &[YamlEntry]| {
        entries
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(&node.name))
            .map(|entry| vec![(entry.first, entry.last)])
    };
    match node.kind {
        NodeKind::Model => named(&sections.models),
        NodeKind::Seed => named(&sections.seeds),
        NodeKind::Snapshot => named(&sections.snapshots),
        NodeKind::Source => {
            let parts: Vec<&str> = node.id.0.splitn(4, '.').collect();
            let [_, _, source, table] = parts.as_slice() else {
                return None;
            };
            let found = sections
                .sources
                .iter()
                .find(|found| found.entry.name.eq_ignore_ascii_case(source))?;
            let own = found
                .tables
                .iter()
                .find(|entry| entry.name.eq_ignore_ascii_case(table))?;
            let mut spans = vec![(own.first, own.last)];
            spans.extend(find_gaps(found));
            Some(spans)
        }
    }
}

/// The lines of a source that none of its tables holds.
fn find_gaps(source: &YamlSource) -> Vec<(u32, u32)> {
    let mut gaps = Vec::new();
    let mut next = source.entry.first;
    for table in &source.tables {
        if next < table.first {
            gaps.push((next, table.first - 1));
        }
        next = table.last + 1;
    }
    if next <= source.entry.last {
        gaps.push((next, source.entry.last));
    }
    gaps
}

fn read_yaml_sections(text: &str) -> YamlSections {
    let lines: Vec<&str> = text.lines().collect();
    let mut sections = YamlSections::default();
    for (index, line) in lines.iter().enumerate() {
        if indent(line) != 0 || is_skipped(line) {
            continue;
        }
        let key = line.split('#').next().unwrap_or_default().trim_end();
        let Some(key) = key.strip_suffix(':') else {
            continue;
        };
        let items = list_items(&lines, index, lines.len());
        match key.trim() {
            "models" => sections.models = read_entries(&lines, &items),
            "seeds" => sections.seeds = read_entries(&lines, &items),
            "snapshots" => sections.snapshots = read_entries(&lines, &items),
            "sources" => sections.sources = read_sources(&lines, &items),
            _ => {}
        }
    }
    sections
}

fn read_sources(lines: &[&str], items: &[(usize, usize)]) -> Vec<YamlSource> {
    items
        .iter()
        .filter_map(|(first, last)| {
            // An item is named and placed together: one that cannot be named is skipped
            // whole, and no later source takes its lines.
            let entry = read_entry(lines, *first, *last)?;
            let content = content_indent(lines[*first]);
            let tables = (*first..=*last)
                .find(|line| {
                    indent(lines[*line]) == content
                        && lines[*line].trim_start().starts_with("tables:")
                })
                .map(|line| list_items(lines, line, last + 1))
                .unwrap_or_default();
            Some(YamlSource {
                entry,
                tables: read_entries(lines, &tables),
            })
        })
        .collect()
}

fn read_entries(lines: &[&str], items: &[(usize, usize)]) -> Vec<YamlEntry> {
    items
        .iter()
        .filter_map(|(first, last)| read_entry(lines, *first, *last))
        .collect()
}

/// The entry of an item (0-based first and last line); none when it names nothing.
fn read_entry(lines: &[&str], first: usize, last: usize) -> Option<YamlEntry> {
    Some(YamlEntry {
        name: read_entry_name(lines, first, last)?,
        first: first as u32 + 1,
        last: last as u32 + 1,
    })
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn is_skipped(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// Where the keys of a list item start: after the dash and its spaces.
fn content_indent(first_line: &str) -> usize {
    let after = first_line.trim_start().trim_start_matches('-');
    indent(first_line) + 1 + (after.len() - after.trim_start().len())
}

/// The `- ` items of the list under the key at `key_line`, as first and last line
/// (0-based): an item goes on while the lines are deeper than its dash.
fn list_items(lines: &[&str], key_line: usize, limit: usize) -> Vec<(usize, usize)> {
    let key_indent = indent(lines[key_line]);
    let mut items: Vec<(usize, usize)> = Vec::new();
    let mut dash_indent = None;
    for (index, line) in lines.iter().enumerate().take(limit).skip(key_line + 1) {
        if is_skipped(line) {
            continue;
        }
        let here = indent(line);
        let is_dash = line.trim_start().starts_with("- ") || line.trim() == "-";
        match dash_indent {
            None if is_dash && here >= key_indent => {
                dash_indent = Some(here);
                items.push((index, index));
            }
            None => break,
            Some(dash) if here == dash && is_dash => items.push((index, index)),
            Some(dash) if here <= dash => break,
            Some(_) => {
                if let Some(item) = items.last_mut() {
                    item.1 = index;
                }
            }
        }
    }
    items
}

fn read_entry_name(lines: &[&str], first: usize, last: usize) -> Option<String> {
    let dash_line = lines[first];
    let content = content_indent(dash_line);
    let after_dash = dash_line.trim_start().trim_start_matches('-').trim_start();
    for (offset, line) in lines[first..=last].iter().enumerate() {
        let text = match offset {
            0 => after_dash,
            _ if indent(line) == content => line.trim_start(),
            _ => continue,
        };
        if let Some(value) = text.strip_prefix("name:") {
            let value = value.split(" #").next().unwrap_or_default().trim();
            return Some(value.trim_matches(['"', '\'']).to_string());
        }
    }
    None
}

// --- macros -----------------------------------------------------------------------

/// A macro of a file: its lines (1-based, both ends included) and the names it calls.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MacroFact {
    name: String,
    first_line: u32,
    last_line: u32,
    /// Lower case.
    calls: BTreeSet<String>,
}

/// The macros of a file, from `{% macro name(` to `{% endmacro %}`.
fn read_macros(text: &str) -> Vec<MacroFact> {
    let line_of = |offset: usize| text[..offset].matches('\n').count() as u32 + 1;
    let mut found = Vec::new();
    let mut open: Option<MacroFact> = None;
    for tag in find_tags(text) {
        let words = tag.inner.trim_matches(['-', '+']).trim();
        let defines = (tag.kind == TagKind::Statement)
            .then(|| words.strip_prefix("macro "))
            .flatten();
        if let Some(rest) = defines {
            let name: String = rest
                .trim_start()
                .chars()
                .take_while(|found| found.is_alphanumeric() || *found == '_')
                .collect();
            found.extend(open.take());
            open = Some(MacroFact {
                name,
                first_line: line_of(tag.start),
                last_line: 0,
                calls: BTreeSet::new(),
            });
        } else if tag.kind == TagKind::Statement && words.starts_with("endmacro") {
            if let Some(mut closed) = open.take() {
                closed.last_line = line_of(tag.end.saturating_sub(1));
                found.push(closed);
            }
        } else if let Some(inside) = open.as_mut() {
            inside.calls.extend(find_calls_in(tag.inner));
        }
    }
    let last = text.lines().count() as u32;
    found.extend(open.take().map(|unclosed| MacroFact {
        last_line: last,
        ..unclosed
    }));
    found.retain(|found| !found.name.is_empty());
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Expression,
    Statement,
}

struct Tag<'a> {
    kind: TagKind,
    /// Offset of the `{`, and after the closing `}`.
    start: usize,
    end: usize,
    inner: &'a str,
}

/// The `{{ }}` and `{% %}` of a template, comments left out.
fn find_tags(text: &str) -> Vec<Tag<'_>> {
    let mut tags = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find('{') {
        let open = at + found;
        let (kind, close) = match text[open + 1..].chars().next() {
            Some('{') => (Some(TagKind::Expression), "}}"),
            Some('%') => (Some(TagKind::Statement), "%}"),
            Some('#') => (None, "#}"),
            _ => {
                at = open + 1;
                continue;
            }
        };
        let Some(length) = text[open + 2..].find(close) else {
            break;
        };
        let end = open + 2 + length + 2;
        if let Some(kind) = kind {
            tags.push(Tag {
                kind,
                start: open,
                end,
                inner: &text[open + 2..open + 2 + length],
            });
        }
        at = end;
    }
    tags
}

/// The names called in the Jinja of a template: each one followed by `(`, lower case.
fn find_calls(template: &str) -> BTreeSet<String> {
    find_tags(template)
        .iter()
        .flat_map(|tag| find_calls_in(tag.inner))
        .collect()
}

/// The names followed by `(` outside strings; a call of a package's macro is its last
/// name.
fn find_calls_in(expression: &str) -> BTreeSet<String> {
    let characters: Vec<char> = expression.chars().collect();
    let mut calls = BTreeSet::new();
    let mut index = 0;
    while index < characters.len() {
        let found = characters[index];
        if found == '\'' || found == '"' {
            index = skip_string(&characters, index);
        } else if found.is_alphabetic() || found == '_' {
            let start = index;
            while index < characters.len()
                && (characters[index].is_alphanumeric() || characters[index] == '_')
            {
                index += 1;
            }
            let mut after = index;
            while after < characters.len() && characters[after].is_whitespace() {
                after += 1;
            }
            if characters.get(after) == Some(&'(') {
                let name: String = characters[start..index].iter().collect();
                calls.insert(name.to_lowercase());
            }
        } else {
            index += 1;
        }
    }
    calls
}

/// The index after the string that starts at `open`.
fn skip_string(characters: &[char], open: usize) -> usize {
    let quote = characters[open];
    let mut index = open + 1;
    while index < characters.len() {
        match characters[index] {
            '\\' => index += 2,
            found if found == quote => return index + 1,
            _ => index += 1,
        }
    }
    characters.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> NodeId {
        NodeId(text.to_string())
    }

    fn node<'a>(
        kind: NodeKind,
        name: &str,
        file: &str,
        depends_on: &[&str],
        template: Option<&'a str>,
    ) -> NodeFact<'a> {
        let prefix = match kind {
            NodeKind::Model => "model",
            NodeKind::Seed => "seed",
            NodeKind::Snapshot => "snapshot",
            NodeKind::Source => "source",
        };
        NodeFact {
            id: id(&format!("{prefix}.shop.{name}")),
            kind,
            name: name.to_string(),
            enabled: true,
            file: Some(PathBuf::from(file)),
            yaml: None,
            depends_on: depends_on.iter().map(|parent| id(parent)).collect(),
            template,
        }
    }

    fn change(path: &str, status: ChangeStatus, lines: &[(u32, u32)]) -> ChangedFile {
        ChangedFile {
            path: path.to_string(),
            status,
            old_path: None,
            lines: lines
                .iter()
                .map(|(start, end)| ChangedLines {
                    start: *start,
                    end: *end,
                })
                .collect(),
        }
    }

    fn modify(path: &str) -> ChangedFile {
        change(path, ChangeStatus::Modified, &[(1, 1)])
    }

    fn files_of(files: &[(&str, &str)]) -> impl Fn(&Path) -> Option<String> + use<> {
        let owned: Vec<(PathBuf, String)> = files
            .iter()
            .map(|(name, text)| (PathBuf::from(name), text.to_string()))
            .collect();
        move |path| {
            owned
                .iter()
                .find(|(name, _)| name == path)
                .map(|(_, text)| text.clone())
        }
    }

    fn names(rows: &[ModifiedRow]) -> Vec<String> {
        rows.iter()
            .map(|row| format!("{} [{}]", row.name, row.reasons.join(", ")))
            .collect()
    }

    /// raw.orders -> stg_orders -> orders -> report, stg_orders -> audit.
    fn shop() -> ProjectFacts<'static> {
        let mut nodes = vec![
            node(NodeKind::Source, "orders", "models/sources.yml", &[], None),
            node(
                NodeKind::Model,
                "stg_orders",
                "models/stg_orders.sql",
                &["source.shop.orders"],
                Some("select {{ cents(amount) }} from {{ source('raw', 'orders') }}"),
            ),
            node(
                NodeKind::Model,
                "orders",
                "models/orders.sql",
                &["model.shop.stg_orders"],
                Some("select * from {{ ref('stg_orders') }}"),
            ),
            node(
                NodeKind::Model,
                "report",
                "models/report.sql",
                &["model.shop.orders"],
                Some("select {{ dollars(total) }} from {{ ref('orders') }}"),
            ),
            node(
                NodeKind::Model,
                "audit",
                "models/audit.sql",
                &["model.shop.stg_orders"],
                Some("select 1"),
            ),
            node(NodeKind::Seed, "regions", "seeds/regions.csv", &[], None),
        ];
        nodes[0].id = id("source.shop.raw.orders");
        nodes[1].depends_on = vec![id("source.shop.raw.orders")];
        for position in [0, 1, 2, 3] {
            nodes[position].yaml = Some(PathBuf::from("models/props.yml"));
        }
        ProjectFacts {
            nodes,
            folders: FolderFacts::default(),
            macro_files: vec![PathBuf::from("macros/money.sql")],
            turned_off_files: BTreeSet::new(),
        }
    }

    const PROPS: &str = "\
version: 2

sources:
  - name: raw
    description: the raw schema
    tables:
      - name: orders
        description: one row per order
      - name: customers
models:
  - name: stg_orders
    description: cleaned
    columns:
      - name: id
  - name: orders
    description: one per order
  # a comment
  - name: report
seeds:
  - name: regions
";

    const MONEY: &str = "\
{% macro cents(value) %}
  {{ value }} * 100
{% endmacro %}

{% macro dollars(value) %}
  {{ cents(value) }} / 100
{% endmacro %}

{# {% macro ghost() %} #}
{% macro unrelated() %}1{% endmacro %}
";

    fn nothing(_: &Path) -> Option<String> {
        None
    }

    #[test]
    fn a_node_file_is_a_row_with_its_reason_and_rows_run_upstream_first() {
        let facts = shop();
        let files = [
            modify("models/report.sql"),
            change("models/orders.sql", ChangeStatus::Added, &[]),
            modify("seeds/regions.csv"),
            modify("models/stg_orders.sql"),
        ];
        let result = prepare_modified_nodes(&facts, &files, &nothing);
        assert_eq!(
            names(&result.rows),
            [
                "regions [seedData]",
                "stg_orders [template]",
                "orders [added]",
                "report [template]"
            ]
        );
        assert!(result.rows.iter().all(|row| row.buildable));
        assert_eq!(result.rows[1].file, "models/stg_orders.sql");
    }

    #[test]
    fn deleted_files_and_the_old_side_of_a_rename_are_rows_that_cannot_be_built() {
        let facts = shop();
        let mut renamed = change("models/marts/report.sql", ChangeStatus::Renamed, &[]);
        renamed.old_path = Some("models/old_report.sql".to_string());
        let files = [
            change("models/gone.sql", ChangeStatus::Deleted, &[]),
            change("tests/gone_test.sql", ChangeStatus::Deleted, &[]),
            change("macros/gone.sql", ChangeStatus::Deleted, &[]),
            change("docs/gone.md", ChangeStatus::Deleted, &[]),
            renamed,
        ];
        let result = prepare_modified_nodes(&facts, &files, &nothing);
        let shown: Vec<(ModifiedKind, &str, bool)> = result
            .rows
            .iter()
            .map(|row| (row.kind, row.name.as_str(), row.buildable))
            .collect();
        assert_eq!(
            shown,
            [
                (ModifiedKind::Model, "report", true),
                (ModifiedKind::Model, "gone", false),
                (ModifiedKind::Macro, "gone", false),
                (ModifiedKind::Test, "gone_test", false),
                (ModifiedKind::Model, "old_report", false),
            ]
        );
        assert_eq!(result.rows[1].reasons, ["deleted"]);
        assert_eq!(result.other_files, ["docs/gone.md"]);
    }

    #[test]
    fn a_rename_inside_the_models_keeps_one_row() {
        let facts = shop();
        let mut moved = change("models/new/orders.sql", ChangeStatus::Renamed, &[]);
        moved.old_path = Some("models/orders.sql".to_string());
        let result = prepare_modified_nodes(&facts, &[moved], &nothing);
        let rows: Vec<&str> = result.rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(rows, ["orders"]);
        assert!(result.rows[0].buildable);
        assert_eq!(result.rows[0].reasons, ["renamed"]);
    }

    #[test]
    fn a_properties_file_gives_the_entries_with_a_changed_line() {
        let facts = shop();
        let read = files_of(&[("models/props.yml", PROPS)]);
        let rows_of = |lines: &[(u32, u32)]| {
            let file = change("models/props.yml", ChangeStatus::Modified, lines);
            names(&prepare_modified_nodes(&facts, &[file], &read).rows)
        };
        // Line 5 is the source's description: no table's, so every table's.
        assert_eq!(rows_of(&[(5, 5)]), ["raw.orders [properties]"]);
        // Line 8 is the table's own.
        assert_eq!(rows_of(&[(8, 8)]), ["raw.orders [properties]"]);
        // The first and last line of an entry belong to it; the one after is the next.
        assert_eq!(rows_of(&[(11, 11)]), ["stg_orders [properties]"]);
        assert_eq!(rows_of(&[(14, 14)]), ["stg_orders [properties]"]);
        assert_eq!(rows_of(&[(15, 15)]), ["orders [properties]"]);
        assert_eq!(rows_of(&[(16, 16)]), ["orders [properties]"]);
        // A comment between entries, a table of no node, and the version line.
        assert_eq!(rows_of(&[(17, 17)]), Vec::<String>::new());
        assert_eq!(rows_of(&[(9, 9)]), Vec::<String>::new());
        assert_eq!(rows_of(&[(1, 1)]), Vec::<String>::new());
        assert_eq!(
            rows_of(&[(8, 8), (18, 18)]),
            ["raw.orders [properties]", "report [properties]"]
        );
    }

    #[test]
    fn a_properties_file_that_cannot_be_read_or_has_no_entry_gives_its_nodes() {
        let facts = shop();
        let file = change("models/props.yml", ChangeStatus::Modified, &[(1, 1)]);
        let unreadable =
            prepare_modified_nodes(&facts, std::slice::from_ref(&file), &nothing);
        assert_eq!(
            names(&unreadable.rows),
            [
                "raw.orders [properties]",
                "stg_orders [properties]",
                "orders [properties]",
                "report [properties]"
            ]
        );
        assert!(!unreadable.rows[0].buildable, "a source is not built");
        let templated = "models:\n  - name: \"{{ var('x') }}\"\n";
        let read = files_of(&[("models/props.yml", templated)]);
        let result = prepare_modified_nodes(&facts, &[file], &read);
        assert_eq!(result.rows.len(), 4);
        let added = change("models/props.yml", ChangeStatus::Added, &[]);
        let read = files_of(&[("models/props.yml", PROPS)]);
        assert_eq!(
            prepare_modified_nodes(&facts, &[added], &read).rows.len(),
            4
        );
    }

    #[test]
    fn a_properties_file_of_no_node_is_another_file() {
        let facts = shop();
        let file = change("models/exposures.yml", ChangeStatus::Modified, &[(1, 1)]);
        let result = prepare_modified_nodes(&facts, &[file], &nothing);
        assert!(result.rows.is_empty());
        assert_eq!(result.other_files, ["models/exposures.yml"]);
    }

    #[test]
    fn a_changed_macro_gives_its_callers_and_every_template_that_calls_one() {
        let facts = shop();
        let read = files_of(&[("macros/money.sql", MONEY)]);
        // Line 2 is in `cents`; `dollars` calls it, `unrelated` does not.
        let file = change("macros/money.sql", ChangeStatus::Modified, &[(2, 2)]);
        let result = prepare_modified_nodes(&facts, &[file], &read);
        assert_eq!(
            names(&result.rows),
            ["stg_orders [macro cents]", "report [macro dollars]",]
        );
        // A line in `dollars` only: `cents` is not a caller of it.
        let file = change("macros/money.sql", ChangeStatus::Modified, &[(6, 6)]);
        let result = prepare_modified_nodes(&facts, &[file], &read);
        assert_eq!(names(&result.rows), ["report [macro dollars]"]);
        // The line between two macros, and the commented one.
        for lines in [(4, 4), (9, 9)] {
            let file = change("macros/money.sql", ChangeStatus::Modified, &[lines]);
            let result = prepare_modified_nodes(&facts, &[file], &read);
            assert!(result.rows.is_empty(), "{lines:?}");
            assert_eq!(result.other_files, ["macros/money.sql"]);
        }
    }

    #[test]
    fn a_changed_implementation_of_a_dispatched_macro_gives_the_callers_of_its_name() {
        let facts = shop();
        let dispatched = "\
{% macro cents(value) %}{{ return(adapter.dispatch('cents')(value)) }}{% endmacro %}
{% macro default__cents(value) %}{{ value }} * 100{% endmacro %}
{% macro singlestore__cents(value) %}{{ value }} * 100{% endmacro %}
";
        let read = files_of(&[("macros/money.sql", dispatched)]);
        let file = change("macros/money.sql", ChangeStatus::Modified, &[(3, 3)]);
        let result = prepare_modified_nodes(&facts, &[file], &read);
        assert_eq!(names(&result.rows), ["stg_orders [macro cents]"]);
    }

    #[test]
    fn a_macro_call_chain_is_followed_through_every_level() {
        let mut facts = shop();
        facts.macro_files = vec![PathBuf::from("macros/chain.sql")];
        let chain = "\
{% macro low() %}1{% endmacro %}
{% macro middle() %}{{ low() }}{% endmacro %}
{% macro top() -%}
  {%- set x = middle() -%}
{%- endmacro %}
";
        let read = files_of(&[("macros/chain.sql", chain)]);
        facts.nodes[3].template = Some("select {{ dbt_utils.top() }} from t");
        let file = change("macros/chain.sql", ChangeStatus::Modified, &[(1, 1)]);
        let result = prepare_modified_nodes(&facts, &[file], &read);
        assert_eq!(names(&result.rows), ["report [macro top]"]);
        // A macro of a new file is all changed.
        let added = change("macros/chain.sql", ChangeStatus::Added, &[]);
        let result = prepare_modified_nodes(&facts, &[added], &read);
        assert_eq!(names(&result.rows), ["report [macro top]"]);
    }

    #[test]
    fn calls_are_the_names_before_a_parenthesis_outside_strings() {
        let calls = find_calls(
            "{# hidden() #}select count(*), {{ Pkg.Money ('a(b)') }} \
             {% set x = other(1) %} {{ plain }} {{ \"say(\" ~ last() }}",
        );
        assert_eq!(
            calls.into_iter().collect::<Vec<_>>(),
            ["last", "money", "other"]
        );
    }

    #[test]
    fn singular_tests_new_models_and_project_files_are_placed() {
        let facts = shop();
        let files = [
            modify("tests/orders_are_positive.sql"),
            change(
                "tests/generic/is_even.sql",
                ChangeStatus::Modified,
                &[(1, 1)],
            ),
            change("models/brand_new.sql", ChangeStatus::Added, &[]),
            modify("dbt_project.yml"),
            modify("packages.yml"),
            modify("selectors.yml"),
            modify("README.md"),
            modify("sub/dbt_project.yml"),
        ];
        let mut facts = facts;
        facts
            .turned_off_files
            .insert(PathBuf::from("models/off.sql"));
        let files = files
            .into_iter()
            .chain([change("models/off.sql", ChangeStatus::Modified, &[(1, 1)])])
            .collect::<Vec<_>>();
        let result = prepare_modified_nodes(&facts, &files, &nothing);
        let shown: Vec<(ModifiedKind, String, bool)> = result
            .rows
            .iter()
            .map(|row| (row.kind, row.name.clone(), row.buildable))
            .collect();
        assert_eq!(
            shown,
            [
                (ModifiedKind::Model, "brand_new".to_string(), true),
                (ModifiedKind::Model, "off".to_string(), false),
                (ModifiedKind::Test, "orders_are_positive".to_string(), true),
            ]
        );
        let noted: Vec<&str> =
            result.notes.iter().map(|note| note.file.as_str()).collect();
        assert_eq!(noted, ["dbt_project.yml", "packages.yml", "selectors.yml"]);
        assert_eq!(
            result.other_files,
            [
                "tests/generic/is_even.sql",
                "README.md",
                "sub/dbt_project.yml"
            ]
        );
    }

    #[test]
    fn the_chain_is_what_lies_between_two_modified_nodes() {
        let mut facts = shop();
        // raw.orders -> stg_orders -> orders -> report, and stg_orders -> audit.
        facts.nodes[3].file = Some(PathBuf::from("models/report.sql"));
        let files = [modify("models/stg_orders.sql"), modify("models/report.sql")];
        let result = prepare_modified_nodes(&facts, &files, &nothing);
        assert_eq!(names(&result.in_chain), ["orders []"]);
        assert_eq!(result.in_chain[0].file, "models/orders.sql");
        assert!(result.in_chain[0].buildable);
        // The ends and the branch that leads nowhere are not in it.
        let files = [modify("models/stg_orders.sql"), modify("models/audit.sql")];
        let result = prepare_modified_nodes(&facts, &files, &nothing);
        assert!(result.in_chain.is_empty());
        // The source counts as a modified node: stg_orders lies after it.
        let read = files_of(&[("models/props.yml", PROPS)]);
        let files = [
            change("models/props.yml", ChangeStatus::Modified, &[(7, 7)]),
            modify("models/orders.sql"),
        ];
        let result = prepare_modified_nodes(&facts, &files, &read);
        assert_eq!(names(&result.in_chain), ["stg_orders []"]);
    }

    #[test]
    fn a_deleted_line_range_that_is_the_seam_touches_both_entries_around_it() {
        let facts = shop();
        let read = files_of(&[("models/props.yml", PROPS)]);
        let file = change("models/props.yml", ChangeStatus::Modified, &[(14, 15)]);
        let result = prepare_modified_nodes(&facts, &[file], &read);
        assert_eq!(
            names(&result.rows),
            ["stg_orders [properties]", "orders [properties]"]
        );
    }

    /// Sources and a model in one folder, as the manifest holds them: a source's file is
    /// the properties file that declares it.
    fn sources_folder() -> ProjectFacts<'static> {
        let source = |source: &str, table: &str| {
            let mut node =
                node(NodeKind::Source, table, "models/sources.yml", &[], None);
            node.id = id(&format!("source.shop.{source}.{table}"));
            node.yaml = Some(PathBuf::from("models/sources.yml"));
            node
        };
        // In id order: erp.invoices comes before raw.customers and raw.orders.
        let mut nodes = vec![
            source("erp", "invoices"),
            source("raw", "customers"),
            source("raw", "orders"),
        ];
        nodes.push(node(
            NodeKind::Model,
            "stg_orders",
            "models/stg_orders.sql",
            &["source.shop.raw.orders"],
            Some("select * from {{ source('raw', 'orders') }}"),
        ));
        ProjectFacts {
            nodes,
            folders: FolderFacts::default(),
            macro_files: Vec::new(),
            turned_off_files: BTreeSet::new(),
        }
    }

    /// Two sources, a source of no name before them, and a model's file beside.
    const SOURCES: &str = "\
version: 2

sources:
  - description: a source that has no name
    tables:
      - name: ghost
  - name: raw
    description: the raw schema
    tables:
      - name: orders
        description: one row per order
      - name: customers
  - name: erp
    tables:
      - name: invoices
        description: one row per invoice
";

    #[test]
    fn a_sources_file_gives_the_tables_with_a_changed_line_and_not_the_first_source() {
        let facts = sources_folder();
        let read = files_of(&[("models/sources.yml", SOURCES)]);
        let rows_of = |lines: &[(u32, u32)]| {
            let file = change("models/sources.yml", ChangeStatus::Modified, lines);
            names(&prepare_modified_nodes(&facts, &[file], &read).rows)
        };
        // The last source's table: the nameless source before the two does not count.
        assert_eq!(rows_of(&[(16, 16)]), ["erp.invoices [properties]"]);
        assert_eq!(rows_of(&[(15, 15)]), ["erp.invoices [properties]"]);
        // The first named source's two tables, each by its own lines.
        assert_eq!(rows_of(&[(10, 10)]), ["raw.orders [properties]"]);
        assert_eq!(rows_of(&[(12, 12)]), ["raw.customers [properties]"]);
        // A line of the source that no table holds is every table's, and only its.
        assert_eq!(
            rows_of(&[(8, 8)]),
            ["raw.customers [properties]", "raw.orders [properties]"]
        );
        assert_eq!(rows_of(&[(14, 14)]), ["erp.invoices [properties]"]);
        // The nameless source and the version line belong to no table.
        assert_eq!(rows_of(&[(5, 5)]), Vec::<String>::new());
        assert_eq!(rows_of(&[(1, 1)]), Vec::<String>::new());
        // Never the reason of a template, and the model of the folder is not touched.
        let file = change("models/sources.yml", ChangeStatus::Modified, &[(10, 10)]);
        let result = prepare_modified_nodes(&facts, &[file], &read);
        assert!(result.rows.iter().all(|row| row.reasons == ["properties"]));
        assert!(
            result
                .rows
                .iter()
                .all(|row| row.kind == ModifiedKind::Source)
        );
    }

    #[test]
    fn an_entry_that_cannot_be_named_does_not_move_the_sources_after_it() {
        let sections = read_yaml_sections(SOURCES);
        let shown: Vec<(String, u32, u32, Vec<String>)> = sections
            .sources
            .iter()
            .map(|source| {
                (
                    source.entry.name.clone(),
                    source.entry.first,
                    source.entry.last,
                    source
                        .tables
                        .iter()
                        .map(|table| table.name.clone())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "raw".to_string(),
                    7,
                    12,
                    vec!["orders".into(), "customers".into()]
                ),
                ("erp".to_string(), 13, 16, vec!["invoices".into()]),
            ]
        );
    }

    #[test]
    fn yaml_entries_end_before_the_next_item_or_the_next_key() {
        let sections = read_yaml_sections(PROPS);
        let shown = |entries: &[YamlEntry]| -> Vec<(String, u32, u32)> {
            entries
                .iter()
                .map(|entry| (entry.name.clone(), entry.first, entry.last))
                .collect()
        };
        assert_eq!(
            shown(&sections.models),
            [
                ("stg_orders".to_string(), 11, 14),
                ("orders".to_string(), 15, 16),
                ("report".to_string(), 18, 18)
            ]
        );
        assert_eq!(shown(&sections.seeds), [("regions".to_string(), 20, 20)]);
        assert_eq!(sections.sources[0].entry.first, 4);
        assert_eq!(sections.sources[0].entry.last, 9);
        assert_eq!(
            shown(&sections.sources[0].tables),
            [
                ("orders".to_string(), 7, 8),
                ("customers".to_string(), 9, 9)
            ]
        );
        let same_indent = read_yaml_sections(
            "models:\n- name: a\n  tags: [x]\n- name: b\nseeds:\n- name: c\n",
        );
        assert_eq!(
            shown(&same_indent.models),
            [("a".to_string(), 2, 3), ("b".to_string(), 4, 4)]
        );
        assert_eq!(shown(&same_indent.seeds), [("c".to_string(), 6, 6)]);
    }
}
