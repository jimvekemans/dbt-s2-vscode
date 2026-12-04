//! The main thread: answers requests from the current snapshot, forwards saves to the
//! worker, and relays the worker's statuses, snapshots and diagnostics.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, select};
use lsp_server::{
    Connection, ErrorCode, Message, Notification, Request, Response, ResponseError,
};
use lsp_types::notification::{
    DidChangeWatchedFiles, DidSaveTextDocument, LogMessage, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    DocumentSymbolRequest, GotoDefinition, HoverRequest, References, Request as _,
};
use lsp_types::{
    Diagnostic, DocumentSymbol, DocumentSymbolParams, GotoDefinitionParams, Hover,
    HoverContents, HoverParams, Location, LogMessageParams, MarkupContent, MarkupKind,
    Position, PublishDiagnosticsParams, Range, ReferenceParams, SymbolKind, Uri,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::analysis::{Analysis, FileIndex};
use crate::describe::hover_for_spot;
use crate::live::{
    LiveState, MetaCommand, describe_connection_target, find_target, spawn_meta_worker,
};
use crate::navigate::{
    describe_column_at, find_definitions, find_references, find_spot,
};
use crate::no_lineage::{describe_project_not_ready, find_no_lineage};
use crate::paths::path_from_uri;
use crate::protocol::{
    CompiledSqlParams, ConnectionPhase, DocumentPosition, FileLocation, GoLiveParams,
    ImpactReportParams, MapRangeParams, NeighbourhoodParams, NoLineage,
    NoLineageReason, PlaceholderInfo, StatusParams, StatusPhase, TextPosition,
    TextRange, TraceLevelParams, method,
};
use crate::reports::{
    map_range, prepare_compiled_sql, prepare_coverage, prepare_impact_report,
    prepare_neighbourhood, prepare_trace_level, reach_of, variant_of,
};
use crate::worker::{WorkerCommand, WorkerEvent, spawn_worker};
use crate::{LspError, ServerOptions, WarehouseConnector};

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
}

pub fn run(
    connection: &Connection,
    options: ServerOptions,
    placeholders: Vec<PlaceholderInfo>,
    connector: Arc<dyn WarehouseConnector>,
) -> Result<(), LspError> {
    wait_for_initialized(connection)?;
    let (event_sender, events) = crossbeam_channel::unbounded();
    let cache_dir = options.cache_dir();
    let (commands, worker) = spawn_worker(options, placeholders, event_sender.clone())
        .map_err(|error| LspError::Io(error.to_string()))?;
    let (meta, meta_worker) =
        spawn_meta_worker(cache_dir, connector, event_sender, commands.clone())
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
    };
    let mut events: Receiver<WorkerEvent> = events;
    loop {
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
        }
    }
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
            send(connection, Response::new_ok(request.id, Value::Null));
        }
        Message::Request(request) if is_live_request(&request) => {
            if let Some(response) = route_live_request(state, meta, request) {
                send(connection, response);
            }
        }
        Message::Request(request) => {
            let response = answer_request(state, commands, request);
            send(connection, response);
        }
        Message::Notification(note) if note.method == "exit" => return true,
        Message::Notification(note) => {
            if let Some(files) = gather_changed_files(&note) {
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
            let params: GoLiveParams = match request.params {
                Value::Null => GoLiveParams::default(),
                params => match serde_json::from_value(params) {
                    Ok(params) => params,
                    Err(error) => {
                        return Some(Response::new_err(
                            id,
                            ErrorCode::InvalidParams as i32,
                            format!("invalid params for {}: {error}", request.method),
                        ));
                    }
                },
            };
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
                return refuse(
                    "dbt S2 is offline. Go live first: the warehouse is only read while                      live."
                        .to_string(),
                );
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
            state.phase = Some(status.phase);
            state.status_message = status.message.clone();
            state.last_status = Some(status);
            send_status(connection, state);
        }
        WorkerEvent::Connection(live) => {
            state.live = live;
            send_status(connection, state);
        }
        WorkerEvent::LiveContext {
            connection: status,
            relations,
        } => {
            state.connection = status;
            state.relations_to_sync = relations;
        }
        WorkerEvent::Answer(response) => send(connection, response),
        WorkerEvent::Published {
            analysis,
            diagnostics,
        } => {
            state.analysis = Some(analysis);
            if let Some(diagnostics) = diagnostics {
                publish_diagnostics(connection, state, diagnostics);
            }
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
            DocumentSymbolRequest::METHOD => Ok(Value::Array(Vec::new())),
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
        other => Err(Refusal::Plain(
            ErrorCode::MethodNotFound,
            format!("unknown method {other}"),
        )),
    }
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
