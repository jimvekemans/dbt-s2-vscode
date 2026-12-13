//! Rename and the other changes of `s2-refactor`, planned and proven on the worker
//! that owns the engine, and answered as the editor's edits.
//!
//! A rename inside one file reads the text on screen; one that leaves the file reads
//! the saved project, and the crate refuses it while a file it changes is not saved.

mod actions;
mod edits;
mod ports;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use lsp_server::{ErrorCode, RequestId, Response};
use lsp_types::{
    CodeActionOrCommand, CodeActionParams, FileRename, Position, PrepareRenameResponse,
};
use s2_engine::{CannotRender, EngineProject};
use s2_graph::NodeLineage;
use s2_project::{NodeKind, ProjectNode};
use s2_refactor::{
    ChangeSet, OpenModel, ProjectFiles, Refusal, World, describe_refusal, find_thing,
    plan_rename, plan_rename_file,
};
use s2_sql::SqlText;
use serde::Serialize;

use crate::analysis::{Analysis, BufferIndex, ProjectIndex};
use crate::docs::{self, DocsRequest};
use crate::paths::path_from_uri;
use crate::preview::LiveConnection;
use crate::protocol::{
    ChangePlacesParams, DescribeParams, ModelDocsParams, PlanSourcesParams, PlannedEdit,
};
use crate::sources::{self, ConvertRequest, ConvertTarget};
use crate::style::StyleState;

pub(crate) use edits::{Confirmation, prepare_change_places, prepare_workspace_edit};
pub use ports::{EditorFiles, EngineRenderer, ScreenText, list_project_files};
pub(crate) use ports::{editor_range_of, is_saved_text, offset_of_editor_position};

pub(crate) use edits::to_lsp_range;

/// A request the worker answers with the crate.
pub(crate) struct RefactorJob {
    pub id: RequestId,
    pub ask: RefactorAsk,
    /// What the editor was served when the request came.
    pub analysis: Analysis,
    /// Every open file of the project.
    pub on_screen: Vec<OpenText>,
    /// Set by the main thread when a newer request replaces this one.
    pub cancel: Arc<AtomicBool>,
    /// Whether dbt S2 can ask the warehouse, for what a report says of the types.
    pub connectivity: s2_refactor::Connectivity,
    /// The editor's connection when live: *Refactor File* asks it for the types.
    pub live: Option<Arc<LiveConnection>>,
}

/// An open file, with the analysis of its text on screen when that is current.
pub(crate) struct OpenText {
    pub screen: ScreenText,
    pub analysed: Option<Arc<BufferIndex>>,
}

pub(crate) enum RefactorAsk {
    PrepareRename {
        uri: String,
        position: Position,
    },
    Rename {
        uri: String,
        position: Position,
        new_name: String,
    },
    /// Files the editor is about to rename.
    RenameFiles(Vec<FileRename>),
    /// The model file in the house style.
    File {
        uri: String,
    },
    /// `fixes` are the quick fixes the main thread answers itself, `turn_offs` the actions
    /// that turn a rule off: the last of the answer.
    CodeActions {
        params: CodeActionParams,
        fixes: Vec<CodeActionOrCommand>,
        turn_offs: Vec<CodeActionOrCommand>,
    },
    /// The tables the project reads that no YAML declares.
    MissingSources,
    /// The edit of the sources files that declares these tables.
    PlanSources(PlanSourcesParams),
    /// The tables of a file written as `ref()` and `source()`.
    Convert(ConvertTarget),
    /// What the Documentation tab shows of a model.
    ModelDocs(ModelDocsParams),
    /// The edit that writes the descriptions a person typed in the tab.
    Describe(DescribeParams),
}

/// Which requests a newer one cancels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefactorKind {
    Rename,
    RenameFiles,
    CodeActions,
    File,
    Sources,
    Convert,
    Docs,
}

impl RefactorAsk {
    /// As the log names it.
    pub(crate) fn describe(&self) -> &'static str {
        match self {
            RefactorAsk::PrepareRename { .. } => "prepareRename",
            RefactorAsk::Rename { .. } => "rename",
            RefactorAsk::RenameFiles(_) => "willRenameFiles",
            RefactorAsk::CodeActions { .. } => "codeAction",
            RefactorAsk::File { .. } => "refactorFile",
            RefactorAsk::MissingSources => "missingSources",
            RefactorAsk::PlanSources(_) => "planSources",
            RefactorAsk::Convert(_) => "convertToModel",
            RefactorAsk::ModelDocs(_) => "modelDocs",
            RefactorAsk::Describe(_) => "describe",
        }
    }

    pub(crate) fn kind(&self) -> RefactorKind {
        match self {
            RefactorAsk::PrepareRename { .. } | RefactorAsk::Rename { .. } => {
                RefactorKind::Rename
            }
            RefactorAsk::RenameFiles(_) => RefactorKind::RenameFiles,
            RefactorAsk::CodeActions { .. } => RefactorKind::CodeActions,
            RefactorAsk::File { .. } => RefactorKind::File,
            RefactorAsk::MissingSources | RefactorAsk::PlanSources(_) => {
                RefactorKind::Sources
            }
            RefactorAsk::Convert(_) => RefactorKind::Convert,
            RefactorAsk::ModelDocs(_) | RefactorAsk::Describe(_) => RefactorKind::Docs,
        }
    }
}

pub(crate) struct RefactorOutcome {
    pub response: Response,
    pub places: Option<ChangePlacesParams>,
    /// The files the edit renames: the editor announces them as file renames.
    pub renamed_files: Vec<PlannedFileRename>,
    /// Sentences the user reads as they are.
    pub messages: Vec<String>,
}

impl RefactorOutcome {
    fn answer(id: RequestId, value: impl Serialize) -> RefactorOutcome {
        RefactorOutcome::of(crate::server::respond_with(id, value))
    }

    fn refuse(id: RequestId, refusal: &Refusal) -> RefactorOutcome {
        RefactorOutcome::refuse_with(id, describe_refusal(refusal))
    }

    pub(crate) fn refuse_with(id: RequestId, sentence: String) -> RefactorOutcome {
        RefactorOutcome::of(Response::new_err(
            id,
            ErrorCode::RequestFailed as i32,
            sentence,
        ))
    }

    pub(crate) fn cancelled(id: RequestId) -> RefactorOutcome {
        RefactorOutcome::of(Response::new_err(
            id,
            ErrorCode::RequestCanceled as i32,
            "a newer request replaced this one".to_string(),
        ))
    }

    pub(crate) fn fail(id: RequestId) -> RefactorOutcome {
        RefactorOutcome::of(Response::new_err(
            id,
            ErrorCode::InternalError as i32,
            "dbt S2 failed while planning the change; the log says why".to_string(),
        ))
    }

    fn of(response: Response) -> RefactorOutcome {
        RefactorOutcome {
            response,
            places: None,
            renamed_files: Vec::new(),
            messages: Vec::new(),
        }
    }
}

/// A file a change renames, and a text edit of the same change that shows, once it
/// stands in its document, that the editor made the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlannedFileRename {
    pub old_uri: String,
    pub new_uri: String,
    /// The first edit of the first file edited: no other edit moves it.
    pub sign: Option<PlannedEdit>,
}

/// The model of the request's file as the text on screen has it.
struct ScreenModel {
    node: ProjectNode,
    lineage: NodeLineage,
}

pub(crate) fn answer_refactor(
    engine: &EngineProject,
    job: &RefactorJob,
    style: &StyleState,
) -> RefactorOutcome {
    let index = job.analysis.project_index();
    let renderer = EngineRenderer {
        engine,
        project: &index.project,
        cancel: Some(&job.cancel),
    };
    let screens = job
        .on_screen
        .iter()
        .map(|open| open.screen.clone())
        .collect();
    let files = EditorFiles::new(&index.root, screens, index.project_folders());
    let unsaved = files.gather_unsaved();
    let reads_project = matches!(
        job.ask,
        RefactorAsk::Rename { .. }
            | RefactorAsk::RenameFiles(_)
            | RefactorAsk::MissingSources
            | RefactorAsk::Convert(ConvertTarget::File { .. })
    );
    if reads_project && let Some(file) = find_unread_save(index, &files, &unsaved) {
        let sentence = format!(
            "{} changed since dbt S2 last read the project. Try again once it is read.",
            file.display()
        );
        return match job.ask {
            RefactorAsk::RenameFiles(_) => RefactorOutcome {
                messages: vec![format!(
                    "No ref was changed for this rename: {sentence}"
                )],
                ..RefactorOutcome::answer(job.id.clone(), serde_json::Value::Null)
            },
            RefactorAsk::Convert(_) => RefactorOutcome::answer(
                job.id.clone(),
                sources::refuse_convert(sentence),
            ),
            _ => RefactorOutcome::refuse_with(job.id.clone(), sentence),
        };
    }
    let request_file = match &job.ask {
        RefactorAsk::PrepareRename { uri, .. } | RefactorAsk::Rename { uri, .. } => {
            Some(uri.as_str())
        }
        RefactorAsk::CodeActions { params, .. } => {
            Some(params.text_document.uri.as_str())
        }
        RefactorAsk::File { uri }
        | RefactorAsk::Convert(ConvertTarget::File { uri }) => Some(uri.as_str()),
        RefactorAsk::RenameFiles(_)
        | RefactorAsk::MissingSources
        | RefactorAsk::PlanSources(_)
        | RefactorAsk::ModelDocs(_)
        | RefactorAsk::Describe(_)
        | RefactorAsk::Convert(ConvertTarget::Scratch { .. }) => None,
    };
    let screen_model = match request_file {
        Some(uri) => match prepare_screen_model(job, index, &renderer, uri) {
            Ok(model) => model,
            Err(refusal) => return answer_unreadable(job, &refusal),
        },
        None => None,
    };
    let world = World {
        project: &index.project,
        files: &files,
        render: &renderer,
        open: screen_model.as_ref().map(|model| OpenModel {
            node: &model.node,
            lineage: &model.lineage,
        }),
        unsaved: &unsaved,
    };
    let outcome = match &job.ask {
        RefactorAsk::PrepareRename { uri, position } => {
            answer_prepare(job, &world, &files, uri, *position)
        }
        RefactorAsk::Rename {
            uri,
            position,
            new_name,
        } => answer_rename(job, &world, &files, uri, *position, new_name),
        RefactorAsk::RenameFiles(renames) => {
            answer_file_renames(job, &world, &files, renames)
        }
        RefactorAsk::CodeActions {
            params,
            fixes,
            turn_offs,
        } => {
            let mut answer = fixes.clone();
            if let Some(relative) =
                relative_of(index, params.text_document.uri.as_str())
            {
                let styled = actions::StyleAsk {
                    state: style,
                    connectivity: job.connectivity,
                };
                answer.extend(actions::gather_refactor_actions(
                    &world, &files, &relative, params, &styled,
                ));
            }
            answer.extend(turn_offs.iter().cloned());
            RefactorOutcome::answer(job.id.clone(), answer)
        }
        RefactorAsk::File { uri } => {
            answer_refactor_file(job, &world, &files, uri, style)
        }
        RefactorAsk::MissingSources => RefactorOutcome::answer(
            job.id.clone(),
            sources::answer_missing_sources(&world, &files),
        ),
        RefactorAsk::PlanSources(params) => RefactorOutcome::answer(
            job.id.clone(),
            sources::answer_plan_sources(&world, &files, params),
        ),
        RefactorAsk::Convert(target) => {
            let request = ConvertRequest {
                world: &world,
                files: &files,
                index,
                target,
            };
            RefactorOutcome::answer(job.id.clone(), sources::answer_convert(&request))
        }
        RefactorAsk::ModelDocs(params) => RefactorOutcome::answer(
            job.id.clone(),
            docs::answer_model_docs(&DocsRequest::new(&world, &files, job), params),
        ),
        RefactorAsk::Describe(params) => RefactorOutcome::answer(
            job.id.clone(),
            docs::answer_describe(&DocsRequest::new(&world, &files, job), params),
        ),
    };
    match renderer.is_cancelled() {
        true => RefactorOutcome::cancelled(job.id.clone()),
        false => outcome,
    }
}

/// A saved model whose text is not the text the analysis read: a save the worker read
/// after the request took its analysis.
fn find_unread_save(
    index: &ProjectIndex,
    files: &EditorFiles,
    unsaved: &[PathBuf],
) -> Option<PathBuf> {
    index
        .indexed_templates()
        .filter(|(path, _)| !unsaved.contains(path))
        .find(|(path, indexed)| {
            files.read_file(path).is_some_and(|text| text != *indexed)
        })
        .map(|(path, _)| path.clone())
}

/// A request on a file whose text on screen does not render: code actions answer the
/// quick fixes alone.
fn answer_unreadable(job: &RefactorJob, refusal: &Refusal) -> RefactorOutcome {
    match &job.ask {
        RefactorAsk::CodeActions {
            fixes, turn_offs, ..
        } => {
            let all: Vec<_> = fixes.iter().chain(turn_offs).cloned().collect();
            RefactorOutcome::answer(job.id.clone(), all)
        }
        RefactorAsk::Convert(_) => {
            RefactorOutcome::answer(job.id.clone(), sources::refuse_unreadable(refusal))
        }
        _ => RefactorOutcome::refuse(job.id.clone(), refusal),
    }
}

fn relative_of(index: &ProjectIndex, uri: &str) -> Option<PathBuf> {
    index.relative_path(&path_from_uri(uri)?)
}

/// `None` when the file is no model, or its text on screen is the saved text.
fn prepare_screen_model(
    job: &RefactorJob,
    index: &ProjectIndex,
    renderer: &EngineRenderer,
    uri: &str,
) -> Result<Option<ScreenModel>, Refusal> {
    let Some(open) = job.on_screen.iter().find(|open| {
        relative_of(index, uri).is_some_and(|relative| relative == open.screen.path)
    }) else {
        return Ok(None);
    };
    let saved = path_from_uri(uri)
        .and_then(|path| index.node_of_file(&path).cloned())
        .and_then(|node| index.find_project_node(&node))
        .filter(|node| matches!(node.kind, NodeKind::Model | NodeKind::Snapshot));
    let Some(saved) = saved else {
        return Ok(None);
    };
    let text = &open.screen.text;
    let indexed = index.indexed_template(&open.screen.path);
    if indexed.is_some_and(|indexed| ports::is_saved_text(indexed, text)) {
        return Ok(None);
    }
    if let Some(buffer) = &open.analysed {
        return Ok(Some(ScreenModel {
            node: buffer.node.clone(),
            lineage: buffer.lineage.clone(),
        }));
    }
    match renderer.render_text(saved, text) {
        Ok(renders) => {
            let mut node = saved.clone();
            node.renders = renders;
            let lineage = index.project.trace_buffer(&node, &[]);
            Ok(Some(ScreenModel { node, lineage }))
        }
        Err(failure) => Err(Refusal::FileError {
            file: open.screen.path.clone(),
            line: match failure {
                CannotRender::Jinja { at: Some(at), .. } => u64::from(at.line),
                _ => 1,
            },
        }),
    }
}

/// The byte offset of `position` in the file as the change reads it.
fn find_offset(
    files: &EditorFiles,
    relative: &Path,
    position: Position,
) -> Option<usize> {
    let text = files.read_file(relative)?;
    ports::offset_of_editor_position(&text, position)
}

/// The model file written in the house style: the edit for the preview, and what is
/// said before and after it is applied.
fn answer_refactor_file(
    job: &RefactorJob,
    world: &World,
    files: &EditorFiles,
    uri: &str,
    style: &StyleState,
) -> RefactorOutcome {
    let index = job.analysis.project_index();
    let Some(relative) = relative_of(index, uri) else {
        let sentence = describe_refusal(&Refusal::NoName);
        return RefactorOutcome::refuse_with(job.id.clone(), sentence);
    };
    let mut options = style.options(job.connectivity);
    let live_level = job
        .live
        .as_deref()
        .and_then(|live| live.warehouse.conversion_level());
    options.conversion_level = live_level.or(options.conversion_level);
    // Live without a connection, the report says that the types were not checked.
    let refactoring = match job.live.as_deref() {
        Some(live) => {
            let warehouse = WarehouseTypes {
                project: &index.project,
                warehouse: live.warehouse.as_ref(),
                details: &live.details,
            };
            s2_refactor::refactor_file_on_warehouse(
                world, &relative, &options, &warehouse,
            )
        }
        None => s2_refactor::refactor_file(world, &relative, &options),
    };
    let edit = refactoring.changes.as_ref().map(|changes| {
        let mut edit = prepare_workspace_edit(changes, files, Confirmation::Preview);
        let about = format!(
            "{} by {}",
            s2_refactor::describe_count(refactoring.places, "change", "changes"),
            s2_refactor::describe_count(refactoring.rules, "rule", "rules")
        );
        for annotation in edit
            .change_annotations
            .iter_mut()
            .flat_map(|all| all.values_mut())
        {
            annotation.description = Some(about.clone());
        }
        serde_json::to_value(edit).unwrap_or_default()
    });
    RefactorOutcome::answer(
        job.id.clone(),
        crate::protocol::RefactorFileResult {
            outcome: describe_file_outcome(refactoring.outcome),
            message: refactoring.message,
            report: refactoring.report,
            edit,
            places: refactoring.places as u32,
            rules: refactoring.rules as u32,
        },
    )
}

fn describe_file_outcome(
    outcome: s2_refactor::FileOutcome,
) -> crate::protocol::RefactorFileOutcome {
    use crate::protocol::RefactorFileOutcome as Told;
    use s2_refactor::FileOutcome as Found;
    match outcome {
        Found::Changes => Told::Changes,
        Found::NothingToDo => Told::NothingToDo,
        Found::NothingProven => Told::NothingProven,
        Found::NotCompiling => Told::NotCompiling,
        Found::NotAModel => Told::NotAModel,
    }
}

fn answer_prepare(
    job: &RefactorJob,
    world: &World,
    files: &EditorFiles,
    uri: &str,
    position: Position,
) -> RefactorOutcome {
    let index = job.analysis.project_index();
    let found = relative_of(index, uri)
        .and_then(|relative| Some((find_offset(files, &relative, position)?, relative)))
        .ok_or(Refusal::NoName)
        .and_then(|(offset, relative)| find_thing(world, &relative, offset));
    let found = match found {
        Ok(found) => found,
        Err(refusal) => return RefactorOutcome::refuse(job.id.clone(), &refusal),
    };
    let text = files.read_file(&found.file).unwrap_or_default();
    let range = to_lsp_range(ports::editor_range_of(&SqlText::new(&text), found.at));
    RefactorOutcome::answer(
        job.id.clone(),
        PrepareRenameResponse::RangeWithPlaceholder {
            range,
            placeholder: found.name,
        },
    )
}

fn answer_rename(
    job: &RefactorJob,
    world: &World,
    files: &EditorFiles,
    uri: &str,
    position: Position,
    new_name: &str,
) -> RefactorOutcome {
    let index = job.analysis.project_index();
    let planned = relative_of(index, uri)
        .and_then(|relative| Some((find_offset(files, &relative, position)?, relative)))
        .ok_or(Refusal::NoName)
        .and_then(|(offset, relative)| {
            let found = find_thing(world, &relative, offset)?;
            let changes = plan_rename(world, &found.thing, new_name)?;
            Ok((changes, relative))
        });
    let (changes, relative) = match planned {
        Ok(planned) => planned,
        Err(refusal) => return RefactorOutcome::refuse(job.id.clone(), &refusal),
    };
    let confirmation = match stays_in_file(&changes, &relative) {
        true => Confirmation::AtOnce,
        false => Confirmation::Preview,
    };
    let edit = prepare_workspace_edit(&changes, files, confirmation);
    RefactorOutcome {
        places: prepare_change_places(&changes, files),
        renamed_files: gather_renamed_uris(&changes, files),
        ..RefactorOutcome::answer(job.id.clone(), edit)
    }
}

fn stays_in_file(changes: &ChangeSet, relative: &Path) -> bool {
    changes.edits.iter().all(|edit| edit.file == relative)
        && changes.renamed_files.is_empty()
        && changes.new_files.is_empty()
}

fn gather_renamed_uris(
    changes: &ChangeSet,
    files: &EditorFiles,
) -> Vec<PlannedFileRename> {
    let sign = changes.gather_edited_files().first().and_then(|file| {
        let edit = changes
            .edits
            .iter()
            .filter(|edit| &edit.file == *file)
            .min_by_key(|edit| edit.span.start)?;
        let text = SqlText::new(&files.read_file(file)?);
        Some(PlannedEdit {
            uri: files.uri_of(file),
            range: ports::editor_range_of(&text, edit.span),
            new_text: edit.text.clone(),
        })
    });
    changes
        .renamed_files
        .iter()
        .map(|rename| PlannedFileRename {
            old_uri: files.uri_of(&rename.from),
            new_uri: files.uri_of(&rename.to),
            sign: sign.clone(),
        })
        .collect()
}

/// The `ref`s to each model whose file the editor renames, changed before it is; the
/// renamed file itself is left to the editor.
fn answer_file_renames(
    job: &RefactorJob,
    world: &World,
    files: &EditorFiles,
    renames: &[FileRename],
) -> RefactorOutcome {
    let index = job.analysis.project_index();
    let mut merged: Option<ChangeSet> = None;
    let mut messages = Vec::new();
    for rename in renames {
        let (Some(from), Some(to)) = (
            relative_of_new(index, &rename.old_uri),
            relative_of_new(index, &rename.new_uri),
        ) else {
            continue;
        };
        if !renames_a_model(world, &from, &to) {
            continue;
        }
        match plan_rename_file(world, &from, &to) {
            Ok(mut changes) => {
                changes.renamed_files.retain(|renamed| renamed.from != from);
                merged = Some(match merged.take() {
                    Some(earlier) => merge_changes(earlier, changes),
                    None => changes,
                });
            }
            Err(refusal) => messages.push(format!(
                "{} is renamed, and no ref('{}') was changed: {}",
                to.display(),
                from.file_stem().unwrap_or_default().to_string_lossy(),
                describe_refusal(&refusal)
            )),
        }
    }
    let Some(changes) = merged else {
        return RefactorOutcome {
            messages,
            ..RefactorOutcome::answer(job.id.clone(), serde_json::Value::Null)
        };
    };
    let edit = prepare_workspace_edit(&changes, files, Confirmation::AtOnce);
    RefactorOutcome {
        places: prepare_change_places(&changes, files),
        renamed_files: gather_renamed_uris(&changes, files),
        messages,
        ..RefactorOutcome::answer(job.id.clone(), edit)
    }
}

/// A project-relative path for a file that need not exist yet.
fn relative_of_new(index: &ProjectIndex, uri: &str) -> Option<PathBuf> {
    let path = path_from_uri(uri)?;
    if let Some(relative) = index.relative_path(&path) {
        return Some(relative);
    }
    let parent = path.parent()?.canonicalize().ok()?;
    let relative = parent.strip_prefix(&index.root).ok()?;
    Some(relative.join(path.file_name()?))
}

/// A model's `.sql` file that gets another name; a file moved to another folder keeps
/// its model's name.
fn renames_a_model(world: &World, from: &Path, to: &Path) -> bool {
    let is_sql = |path: &Path| path.extension().is_some_and(|ext| ext == "sql");
    let is_model = world.project.snapshot.enabled_nodes().any(|node| {
        node.kind == NodeKind::Model && node.file_path.as_deref() == Some(from)
    });
    is_sql(from) && is_sql(to) && is_model && from.file_stem() != to.file_stem()
}

fn merge_changes(mut earlier: ChangeSet, later: ChangeSet) -> ChangeSet {
    earlier.edits.extend(later.edits);
    earlier.renamed_files.extend(later.renamed_files);
    earlier.new_files.extend(later.new_files);
    earlier.by_hand.extend(later.by_hand);
    earlier.look_at.extend(later.look_at);
    earlier.notes.extend(later.notes);
    earlier
}

/// SingleStore's types of a model's columns, asked as a check asks them: the guarded
/// SELECT of the compiled model, its inputs that are not built read on the fly, within
/// ten seconds.
pub struct WarehouseTypes<'a> {
    pub project: &'a s2_graph::IndexedProject,
    pub warehouse: &'a dyn s2_warehouse::Warehouse,
    pub details: &'a s2_warehouse::ConnectionDetails,
}

impl s2_refactor::ResultTypes for WarehouseTypes<'_> {
    fn ask_result_types(
        &self,
        model: &s2_project::NodeId,
        renders: &[s2_project::CompiledRender],
    ) -> Result<Vec<s2_refactor::ResultColumn>, s2_refactor::TypesNotChecked> {
        crate::check::ask_result_types(
            self.project,
            self.warehouse,
            self.details,
            model,
            renders,
        )
        .map_err(s2_refactor::TypesNotChecked)
    }
}
