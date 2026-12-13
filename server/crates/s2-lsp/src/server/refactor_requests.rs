//! The refactor requests at the server's door: which requests go to the worker, how each
//! is read into an ask, and what is answered at once when there is no project to ask.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::Sender;
use lsp_server::{Connection, ErrorCode, Request, RequestId, Response};
use lsp_types::request::{
    CodeActionRequest, PrepareRenameRequest, Rename, Request as _, WillRenameFiles,
};
use lsp_types::{
    CodeActionParams, RenameFilesParams, RenameParams, TextDocumentPositionParams,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{
    PROJECT_NOT_READ, State, is_scratch_sql, prepare_fix_actions, respond_with, send,
};
use crate::analysis::Analysis;
use crate::lint::{prepare_explain_actions, prepare_turn_off_actions};
use crate::locks::lock;
use crate::paths::path_from_uri;
use crate::protocol::{ConnectionPhase, RefactorFileParams, method};
use crate::refactor::{
    AuthoringAsk, OpenText, RefactorAsk, RefactorJob, RefactorKind, ScreenText,
    is_authoring_request,
};
use crate::sources::find_convert_target;
use crate::worker::WorkerCommand;

pub(super) fn is_refactor_request(request: &Request) -> bool {
    [
        PrepareRenameRequest::METHOD,
        Rename::METHOD,
        WillRenameFiles::METHOD,
        CodeActionRequest::METHOD,
        method::REFACTOR_FILE,
    ]
    .contains(&request.method.as_str())
        || is_authoring_request(&request.method)
}

/// Hands a rename or a code action to the worker, which renders; answers at once what
/// needs no project. A newer rename cancels the older one; code actions are asked for
/// by several parts of the editor at once, and each cancels its own.
pub(super) fn start_refactor(
    connection: &Connection,
    state: &mut State,
    commands: &Sender<WorkerCommand>,
    request: Request,
) {
    let id = request.id.clone();
    let ask = match read_refactor_ask(state, &request) {
        Ok(ask) => ask,
        Err(response) => return send(connection, response),
    };
    let Some(analysis) = state.analysis.clone() else {
        let why = PROJECT_NOT_READ.to_string();
        return send(connection, answer_without_project(id, ask, why));
    };
    let kind = ask.kind();
    let replaces = matches!(ask, RefactorAsk::Rename { .. });
    for (running, cancel) in state.refactors.values() {
        if replaces && *running == RefactorKind::Rename {
            cancel.store(true, Ordering::Relaxed);
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    state.refactors.insert(id.clone(), (kind, cancel.clone()));
    let connectivity = match state.live.phase {
        ConnectionPhase::Live => s2_refactor::Connectivity::Live,
        _ => s2_refactor::Connectivity::Offline,
    };
    let live = match connectivity {
        s2_refactor::Connectivity::Live => lock(&state.live_slot).clone(),
        s2_refactor::Connectivity::Offline => None,
    };
    let job = RefactorJob {
        id,
        ask,
        on_screen: gather_open_texts(state, &analysis),
        analysis,
        cancel,
        connectivity,
        live,
    };
    let _ = commands.send(WorkerCommand::Refactor(Box::new(job)));
}

/// What the worker is asked; `Err` is the answer when nothing is to be asked.
fn read_refactor_ask(
    state: &mut State,
    request: &Request,
) -> Result<RefactorAsk, Response> {
    if state.shutdown_requested {
        let message = "shutting down".to_string();
        let code = ErrorCode::InvalidRequest as i32;
        return Err(Response::new_err(request.id.clone(), code, message));
    }
    let find_target = |uri| {
        let served = state.analysis.as_ref();
        find_convert_target(&state.documents, &state.root, served, uri)
    };
    if let Some(asked) = AuthoringAsk::read(request, find_target) {
        let invalid = |error| refuse_params(request, error);
        return asked.map(RefactorAsk::Authoring).map_err(invalid);
    }
    let ask = read_editor_ask(state, request)?;
    refuse_scratch_sql(state, request.id.clone(), ask)
}

fn refuse_params(request: &Request, error: serde_json::Error) -> Response {
    let message = format!("invalid params for {}: {error}", request.method);
    Response::new_err(request.id.clone(), ErrorCode::InvalidParams as i32, message)
}

/// The params of the request as the type its method takes.
fn read_params<T: DeserializeOwned>(request: &Request) -> Result<T, Response> {
    serde_json::from_value(request.params.clone())
        .map_err(|error| refuse_params(request, error))
}

/// The ask of a rename, a code action or *Refactor File*.
fn read_editor_ask(
    state: &mut State,
    request: &Request,
) -> Result<RefactorAsk, Response> {
    let ask = match request.method.as_str() {
        PrepareRenameRequest::METHOD => {
            let at: TextDocumentPositionParams = read_params(request)?;
            RefactorAsk::PrepareRename {
                uri: at.text_document.uri.to_string(),
                position: at.position,
            }
        }
        Rename::METHOD => {
            let rename: RenameParams = read_params(request)?;
            let at = rename.text_document_position;
            RefactorAsk::Rename {
                uri: at.text_document.uri.to_string(),
                position: at.position,
                new_name: rename.new_name,
            }
        }
        method::REFACTOR_FILE => {
            let file: RefactorFileParams = read_params(request)?;
            RefactorAsk::File { uri: file.uri }
        }
        WillRenameFiles::METHOD => {
            let renames: RenameFilesParams = read_params(request)?;
            let files = forget_planned_renames(state, renames.files);
            if files.is_empty() {
                return Err(Response::new_ok(request.id.clone(), Value::Null));
            }
            RefactorAsk::RenameFiles(files)
        }
        _ => read_code_action_ask(state, read_params(request)?),
    };
    Ok(ask)
}

/// The quick fixes that the main thread answers itself, and the turn-offs, which the
/// worker puts at the end of its answer.
fn read_code_action_ask(state: &State, params: CodeActionParams) -> RefactorAsk {
    let uri = &params.text_document.uri;
    let mut fixes = prepare_fix_actions(state, uri, &params.context.diagnostics);
    let project_file = state
        .rules
        .as_deref()
        .and_then(|shown| shown.in_force.project_file_name())
        .map_or(s2_refactor::PROJECT_FILE_NAME, |name| name.as_str());
    let in_force = state.rules.as_deref().map(|shown| &shown.in_force);
    fixes.extend(prepare_explain_actions(
        &params.context.diagnostics,
        in_force,
    ));
    let turn_offs = prepare_turn_off_actions(
        &params.context.diagnostics,
        uri.as_str(),
        project_file,
        in_force,
    );
    RefactorAsk::CodeActions {
        params,
        fixes,
        turn_offs,
    }
}

/// The file of the ask, to see whether it is scratch SQL.
fn find_file_of_ask(ask: &RefactorAsk) -> Option<String> {
    match ask {
        RefactorAsk::PrepareRename { uri, .. } | RefactorAsk::Rename { uri, .. } => {
            Some(uri.clone())
        }
        RefactorAsk::CodeActions { params, .. } => {
            Some(params.text_document.uri.to_string())
        }
        RefactorAsk::File { uri } => Some(uri.clone()),
        RefactorAsk::RenameFiles(_) | RefactorAsk::Authoring(_) => None,
    }
}

/// An ask about scratch SQL is answered at once, as one without a project.
fn refuse_scratch_sql(
    state: &State,
    id: RequestId,
    ask: RefactorAsk,
) -> Result<RefactorAsk, Response> {
    let renames = matches!(
        ask,
        RefactorAsk::PrepareRename { .. } | RefactorAsk::Rename { .. }
    );
    // A file of the workspace that creates routines is scratch SQL to the editor, and
    // has names to rename.
    let in_workspace = |uri: &str| {
        path_from_uri(uri).is_some_and(|path| {
            state
                .analysis
                .as_ref()
                .is_some_and(|analysis| analysis.relative_path(&path).is_some())
        })
    };
    match find_file_of_ask(&ask).is_some_and(|uri| {
        is_scratch_sql(state, &uri) && !(renames && in_workspace(&uri))
    }) {
        true => {
            let why = s2_refactor::describe_refusal(&s2_refactor::Refusal::NoName);
            Err(answer_without_project(id, ask, why))
        }
        false => Ok(ask),
    }
}

/// Renames the editor announces that a rename already answered for.
fn forget_planned_renames(
    state: &mut State,
    files: Vec<lsp_types::FileRename>,
) -> Vec<lsp_types::FileRename> {
    files
        .into_iter()
        .filter(|file| {
            let planned = state.planned_renames.iter().position(|known| {
                known.old_uri == file.old_uri && known.new_uri == file.new_uri
            });
            let Some(position) = planned else {
                return true;
            };
            let known = state.planned_renames.remove(position);
            // A preview that was discarded made no edit: this rename is the person's own.
            !is_planned_edit_made(&state.documents, known.sign.as_ref())
        })
        .collect()
}

/// Whether the edit stands in its document; a document that is not open cannot say.
fn is_planned_edit_made(
    documents: &crate::documents::DocumentStore,
    sign: Option<&crate::protocol::PlannedEdit>,
) -> bool {
    let Some(edit) = sign else {
        return true;
    };
    let Some(document) = documents.find(&edit.uri) else {
        return true;
    };
    let at = s2_sql::Utf16Position {
        line: edit.range.start.line,
        character: edit.range.start.character,
    };
    s2_sql::SqlText::new(&document.text)
        .byte_offset_of_utf16(at)
        .is_some_and(|offset| document.text[offset..].starts_with(&edit.new_text))
}

/// Before the project is read, and for scratch SQL: no rename, the quick fixes alone.
fn answer_without_project(id: RequestId, ask: RefactorAsk, why: String) -> Response {
    match ask {
        RefactorAsk::PrepareRename { .. }
        | RefactorAsk::Rename { .. }
        | RefactorAsk::File { .. } => {
            Response::new_err(id, ErrorCode::RequestFailed as i32, why)
        }
        RefactorAsk::RenameFiles(_) => Response::new_ok(id, Value::Null),
        RefactorAsk::CodeActions {
            fixes, turn_offs, ..
        } => {
            let all: Vec<_> = fixes.into_iter().chain(turn_offs).collect();
            respond_with(id, all)
        }
        RefactorAsk::Authoring(ask) => ask.refuse(id, why),
    }
}

/// Every open file of the project, with the analysis of its text when it is current.
fn gather_open_texts(state: &State, analysis: &Analysis) -> Vec<OpenText> {
    state
        .documents
        .gather_open()
        .filter_map(|(uri, document)| {
            let path = analysis.relative_path(&path_from_uri(uri)?)?;
            let analysed = state
                .buffers
                .get(uri)
                .and_then(|buffer| buffer.analysed.as_ref())
                .filter(|analysed| analysed.text == document.text)
                .map(|analysed| analysed.buffer.clone());
            Some(OpenText {
                screen: ScreenText {
                    path,
                    version: Some(document.version),
                    text: document.text.clone(),
                },
                analysed,
            })
        })
        .collect()
}
