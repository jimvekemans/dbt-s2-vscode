//! The main thread: answers requests from the current snapshot, forwards saves to the
//! worker, and relays the worker's statuses, snapshots and diagnostics.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select};
use lsp_server::{
    Connection, ErrorCode, Message, Notification, Request, RequestId, Response,
    ResponseError,
};
use lsp_types::notification::{
    DidChangeWatchedFiles, DidSaveTextDocument, LogMessage, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    CodeActionRequest, CodeLensRequest, DocumentSymbolRequest, GotoDefinition,
    HoverRequest, References, Request as _,
};
use lsp_types::{
    CodeActionParams, CodeLens, CodeLensParams, Command, Diagnostic, DocumentSymbol,
    DocumentSymbolParams, GotoDefinitionParams, Hover, HoverContents, HoverParams,
    Location, LogMessageParams, MarkupContent, MarkupKind, MessageType, Position,
    PublishDiagnosticsParams, Range, ReferenceParams, SymbolKind, Uri,
};
use s2_lint::Rule;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::analysis::{Analysis, FileIndex};
use crate::describe::hover_for_spot;
use crate::lint::{prepare_chunk_lens, prepare_explain_actions};
use crate::live::{
    LiveState, MetaCommand, describe_connection_target, find_target, spawn_meta_worker,
};
use crate::navigate::{
    describe_column_at, find_definitions, find_references, find_spot,
};
use crate::no_lineage::{describe_project_not_ready, find_no_lineage};
use crate::paths::path_from_uri;
use crate::preview::{
    CancelToken, ConnectionSlot, KeptSlot, LiveCommand, PREVIEW_OFFLINE, PreviewJob,
    prepare_cancelled_before_start, spawn_live_worker,
};
use crate::protocol::{
    CellText, CellTextParams, ChunkPlanParams, CompiledSqlParams, ConnectionPhase,
    DocumentPosition, ExplainRuleParams, FileLocation, GoLiveParams,
    ImpactReportParams, LintOptions, MapRangeParams, NeighbourhoodParams, NoLineage,
    NoLineageReason, PlaceholderInfo, PreviewParams, RuleExplanation, StatementLog,
    StatusParams, StatusPhase, TextPosition, TextRange, TraceLevelParams, command,
    method,
};
use crate::reports::{
    map_range, prepare_compiled_sql, prepare_coverage, prepare_impact_report,
    prepare_neighbourhood, prepare_trace_level, reach_of, variant_of,
};
use crate::worker::{WorkerCommand, WorkerEvent, spawn_worker};
use crate::{LensRefresh, LspError, ServerOptions, WarehouseConnector};

/// How long a preview waits for a save of its model to be read.
const SAVE_WAIT: Duration = Duration::from_secs(5);
const STATEMENT_LOG_FILE: &str = "live/statements.sql";

struct State {
    analysis: Option<Analysis>,
    /// Of the last status sent, for requests made before any lineage is served.
    phase: Option<StatusPhase>,
    status_message: String,
    files_with_problems: BTreeSet<String>,
    shutdown_requested: bool,
    /// The last status, to send again when the connection changes.
    last_status: Option<StatusParams>,
    live: LiveState,
    /// `None` until the project is read.
    connection: Option<s2_engine::ConnectionStatus>,
    relations_to_sync: Vec<s2_live::RelationToSync>,
    cache_dir: PathBuf,
    lens_refresh: LensRefresh,
    lens_refreshes: u32,
    /// Saved files the index worker has not read yet.
    unread_saves: BTreeSet<PathBuf>,
    /// Previews waiting for a save of their model to be read.
    waiting: Vec<WaitingPreview>,
    /// Previews handed to the live worker and not answered yet.
    running: HashMap<RequestId, Arc<CancelToken>>,
    next_result_id: u32,
    kept: KeptSlot,
    live_commands: Sender<LiveCommand>,
}

struct WaitingPreview {
    id: RequestId,
    params: PreviewParams,
    path: PathBuf,
    result_id: u32,
    token: Arc<CancelToken>,
    deadline: Instant,
}

pub fn run(
    connection: &Connection,
    options: ServerOptions,
    placeholders: Vec<PlaceholderInfo>,
    connector: Arc<dyn WarehouseConnector>,
    lens_refresh: LensRefresh,
) -> Result<(), LspError> {
    wait_for_initialized(connection)?;
    let (event_sender, events) = crossbeam_channel::unbounded();
    let cache_dir = options.cache_dir();
    let (commands, worker) = spawn_worker(options, placeholders, event_sender.clone())
        .map_err(|error| LspError::Io(error.to_string()))?;
    let shared: ConnectionSlot = Arc::new(Mutex::new(None));
    let kept: KeptSlot = Arc::new(Mutex::new(None));
    let (live_commands, live_worker) =
        spawn_live_worker(shared.clone(), kept.clone(), event_sender.clone())
            .map_err(|error| LspError::Io(error.to_string()))?;
    let (meta, meta_worker) = spawn_meta_worker(
        cache_dir.clone(),
        connector,
        event_sender,
        commands.clone(),
        shared,
    )
    .map_err(|error| LspError::Io(error.to_string()))?;
    let mut state = State {
        analysis: None,
        phase: None,
        status_message: String::new(),
        files_with_problems: BTreeSet::new(),
        shutdown_requested: false,
        last_status: None,
        live: LiveState {
            phase: ConnectionPhase::Offline,
            message: None,
        },
        connection: None,
        relations_to_sync: Vec::new(),
        cache_dir,
        lens_refresh,
        lens_refreshes: 0,
        unread_saves: BTreeSet::new(),
        waiting: Vec::new(),
        running: HashMap::new(),
        next_result_id: 0,
        kept,
        live_commands,
    };
    let mut events: Receiver<WorkerEvent> = events;
    loop {
        let timer = match state.waiting.iter().map(|waiting| waiting.deadline).min() {
            Some(deadline) => crossbeam_channel::at(deadline),
            None => crossbeam_channel::never(),
        };
        select! {
            recv(connection.receiver) -> message => {
                let Ok(message) = message else { break };
                if handle_message(connection, &mut state, &commands, &meta, message) {
                    break;
                }
            }
            recv(events) -> event => match event {
                Ok(event) => apply_event(connection, &mut state, event),
                Err(_) => events = crossbeam_channel::never(),
            },
            recv(timer) -> _ => start_expired_previews(connection, &mut state),
        }
    }
    cancel_previews(connection, &mut state);
    let _ = state.live_commands.send(LiveCommand::Shutdown);
    let _ = live_worker.join();
    let _ = meta.send(MetaCommand::Shutdown);
    let _ = commands.send(WorkerCommand::Shutdown);
    let _ = meta_worker.join();
    let _ = worker.join();
    Ok(())
}

fn wait_for_initialized(connection: &Connection) -> Result<(), LspError> {
    for message in &connection.receiver {
        match message {
            Message::Notification(note) if note.method == "initialized" => {
                return Ok(());
            }
            Message::Notification(note) if note.method == "exit" => break,
            _ => {}
        }
    }
    Err(LspError::Io(
        "the client left before `initialized`".to_string(),
    ))
}

/// `true` when the session is over.
fn handle_message(
    connection: &Connection,
    state: &mut State,
    commands: &crossbeam_channel::Sender<WorkerCommand>,
    meta: &crossbeam_channel::Sender<MetaCommand>,
    message: Message,
) -> bool {
    match message {
        Message::Request(request) if request.method == "shutdown" => {
            state.shutdown_requested = true;
            cancel_previews(connection, state);
            send(connection, Response::new_ok(request.id, Value::Null));
        }
        Message::Request(request) if request.method == method::PREVIEW_ROWS => {
            if let Some(response) = start_preview(connection, state, request) {
                send(connection, response);
            }
        }
        Message::Request(request) if is_live_request(&request) => {
            if request.method == method::GO_OFFLINE {
                cancel_previews(connection, state);
            }
            if let Some(response) = route_live_request(state, meta, request) {
                send(connection, response);
            }
        }
        Message::Request(request) => {
            let response = answer_request(state, commands, request);
            send(connection, response);
        }
        Message::Notification(note) if note.method == "exit" => return true,
        Message::Notification(note) if note.method == "$/cancelRequest" => {
            if let Ok(id) =
                serde_json::from_value::<RequestId>(note.params["id"].clone())
            {
                cancel_preview(connection, state, &id);
            }
        }
        Message::Notification(note) if note.method == method::LINT_OPTIONS => {
            match serde_json::from_value::<LintOptions>(note.params) {
                Ok(options) => {
                    let _ = commands
                        .send(WorkerCommand::LintOptions(options.disabled_rules));
                }
                Err(error) => {
                    let message =
                        format!("invalid params for {}: {error}", note.method);
                    let params = LogMessageParams {
                        typ: MessageType::WARNING,
                        message,
                    };
                    send(
                        connection,
                        Notification::new(LogMessage::METHOD.to_string(), params),
                    );
                }
            }
        }
        Message::Notification(note) => {
            if let Some(files) = gather_changed_files(&note) {
                state.unread_saves.extend(files.iter().cloned());
                let _ = commands.send(WorkerCommand::FilesChanged(files));
            }
        }
        Message::Response(_) => {}
    }
    false
}

fn is_live_request(request: &Request) -> bool {
    [
        method::CONNECTION_TARGET,
        method::GO_LIVE,
        method::GO_OFFLINE,
        method::SYNC_CATALOG,
    ]
    .contains(&request.method.as_str())
}

/// Answers at once what needs no warehouse; hands the rest to the metadata worker,
/// which answers later (`None` here).
fn route_live_request(
    state: &State,
    meta: &crossbeam_channel::Sender<MetaCommand>,
    request: Request,
) -> Option<Response> {
    let id = request.id.clone();
    let refuse = |message: String| {
        Some(Response::new_err(
            id.clone(),
            ErrorCode::RequestFailed as i32,
            message,
        ))
    };
    if state.shutdown_requested {
        return refuse("shutting down".to_string());
    }
    let Some(status) = &state.connection else {
        return refuse(
            "dbt S2 is still reading the project; try again when it is ready."
                .to_string(),
        );
    };
    let command = match request.method.as_str() {
        method::CONNECTION_TARGET => {
            let target = describe_connection_target(status);
            let value = serde_json::to_value(target).unwrap_or_default();
            return Some(Response::new_ok(id, value));
        }
        method::GO_LIVE => {
            let s2_engine::ConnectionStatus::Ready(details) = status else {
                return refuse(status.describe_refusal().unwrap_or_default());
            };
            let params: GoLiveParams = match serde_json::from_value(request.params) {
                Ok(params) => params,
                Err(error) => {
                    return Some(Response::new_err(
                        id,
                        ErrorCode::InvalidParams as i32,
                        format!(
                            "invalid params for {}: {error}. Going live needs the host, \
                             port and user the user accepted.",
                            request.method
                        ),
                    ));
                }
            };
            let accepted = &params.accepted;
            let same = accepted.host == details.host()
                && accepted.port == details.port()
                && accepted.user == details.user();
            if !same {
                return refuse(format!(
                    "The connection changed since you were asked: it is now {} as {}. Go \
                     live again to confirm it.",
                    details.address(),
                    details.user()
                ));
            }
            MetaCommand::GoLive {
                id,
                details: details.clone(),
                driver_path: params
                    .driver_path
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from),
                relations: state.relations_to_sync.clone(),
            }
        }
        method::GO_OFFLINE => MetaCommand::GoOffline { id },
        _ => {
            if state.live.phase != ConnectionPhase::Live {
                return refuse(PREVIEW_OFFLINE.to_string());
            }
            MetaCommand::Sync {
                id,
                relations: state.relations_to_sync.clone(),
            }
        }
    };
    let _ = meta.send(command);
    None
}

fn gather_changed_files(note: &Notification) -> Option<Vec<std::path::PathBuf>> {
    let uris: Vec<String> = match note.method.as_str() {
        DidSaveTextDocument::METHOD => {
            vec![note.params["textDocument"]["uri"].as_str()?.to_string()]
        }
        DidChangeWatchedFiles::METHOD => note.params["changes"]
            .as_array()?
            .iter()
            .filter_map(|change| change["uri"].as_str().map(str::to_string))
            .collect(),
        _ => return None,
    };
    let files: Vec<_> = uris.iter().filter_map(|uri| path_from_uri(uri)).collect();
    (!files.is_empty()).then_some(files)
}

/// `diagnostics` are all there are: a file that had problems and is not listed has
/// none now.
fn publish_diagnostics(
    connection: &Connection,
    state: &mut State,
    mut diagnostics: BTreeMap<String, Vec<Diagnostic>>,
) {
    for uri in &state.files_with_problems {
        diagnostics.entry(uri.clone()).or_default();
    }
    for (uri, found) in diagnostics {
        let had_problems = state.files_with_problems.contains(&uri);
        if found.is_empty() && !had_problems {
            continue;
        }
        match found.is_empty() {
            true => state.files_with_problems.remove(&uri),
            false => state.files_with_problems.insert(uri.clone()),
        };
        let Ok(uri) = uri.parse::<Uri>() else {
            continue;
        };
        let params = PublishDiagnosticsParams {
            uri,
            diagnostics: found,
            version: None,
        };
        let note = Notification::new(PublishDiagnostics::METHOD.to_string(), params);
        send(connection, note);
    }
}

fn apply_event(connection: &Connection, state: &mut State, event: WorkerEvent) {
    match event {
        WorkerEvent::Status(status) => {
            if status.phase == StatusPhase::Error {
                state.unread_saves.clear();
                start_waiting_previews(connection, state, true);
            }
            state.phase = Some(status.phase);
            state.status_message = status.message.clone();
            state.last_status = Some(status);
            send_status(connection, state);
        }
        WorkerEvent::Connection(live) => {
            let changed = live.phase != state.live.phase;
            state.live = live;
            if changed && state.live.phase != ConnectionPhase::Live {
                cancel_previews(connection, state);
            }
            send_status(connection, state);
            if changed {
                refresh_code_lenses(connection, state);
            }
        }
        WorkerEvent::LiveContext {
            connection: status,
            relations,
        } => {
            state.connection = status;
            state.relations_to_sync = relations;
        }
        WorkerEvent::Answer(response) => {
            state.running.remove(&response.id);
            send(connection, response)
        }
        WorkerEvent::Published {
            analysis,
            diagnostics,
        } => {
            state.analysis = Some(analysis);
            if let Some(diagnostics) = diagnostics {
                publish_diagnostics(connection, state, diagnostics);
            }
            state.unread_saves.clear();
            start_waiting_previews(connection, state, false);
            refresh_code_lenses(connection, state);
        }
        WorkerEvent::Diagnostics(diagnostics) => {
            publish_diagnostics(connection, state, diagnostics);
        }
        WorkerEvent::Log(level, message) => {
            let params = LogMessageParams {
                typ: level,
                message,
            };
            send(
                connection,
                Notification::new(LogMessage::METHOD.to_string(), params),
            );
        }
    }
}

/// The worker's last status, with the connection as the metadata worker reported it.
fn send_status(connection: &Connection, state: &State) {
    let Some(mut status) = state.last_status.clone() else {
        return;
    };
    status.connection.phase = state.live.phase;
    status.connection.message = state.live.message.clone();
    status.connection.target = state.connection.as_ref().and_then(find_target);
    send(
        connection,
        Notification::new(method::STATUS.to_string(), status),
    );
}

fn send(connection: &Connection, message: impl Into<Message>) {
    let _ = connection.sender.send(message.into());
}

/// A panicking handler answers with an error instead of ending the server.
fn answer_request(
    state: &State,
    commands: &crossbeam_channel::Sender<WorkerCommand>,
    request: Request,
) -> Response {
    let id = request.id.clone();
    if state.shutdown_requested {
        return Response::new_err(
            id,
            ErrorCode::InvalidRequest as i32,
            "shutting down".into(),
        );
    }
    let outcome =
        catch_unwind(AssertUnwindSafe(|| dispatch(state, commands, &request)));
    match outcome {
        Ok(Ok(result)) => Response::new_ok(id, result),
        Ok(Err(Refusal::Plain(code, message))) => {
            Response::new_err(id, code as i32, message)
        }
        Ok(Err(Refusal::NoLineage(no_lineage))) => Response {
            id,
            response_result: Err(ResponseError {
                code: method::NO_LINEAGE_ERROR,
                message: no_lineage.message.clone(),
                data: serde_json::to_value(no_lineage).ok(),
            }),
        },
        Err(_) => Response::new_err(
            id,
            ErrorCode::InternalError as i32,
            format!("{} failed unexpectedly", request.method),
        ),
    }
}

enum Refusal {
    Plain(ErrorCode, String),
    NoLineage(NoLineage),
}

impl From<(ErrorCode, String)> for Refusal {
    fn from((code, message): (ErrorCode, String)) -> Refusal {
        Refusal::Plain(code, message)
    }
}

type Answer = Result<Value, Refusal>;

fn dispatch(
    state: &State,
    commands: &crossbeam_channel::Sender<WorkerCommand>,
    request: &Request,
) -> Answer {
    match request.method.as_str() {
        method::REINDEX => {
            let _ = commands.send(WorkerCommand::Reindex);
            return Ok(Value::Null);
        }
        method::INSTALL_PACKAGES => {
            let _ = commands.send(WorkerCommand::InstallPackages);
            return Ok(Value::Null);
        }
        method::FORGET_WAREHOUSE_COLUMNS => {
            let _ = commands.send(WorkerCommand::ForgetWarehouseColumns);
            return Ok(Value::Null);
        }
        method::STATEMENT_LOG => {
            let path = state.cache_dir.join(STATEMENT_LOG_FILE);
            return reply(StatementLog {
                exists: path.is_file(),
                path: path.display().to_string(),
            });
        }
        method::CELL_TEXT => {
            let params: CellTextParams = parse(request)?;
            return read_cell(state, params);
        }
        method::EXPLAIN_RULE => {
            let params: ExplainRuleParams = parse(request)?;
            return explain_rule(&params.rule);
        }
        CodeActionRequest::METHOD => {
            let params: CodeActionParams = parse(request)?;
            return reply(prepare_explain_actions(&params.context.diagnostics));
        }
        _ => {}
    }
    let Some(analysis) = state.analysis.as_ref() else {
        let not_ready = describe_project_not_ready(state.phase, &state.status_message);
        return match request.method.as_str() {
            HoverRequest::METHOD => {
                let params: HoverParams = parse(request)?;
                let at = &params.text_document_position_params;
                let shown = is_in_model_folder(at.text_document.uri.as_str());
                reply(shown.then(|| prepare_hover(not_ready.message)))
            }
            GotoDefinition::METHOD | References::METHOD => Ok(Value::Null),
            DocumentSymbolRequest::METHOD | CodeLensRequest::METHOD => {
                Ok(Value::Array(Vec::new()))
            }
            _ => Err(Refusal::NoLineage(not_ready)),
        };
    };
    match request.method.as_str() {
        GotoDefinition::METHOD => {
            let params: GotoDefinitionParams = parse(request)?;
            let at = &params.text_document_position_params;
            let found =
                with_spot(analysis, &at.text_document.uri, at.position, |spot| {
                    find_definitions(analysis, spot)
                });
            reply(found.map(to_locations))
        }
        References::METHOD => {
            let params: ReferenceParams = parse(request)?;
            let at = &params.text_document_position;
            let include = params.context.include_declaration;
            let found =
                with_spot(analysis, &at.text_document.uri, at.position, |spot| {
                    find_references(analysis, spot, include)
                });
            reply(found.map(to_locations))
        }
        HoverRequest::METHOD => {
            let params: HoverParams = parse(request)?;
            let at = &params.text_document_position_params;
            let found =
                with_spot(analysis, &at.text_document.uri, at.position, |spot| {
                    hover_for_spot(analysis, spot)
                });
            let markdown = match found.flatten() {
                Some(markdown) => Some(markdown),
                None => find_hover_reason(analysis, at.text_document.uri.as_str()),
            };
            reply(markdown.map(prepare_hover))
        }
        DocumentSymbolRequest::METHOD => {
            let params: DocumentSymbolParams = parse(request)?;
            let file = find_file(analysis, params.text_document.uri.as_str());
            reply(
                file.map(|file| gather_document_symbols(analysis, file))
                    .unwrap_or_default(),
            )
        }
        method::COLUMN_AT => {
            let params: DocumentPosition = parse(request)?;
            let position = to_lsp_position(params.position);
            let uri = parse_uri(&params.text_document.uri)?;
            refuse_without_lineage(analysis, uri.as_str())?;
            let found = with_spot(analysis, &uri, position, |spot| {
                describe_column_at(analysis, spot)
            });
            reply(found.flatten())
        }
        method::TRACE_LEVEL => {
            let params: TraceLevelParams = parse(request)?;
            let column = analysis.column_id(&params.column);
            reply(prepare_trace_level(analysis, &column, params.direction))
        }
        method::NEIGHBOURHOOD => {
            let params: NeighbourhoodParams = parse(request)?;
            if let Some(document) = &params.text_document {
                refuse_without_lineage(analysis, &document.uri)?;
            }
            let centre = find_centre(analysis, &params).ok_or((
                ErrorCode::InvalidParams,
                "no model matches the request".to_string(),
            ))?;
            let reach = reach_of(params.upstream, params.downstream);
            let column = params.column.as_deref();
            reply(prepare_neighbourhood(analysis, &centre, column, reach))
        }
        method::IMPACT_REPORT => {
            let params: ImpactReportParams = parse(request)?;
            let column = analysis.column_id(&params.column);
            reply(prepare_impact_report(analysis, &column))
        }
        method::COMPILED_SQL => {
            let params: CompiledSqlParams = parse(request)?;
            refuse_without_lineage(analysis, &params.text_document.uri)?;
            let node = find_node_of_uri(analysis, &params.text_document.uri);
            let variant = variant_of(params.variant);
            reply(node.and_then(|node| prepare_compiled_sql(analysis, &node, variant)))
        }
        method::MAP_RANGE => {
            let params: MapRangeParams = parse(request)?;
            let node =
                find_node_of_uri(analysis, &params.text_document.uri).ok_or((
                    ErrorCode::InvalidParams,
                    "not a model file of this project".to_string(),
                ))?;
            let variant = variant_of(params.variant);
            reply(map_range(
                analysis,
                &node,
                variant,
                params.direction,
                params.range,
            ))
        }
        method::COVERAGE => reply(prepare_coverage(analysis)),
        method::CHUNK_PLAN => {
            let params: ChunkPlanParams = parse(request)?;
            let plan = find_node_of_uri(analysis, &params.uri)
                .and_then(|node| analysis.chunk_plan(&node));
            reply(plan)
        }
        CodeLensRequest::METHOD => {
            let params: CodeLensParams = parse(request)?;
            let uri = params.text_document.uri.as_str();
            let mut lenses = match state.live.phase {
                ConnectionPhase::Live => prepare_code_lenses(analysis, uri),
                _ => Vec::new(),
            };
            let chunk_lens = find_node_of_uri(analysis, uri)
                .and_then(|node| analysis.chunk_plan(&node))
                .and_then(|plan| prepare_chunk_lens(plan, uri));
            lenses.extend(chunk_lens);
            reply(lenses)
        }
        other => Err(Refusal::Plain(
            ErrorCode::MethodNotFound,
            format!("unknown method {other}"),
        )),
    }
}

fn explain_rule(name: &str) -> Answer {
    let Some(rule) = Rule::parse(name) else {
        let known: Vec<&str> = Rule::ALL.iter().map(|rule| rule.id()).collect();
        let message =
            format!("unknown rule {name:?}; the rules are: {}", known.join(", "));
        return Err(Refusal::Plain(ErrorCode::InvalidParams, message));
    };
    reply(RuleExplanation {
        rule: rule.id().to_string(),
        text: s2_lint::explain_rule(rule).to_string(),
    })
}

fn parse<T: DeserializeOwned>(request: &Request) -> Result<T, Refusal> {
    serde_json::from_value(request.params.clone()).map_err(|error| {
        let message = format!("invalid params for {}: {error}", request.method);
        Refusal::Plain(ErrorCode::InvalidParams, message)
    })
}

fn reply(value: impl Serialize) -> Answer {
    serde_json::to_value(value)
        .map_err(|error| Refusal::Plain(ErrorCode::InternalError, error.to_string()))
}

fn parse_uri(uri: &str) -> Result<Uri, Refusal> {
    uri.parse::<Uri>().map_err(|_| {
        Refusal::Plain(ErrorCode::InvalidParams, format!("not a URI: {uri}"))
    })
}

fn refuse_without_lineage(analysis: &Analysis, uri: &str) -> Result<(), Refusal> {
    let Some(path) = path_from_uri(uri) else {
        return Ok(());
    };
    match find_no_lineage(analysis, &path) {
        Some(no_lineage) => Err(Refusal::NoLineage(no_lineage)),
        None => Ok(()),
    }
}

/// Why a model-like file has no lineage; nothing for macros, tests and other files
/// that are not meant to have any.
fn find_hover_reason(analysis: &Analysis, uri: &str) -> Option<String> {
    let path = path_from_uri(uri)?;
    let no_lineage = find_no_lineage(analysis, &path)?;
    match no_lineage.reason {
        NoLineageReason::NotInProject => None,
        _ => Some(no_lineage.message),
    }
}

fn is_in_model_folder(uri: &str) -> bool {
    let Some(path) = path_from_uri(uri) else {
        return false;
    };
    path.components()
        .any(|part| part.as_os_str() == "models" || part.as_os_str() == "snapshots")
}

fn prepare_hover(markdown: String) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: markdown,
        }),
        range: None,
    }
}

fn find_file<'a>(analysis: &'a Analysis, uri: &str) -> Option<&'a FileIndex> {
    let path = path_from_uri(uri)?;
    analysis.file_index_of_path(&path)
}

fn find_node_of_uri(analysis: &Analysis, uri: &str) -> Option<s2_project::NodeId> {
    let path = path_from_uri(uri)?;
    analysis.node_of_file(&path).cloned()
}

fn find_centre(
    analysis: &Analysis,
    params: &NeighbourhoodParams,
) -> Option<s2_project::NodeId> {
    if let Some(document) = &params.text_document {
        let path = path_from_uri(&document.uri)?;
        return analysis.node_of_any_file(&path);
    }
    analysis.find_node_named(params.node.as_deref()?)
}

fn with_spot<T>(
    analysis: &Analysis,
    uri: &Uri,
    position: Position,
    answer: impl FnOnce(&crate::navigate::Spot) -> T,
) -> Option<T> {
    let file = find_file(analysis, uri.as_str())?;
    let offset = file.template_offset(TextPosition {
        line: position.line,
        character: position.character,
    })?;
    let spot = find_spot(analysis, file, offset)?;
    Some(answer(&spot))
}

fn to_lsp_position(position: TextPosition) -> Position {
    Position::new(position.line, position.character)
}

fn to_lsp_range(range: TextRange) -> Range {
    Range::new(to_lsp_position(range.start), to_lsp_position(range.end))
}

fn to_locations(locations: Vec<FileLocation>) -> Option<Vec<Location>> {
    let converted: Vec<Location> = locations
        .into_iter()
        .filter_map(|location| {
            Some(Location {
                uri: location.uri.parse().ok()?,
                range: to_lsp_range(location.range),
            })
        })
        .collect();
    (!converted.is_empty()).then_some(converted)
}

/// CTEs and output columns, in file order.
#[allow(deprecated)]
fn gather_document_symbols(
    analysis: &Analysis,
    file: &FileIndex,
) -> Vec<DocumentSymbol> {
    let Some(render) = file.renders.first() else {
        return Vec::new();
    };
    let symbol = |name: String, kind: SymbolKind, range: TextRange| DocumentSymbol {
        name,
        detail: None,
        kind,
        tags: None,
        deprecated: None,
        range: to_lsp_range(range),
        selection_range: to_lsp_range(range),
        children: None,
    };
    let mut symbols = Vec::new();
    let parsed = s2_sql::parse_statements(render.compiled.as_str());
    let ctes = s2_sql::find_model_query(&parsed)
        .and_then(|query| query.with.as_ref())
        .map(|with| with.cte_tables.as_slice())
        .unwrap_or_default();
    for cte in ctes {
        let Some(span) = s2_sql::locate_span(&render.compiled, cte.alias.name.span)
        else {
            continue;
        };
        if let Some(location) = analysis.location_in_file(file, render, span) {
            symbols.push(symbol(
                cte.alias.name.value.clone(),
                SymbolKind::NAMESPACE,
                location.range,
            ));
        }
    }
    for output in &render.outputs {
        if let Some(location) = analysis.location_in_file(file, render, output.defined)
        {
            symbols.push(symbol(
                output.name.clone(),
                SymbolKind::FIELD,
                location.range,
            ));
        }
    }
    symbols
        .sort_by_key(|symbol| (symbol.range.start.line, symbol.range.start.character));
    symbols
}

/// Hands the preview to the live worker, or holds it while a save of its model is
/// being read; `Some` when it is answered at once.
fn start_preview(
    connection: &Connection,
    state: &mut State,
    request: Request,
) -> Option<Response> {
    let id = request.id.clone();
    let failed = |code: ErrorCode, message: String| {
        Some(Response::new_err(id.clone(), code as i32, message))
    };
    if state.shutdown_requested {
        return failed(ErrorCode::InvalidRequest, "shutting down".to_string());
    }
    let params: PreviewParams = match serde_json::from_value(request.params) {
        Ok(params) => params,
        Err(error) => {
            let message = format!("invalid params for {}: {error}", request.method);
            return failed(ErrorCode::InvalidParams, message);
        }
    };
    if state.live.phase != ConnectionPhase::Live {
        return failed(ErrorCode::RequestFailed, PREVIEW_OFFLINE.to_string());
    }
    let uri = params.text_document.uri.clone();
    let Some(path) = path_from_uri(&uri) else {
        return failed(ErrorCode::InvalidParams, format!("not a file: {uri}"));
    };
    let Some(analysis) = state.analysis.as_ref() else {
        let not_ready = describe_project_not_ready(state.phase, &state.status_message);
        return Some(refuse_no_lineage(id, not_ready));
    };
    if let Some(no_lineage) = find_no_lineage(analysis, &path) {
        return Some(refuse_no_lineage(id, no_lineage));
    }
    for (_, token) in state.running.iter() {
        token.cancel();
    }
    let waiting_before = std::mem::take(&mut state.waiting);
    for older in waiting_before {
        answer_cancelled(connection, state, older);
    }
    state.next_result_id += 1;
    let waiting = WaitingPreview {
        id,
        params,
        path: path.clone(),
        result_id: state.next_result_id,
        token: Arc::new(CancelToken::default()),
        deadline: Instant::now() + SAVE_WAIT,
    };
    match state.unread_saves.contains(&path) {
        true => state.waiting.push(waiting),
        false => hand_to_live_worker(connection, state, waiting, false),
    }
    None
}

fn refuse_no_lineage(id: RequestId, no_lineage: NoLineage) -> Response {
    Response {
        id,
        response_result: Err(ResponseError {
            code: method::NO_LINEAGE_ERROR,
            message: no_lineage.message.clone(),
            data: serde_json::to_value(no_lineage).ok(),
        }),
    }
}

fn prepare_job(
    state: &State,
    waiting: &WaitingPreview,
    stale: bool,
) -> Option<PreviewJob> {
    let analysis = state.analysis.as_ref()?;
    let node = analysis.node_of_file(&waiting.path)?.clone();
    let template = analysis
        .file_index(&node)
        .map(|file| file.template.as_str().to_string())
        .unwrap_or_default();
    Some(PreviewJob {
        id: waiting.id.clone(),
        result_id: waiting.result_id,
        params: waiting.params.clone(),
        analysis: analysis.clone(),
        node,
        template,
        stale,
        token: waiting.token.clone(),
    })
}

fn hand_to_live_worker(
    connection: &Connection,
    state: &mut State,
    waiting: WaitingPreview,
    stale: bool,
) {
    let Some(job) = prepare_job(state, &waiting, stale) else {
        let message = "This file is no model of the project any more.".to_string();
        let response =
            Response::new_err(waiting.id, ErrorCode::RequestFailed as i32, message);
        return send(connection, response);
    };
    state.running.insert(job.id.clone(), job.token.clone());
    let _ = state
        .live_commands
        .send(LiveCommand::Preview(Box::new(job)));
}

/// The save was read (or failed): the waiting previews run now.
fn start_waiting_previews(connection: &Connection, state: &mut State, stale: bool) {
    for waiting in std::mem::take(&mut state.waiting) {
        hand_to_live_worker(connection, state, waiting, stale);
    }
}

/// Waited long enough: they run on the lineage there is, marked stale.
fn start_expired_previews(connection: &Connection, state: &mut State) {
    let now = Instant::now();
    let (expired, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut state.waiting)
        .into_iter()
        .partition(|waiting| waiting.deadline <= now);
    state.waiting = waiting;
    for waiting in expired {
        hand_to_live_worker(connection, state, waiting, true);
    }
}

fn answer_cancelled(connection: &Connection, state: &State, waiting: WaitingPreview) {
    let target = state
        .connection
        .as_ref()
        .and_then(find_target)
        .unwrap_or_default();
    let response = match prepare_job(state, &waiting, false) {
        Some(job) => {
            let result = prepare_cancelled_before_start(&job, &target);
            Response::new_ok(
                waiting.id,
                serde_json::to_value(result).unwrap_or_default(),
            )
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
fn cancel_preview(connection: &Connection, state: &mut State, id: &RequestId) {
    if let Some(position) = state.waiting.iter().position(|waiting| waiting.id == *id) {
        let waiting = state.waiting.remove(position);
        return answer_cancelled(connection, state, waiting);
    }
    if let Some(token) = state.running.get(id) {
        token.cancel();
    }
}

fn cancel_previews(connection: &Connection, state: &mut State) {
    for token in state.running.values() {
        token.cancel();
    }
    for waiting in std::mem::take(&mut state.waiting) {
        answer_cancelled(connection, state, waiting);
    }
}

fn refresh_code_lenses(connection: &Connection, state: &mut State) {
    if state.lens_refresh != LensRefresh::Supported {
        return;
    }
    state.lens_refreshes += 1;
    let id = RequestId::from(format!("dbt-s2-code-lens-{}", state.lens_refreshes));
    let request =
        Request::new(id, "workspace/codeLens/refresh".to_string(), Value::Null);
    send(connection, request);
}

fn read_cell(state: &State, params: CellTextParams) -> Answer {
    let kept = state
        .kept
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let replaced = || {
        Refusal::Plain(
            ErrorCode::RequestFailed,
            "A newer preview replaced this result.".to_string(),
        )
    };
    let kept = kept
        .as_ref()
        .filter(|kept| kept.result_id == params.result_id)
        .ok_or_else(replaced)?;
    let cell = s2_live::read_cell_text(
        &kept.result,
        params.row as usize,
        params.column as usize,
    );
    match cell {
        Some(Some(text)) => reply(CellText { text }),
        Some(None) => Err(Refusal::Plain(
            ErrorCode::RequestFailed,
            "This cell is NULL.".to_string(),
        )),
        None => Err(Refusal::Plain(
            ErrorCode::InvalidParams,
            "No such cell in this result.".to_string(),
        )),
    }
}

/// `Preview` on the first line, `Preview <cte>` where each main-query CTE starts.
fn prepare_code_lenses(analysis: &Analysis, uri: &str) -> Vec<CodeLens> {
    let Some(file) = find_file(analysis, uri) else {
        return Vec::new();
    };
    let lens = |line: u32, title: String, name: &str, arguments: Vec<Value>| CodeLens {
        range: Range::new(Position::new(line, 0), Position::new(line, 0)),
        command: Some(Command {
            title,
            command: name.to_string(),
            arguments: Some(arguments),
        }),
        data: None,
    };
    let mut lenses = vec![lens(
        0,
        "Preview".to_string(),
        command::PREVIEW_MODEL,
        vec![Value::String(uri.to_string())],
    )];
    let Some(render) = file.renders.first() else {
        return lenses;
    };
    for cte in s2_live::gather_main_query_ctes(render.compiled.as_str()) {
        let offset = match render.template_location(cte.name_span) {
            s2_sourcemap::TemplateLocation::Exact(span) => span.start,
            s2_sourcemap::TemplateLocation::InsideMacroCall { call } => call.start,
            s2_sourcemap::TemplateLocation::Injected => continue,
        };
        let line = file.template.utf16_position(offset).line;
        lenses.push(lens(
            line,
            format!("Preview {}", cte.name),
            command::PREVIEW_CTE,
            vec![
                Value::String(uri.to_string()),
                Value::String(cte.name.clone()),
            ],
        ));
    }
    lenses
}
