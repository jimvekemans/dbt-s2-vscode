//! The two requests of the Documentation tab: what a model's SQL and properties file say of
//! its columns, and the edit of the properties file that writes the descriptions a person
//! typed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lsp_types::Position;
use s2_graph::NodeColumn;
use s2_project::{Materialization, NodeId, NodeKind, ProjectNode};
use s2_refactor::{
    ColumnText, Descriptions, ListedColumn, ModelDescriptions, OpenModel, ProjectFiles,
    World, describe_refusal, find_entry_node_at, is_documentable, plan_descriptions,
    read_descriptions,
};
use s2_sql::SqlText;

use crate::analysis::{Analysis, BufferIndex, ProjectIndex};
use crate::describe::kind_label;
use crate::paths::path_from_uri;
use crate::protocol::{
    DescribeParams, DocColumn, DocColumnState, DocNeighbour, FileLocation, ModelDocs,
    ModelDocsParams, PlannedChange, PlannedOutcome,
};
use crate::refactor::{
    Confirmation, EditorFiles, OpenText, RefactorJob, editor_range_of, is_saved_text,
    offset_of_editor_position,
};
use crate::sources::{describe_path, prepare_planned_change, refuse_plan};

/// What is said when what was typed is what the project says already.
pub(crate) const NOTHING_TO_WRITE: &str =
    "Nothing to write: the descriptions are as the project has them already.";

/// What a request of the tab is answered from.
pub(crate) struct DocsRequest<'a> {
    world: &'a World<'a>,
    files: &'a EditorFiles,
    analysis: &'a Analysis,
    open: &'a [OpenText],
}

impl<'a> DocsRequest<'a> {
    pub(crate) fn new(
        world: &'a World<'a>,
        files: &'a EditorFiles,
        job: &'a RefactorJob,
    ) -> DocsRequest<'a> {
        DocsRequest {
            world,
            files,
            analysis: &job.analysis,
            open: &job.on_screen,
        }
    }

    fn index(&self) -> &ProjectIndex {
        self.analysis.project_index()
    }

    /// The analysis of the model's SQL as the text on screen has it, when that was
    /// analysed: the columns the editor shows are the ones the tab shows.
    fn find_analysed_buffer(&self, node: &ProjectNode) -> Option<Arc<BufferIndex>> {
        let template = node.file_path.as_ref()?;
        self.open
            .iter()
            .find(|open| &open.screen.path == template)
            .and_then(|open| open.analysed.clone())
    }
}

/// The model the tab shows, with the analysis and the world its answer is made from.
struct Shown {
    node: NodeId,
    analysis: Analysis,
    /// The analysis of the text on screen, when there is one.
    buffer: Option<Arc<BufferIndex>>,
}

impl Shown {
    fn find(request: &DocsRequest, node: &ProjectNode) -> Shown {
        let buffer = request.find_analysed_buffer(node);
        let analysis = match &buffer {
            Some(buffer) => request.analysis.with_buffer(buffer.clone()),
            None => request.analysis.clone(),
        };
        Shown {
            node: node.id.clone(),
            analysis,
            buffer,
        }
    }

    /// The world with the model as the text on screen has it, so that a column the editor
    /// shows is a column a save may name.
    fn world<'s>(&'s self, request: &DocsRequest<'s>) -> World<'s> {
        World {
            open: self.buffer.as_deref().map(|buffer| OpenModel {
                node: &buffer.node,
                lineage: &buffer.lineage,
            }),
            ..*request.world
        }
    }
}

/// The model or snapshot of the file, or of the entry the position is in, with what its
/// SQL and its properties file say of it; `None` for anything else.
pub(crate) fn answer_model_docs(
    request: &DocsRequest,
    params: &ModelDocsParams,
) -> Option<ModelDocs> {
    let path = path_from_uri(&params.text_document.uri)?;
    let relative = request.index().relative_path(&path)?;
    let node = find_node_to_document(request, &path, &relative, params)?;
    let found = request.index().find_project_node(&node)?;
    if !is_documentable(request.world, found) {
        return None;
    }
    let shown = Shown::find(request, found);
    gather_model_docs(request, &shown)
}

/// By the template's file for a `.sql`; by the entry the position is in for a properties
/// file.
fn find_node_to_document(
    request: &DocsRequest,
    path: &Path,
    relative: &Path,
    params: &ModelDocsParams,
) -> Option<NodeId> {
    match relative
        .extension()
        .and_then(|extension| extension.to_str())
    {
        Some("sql") => request.index().node_of_file(path).cloned(),
        Some("yml" | "yaml") => {
            let at = params.position?;
            let text = request.files.read_file(relative)?;
            let offset =
                offset_of_editor_position(&text, Position::new(at.line, at.character))?;
            find_entry_node_at(request.world, relative, &text, offset)
        }
        _ => None,
    }
}

fn gather_model_docs(request: &DocsRequest, shown: &Shown) -> Option<ModelDocs> {
    let index = request.index();
    let node = shown.analysis.find_project_node(&shown.node)?;
    let template = node.file_path.as_ref()?;
    let world = shown.world(request);
    let read = read_descriptions(&world, &node.id).ok()?;
    Some(ModelDocs {
        node: node.id.0.clone(),
        name: node.name.clone(),
        kind: kind_label(node.kind).to_string(),
        materialization: describe_materialization(node.config.materialization)
            .to_string(),
        tags: node.config.tags.clone(),
        uri: index.file_uri(template),
        entry: describe_entry(&read, request.files),
        writes_to: describe_path(&read.writes_to),
        creates_file: read.creates_file,
        description: read.description.text.clone(),
        description_read_only: read.description.read_only,
        columns: gather_doc_columns(&shown.analysis, node, &read),
        tests: read.tests.clone(),
        parents: gather_parents(index, node),
        children: gather_children(index, node),
        not_editable: read.not_editable.as_ref().map(ToString::to_string),
        stale: is_stale(request, shown, template),
    })
}

fn describe_materialization(materialization: Materialization) -> &'static str {
    match materialization {
        Materialization::Table => "table",
        Materialization::View => "view",
        Materialization::Incremental => "incremental",
        Materialization::Ephemeral => "ephemeral",
        Materialization::Seed | Materialization::Other => "other",
    }
}

fn describe_entry(
    read: &ModelDescriptions,
    files: &EditorFiles,
) -> Option<FileLocation> {
    let place = read.entry.as_ref()?;
    let text = files.read_file(&place.file)?;
    Some(FileLocation {
        uri: files.uri_of(&place.file),
        range: editor_range_of(&SqlText::new(&text), place.name),
    })
}

/// The SQL on screen is newer than the columns shown: the project does not compile, or
/// the template is not what was read and no analysis of it is current.
fn is_stale(request: &DocsRequest, shown: &Shown, template: &Path) -> bool {
    if request.analysis.is_stale() {
        return true;
    }
    if shown.buffer.is_some() {
        return false;
    }
    let Some(read) = request.index().indexed_template(template) else {
        return false;
    };
    let current = request.files.read_file(template);
    current.is_some_and(|current| !is_saved_text(read, &current))
}

/// What the model returns, in its order, then what only the properties file lists.
fn gather_doc_columns(
    analysis: &Analysis,
    node: &ProjectNode,
    read: &ModelDescriptions,
) -> Vec<DocColumn> {
    let returned: Vec<&NodeColumn> = analysis
        .find_lineage(&node.id)
        .map(|lineage| lineage.columns.iter().collect())
        .unwrap_or_default();
    let mut columns: Vec<DocColumn> = returned
        .iter()
        .map(|column| {
            let listed = find_listed(&read.columns, &column.name);
            let data_type = find_type(analysis, node, column);
            describe_column(&column.name, data_type, listed)
        })
        .collect();
    for listed in &read.columns {
        let is_returned = returned
            .iter()
            .any(|column| is_same_name(&column.name, &listed.name));
        if is_returned {
            continue;
        }
        let declared = find_declared_type(node, &listed.name);
        let column = describe_column(&listed.name, declared, Some(listed));
        // With nothing known of what the model returns, a column of the file is not "no
        // longer returned": the model has not been read, or does not compile.
        columns.push(match returned.is_empty() {
            true => column,
            false => DocColumn {
                state: DocColumnState::NotReturned,
                ..column
            },
        });
    }
    columns
}

/// A column as the tab shows it: listed or not, described or not.
fn describe_column(
    name: &str,
    data_type: Option<String>,
    listed: Option<&ListedColumn>,
) -> DocColumn {
    let state = match listed {
        None => DocColumnState::NotInYaml,
        Some(listed) if listed.description.is_empty() => DocColumnState::Listed,
        Some(_) => DocColumnState::Described,
    };
    DocColumn {
        name: name.to_string(),
        data_type,
        description: listed
            .map_or_else(String::new, |listed| listed.description.text.clone()),
        state,
        tests: listed.map_or_else(Vec::new, |listed| listed.tests.clone()),
        read_only: listed.is_some_and(|listed| listed.description.read_only),
    }
}

fn find_listed<'r>(
    columns: &'r [ListedColumn],
    name: &str,
) -> Option<&'r ListedColumn> {
    columns
        .iter()
        .find(|listed| is_same_name(&listed.name, name))
}

/// Column names are the same without regard to case.
fn is_same_name(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// The engine's type when it was asked, else the type dbt S2 infers, else the one the
/// properties file declares.
fn find_type(
    analysis: &Analysis,
    node: &ProjectNode,
    column: &NodeColumn,
) -> Option<String> {
    analysis
        .find_engine_type(&node.id, &column.name)
        .map(str::to_string)
        .or_else(|| column.data_type.clone())
        .or_else(|| find_declared_type(node, &column.name))
}

fn find_declared_type(node: &ProjectNode, column: &str) -> Option<String> {
    node.declared_columns
        .iter()
        .find(|declared| is_same_name(&declared.name, column))
        .and_then(|declared| declared.data_type.clone())
}

fn gather_parents(index: &ProjectIndex, node: &ProjectNode) -> Vec<DocNeighbour> {
    describe_neighbours(index, node.depends_on.iter())
}

fn gather_children(index: &ProjectIndex, node: &ProjectNode) -> Vec<DocNeighbour> {
    describe_neighbours(index, index.children_of(&node.id).iter())
}

/// The nodes of the project among them, by name, each once.
fn describe_neighbours<'n>(
    index: &ProjectIndex,
    nodes: impl Iterator<Item = &'n NodeId>,
) -> Vec<DocNeighbour> {
    let mut found: Vec<DocNeighbour> = nodes
        .filter_map(|id| {
            let node = index.find_project_node(id)?;
            Some(DocNeighbour {
                name: index.display_node(id),
                kind: kind_label(node.kind).to_string(),
                uri: find_neighbour_uri(index, node),
            })
        })
        .collect();
    found.sort_by(|left, right| {
        (&left.name, &left.kind).cmp(&(&right.name, &right.kind))
    });
    found.dedup_by(|left, right| left.name == right.name && left.kind == right.kind);
    found
}

/// A source's YAML, a seed's CSV, a model's template; a package's file stands under the
/// folder of packages.
fn find_neighbour_uri(index: &ProjectIndex, node: &ProjectNode) -> Option<String> {
    let file = match node.kind {
        NodeKind::Source => node.yaml_path.as_ref().or(node.file_path.as_ref())?,
        _ => node.file_path.as_ref()?,
    };
    let package = node
        .id
        .0
        .split('.')
        .nth(1)
        .filter(|package| *package != index.project.snapshot.project_name);
    match package {
        None => Some(index.file_uri(file)),
        Some(package) => {
            let folder: PathBuf = index.packages_folder()?.join(package);
            Some(index.file_uri(&folder.join(file)))
        }
    }
}

/// The edit of the properties file that writes what was typed: made by the editor at once,
/// with nothing to confirm, so that it applies as it is.
pub(crate) fn answer_describe(
    request: &DocsRequest,
    params: &DescribeParams,
) -> PlannedChange {
    let node = NodeId(params.node.clone());
    let Some(found) = request.index().find_project_node(&node) else {
        return refuse_plan(not_a_model(&params.node));
    };
    if let Some(file) = find_unread_template(request, found) {
        return refuse_plan(format!(
            "{} changed since dbt S2 last read the project. Try again once it is read.",
            file.display()
        ));
    }
    let shown = Shown::find(request, found);
    let world = shown.world(request);
    match plan_descriptions(&world, &node, &find_wanted(params)) {
        Ok(plan) => prepare_described(&plan, request.files),
        Err(refusal) => refuse_plan(describe_refusal(&refusal)),
    }
}

/// What the request asks to be written, as the refactor crate takes it.
fn find_wanted(params: &DescribeParams) -> Descriptions {
    Descriptions {
        model: params.description.clone(),
        columns: params
            .columns
            .iter()
            .map(|column| ColumnText {
                name: column.name.clone(),
                description: column.description.clone(),
            })
            .collect(),
    }
}

fn not_a_model(node: &str) -> String {
    describe_refusal(&s2_refactor::Refusal::Describe(
        s2_refactor::DescribeRefusal::NotAModel {
            node: node.to_string(),
        },
    ))
}

/// A model whose saved template is not the text the analysis read: a save the worker has
/// not read yet, whose columns the lineage does not have. An open file with changes is
/// what its editor shows, not what is saved.
fn find_unread_template(request: &DocsRequest, node: &ProjectNode) -> Option<PathBuf> {
    let template = node.file_path.as_ref()?;
    if request.world.unsaved.contains(template) {
        return None;
    }
    let indexed = request.index().indexed_template(template)?;
    let current = request.files.read_file(template)?;
    (current != indexed).then(|| template.clone())
}

fn prepare_described(
    plan: &s2_refactor::DescribePlan,
    files: &EditorFiles,
) -> PlannedChange {
    let changes = &plan.changes;
    let file = changes
        .gather_edited_files()
        .first()
        .map(|file| (*file).clone())
        .or_else(|| changes.new_files.first().map(|new| new.path.clone()));
    let Some(file) = file else {
        return PlannedChange {
            outcome: PlannedOutcome::Nothing,
            message: NOTHING_TO_WRITE.to_string(),
            edit: None,
            files: Vec::new(),
        };
    };
    PlannedChange {
        message: describe_written(plan.written, &file),
        ..prepare_planned_change(changes, files, Confirmation::AtOnce)
    }
}

/// `Wrote 3 descriptions to models/marts/orders.yml.`
fn describe_written(count: usize, file: &Path) -> String {
    let noun = match count {
        1 => "description",
        _ => "descriptions",
    };
    format!("Wrote {count} {noun} to {}.", describe_path(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fenced blocks of the section `describe` of the golden file.
    fn golden_blocks() -> Vec<String> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/edit/goldens/changes.md");
        let text = std::fs::read_to_string(path).unwrap();
        let section = text.split("\n## describe\n").nth(1).unwrap();
        let section = section.split("\n## ").next().unwrap();
        section
            .split("```\n")
            .skip(1)
            .step_by(2)
            .map(|block| block.trim_end().to_string())
            .collect()
    }

    #[test]
    fn what_the_tab_is_told_afterwards_is_the_golden_sentence() {
        let blocks = golden_blocks();
        let lines: Vec<&str> = blocks[1].lines().collect();
        let file = Path::new("models/raw_vault/hub_customer.yml");
        assert_eq!(describe_written(1, file), lines[0]);
        assert_eq!(describe_written(3, file), lines[1]);
        assert_eq!(NOTHING_TO_WRITE, lines[2]);
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn a_node_that_is_not_in_the_project_is_named_in_the_golden_sentence() {
        let blocks = golden_blocks();
        let last = blocks[4].lines().last().unwrap();
        assert_eq!(not_a_model("model.rename_vault.nowhere"), last);
    }

    #[test]
    fn every_materialization_has_a_word_the_tab_knows() {
        let words: Vec<&str> = [
            Materialization::Table,
            Materialization::View,
            Materialization::Incremental,
            Materialization::Ephemeral,
            Materialization::Seed,
            Materialization::Other,
        ]
        .into_iter()
        .map(describe_materialization)
        .collect();
        assert_eq!(
            words,
            [
                "table",
                "view",
                "incremental",
                "ephemeral",
                "other",
                "other"
            ]
        );
    }
}
