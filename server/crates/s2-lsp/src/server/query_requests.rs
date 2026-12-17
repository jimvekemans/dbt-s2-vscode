//! The requests that start a query, change its time limit, close it or cancel it. A query
//! takes a lane when it is handed to the live worker and gives it back when it is
//! answered; starting another cancels nothing. A client names a query by its token to
//! lift its time limit, to set the limit again, or to close it.

use lsp_server::{Connection, ErrorCode, Notification, Request, RequestId, Response};
use lsp_types::notification::{LogMessage, Notification as _};
use lsp_types::{LogMessageParams, MessageType};
use s2_project::NodeId;

use super::{
    State, WaitingPreview, answer_cancelled_plans, respond_with, send, start_plan,
    start_preview, start_scratch_file_run, start_scratch_run,
};
use crate::analysis::Analysis;
use crate::cancel_token::limit_of_keep_alive;
use crate::live::find_target;
use crate::locks::lock;
use crate::preview::{
    LiveCommand, PreviewAsk, PreviewJob, prepare_cancelled_before_start,
};
use crate::protocol::{CloseQueryParams, KeepQueryAliveParams, method};
use crate::query_lanes::{QueryAsk, QueryToken};

/// Explains and profiles take no lane, but are started with the queries.
pub(super) fn is_live_start(request: &Request) -> bool {
    [
        method::PREVIEW_ROWS,
        method::EXPLAIN_QUERY,
        method::PROFILE_QUERY,
        method::RUN_SCRATCH,
        method::RUN_SCRATCH_FILE,
    ]
    .contains(&request.method.as_str())
}

/// `Some` when the request is answered at once.
pub(super) fn start_live_request(
    connection: &Connection,
    state: &mut State,
    request: Request,
) -> Option<Response> {
    match request.method.as_str() {
        method::PREVIEW_ROWS => start_preview(connection, state, request),
        method::RUN_SCRATCH => start_scratch_run(state, request),
        method::RUN_SCRATCH_FILE => start_scratch_file_run(state, request),
        _ => start_plan(connection, state, request),
    }
}

pub(super) fn is_query_notification(note: &Notification) -> bool {
    note.method == method::KEEP_QUERY_ALIVE || note.method == method::CLOSE_QUERY
}

pub(super) fn answer_query_notification(
    connection: &Connection,
    state: &mut State,
    note: Notification,
) {
    let read = match note.method.as_str() {
        method::KEEP_QUERY_ALIVE => serde_json::from_value(note.params.clone())
            .map(|params| keep_query_alive(state, params)),
        _ => serde_json::from_value(note.params.clone())
            .map(|params| close_query(connection, state, params)),
    };
    if let Err(error) = read {
        let params = LogMessageParams {
            typ: MessageType::WARNING,
            message: format!("invalid params for {}: {error}", note.method),
        };
        let method = LogMessage::METHOD.to_string();
        send(connection, Notification::new(method, params));
    }
}

/// The time limit of a query that runs, or waits for its model's save, is lifted or set
/// again to count from now. A query that is gone is ignored.
fn keep_query_alive(state: &mut State, params: KeepQueryAliveParams) {
    let limit = limit_of_keep_alive(params.keep_alive.into(), params.timeout_seconds);
    let name = params.query_token.as_str();
    let waiting = state
        .waiting
        .iter()
        .find(|waiting| waiting.params.query_token.as_deref() == Some(name))
        .map(|waiting| &waiting.token);
    if let Some(token) = state.running.find_query(name).or(waiting) {
        token.set_limit(limit);
    }
}

/// A query that runs is cancelled and a waiting one is answered as cancelled; its rows
/// are forgotten, now or when its thread ends.
fn close_query(connection: &Connection, state: &mut State, params: CloseQueryParams) {
    let name = params.query_token.as_str();
    let waiting = state
        .waiting
        .iter()
        .position(|waiting| waiting.params.query_token.as_deref() == Some(name));
    match (state.running.find_query(name), waiting) {
        (Some(token), _) => token.close(),
        (None, Some(position)) => {
            let waiting = state.waiting.remove(position);
            answer_cancelled(connection, state, waiting);
        }
        (None, None) => {}
    }
    lock(&state.kept).forget_query(&QueryToken::new(name));
}

/// The saved model a preview is of, with the analysis it was found in and its template.
fn find_model_to_preview(
    state: &State,
    path: &std::path::Path,
) -> Option<(Analysis, NodeId, String)> {
    let analysis = state.analysis.as_ref()?;
    let node = analysis.node_of_file(path)?.clone();
    let template = analysis
        .file_index(&node)
        .map(|file| file.template.as_str().to_string())
        .unwrap_or_default();
    Some((analysis.clone(), node, template))
}

/// Takes a lane for the preview and hands it to the live worker; refused, with a
/// sentence, when all lanes are taken.
pub(super) fn hand_to_live_worker(
    connection: &Connection,
    state: &mut State,
    waiting: WaitingPreview,
) {
    let refuse = |id: RequestId, code: ErrorCode, message: String| {
        send(connection, Response::new_err(id, code as i32, message));
    };
    let Some((analysis, node, template)) = find_model_to_preview(state, &waiting.path)
    else {
        let message = "This file is no model of the project any more.".to_string();
        return refuse(waiting.id, ErrorCode::RequestFailed, message);
    };
    let name = QueryAsk::from(&waiting.params).name(waiting.result_id);
    let seat = match state.running.seat(&waiting.id, &waiting.token, name) {
        Ok(seat) => seat,
        Err(refused) => {
            return refuse(waiting.id, refused.code(), refused.to_string());
        }
    };
    let job = PreviewJob {
        id: waiting.id,
        result_id: waiting.result_id,
        params: waiting.params,
        analysis,
        node,
        template,
        token: waiting.token,
        seat,
        full_reads: state.full_reads,
    };
    let _ = state
        .live_commands
        .send(LiveCommand::Preview(Box::new(job)));
}

/// A preview that was cancelled before it reached the live worker is answered as cancelled.
pub(super) fn answer_cancelled(
    connection: &Connection,
    state: &State,
    waiting: WaitingPreview,
) {
    let target = state
        .connection
        .as_ref()
        .and_then(find_target)
        .unwrap_or_default();
    let response = match find_model_to_preview(state, &waiting.path) {
        Some((analysis, node, _)) => {
            let ask = PreviewAsk {
                result_id: waiting.result_id,
                params: &waiting.params,
                analysis: &analysis,
                node: &node,
            };
            respond_with(waiting.id, prepare_cancelled_before_start(&ask, &target))
        }
        None => Response::new_err(
            waiting.id,
            ErrorCode::RequestCanceled as i32,
            "cancelled".to_string(),
        ),
    };
    send(connection, response);
}

/// `$/cancelRequest`: a waiting preview is answered at once, a running one when its
/// statement has stopped.
pub(super) fn cancel_preview(
    connection: &Connection,
    state: &mut State,
    id: &RequestId,
) {
    if let Some(position) = state.waiting.iter().position(|waiting| waiting.id == *id) {
        let waiting = state.waiting.remove(position);
        return answer_cancelled(connection, state, waiting);
    }
    if let Some(token) = state.running.get(id) {
        token.cancel();
    }
    answer_cancelled_plans(connection, state);
}

/// Everything that runs or waits: when the connection ends, or the server does.
pub(super) fn cancel_previews(connection: &Connection, state: &mut State) {
    state.running.cancel_all();
    for waiting in std::mem::take(&mut state.waiting) {
        answer_cancelled(connection, state, waiting);
    }
    answer_cancelled_plans(connection, state);
}
