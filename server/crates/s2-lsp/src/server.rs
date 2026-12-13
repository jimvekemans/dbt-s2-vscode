//! The main thread: answers requests from the current snapshot, forwards saves to the
//! worker, and relays the worker's statuses, snapshots and diagnostics.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select};
use lsp_server::{
    Connection, ErrorCode, Message, Notification, Request, RequestId, Response,
    ResponseError,
};
use lsp_types::notification::{
    DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument,
    DidOpenTextDocument, DidSaveTextDocument, LogMessage, Notification as _,
    PublishDiagnostics, ShowMessage,
};
use lsp_types::request::{
    CallHierarchyIncomingCalls, CallHierarchyOutgoingCalls, CallHierarchyPrepare,
    CodeActionRequest, CodeLensRequest, Completion, DocumentHighlightRequest,
    DocumentLinkRequest, DocumentSymbolRequest, FoldingRangeRequest, Formatting,
    GotoDefinition, HoverRequest, InlayHintRequest, PrepareRenameRequest, References,
    Rename, Request as _, ResolveCompletionItem, SelectionRangeRequest,
    SemanticTokensFullRequest, SignatureHelpRequest, WillRenameFiles,
    WorkspaceSymbolRequest,
};
use lsp_types::{
    CallHierarchyIncomingCallsParams, CallHierarchyOutgoingCallsParams,
    CallHierarchyPrepareParams, DocumentFormattingParams, DocumentHighlightParams,
    DocumentLinkParams, FoldingRangeParams, InlayHintParams, SelectionRangeParams,
    SemanticTokensParams, WorkspaceSymbolParams,
};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, CodeLens,
    CodeLensParams, Command, Diagnostic, DocumentChanges, DocumentSymbol,
    DocumentSymbolParams, GotoDefinitionParams, Hover, HoverContents, HoverParams,
    Location, LogMessageParams, MarkupContent, MarkupKind, MessageType, OneOf,
    OptionalVersionedTextDocumentIdentifier, Position, PublishDiagnosticsParams, Range,
    ReferenceParams, RenameFilesParams, RenameParams, ShowMessageParams, SymbolKind,
    TextDocumentEdit, TextDocumentPositionParams, TextEdit, Uri, WorkspaceEdit,
};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionParams, CompletionResponse,
    CompletionTriggerKind, Documentation, ParameterInformation, ParameterLabel,
    SignatureHelpParams, SignatureInformation,
};
use s2_cards::{Stale, add_stale_line, render_card};
use s2_lint::Rule;
use s2_refactor::ProjectRule;
use s2_sql::{SqlText, Utf16Position};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::analysis::{Analysis, BufferIndex, FileIndex, range_of, read_macro_names};
use crate::analysis::{EngineTypes, hash_compiled_sql};
use crate::buffer::{
    Blocked, BufferOutcome, Scratch, compose_buffer_diagnostics, move_diagnostics,
    move_range,
};
use crate::check::{CheckDone, CheckJob, describe_checked_connection};
use crate::completion::{
    CardContext, CardOf, CompletionRequest, Trigger, describe_card, gather_completion,
    prepare_help, prepare_item, read_subject,
};
use crate::dbt_runs::DbtRunState;
use crate::diagnostics::read_fix_data;
use crate::documents::{DocumentStore, TextChange};
use crate::format::{
    Occasion, format_file_text, is_sql_file, prepare_format_result,
    prepare_sqlfmt_command,
};
use crate::hover::{HoverInput, Problems, describe_declared_name, find_card};
use crate::lint::{
    prepare_chunk_lens, prepare_explain_actions, prepare_turn_off_actions,
};
use crate::live::{
    LiveState, MetaCommand, describe_connection_target, find_target, prepare_response,
    spawn_meta_worker,
};
use crate::locks::lock;
use crate::modified::{gather_project_facts, prepare_modified_nodes};
use crate::navigate::{
    describe_column_at, find_definitions, find_references, find_spot,
};
use crate::no_lineage::{describe_project_not_ready, find_no_lineage};
use crate::paths::{is_below_project, path_from_uri, read_project_text};
use crate::plan::{PlanJob, PlanOf, prepare_cancelled_plan};
use crate::preview::{
    CancelToken, ConnectionSlot, KeptResults, KeptSlot, LiveCommand, PREVIEW_OFFLINE,
    PreviewJob, SharedBuilds, prepare_cancelled_before_start, spawn_live_worker,
};
use crate::preview::{
    DescribeTargetJob, RunOn, ScratchJob, ScratchRunJob, describe_scratch_file,
    refuse_scratch_statement,
};
use crate::protocol::{
    AcceptedTarget, PlanKind, PlanParams, RunTargetParams, ScratchFileRunParams,
    ScratchRunParams,
};
use crate::protocol::{
    CellText, CellTextParams, CheckParams, ChunkPlanParams, ChunkPlanView,
    CompiledSqlParams, ConnectionPhase, ConvertToModelParams, DbtCommandParams,
    DbtRunEndedParams, DocumentPosition, EditorOptions, ExplainRuleParams,
    FileLocation, FormatDocumentParams, FormatDocumentResult, GoLiveParams,
    ImpactReportParams, MapDirection, MapRangeParams, MappedRanges,
    ModifiedCommandParams, ModifiedKind, ModifiedNodesParams, NeighbourhoodParams,
    NoLineage, NoLineageReason, NodeOfFile, NodeOfFileParams, PlaceholderInfo,
    PlannedEdit, PreviewParams, ProjectFileStarter, ProjectTaskParams,
    RefactorFileParams, RuleExplanation, RulesOptions, SettingChangesNothing,
    ShowRulesResult, StatementLog, StatusParams, StatusPhase, TextAnalysedOutcome,
    TextAnalysedParams, TextPosition, TextRange, TraceLevelParams, TurnOffRuleParams,
    TurnOffRuleResult, command, method,
};
use crate::reading::{
    ModelView, OnScreen, gather_colours, gather_document_links, gather_folding_ranges,
    gather_highlights, gather_macro_symbols, gather_readers, gather_reads,
    gather_routine_symbols, gather_selection_ranges, gather_star_hints, node_of_item,
    prepare_model_item,
};
use crate::refactor::{OpenText, RefactorAsk, RefactorJob, RefactorKind, ScreenText};
use crate::reports::{
    map_range, prepare_compiled_sql, prepare_coverage, prepare_impact_report,
    prepare_neighbourhood, prepare_trace_level, reach_of, variant_of,
};
use crate::routine_places::{PlacesAsk, find_places as find_routine_places};
use crate::routines::RoutineCache;
use crate::run_target::{OtherTarget, ReadCount, RunTargets, TargetPool};
use crate::scratch::{
    FileRole, check_scratch_text, find_file_role, prepare_project_names,
};
use crate::scratch_file_run::plan_run;
use crate::scratch_run::{
    ScratchStatement, find_scratch_statement, gather_scratch_statements,
};
use crate::style::prepare_style_lens;
use crate::symbols::answer_workspace_symbols;
use crate::waiting::{Moment, select_published};
use crate::worker::{
    BufferReport, BufferText, WorkerCommand, WorkerEvent, spawn_worker,
};
use crate::{
    AsYouType, ClientRefreshes, LspError, Refresh, ServerOptions, SharedBuildRequest,
    WarehouseConnector,
};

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
    /// The driver file the client named when it last went live; a run on another
    /// target connects with it too.
    driver_path: Option<PathBuf>,
    relations_to_sync: Vec<s2_live::RelationToSync>,
    cache_dir: PathBuf,
    refreshes: ClientRefreshes,
    /// Requests the server sent, for their ids.
    requests_sent: u32,
    editor: EditorOptions,
    /// By URI: the one `sqlfmt` run of the file, and who waits for it.
    formats: HashMap<String, RunningFormat>,
    next_format_run: u64,
    events: Sender<WorkerEvent>,
    /// Saved files the index worker has not read yet, with the number of the
    /// `FilesChanged` command that announced the newest save.
    unread_saves: BTreeMap<PathBuf, u64>,
    /// `FilesChanged` commands sent.
    saves_sent: u64,
    /// Saves a reading was published for without serving them (the project did not
    /// compile), by a hash of the text on disk then.
    failed_saves: BTreeMap<PathBuf, u64>,
    /// Previews waiting for a save of their model to be read.
    waiting: Vec<WaitingPreview>,
    /// Previews handed to the live worker and not answered yet.
    running: HashMap<RequestId, Arc<CancelToken>>,
    next_result_id: u32,
    kept: KeptSlot,
    /// The editor's live connection, read by *Refactor File* for its type check.
    live_slot: ConnectionSlot,
    live_commands: Sender<LiveCommand>,
    documents: DocumentStore,
    /// By URI, for open files.
    buffers: BTreeMap<String, BufferState>,
    /// The last diagnostics of the saved files, by URI.
    saved_diagnostics: BTreeMap<String, Vec<Diagnostic>>,
    as_you_type: AsYouType,
    /// The worker is reading the whole project again.
    reading_again: bool,
    /// How often the worker started reading the whole project.
    full_reads: u64,
    /// The project folder, as the engine reports paths under it.
    root: PathBuf,
    /// By URI: the document version the last diagnostics were published for.
    published_versions: BTreeMap<String, Option<i32>>,
    /// Read once, for requests made before the project is.
    macros_before_project: OnceLock<BTreeSet<String>>,
    /// The routines the saved files create.
    routines: RoutineCache,
    /// How many analyses of the project were served.
    analysis_epoch: u64,
    colours: ColourCache,
    /// Environment variables the server made up so that the models could render.
    placeholder_names: BTreeSet<String>,
    /// `--vars`, as the client gave it.
    vars: Option<String>,
    /// Renames and code actions handed to the worker and not answered yet.
    refactors: HashMap<RequestId, (RefactorKind, Arc<AtomicBool>)>,
    /// Files a rename answered with: the editor announces them as file renames, and
    /// their `ref`s are changed already.
    planned_renames: Vec<crate::refactor::PlannedFileRename>,
    /// Runs of dbt: their lenses, problems and list.
    dbt: DbtRunState,
    /// Checks of models against the warehouse.
    checks: CheckState,
    /// Explains and profiles waiting for a save of their model to be read, until the
    /// deadline.
    waiting_plans: Vec<(Instant, PlanJob)>,
    /// The rules in force the worker read last; `None` until it has.
    rules: Option<Box<crate::style::RulesShown>>,
    /// The files outside the project that the client was asked to watch, for the style
    /// files that `extends` reads.
    style_watches: Vec<PathBuf>,
    /// How many times the client was asked to watch them.
    style_watch_requests: u32,
}

#[derive(Default)]
struct CheckState {
    /// Waiting for a save of their model to be read, until the deadline.
    waiting: Vec<(Instant, CheckJob)>,
    /// Handed to the live worker, by request: the file and the token.
    running: HashMap<RequestId, (String, Arc<CancelToken>)>,
    /// By URI: the last check's problems and the compiled SQL they are for.
    problems: BTreeMap<String, (s2_project::NodeId, u64, Vec<Diagnostic>)>,
    engine: Arc<EngineTypes>,
}

impl CheckState {
    /// Those of the last check, while the model's compiled SQL is the one checked.
    fn problems_of(&self, uri: &str, analysis: Option<&Analysis>) -> Vec<Diagnostic> {
        let Some((node, sql_hash, problems)) = self.problems.get(uri) else {
            return Vec::new();
        };
        let current = analysis
            .and_then(|analysis| analysis.project_index().find_project_node(node))
            .map(hash_compiled_sql);
        match current == Some(*sql_hash) {
            true => problems.clone(),
            false => Vec::new(),
        }
    }
}

/// What a file's colours were made from: the version of its text on screen, the
/// version of the text its analysis read, and the project analysis.
type ColourKey = (Option<i32>, Option<i32>, u64);

/// The colours last answered for each file: parsing the SQL of a model of several
/// thousand lines on every request costs more than the editor should wait.
#[derive(Default)]
struct ColourCache {
    answers: Mutex<BTreeMap<String, (ColourKey, Value)>>,
}

impl ColourCache {
    const MOST_FILES: usize = 32;

    fn find(&self, uri: &str, key: ColourKey) -> Option<Value> {
        let answers = self.lock();
        let (kept, answer) = answers.get(uri)?;
        (*kept == key).then(|| answer.clone())
    }

    fn keep(&self, uri: &str, key: ColourKey, answer: Value) {
        let mut answers = self.lock();
        if answers.len() >= Self::MOST_FILES && !answers.contains_key(uri) {
            answers.clear();
        }
        answers.insert(uri.to_string(), (key, answer));
    }

    fn forget(&self, uri: &str) {
        self.lock().remove(uri);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, (ColourKey, Value)>> {
        self.answers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The analyses of one open file's text on screen.
#[derive(Default)]
struct BufferState {
    /// The last analysis whose SQL parsed: what requests answer from.
    analysed: Option<AnalysedText>,
    /// The newest analysis, when its SQL does not parse.
    incomplete: Option<AnalysedText>,
    /// The newest text, when the engine could not render it.
    blocked: Option<BlockedText>,
    /// The diagnostics last published, and the text they were published for.
    published: Option<(String, Vec<Diagnostic>)>,
    changed_at: Option<Instant>,
    /// When the problems that wait are published.
    settle_at: Option<Instant>,
    /// A file that is no model: its text's own problems.
    text_only: Option<(String, Vec<Diagnostic>, Scratch)>,
}

struct AnalysedText {
    version: i32,
    text: String,
    buffer: Arc<BufferIndex>,
    diagnostics: Vec<Diagnostic>,
}

struct BlockedText {
    version: i32,
    text: String,
    reason: Blocked,
}

struct RunningFormat {
    run: u64,
    /// The text `sqlfmt` was given.
    text: String,
    waiting: Vec<(RequestId, FormatReply)>,
    stop: Arc<AtomicBool>,
}

/// Which request a format answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormatReply {
    /// `dbtS2/formatDocument`
    Verdict,
    /// `textDocument/formatting`: the edits or none.
    Edits,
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
    refreshes: ClientRefreshes,
) -> Result<(), LspError> {
    wait_for_initialized(connection)?;
    let (event_sender, events) = crossbeam_channel::unbounded();
    let cache_dir = options.cache_dir();
    let as_you_type = options.as_you_type;
    let editor = options.editor.clone();
    let format_events = event_sender.clone();
    let root = options.project_root();
    let vars = options.vars.clone();
    let profiles_dir = options.profiles_dir.clone();
    let placeholder_names: BTreeSet<String> = placeholders
        .iter()
        .map(|placeholder| placeholder.name.clone())
        .collect();
    let dbt = DbtRunState::new(&options, root.clone(), &cache_dir);
    let (commands, worker) = spawn_worker(options, placeholders, event_sender.clone())
        .map_err(|error| LspError::Io(error.to_string()))?;
    let shared: ConnectionSlot = Arc::new(Mutex::new(None));
    let pool = Arc::new(TargetPool::new(shared.clone()));
    let kept: KeptSlot = Arc::new(Mutex::new(KeptResults::default()));
    let ask = SharedBuildRequest {
        project_dir: root.clone(),
        profiles_dir: profiles_dir.clone(),
        vars: vars.clone(),
        target: String::new(),
        cache_dir: cache_dir.clone(),
    };
    let shared_builds = SharedBuilds::new(connector.clone(), ask.clone());
    let run_targets = RunTargets::new(connector.clone(), ask, pool.clone());
    let live_slot = shared.clone();
    let (live_commands, live_worker) = spawn_live_worker(
        shared,
        kept.clone(),
        shared_builds,
        run_targets,
        event_sender.clone(),
    )
    .map_err(|error| LspError::Io(error.to_string()))?;
    let (meta, meta_worker) = spawn_meta_worker(
        cache_dir.clone(),
        connector,
        event_sender,
        commands.clone(),
        pool,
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
        driver_path: None,
        relations_to_sync: Vec::new(),
        cache_dir,
        refreshes,
        requests_sent: 0,
        editor,
        formats: HashMap::new(),
        next_format_run: 0,
        events: format_events,
        unread_saves: BTreeMap::new(),
        saves_sent: 0,
        failed_saves: BTreeMap::new(),
        waiting: Vec::new(),
        running: HashMap::new(),
        next_result_id: 0,
        kept,
        live_slot,
        live_commands,
        documents: DocumentStore::default(),
        buffers: BTreeMap::new(),
        saved_diagnostics: BTreeMap::new(),
        as_you_type,
        reading_again: false,
        full_reads: 0,
        checks: CheckState::default(),
        waiting_plans: Vec::new(),
        rules: None,
        style_watches: Vec::new(),
        style_watch_requests: 0,
        published_versions: BTreeMap::new(),
        macros_before_project: OnceLock::new(),
        routines: RoutineCache::default(),
        analysis_epoch: 0,
        colours: ColourCache::default(),
        placeholder_names,
        vars,
        root,
        refactors: HashMap::new(),
        planned_renames: Vec::new(),
        dbt,
    };
    let mut events: Receiver<WorkerEvent> = events;
    loop {
        let settle = state.buffers.values().filter_map(|buffer| buffer.settle_at);
        let previews = state.waiting.iter().map(|waiting| waiting.deadline);
        let checks = state.checks.waiting.iter().map(|(deadline, _)| *deadline);
        let plans = state.waiting_plans.iter().map(|(deadline, _)| *deadline);
        let timer = match previews.chain(checks).chain(plans).chain(settle).min() {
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
            recv(timer) -> _ => {
                release_waiting(connection, &mut state, Road::TimeOut);
                publish_settled_diagnostics(connection, &mut state);
            }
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
        Message::Request(request)
            if request.method == method::EXPLAIN_QUERY
                || request.method == method::PROFILE_QUERY =>
        {
            if let Some(response) = start_plan(connection, state, request) {
                send(connection, response);
            }
        }
        Message::Request(request) if request.method == method::RUN_SCRATCH => {
            if let Some(response) = start_scratch_run(connection, state, request) {
                send(connection, response);
            }
        }
        Message::Request(request) if request.method == method::RUN_SCRATCH_FILE => {
            if let Some(response) = start_scratch_file_run(connection, state, request) {
                send(connection, response);
            }
        }
        Message::Request(request) if request.method == method::RUN_TARGET => {
            if let Some(response) = start_run_target(state, request) {
                send(connection, response);
            }
        }
        Message::Request(request) if request.method == method::CHECK_MODEL => {
            if let Some(response) = start_check(connection, state, request) {
                send(connection, response);
            }
        }
        Message::Request(request) if is_format_request(&request) => {
            start_format(connection, state, request);
        }
        Message::Request(request) if request.method == method::DBT_RUN_ENDED => {
            let response = end_dbt_run(connection, state, request);
            send(connection, response);
        }
        Message::Request(request) if is_refactor_request(&request) => {
            start_refactor(connection, state, commands, request);
        }
        Message::Request(request) if is_live_request(&request) => {
            if request.method == method::GO_OFFLINE {
                cancel_previews(connection, state);
                cancel_checks(connection, state, None);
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
                cancel_check(connection, state, &id);
                cancel_format(connection, state, &id);
                if let Some((_, cancel)) = state.refactors.get(&id) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        }
        Message::Notification(note) if note.method == method::EDITOR_OPTIONS => {
            match serde_json::from_value::<EditorOptions>(note.params) {
                Ok(options) => {
                    apply_editor_options(connection, state, commands, options)
                }
                Err(error) => {
                    let params = LogMessageParams {
                        typ: MessageType::WARNING,
                        message: format!("invalid params for {}: {error}", note.method),
                    };
                    send(
                        connection,
                        Notification::new(LogMessage::METHOD.to_string(), params),
                    );
                }
            }
        }
        Message::Notification(note) if note.method == method::RULES_OPTIONS => {
            match serde_json::from_value::<RulesOptions>(note.params) {
                Ok(options) => {
                    let _ = commands.send(WorkerCommand::RulesSettings(options));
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
        Message::Notification(note) if is_document_sync(&note) => {
            update_document(connection, state, commands, note);
        }
        Message::Notification(note) => {
            if note.method == DidSaveTextDocument::METHOD
                || note.method == DidChangeWatchedFiles::METHOD
            {
                state.routines.forget();
            }
            if note.method == DidSaveTextDocument::METHOD
                && let Some(uri) = note.params["textDocument"]["uri"].as_str()
            {
                if state.dbt.mark_saved(uri) {
                    republish_diagnostics(connection, state, uri);
                    refresh_code_lenses(connection, state);
                }
                if state.buffers.contains_key(uri) {
                    publish_buffer_diagnostics(connection, state, uri, Moment::Settled);
                }
            }
            let uri = note.params["textDocument"]["uri"]
                .as_str()
                .unwrap_or_default();
            if is_scratch_sql(state, uri) {
                return false;
            }
            if let Some(files) = gather_changed_files(&note) {
                if note.method == DidChangeWatchedFiles::METHOD {
                    mark_changed_on_disk(connection, state, &files);
                }
                let (style_files, files): (Vec<_>, Vec<_>) = files
                    .into_iter()
                    .partition(|file| is_project_style_file(state, file));
                if !style_files.is_empty() {
                    let _ = commands.send(WorkerCommand::StyleFileChanged);
                }
                if files.is_empty() {
                    return false;
                }
                if files.iter().any(|file| decides_shared_build(file)) {
                    state.full_reads += 1;
                }
                state.saves_sent += 1;
                for file in &files {
                    state.unread_saves.insert(file.clone(), state.saves_sent);
                }
                let _ = commands.send(WorkerCommand::FilesChanged(files));
            }
        }
        Message::Response(_) => {}
    }
    false
}

/// A file changed on disk without being saved in this editor (a checkout, another
/// editor, `dbt-s2 style --out`): what a run said about it is out of date like after a
/// save.
fn mark_changed_on_disk(
    connection: &Connection,
    state: &mut State,
    files: &[std::path::PathBuf],
) {
    let mut marked = false;
    for file in files {
        let uri = crate::paths::uri_from_path(file);
        if state.dbt.mark_saved(&uri) {
            republish_diagnostics(connection, state, &uri);
            marked = true;
        }
    }
    if marked {
        refresh_code_lenses(connection, state);
    }
}

/// The project's `dbt_s2.yml`, next to its `dbt_project.yml`, or a file that its
/// `extends` (or the settings') reads: no model reads it, so a save of it does not read
/// the project again.
fn is_project_style_file(state: &State, file: &std::path::Path) -> bool {
    let named = file.file_name().is_some_and(|name| {
        s2_refactor::ProjectFileName::ALL
            .iter()
            .any(|known| name == known.as_str())
    });
    let is_the_project_file = named
        && state
            .analysis
            .as_ref()
            .is_none_or(|analysis| file.parent() == Some(analysis.root.as_path()));
    is_the_project_file || is_extended_style_file(state, file)
}

/// A file that the rules in force read or looked for through `extends`. The paths the
/// rules hold are those of the files themselves, so the folder of the changed file is
/// read the same way before they are compared; the file may be gone.
fn is_extended_style_file(state: &State, file: &std::path::Path) -> bool {
    let Some(shown) = state.rules.as_deref() else {
        return false;
    };
    let watched = shown.in_force.watched_files();
    // Most projects extend nothing: then no changed file is looked up on disk here.
    if watched.is_empty() {
        return false;
    }
    let there = file
        .parent()
        .and_then(|folder| folder.canonicalize().ok())
        .zip(file.file_name())
        .map(|(folder, name)| folder.join(name));
    watched
        .iter()
        .any(|path| path == file || there.as_ref().is_some_and(|there| there == path))
}

/// The files `extends` reads that lie outside the project's folder are watched by
/// the client, when the client takes watchers after the start: the project's own
/// folder is watched from the start. Asked again only when they change.
fn ask_to_watch_style_files(connection: &Connection, state: &mut State) {
    if state.refreshes.file_watching != Refresh::Supported {
        return;
    }
    let Some(shown) = state.rules.as_deref() else {
        return;
    };
    let inside = [Some(state.root.clone()), state.root.canonicalize().ok()];
    let mut outside: Vec<PathBuf> = shown
        .in_force
        .watched_files()
        .iter()
        .filter(|path| !inside.iter().flatten().any(|root| path.starts_with(root)))
        .cloned()
        .collect();
    outside.sort();
    outside.dedup();
    if outside == state.style_watches {
        return;
    }
    const METHOD: &str = "workspace/didChangeWatchedFiles";
    let before = state.style_watch_requests;
    if !state.style_watches.is_empty() {
        let id = format!("dbt-s2-style-files-{before}");
        state.requests_sent += 1;
        send(
            connection,
            Request::new(
                RequestId::from(format!("dbt-s2-unwatch-{}", state.requests_sent)),
                "client/unregisterCapability".to_string(),
                serde_json::json!({"unregisterations": [{"id": id, "method": METHOD}]}),
            ),
        );
    }
    state.style_watch_requests += 1;
    if !outside.is_empty() {
        let watchers: Vec<Value> = outside
            .iter()
            .filter_map(|path| {
                let folder = path.parent()?;
                let name = path.file_name()?.to_str()?;
                Some(serde_json::json!({
                    "globPattern": {
                        "baseUri": crate::paths::uri_from_path(folder),
                        "pattern": name,
                    },
                    "kind": 7,
                }))
            })
            .collect();
        let id = format!("dbt-s2-style-files-{}", state.style_watch_requests);
        state.requests_sent += 1;
        send(
            connection,
            Request::new(
                RequestId::from(format!("dbt-s2-watch-{}", state.requests_sent)),
                "client/registerCapability".to_string(),
                serde_json::json!({"registrations": [{
                    "id": id,
                    "method": METHOD,
                    "registerOptions": {"watchers": watchers},
                }]}),
            ),
        );
    }
    state.style_watches = outside;
}

/// Where the fallback target's models live comes from these two files.
fn decides_shared_build(file: &std::path::Path) -> bool {
    matches!(
        file.file_name().and_then(|name| name.to_str()),
        Some("profiles.yml" | "dbt_project.yml")
    )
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
    state: &mut State,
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
            return Some(respond_with(id, target));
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
            let driver_path = params
                .driver_path
                .filter(|path| !path.is_empty())
                .map(PathBuf::from);
            let command = MetaCommand::GoLive {
                id,
                details: details.clone(),
                driver_path: driver_path.clone(),
                relations: state.relations_to_sync.clone(),
            };
            state.driver_path = driver_path;
            command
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

/// Scratch SQL is read by nobody else: saving it changes nothing of the project. The
/// text-only check may be older than the project's last read, so the file's role is
/// asked again: a file in a folder of models, known or not, is not scratch.
fn is_scratch_sql(state: &State, uri: &str) -> bool {
    let text_only = state
        .buffers
        .get(uri)
        .is_some_and(|buffer| matches!(buffer.text_only, Some((_, _, Scratch::Sql))));
    text_only
        && path_from_uri(uri).is_none_or(|path| {
            let served = state.analysis.as_ref();
            find_file_role(&path, "", &state.root, served) == FileRole::Scratch
        })
}

fn is_document_sync(note: &Notification) -> bool {
    [
        DidOpenTextDocument::METHOD,
        DidChangeTextDocument::METHOD,
        DidCloseTextDocument::METHOD,
    ]
    .contains(&note.method.as_str())
}

/// Keeps the text on screen and hands it to the worker; a closed file gets its
/// saved diagnostics back.
fn update_document(
    connection: &Connection,
    state: &mut State,
    commands: &Sender<WorkerCommand>,
    note: Notification,
) {
    let document = &note.params["textDocument"];
    let Some(uri) = document["uri"].as_str().map(str::to_string) else {
        return;
    };
    let version = document["version"].as_i64().unwrap_or(0) as i32;
    let text = match note.method.as_str() {
        DidOpenTextDocument::METHOD => document["text"].as_str().map(str::to_string),
        DidChangeTextDocument::METHOD => note.params["contentChanges"]
            .as_array()
            .and_then(|changes| changes.last())
            .and_then(|change| change["text"].as_str())
            .map(str::to_string),
        _ => None,
    };
    let Some(text) = text else {
        state.documents.close(&uri);
        state.buffers.remove(&uri);
        state.colours.forget(&uri);
        let _ = commands.send(WorkerCommand::BufferClosed(uri.clone()));
        let saved = state
            .saved_diagnostics
            .get(&uri)
            .cloned()
            .unwrap_or_default();
        return publish_file_diagnostics(connection, state, &uri, saved, None);
    };
    match note.method.as_str() {
        DidOpenTextDocument::METHOD => {
            state.documents.open(&uri, version, text.clone())
        }
        _ => {
            if !state.documents.change(&uri, version, text.clone()) {
                state.documents.open(&uri, version, text.clone());
            }
            let buffer = state.buffers.entry(uri.clone()).or_default();
            buffer.changed_at = Some(Instant::now());
        }
    }
    let path = path_from_uri(&uri).unwrap_or_else(|| PathBuf::from(&uri));
    let scratch = find_file_role(&path, &text, &state.root, None) == FileRole::Scratch;
    if scratch && state.analysis.is_none() {
        // Its syntax and Jinja need no project: checked here while the worker reads it.
        let report = BufferReport {
            uri: uri.clone(),
            version,
            text: text.clone(),
            outcome: BufferOutcome::TextOnly {
                diagnostics: check_scratch_text(&text, &uri, None),
                scratch: Scratch::Sql,
            },
        };
        apply_buffer_report(connection, state, report);
    }
    let buffer = BufferText {
        uri,
        path,
        version,
        text,
        changed_at: Instant::now(),
    };
    let _ = commands.send(WorkerCommand::BufferChanged(buffer));
}

/// Keeps the analysis of an open file's text, and publishes its diagnostics.
fn apply_buffer_report(
    connection: &Connection,
    state: &mut State,
    report: BufferReport,
) {
    if state.documents.find(&report.uri).is_none() {
        return;
    }
    let uri = report.uri.clone();
    let outcome = describe_text_outcome(&report.outcome);
    let style_before = state
        .buffers
        .get(&uri)
        .and_then(|buffer| buffer.analysed.as_ref())
        .map(|analysed| analysed.buffer.style_changes);
    let style_after = match &report.outcome {
        BufferOutcome::Analysed { buffer, .. } => Some(buffer.style_changes),
        _ => None,
    };
    let buffer = state.buffers.entry(uri.clone()).or_default();
    match report.outcome {
        BufferOutcome::Analysed {
            buffer: index,
            diagnostics,
        } => {
            let parsed = !diagnostics
                .iter()
                .any(|diagnostic| has_code(diagnostic, SYNTAX_CODE));
            let analysed = AnalysedText {
                version: report.version,
                text: report.text,
                buffer: index,
                diagnostics,
            };
            buffer.text_only = None;
            match parsed {
                true => {
                    buffer.analysed = Some(analysed);
                    buffer.incomplete = None;
                }
                false => buffer.incomplete = Some(analysed),
            }
            if buffer
                .blocked
                .as_ref()
                .is_some_and(|blocked| blocked.version <= report.version)
            {
                buffer.blocked = None;
            }
        }
        BufferOutcome::Blocked(reason) => {
            buffer.text_only = None;
            let newer = buffer
                .analysed
                .as_ref()
                .is_none_or(|analysed| analysed.version <= report.version);
            if newer {
                buffer.blocked = Some(BlockedText {
                    version: report.version,
                    text: report.text,
                    reason,
                });
                buffer.incomplete = None;
            }
        }
        BufferOutcome::NotInProject => {
            state.buffers.remove(&uri);
        }
        BufferOutcome::WaitingForProject => {}
        BufferOutcome::TextOnly {
            diagnostics,
            scratch,
        } => {
            buffer.text_only = Some((report.text, diagnostics, scratch));
        }
    }
    let analysed = TextAnalysedParams {
        uri: uri.clone(),
        version: report.version,
        outcome,
        scratch: is_scratch_sql(state, &uri),
    };
    send_text_analysed(connection, analysed);
    // The style lens follows the analysis: it is asked for again when its count moved.
    if style_after.is_some() && style_before != style_after {
        refresh_code_lenses(connection, state);
    }
    match state.buffers.contains_key(&uri) {
        true => publish_buffer_diagnostics(
            connection,
            state,
            &uri,
            Moment::Typing(Duration::ZERO),
        ),
        false => return_to_saved_diagnostics(connection, state, &uri),
    }
}

/// The saved file's problems, when those of a text on screen were published last.
fn return_to_saved_diagnostics(connection: &Connection, state: &mut State, uri: &str) {
    if matches!(state.published_versions.get(uri), Some(Some(_))) {
        republish_diagnostics(connection, state, uri);
    }
}

const SYNTAX_CODE: &str = "sql-syntax";
const JINJA_CODE: &str = "jinja";

fn has_code(diagnostic: &Diagnostic, code: &str) -> bool {
    diagnostic.code == Some(lsp_types::NumberOrString::String(code.to_string()))
}

/// Publishes what rule 4 allows now, and keeps when to publish the rest. A
/// `Moment::Typing` is measured from the file's last change.
fn publish_buffer_diagnostics(
    connection: &Connection,
    state: &mut State,
    uri: &str,
    moment: Moment,
) {
    let Some((found, version)) = prepare_buffer_diagnostics(state, uri) else {
        return return_to_saved_diagnostics(connection, state, uri);
    };
    let Some(document) = state.documents.find(uri) else {
        return;
    };
    let on_screen = document.text.clone();
    let Some(buffer) = state.buffers.get_mut(uri) else {
        return;
    };
    let (published, changed) = match &buffer.published {
        Some((text, published)) => {
            let changed = TextChange::between(text, &on_screen)
                .region()
                .map(|region| range_of(&SqlText::new(&on_screen), region.after));
            let changed = changed.map(|range| {
                Range::new(
                    Position::new(range.start.line, range.start.character),
                    Position::new(range.end.line, range.end.character),
                )
            });
            (move_diagnostics(published, text, &on_screen), changed)
        }
        None => (Vec::new(), None),
    };
    let moment = match (moment, buffer.changed_at) {
        (Moment::Typing(_), Some(changed_at)) => Moment::Typing(changed_at.elapsed()),
        (Moment::Typing(_), None) => Moment::Settled,
        (Moment::Settled, _) => Moment::Settled,
    };
    let publication = select_published(&published, &found, changed, moment);
    buffer.published = Some((on_screen, publication.now.clone()));
    buffer.settle_at = publication
        .look_again_in
        .map(|after| Instant::now() + after);
    publish_file_diagnostics(connection, state, uri, publication.now, Some(version));
}

/// The open files whose waiting problems are due.
fn publish_settled_diagnostics(connection: &Connection, state: &mut State) {
    let now = Instant::now();
    let due: Vec<String> = state
        .buffers
        .iter()
        .filter(|(_, buffer)| buffer.settle_at.is_some_and(|at| at <= now))
        .map(|(uri, _)| uri.clone())
        .collect();
    for uri in due {
        publish_buffer_diagnostics(connection, state, &uri, Moment::Settled);
    }
}

fn describe_text_outcome(outcome: &BufferOutcome) -> TextAnalysedOutcome {
    match outcome {
        BufferOutcome::Analysed { .. }
        | BufferOutcome::NotInProject
        | BufferOutcome::TextOnly { .. } => TextAnalysedOutcome::Current,
        BufferOutcome::Blocked(Blocked::Jinja { .. } | Blocked::JinjaText(_)) => {
            TextAnalysedOutcome::JinjaIncomplete
        }
        BufferOutcome::Blocked(Blocked::TookTooLong) => {
            TextAnalysedOutcome::TookTooLong
        }
        BufferOutcome::Blocked(Blocked::Failed { .. }) => TextAnalysedOutcome::Failed,
        BufferOutcome::WaitingForProject => TextAnalysedOutcome::WaitingForProject,
    }
}

fn send_text_analysed(connection: &Connection, params: TextAnalysedParams) {
    send(
        connection,
        Notification::new(method::TEXT_ANALYSED.to_string(), params),
    );
}

/// The diagnostics of an open file's text on screen, with its version; `None` when
/// the saved ones apply.
fn prepare_buffer_diagnostics(
    state: &State,
    uri: &str,
) -> Option<(Vec<Diagnostic>, i32)> {
    if state.as_you_type == AsYouType::OnSave {
        return None;
    }
    compose_buffer_problems(state, uri)
}

/// The problems of an open file's text on screen, whether or not they are published.
fn compose_buffer_problems(state: &State, uri: &str) -> Option<(Vec<Diagnostic>, i32)> {
    let document = state.documents.find(uri)?;
    let buffer = state.buffers.get(uri)?;
    if let Some((text, diagnostics, _)) = &buffer.text_only {
        let moved = move_diagnostics(diagnostics, text, &document.text);
        return Some((moved, document.version));
    }
    let saved_file = state
        .analysis
        .as_ref()
        .and_then(|analysis| analysis.file_index_of_path(&path_from_uri(uri)?));
    let path = saved_file.map(|file| file.path.clone()).or_else(|| {
        buffer
            .analysed
            .as_ref()
            .map(|found| found.buffer.file.path.clone())
    })?;
    let saved_diagnostics = state
        .saved_diagnostics
        .get(uri)
        .cloned()
        .unwrap_or_default();
    let waiting = buffer.blocked.is_some() || buffer.incomplete.is_some();
    let (analysed_text, mut diagnostics) = match &buffer.analysed {
        Some(analysed) => (analysed.text.as_str(), analysed.diagnostics.clone()),
        None if waiting => (saved_file?.template.as_str(), saved_diagnostics),
        None => return None,
    };
    let blocked = buffer
        .blocked
        .as_ref()
        .map(|blocked| (blocked.text.as_str(), &blocked.reason));
    if let Some(incomplete) = &buffer.incomplete {
        diagnostics.retain(|diagnostic| {
            !has_code(diagnostic, SYNTAX_CODE) && !has_code(diagnostic, JINJA_CODE)
        });
        let mut composed = compose_buffer_diagnostics(
            analysed_text,
            &diagnostics,
            None,
            &document.text,
            &path,
        );
        let syntax: Vec<Diagnostic> = incomplete
            .diagnostics
            .iter()
            .filter(|diagnostic| has_code(diagnostic, SYNTAX_CODE))
            .cloned()
            .collect();
        composed.extend(move_diagnostics(&syntax, &incomplete.text, &document.text));
        return Some((composed, document.version));
    }
    let composed = compose_buffer_diagnostics(
        analysed_text,
        &diagnostics,
        blocked,
        &document.text,
        &path,
    );
    Some((composed, document.version))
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

/// `diagnostics` are all there are for the saved files: a file that had problems
/// and is not listed has none now. An open file shows those of its text on screen.
fn publish_diagnostics(
    connection: &Connection,
    state: &mut State,
    mut diagnostics: BTreeMap<String, Vec<Diagnostic>>,
) {
    for uri in &state.files_with_problems {
        diagnostics.entry(uri.clone()).or_default();
    }
    state.saved_diagnostics = diagnostics.clone();
    for (uri, found) in diagnostics {
        match prepare_buffer_diagnostics(state, &uri) {
            Some((on_screen, version)) => publish_file_diagnostics(
                connection,
                state,
                &uri,
                on_screen,
                Some(version),
            ),
            None => publish_file_diagnostics(connection, state, &uri, found, None),
        }
    }
}

/// Nothing is sent for a file that had no problems and has none.
fn publish_file_diagnostics(
    connection: &Connection,
    state: &mut State,
    uri: &str,
    mut found: Vec<Diagnostic>,
    version: Option<i32>,
) {
    found.extend(state.dbt.problems_of(uri));
    found.extend(state.checks.problems_of(uri, state.analysis.as_ref()));
    state.published_versions.insert(uri.to_string(), version);
    let had_problems = state.files_with_problems.contains(uri);
    if found.is_empty() && !had_problems && version.is_none() {
        return;
    }
    match found.is_empty() {
        true => state.files_with_problems.remove(uri),
        false => state.files_with_problems.insert(uri.to_string()),
    };
    let Ok(uri) = uri.parse::<Uri>() else {
        return;
    };
    let params = PublishDiagnosticsParams {
        uri,
        diagnostics: found,
        version,
    };
    let note = Notification::new(PublishDiagnostics::METHOD.to_string(), params);
    send(connection, note);
}

/// The file's problems as they stand, after its dbt problems changed.
fn republish_diagnostics(connection: &Connection, state: &mut State, uri: &str) {
    match prepare_buffer_diagnostics(state, uri) {
        Some((on_screen, version)) => {
            publish_file_diagnostics(connection, state, uri, on_screen, Some(version))
        }
        None => {
            let saved = state
                .saved_diagnostics
                .get(uri)
                .cloned()
                .unwrap_or_default();
            publish_file_diagnostics(connection, state, uri, saved, None)
        }
    }
}

fn end_dbt_run(
    connection: &Connection,
    state: &mut State,
    request: Request,
) -> Response {
    let params: DbtRunEndedParams = match serde_json::from_value(request.params) {
        Ok(params) => params,
        Err(error) => {
            let message = format!("invalid params for {}: {error}", request.method);
            return Response::new_err(
                request.id,
                ErrorCode::InvalidParams as i32,
                message,
            );
        }
    };
    let ended = match state.dbt.end_run(state.analysis.as_ref(), params) {
        Ok(ended) => ended,
        Err(error) => {
            return Response::new_err(
                request.id,
                ErrorCode::RequestFailed as i32,
                error.to_string(),
            );
        }
    };
    for message in ended.unkept {
        let params = LogMessageParams {
            typ: MessageType::WARNING,
            message,
        };
        send(
            connection,
            Notification::new(LogMessage::METHOD.to_string(), params),
        );
    }
    for uri in ended.touched {
        republish_diagnostics(connection, state, &uri);
    }
    refresh_code_lenses(connection, state);
    respond_with(request.id, ended.ended)
}

fn apply_event(connection: &Connection, state: &mut State, event: WorkerEvent) {
    match event {
        WorkerEvent::BufferAnalysed(report) => {
            apply_buffer_report(connection, state, *report);
            refresh_reading_aids(connection, state);
        }
        WorkerEvent::Formatted { uri, run, outcome } => {
            answer_format(connection, state, &uri, run, outcome);
        }
        WorkerEvent::Status(status) => {
            let reading_again = status.phase == StatusPhase::Indexing;
            if reading_again && !state.reading_again {
                state.full_reads += 1;
            }
            state.reading_again = reading_again;
            if status.phase == StatusPhase::Error {
                state.unread_saves.clear();
                release_waiting(connection, state, Road::ReadFailed);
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
                cancel_checks(connection, state, None);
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
            forget_engine_types_of_other_connections(state);
        }
        WorkerEvent::Answer(response) => {
            state.running.remove(&response.id);
            send(connection, response)
        }
        WorkerEvent::ScratchProgress(progress) => {
            let method = method::SCRATCH_RUN_PROGRESS.to_string();
            send(connection, Notification::new(method, progress))
        }
        WorkerEvent::Checked(done) => finish_check(connection, state, *done),
        WorkerEvent::Refactored(outcome) => {
            apply_refactored(connection, state, *outcome)
        }
        WorkerEvent::Rules(mut shown) => {
            for message in std::mem::take(&mut shown.changes_nothing) {
                let method = method::SETTING_CHANGES_NOTHING.to_string();
                send(
                    connection,
                    Notification::new(method, SettingChangesNothing { message }),
                );
            }
            state.rules = Some(shown);
            ask_to_watch_style_files(connection, state);
        }
        WorkerEvent::Published {
            analysis,
            diagnostics,
            saves_read,
        } => {
            state.analysis =
                Some(analysis.with_engine_types(state.checks.engine.clone()));
            state.analysis_epoch += 1;
            if let Some(diagnostics) = diagnostics {
                publish_diagnostics(connection, state, diagnostics);
            }
            for uri in state.dbt.take_restored() {
                republish_diagnostics(connection, state, &uri);
            }
            let stale = state.analysis.as_ref().is_some_and(Analysis::is_stale);
            state.phase = Some(match stale {
                true => StatusPhase::Stale,
                false => StatusPhase::Ready,
            });
            if !stale {
                state.failed_saves.clear();
            }
            let covered: Vec<PathBuf> = state
                .unread_saves
                .iter()
                .filter(|(_, number)| **number <= saves_read)
                .map(|(path, _)| path.clone())
                .collect();
            for path in covered {
                state.unread_saves.remove(&path);
                if let Some(hash) = hash_text_of(&path).filter(|_| stale) {
                    state.failed_saves.insert(path, hash);
                }
            }
            release_waiting(connection, state, Road::Published);
            refresh_code_lenses(connection, state);
            refresh_reading_aids(connection, state);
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

/// The target and connection of the profile now, as the engine types name them.
fn describe_current_connection(state: &State) -> Option<String> {
    match &state.connection {
        Some(s2_engine::ConnectionStatus::Ready(details)) => {
            Some(describe_checked_connection(details))
        }
        _ => None,
    }
}

/// Engine types checked on another target or connection than the profile's now.
fn forget_engine_types_of_other_connections(state: &mut State) {
    let current = describe_current_connection(state);
    let kept: EngineTypes = state
        .checks
        .engine
        .iter()
        .filter(|(_, checked)| current.as_deref() == Some(checked.connection.as_str()))
        .map(|(node, checked)| (node.clone(), checked.clone()))
        .collect();
    if kept.len() == state.checks.engine.len() {
        return;
    }
    state.checks.engine = Arc::new(kept);
    state.analysis = state
        .analysis
        .as_ref()
        .map(|analysis| analysis.with_engine_types(state.checks.engine.clone()));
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
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        provoke_panic(&request.method);
        dispatch(state, commands, &request)
    }));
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

/// A debug build panics on the request named by `DBT_S2_PROVOKE_PANIC`, to test what a
/// sweep reports of a panic.
#[cfg(debug_assertions)]
fn provoke_panic(method: &str) {
    if std::env::var("DBT_S2_PROVOKE_PANIC").is_ok_and(|wanted| wanted == method) {
        panic!("provoked panic that quotes SECRET-TEXT-OF-THE-PROJECT");
    }
}

#[cfg(not(debug_assertions))]
fn provoke_panic(_method: &str) {}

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
            return explain_rule(&params.rule, state.rules.as_deref());
        }
        method::TURN_OFF_RULE => {
            let params: TurnOffRuleParams = parse(request)?;
            return turn_off_rule(state, &params.rule);
        }
        method::SHOW_RULES => return show_rules(state),
        method::PROJECT_FILE_STARTER => return prepare_project_file_starter(state),
        method::DBT_COMMAND => {
            let params: DbtCommandParams = parse(request)?;
            let profile_target = state.connection.as_ref().and_then(find_target);
            return state
                .dbt
                .compose(state.analysis.as_ref(), profile_target, params)
                .map_err(|error| {
                    Refusal::Plain(ErrorCode::InvalidParams, error.to_string())
                })
                .and_then(reply);
        }
        method::PROJECT_TASK => {
            let params: ProjectTaskParams = parse(request)?;
            return reply(state.dbt.compose_task(state.analysis.as_ref(), params));
        }
        method::DBT_RUNS => return reply(state.dbt.list_runs()),
        method::MODIFIED_COMMAND => {
            let params: ModifiedCommandParams = parse(request)?;
            return state
                .dbt
                .compose_modified(state.analysis.as_ref(), params)
                .map_err(|error| {
                    Refusal::Plain(ErrorCode::InvalidParams, error.to_string())
                })
                .and_then(reply);
        }
        _ => {}
    }
    match request.method.as_str() {
        HoverRequest::METHOD => return answer_hover(state, request),
        Completion::METHOD => return answer_completion(state, request),
        ResolveCompletionItem::METHOD => return answer_resolve(state, request),
        SignatureHelpRequest::METHOD => return answer_signature_help(state, request),
        _ => {}
    }
    if let Some(answer) = answer_routine_places(state, request) {
        return answer;
    }
    if let Some(answer) = answer_reading(state, request) {
        return answer;
    }
    let document_uri = request.params["textDocument"]["uri"]
        .as_str()
        .or(request.params["uri"].as_str());
    if let Some(uri) = document_uri.filter(|uri| is_scratch_sql(state, uri)) {
        return match request.method.as_str() {
            CodeLensRequest::METHOD => reply(prepare_scratch_lenses(state, uri)),
            DocumentSymbolRequest::METHOD => Ok(Value::Array(Vec::new())),
            _ => Ok(Value::Null),
        };
    }
    let Some(analysis) = state.analysis.as_ref() else {
        let not_ready = describe_project_not_ready(state.phase, &state.status_message);
        return match request.method.as_str() {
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
            let view = prepare_view(state, analysis, at.text_document.uri.as_str());
            let Some(position) = view.position_back(at.position) else {
                return Ok(Value::Null);
            };
            let analysis = &view.analysis;
            let found = with_spot(analysis, &at.text_document.uri, position, |spot| {
                find_definitions(analysis, spot)
            });
            let found = found.map(|locations| view.locations_forward(locations));
            reply(found.and_then(to_locations))
        }
        References::METHOD => {
            let params: ReferenceParams = parse(request)?;
            let at = &params.text_document_position;
            let include = params.context.include_declaration;
            let view = prepare_view(state, analysis, at.text_document.uri.as_str());
            let Some(position) = view.position_back(at.position) else {
                return Ok(Value::Null);
            };
            let analysis = &view.analysis;
            let found = with_spot(analysis, &at.text_document.uri, position, |spot| {
                find_references(analysis, spot, include)
            });
            let found = found.map(|locations| view.locations_forward(locations));
            reply(found.and_then(to_locations))
        }
        DocumentSymbolRequest::METHOD => {
            let params: DocumentSymbolParams = parse(request)?;
            let uri = params.text_document.uri.as_str();
            let view = prepare_view(state, analysis, uri);
            let file = find_file(&view.analysis, uri);
            let symbols = file
                .map(|file| gather_document_symbols(&view.analysis, file))
                .unwrap_or_default();
            reply(view.symbols_forward(symbols))
        }
        method::COLUMN_AT => {
            let params: DocumentPosition = parse(request)?;
            let position = to_lsp_position(params.position);
            let uri = parse_uri(&params.text_document.uri)?;
            refuse_without_lineage(analysis, uri.as_str())?;
            let view = prepare_view(state, analysis, uri.as_str());
            let Some(position) = view.position_back(position) else {
                return Ok(Value::Null);
            };
            let analysis = &view.analysis;
            let found = with_spot(analysis, &uri, position, |spot| {
                describe_column_at(analysis, spot)
            });
            reply(found.flatten())
        }
        method::TRACE_LEVEL => {
            let params: TraceLevelParams = parse(request)?;
            let column = analysis.column_id(&params.column);
            let analysis = prepare_node_view(state, analysis, &column.node);
            reply(prepare_trace_level(&analysis, &column, params.direction))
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
            let view = prepare_view(state, analysis, &params.text_document.uri);
            let analysis = &view.analysis;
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
            let view = prepare_view(state, analysis, &params.text_document.uri);
            let variant = variant_of(params.variant);
            let from_template = params.direction == MapDirection::TemplateToCompiled;
            let range = match from_template {
                true => view.range_back(params.range),
                false => Some(params.range),
            };
            let Some(range) = range else {
                return reply(MappedRanges {
                    ranges: Vec::new(),
                    exact: false,
                });
            };
            let mut mapped =
                map_range(&view.analysis, &node, variant, params.direction, range);
            if !from_template {
                mapped.ranges = mapped
                    .ranges
                    .into_iter()
                    .filter_map(|range| view.range_forward(range))
                    .collect();
            }
            reply(mapped)
        }
        method::COVERAGE => reply(prepare_coverage(analysis)),
        method::MODIFIED_NODES => {
            let params: ModifiedNodesParams = parse(request)?;
            let mut named = params
                .files
                .iter()
                .flat_map(|file| [Some(&file.path), file.old_path.as_ref()])
                .flatten();
            if let Some(outside) = named.find(|path| !is_below_project(Path::new(path)))
            {
                return Err(Refusal::Plain(
                    ErrorCode::InvalidParams,
                    format!("{outside:?} is not a place inside the project"),
                ));
            }
            let facts = gather_project_facts(analysis);
            let read = |path: &Path| read_project_text(&analysis.root, path);
            let mut found = prepare_modified_nodes(&facts, &params.files, &read);
            for row in found
                .rows
                .iter_mut()
                .filter(|row| row.kind == ModifiedKind::Model && row.buildable)
            {
                let uri = crate::paths::uri_from_path(&analysis.root.join(&row.file));
                row.last_run = state.dbt.outcome_text(&uri);
            }
            reply(found)
        }
        method::NODE_OF_FILE => {
            let params: NodeOfFileParams = parse(request)?;
            let found = path_from_uri(&params.uri)
                .and_then(|path| analysis.node_of_any_file(&path))
                .and_then(|node| analysis.find_project_node(&node))
                .map(|node| NodeOfFile {
                    name: node.name.clone(),
                    kind: crate::describe::kind_label(node.kind).to_string(),
                    node: node.id.0.clone(),
                });
            reply(found)
        }
        method::CHUNK_PLAN => {
            let params: ChunkPlanParams = parse(request)?;
            let view = prepare_view(state, analysis, &params.uri);
            let plan = find_node_of_uri(&view.analysis, &params.uri)
                .and_then(|node| view.analysis.chunk_plan(&node))
                .map(|plan| view.chunk_plan_forward(&params.uri, plan.clone()));
            reply(plan)
        }
        CodeLensRequest::METHOD => {
            let params: CodeLensParams = parse(request)?;
            let uri = params.text_document.uri.as_str();
            let view = prepare_view(state, analysis, uri);
            let analysis = &view.analysis;
            let is_model = find_node_of_uri(analysis, uri)
                .and_then(|node| analysis.find_project_node(&node))
                .is_some_and(|node| node.kind == s2_project::NodeKind::Model);
            let mut lenses = match is_model {
                true => state.dbt.prepare_lenses(uri),
                false => Vec::new(),
            };
            if state.live.phase == ConnectionPhase::Live {
                lenses.extend(prepare_code_lenses(analysis, uri));
            }
            let chunk_lens = find_node_of_uri(analysis, uri)
                .and_then(|node| analysis.chunk_plan(&node))
                .and_then(|plan| prepare_chunk_lens(plan, uri));
            lenses.extend(chunk_lens);
            let style_changes = find_node_of_uri(analysis, uri)
                .map_or(0, |node| analysis.style_changes(&node));
            if state.editor.style.enabled {
                lenses.extend(prepare_style_lens(style_changes, uri));
            }
            reply(view.lenses_forward(lenses))
        }
        other => Err(Refusal::Plain(
            ErrorCode::MethodNotFound,
            format!("unknown method {other}"),
        )),
    }
}

/// What the rule does, ending with its state in the project and who says so.
fn explain_rule(name: &str, rules: Option<&crate::style::RulesShown>) -> Answer {
    if let Some(shown) = rules
        && let Ok(id) = s2_refactor::CustomRuleId::parse(name)
        && let Some(rule) = shown.in_force.custom_rule(&id)
    {
        let ending = s2_refactor::describe_custom_rule_in_force(
            &shown.in_force,
            &id,
            &shown.project,
        );
        return reply(RuleExplanation {
            rule: id.to_string(),
            text: format!("{}\n\n{ending}", rule.explain().trim_end()),
        });
    }
    let explained = match s2_refactor::ProjectRule::parse(name) {
        Some(ProjectRule::Check(rule)) => Some(s2_lint::explain_rule(rule).to_string()),
        Some(ProjectRule::Style(rule)) => Some(s2_refactor::explain_style_rule(rule)),
        None => None,
    };
    if let (Some(text), Some(rule)) = (explained, s2_refactor::ProjectRule::parse(name))
    {
        let ending = rules.map(|shown| {
            s2_refactor::describe_rule_in_force(&shown.in_force, rule, &shown.project)
        });
        let text = match ending {
            Some(ending) => format!("{}\n\n{ending}", text.trim_end()),
            None => text,
        };
        return reply(RuleExplanation {
            rule: rule.id().to_string(),
            text,
        });
    }
    let defined = rules
        .into_iter()
        .flat_map(|shown| shown.in_force.custom_rules())
        .map(|rule| rule.id().to_string());
    let known: Vec<String> = Rule::ALL
        .iter()
        .map(|rule| rule.id().to_string())
        .chain(
            s2_refactor::StyleRule::ALL
                .iter()
                .map(|rule| rule.id().to_string()),
        )
        .chain(defined)
        .collect();
    let message = format!("unknown rule {name:?}; the rules are: {}", known.join(", "));
    Err(Refusal::Plain(ErrorCode::InvalidParams, message))
}

/// The edit of the project file that turns the rule off, against the saved text.
fn turn_off_rule(state: &State, name: &str) -> Answer {
    let shown = rules_read(state)?;
    let defined = s2_refactor::CustomRuleId::parse(name)
        .ok()
        .filter(|id| shown.in_force.custom_rule(id).is_some());
    let read = s2_refactor::read_project_file_in(&state.root);
    let planned = match (s2_refactor::ProjectRule::parse(name), &defined) {
        (Some(rule), _) => s2_refactor::plan_turn_off(&read, &shown.in_force, rule),
        (None, Some(id)) => {
            s2_refactor::plan_turn_off_custom(&read, &shown.in_force, id)
        }
        (None, None) => {
            let known = s2_refactor::ProjectRule::ids()
                .into_iter()
                .chain(
                    shown
                        .in_force
                        .custom_rules()
                        .iter()
                        .map(|rule| rule.id().to_string()),
                )
                .collect::<Vec<String>>()
                .join(", ");
            let message = format!("unknown rule {name:?}; the rules are: {known}");
            return Err(Refusal::Plain(ErrorCode::InvalidParams, message));
        }
    }
    .map_err(|refusal| Refusal::Plain(ErrorCode::InvalidParams, refusal.to_string()))?;
    let path = state.root.join(planned.file.as_str());
    // The edit is made on the text on screen, and its range is of the saved text: with
    // another text open the range would cut the wrong lines.
    if !planned.creates_the_file && has_unsaved_changes(state, &path, &read.text) {
        return Err(Refusal::Plain(
            ErrorCode::InvalidParams,
            format!(
                "{} has changes that are not saved. Save it, then turn the rule off.",
                planned.file.as_str()
            ),
        ));
    }
    let range = crate::analysis::range_of(&SqlText::new(&read.text), planned.replaces);
    reply(TurnOffRuleResult {
        creates_the_file: planned.creates_the_file,
        edit: PlannedEdit {
            uri: crate::paths::uri_from_path(&path),
            range,
            new_text: planned.text,
        },
    })
}

/// Whether the file is open in the editor with a text other than `saved` (the editor
/// does not hold a byte order mark).
fn has_unsaved_changes(state: &State, path: &Path, saved: &str) -> bool {
    let saved = saved.strip_prefix('\u{feff}').unwrap_or(saved);
    state.documents.gather_open().any(|(uri, document)| {
        path_from_uri(uri).is_some_and(|open| open == path) && document.text != saved
    })
}

/// *Show Rules* of the project, as the worker read the rules last.
fn show_rules(state: &State) -> Answer {
    let shown = rules_read(state)?;
    reply(ShowRulesResult {
        title: format!("Rules of {}", shown.project),
        markdown: s2_refactor::describe_show_rules(&shown.in_force, &shown.project),
    })
}

/// What *Create dbt_s2.yml* writes, and the project file that is there already.
fn prepare_project_file_starter(state: &State) -> Answer {
    let shown = rules_read(state)?;
    let existing = s2_refactor::find_project_files(&state.root)
        .first()
        .map(|name| state.root.join(name.as_str()).display().to_string());
    reply(ProjectFileStarter {
        path: state
            .root
            .join(s2_refactor::PROJECT_FILE_NAME)
            .display()
            .to_string(),
        existing,
        text: s2_refactor::write_project_file(&shown.in_force),
    })
}

fn rules_read(state: &State) -> Result<&crate::style::RulesShown, Refusal> {
    state.rules.as_deref().ok_or_else(|| {
        let message = "dbt S2 is still reading the project's rules; try again when it \
                       is ready."
            .to_string();
        Refusal::Plain(ErrorCode::ContentModified, message)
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
    let wait = find_wait(state, &uri, Road::Asked);
    if let Wait::Refused(sentence) = wait {
        return Some(refuse_unread_save(id, sentence));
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
    match wait {
        Wait::Read => hand_to_live_worker(connection, state, waiting),
        Wait::Goes | Wait::Refused(_) => state.waiting.push(waiting),
    }
    None
}

type Refused = Box<dyn FnOnce(RequestId) -> Response>;

/// The model of the file and its template, or how to refuse.
fn find_model_to_plan(state: &State, uri: &str) -> Result<PlanOf, Refused> {
    let Some(path) = path_from_uri(uri) else {
        let message = format!("not a file: {uri}");
        return Err(Box::new(move |id| {
            Response::new_err(id, ErrorCode::InvalidParams as i32, message)
        }));
    };
    let Some(analysis) = state.analysis.as_ref() else {
        let not_ready = describe_project_not_ready(state.phase, &state.status_message);
        return Err(Box::new(move |id| refuse_no_lineage(id, not_ready)));
    };
    if let Some(no_lineage) = find_no_lineage(analysis, &path) {
        return Err(Box::new(move |id| refuse_no_lineage(id, no_lineage)));
    }
    let Some(node) = analysis.node_of_file(&path).cloned() else {
        return Err(Box::new(|id| {
            let message = "This is not a model of this project.".to_string();
            Response::new_err(id, ErrorCode::RequestFailed as i32, message)
        }));
    };
    let template = analysis
        .file_index(&node)
        .map(|file| file.template.as_str().to_string())
        .unwrap_or_default();
    Ok(PlanOf::Model { node, template })
}

/// Explain or profile on the live worker; replaces any running preview. `Some` when
/// it is answered at once.
fn start_plan(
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
    let kind = match request.method == method::PROFILE_QUERY {
        true => PlanKind::Profile,
        false => PlanKind::Explain,
    };
    let params: PlanParams = match serde_json::from_value(request.params) {
        Ok(params) => params,
        Err(error) => {
            let message = format!("invalid params for {}: {error}", request.method);
            return failed(ErrorCode::InvalidParams, message);
        }
    };
    if state.live.phase != ConnectionPhase::Live {
        return failed(ErrorCode::RequestFailed, PREVIEW_OFFLINE.to_string());
    }
    if kind == PlanKind::Profile && params.explained.is_none() {
        let message = "Not run: a profile runs only a statement that was explained \
                       first. Explain it, then profile it."
            .to_string();
        return failed(ErrorCode::RequestFailed, message);
    }
    let uri = params.text_document.uri.clone();
    let of = match is_scratch_sql(state, &uri) {
        true => {
            let text = read_text_on_screen(state, &uri);
            let at = Utf16Position {
                line: params.line.unwrap_or_default(),
                character: params.character.unwrap_or_default(),
            };
            let found = find_scratch_statement(&text, at, state.analysis.as_ref());
            let statement = match found {
                Ok(statement) => statement,
                Err(none) => {
                    return failed(
                        ErrorCode::RequestFailed,
                        none.describe().to_string(),
                    );
                }
            };
            PlanOf::Scratch {
                name: describe_scratch_file(&uri),
                statement,
            }
        }
        false => match find_model_to_plan(state, &uri) {
            Ok(of) => of,
            Err(refused) => return Some(refused(id)),
        },
    };
    let Some(analysis) = state.analysis.clone() else {
        let not_ready = describe_project_not_ready(state.phase, &state.status_message);
        return Some(refuse_no_lineage(id, not_ready));
    };
    let wait = find_wait(state, &uri, Road::Asked);
    if let Wait::Refused(sentence) = wait {
        return Some(refuse_unread_save(id, sentence));
    }
    let job = PlanJob {
        id: id.clone(),
        kind,
        params,
        analysis,
        of,
        token: Arc::new(CancelToken::default()),
        full_reads: state.full_reads,
    };
    cancel_previews(connection, state);
    state.running.insert(id, job.token.clone());
    match wait {
        Wait::Read => send_plan_job(state, job),
        Wait::Goes | Wait::Refused(_) => {
            state.waiting_plans.push((Instant::now() + SAVE_WAIT, job));
        }
    }
    None
}

/// With the newest analysis, which read the save it may have waited for.
fn send_plan_job(state: &mut State, job: PlanJob) {
    let job = match state.analysis.as_ref() {
        Some(analysis) => PlanJob {
            analysis: analysis.clone(),
            ..job
        },
        None => job,
    };
    let _ = state.live_commands.send(LiveCommand::Plan(Box::new(job)));
}

/// The statement on the line, through the guard here and sent by the live worker;
/// `Some` when it is answered at once. Replaces any running preview.
fn start_scratch_run(
    connection: &Connection,
    state: &mut State,
    request: Request,
) -> Option<Response> {
    let id = request.id.clone();
    let failed = |code: ErrorCode, message: String| {
        Some(Response::new_err(id.clone(), code as i32, message))
    };
    let params = match read_scratch_run_params(state, request) {
        Ok(params) => params,
        Err((code, message)) => return failed(code, message),
    };
    let text = read_text_on_screen(state, &params.text_document.uri);
    let at = Utf16Position {
        line: params.line,
        character: params.character,
    };
    let statement = match find_scratch_statement(&text, at, state.analysis.as_ref()) {
        Ok(statement) => statement,
        Err(none) => {
            return failed(ErrorCode::RequestFailed, none.describe().to_string());
        }
    };
    let asked = TargetAsked {
        method: method::RUN_SCRATCH,
        target: params.target.clone(),
        accepted: params.accepted.clone(),
    };
    let run_on = match prepare_run_on(state, asked) {
        Ok(run_on) => run_on,
        Err((code, message)) => return failed(code, message),
    };
    cancel_previews(connection, state);
    let job = prepare_scratch_job(state, id.clone(), &params, text, statement, run_on);
    if let Some(answer) = refuse_scratch_statement(&job.step(&job.statement)) {
        return Some(respond_with(id, answer));
    }
    state.running.insert(id, job.token.clone());
    let _ = state
        .live_commands
        .send(LiveCommand::Scratch(Box::new(job)));
    None
}

/// A run of the selection or the whole file: its statements are found and counted here,
/// and sent one after another by the live worker.
fn start_scratch_file_run(
    connection: &Connection,
    state: &mut State,
    request: Request,
) -> Option<Response> {
    let id = request.id.clone();
    let failed = |code: ErrorCode, message: String| {
        Some(Response::new_err(id.clone(), code as i32, message))
    };
    let params: ScratchFileRunParams = match read_live_params(state, request) {
        Ok(params) => params,
        Err((code, message)) => return failed(code, message),
    };
    let uri = &params.text_document.uri;
    if let Some(refusal) = refuse_scratch_file(state, uri) {
        return failed(ErrorCode::RequestFailed, refusal);
    }
    let text = read_text_on_screen(state, uri);
    let name = describe_scratch_file(uri);
    let names = state
        .analysis
        .as_ref()
        .map(prepare_project_names)
        .unwrap_or_default();
    let plan = match plan_run(&text, &name, &params.selections, &names) {
        Ok(plan) => plan,
        Err(refusal) => return failed(ErrorCode::RequestFailed, refusal.to_string()),
    };
    let asked = TargetAsked {
        method: method::RUN_SCRATCH_FILE,
        target: params.target.clone(),
        accepted: params.accepted.clone(),
    };
    let run_on = match prepare_run_on(state, asked) {
        Ok(run_on) => run_on,
        Err((code, message)) => return failed(code, message),
    };
    cancel_previews(connection, state);
    let first_result_id = state.next_result_id + 1;
    state.next_result_id += plan.statements.len() as u32;
    let job = ScratchRunJob {
        id: id.clone(),
        progress_token: params.progress_token.clone(),
        first_result_id,
        name,
        plan,
        run_on,
        row_limit: params.row_limit.clamp(1, 5_000),
        timeout_seconds: params.timeout_seconds.clamp(1, 600),
        token: Arc::new(CancelToken::default()),
    };
    state.running.insert(id, job.token.clone());
    let _ = state
        .live_commands
        .send(LiveCommand::ScratchRun(Box::new(job)));
    None
}

/// The params of a request that needs the server up and live.
fn read_live_params<T: serde::de::DeserializeOwned>(
    state: &State,
    request: Request,
) -> Result<T, (ErrorCode, String)> {
    if state.shutdown_requested {
        return Err((ErrorCode::InvalidRequest, "shutting down".to_string()));
    }
    let params: T = serde_json::from_value(request.params).map_err(|error| {
        let message = format!("invalid params for {}: {error}", request.method);
        (ErrorCode::InvalidParams, message)
    })?;
    match state.live.phase == ConnectionPhase::Live {
        true => Ok(params),
        false => Err((ErrorCode::RequestFailed, PREVIEW_OFFLINE.to_string())),
    }
}

/// The params of a run, once the server is up, live, and the file is one to run.
fn read_scratch_run_params(
    state: &State,
    request: Request,
) -> Result<ScratchRunParams, (ErrorCode, String)> {
    if state.shutdown_requested {
        return Err((ErrorCode::InvalidRequest, "shutting down".to_string()));
    }
    let params: ScratchRunParams =
        serde_json::from_value(request.params).map_err(|error| {
            let message = format!("invalid params for {}: {error}", request.method);
            (ErrorCode::InvalidParams, message)
        })?;
    if state.live.phase != ConnectionPhase::Live {
        return Err((ErrorCode::RequestFailed, PREVIEW_OFFLINE.to_string()));
    }
    match refuse_scratch_file(state, &params.text_document.uri) {
        Some(refusal) => Err((ErrorCode::RequestFailed, refusal)),
        None => Ok(params),
    }
}

/// The target a run asks for, and what the person accepted for it.
struct TargetAsked {
    /// The request that asks, for its error.
    method: &'static str,
    target: Option<String>,
    accepted: Option<AcceptedTarget>,
}

/// The editor's live connection, or the other target the run asks for, once the
/// person has said where it connects.
fn prepare_run_on(
    state: &State,
    asked: TargetAsked,
) -> Result<RunOn, (ErrorCode, String)> {
    let editor_target = state
        .connection
        .as_ref()
        .and_then(find_target)
        .unwrap_or_default();
    let Some(target) = find_other_target(&editor_target, asked.target) else {
        return Ok(RunOn::Editor {
            target: editor_target,
        });
    };
    let Some(accepted) = asked.accepted else {
        let message = format!(
            "invalid params for {}: running on target {target} needs the host, port and \
             user the user accepted for it.",
            asked.method
        );
        return Err((ErrorCode::InvalidParams, message));
    };
    let Some(analysis) = state.analysis.clone() else {
        let not_ready = describe_project_not_ready(state.phase, &state.status_message);
        return Err((ErrorCode::RequestFailed, not_ready.message));
    };
    Ok(RunOn::Elsewhere(OtherTarget {
        target,
        accepted,
        analysis,
        driver_path: state.driver_path.clone(),
        full_reads: ReadCount(state.full_reads),
    }))
}

fn prepare_scratch_job(
    state: &mut State,
    id: RequestId,
    params: &ScratchRunParams,
    text: String,
    statement: ScratchStatement,
    run_on: RunOn,
) -> ScratchJob {
    state.next_result_id += 1;
    ScratchJob {
        id,
        result_id: state.next_result_id,
        name: describe_scratch_file(&params.text_document.uri),
        text,
        statement,
        run_on,
        row_limit: params.row_limit.clamp(1, 5_000),
        timeout_seconds: params.timeout_seconds.clamp(1, 600),
        token: Arc::new(CancelToken::default()),
    }
}

/// The answer with `value` as its result; an internal error when it cannot be written
/// as JSON.
pub(crate) fn respond_with(id: RequestId, value: impl Serialize) -> Response {
    match serde_json::to_value(value) {
        Ok(value) => Response::new_ok(id, value),
        Err(error) => {
            Response::new_err(id, ErrorCode::InternalError as i32, error.to_string())
        }
    }
}

/// The target a run asks for when it is not the editor's own: none, an empty one and
/// the editor's mean the live connection.
fn find_other_target(editor_target: &str, asked: Option<String>) -> Option<String> {
    let asked = asked?.trim().to_string();
    (!asked.is_empty() && asked != editor_target).then_some(asked)
}

/// Where a run on another target would connect: the editor's own target is answered at
/// once, another one by the live worker once the project is resolved under it.
fn start_run_target(state: &mut State, request: Request) -> Option<Response> {
    let id = request.id.clone();
    let failed = |code: ErrorCode, message: String| {
        Some(Response::new_err(id.clone(), code as i32, message))
    };
    if state.shutdown_requested {
        return failed(ErrorCode::InvalidRequest, "shutting down".to_string());
    }
    let params: RunTargetParams = match serde_json::from_value(request.params) {
        Ok(params) => params,
        Err(error) => {
            let message = format!("invalid params for {}: {error}", request.method);
            return failed(ErrorCode::InvalidParams, message);
        }
    };
    let Some(status) = &state.connection else {
        return failed(
            ErrorCode::RequestFailed,
            "dbt S2 is still reading the project; try again when it is ready."
                .to_string(),
        );
    };
    let editor_target = find_target(status).unwrap_or_default();
    let Some(target) = find_other_target(&editor_target, Some(params.target)) else {
        return Some(respond_with(id, describe_connection_target(status)));
    };
    let job = DescribeTargetJob {
        id: id.clone(),
        target,
        full_reads: ReadCount(state.full_reads),
        token: Arc::new(CancelToken::default()),
    };
    state.running.insert(id, job.token.clone());
    let _ = state
        .live_commands
        .send(LiveCommand::DescribeTarget(Box::new(job)));
    None
}

/// A model or snapshot is previewed, and only SQL is run; a file of the project is not
/// told apart before the project is read.
fn refuse_scratch_file(state: &State, uri: &str) -> Option<String> {
    refuse_scratch_path(
        &state.root,
        state.analysis.as_ref(),
        (state.phase, &state.status_message),
        uri,
    )
}

fn refuse_scratch_path(
    root: &std::path::Path,
    analysis: Option<&Analysis>,
    (phase, status_message): (Option<StatusPhase>, &str),
    uri: &str,
) -> Option<String> {
    let path = path_from_uri(uri)?;
    let name = describe_scratch_file(uri);
    if path.extension().and_then(|extension| extension.to_str()) != Some("sql") {
        return Some(format!(
            "{name} is not a SQL file: Run Statement runs statements of .sql files."
        ));
    }
    let Some(analysis) = analysis else {
        return path.starts_with(root).then(|| match phase {
            None | Some(StatusPhase::Indexing) => PROJECT_NOT_READ.to_string(),
            Some(_) => describe_project_not_ready(phase, status_message).message,
        });
    };
    let node = analysis.find_project_node(analysis.node_of_file(&path)?)?;
    let kind = match node.kind {
        s2_project::NodeKind::Model => "model",
        s2_project::NodeKind::Snapshot => "snapshot",
        _ => return None,
    };
    Some(format!(
        "{name} is a {kind} of this project: use Preview Model to see its rows."
    ))
}

/// Hands the check to the live worker, or holds it while a save of its model is being
/// read; a newer check of the same file cancels the older one. `Some` when it is
/// answered at once.
fn start_check(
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
    let params: CheckParams = match serde_json::from_value(request.params) {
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
    let Some(node) = analysis.node_of_file(&path).cloned() else {
        return failed(
            ErrorCode::RequestFailed,
            "This is not a model of this project.".to_string(),
        );
    };
    let analysis = analysis.clone();
    let wait = find_wait(state, &uri, Road::Asked);
    if let Wait::Refused(sentence) = wait {
        return Some(refuse_unread_save(id, sentence));
    }
    cancel_checks(connection, state, Some(&uri));
    let job = CheckJob {
        id,
        uri,
        node,
        params,
        analysis,
        token: Arc::new(CancelToken::default()),
        full_reads: state.full_reads,
    };
    match wait {
        Wait::Read => hand_check_to_live_worker(state, job),
        Wait::Goes | Wait::Refused(_) => {
            state.checks.waiting.push((Instant::now() + SAVE_WAIT, job));
        }
    }
    None
}

/// The save was announced and not read yet, or the file on disk is not the text the
/// analysis read: the editor may ask before its save notification arrives.
fn is_save_unread(state: &State, path: &std::path::Path) -> bool {
    if state.unread_saves.contains_key(path) {
        return true;
    }
    let analysed = state.analysis.as_ref().and_then(|analysis| {
        let node = analysis.node_of_file(path)?;
        analysis
            .file_index(node)
            .map(|file| file.template.as_str().to_string())
    });
    match (analysed, std::fs::read_to_string(path)) {
        (Some(analysed), Ok(on_disk)) => analysed != on_disk,
        _ => false,
    }
}

/// What asks whether a request goes on: it was just made, or what ended its wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Road {
    /// The request was just made.
    Asked,
    /// A reading was published.
    Published,
    /// The project could not be read at all.
    ReadFailed,
    /// The 5 s are over.
    TimeOut,
}

/// What a request does on its road.
enum Wait {
    /// The reading holds its save: it goes on, with the newest analysis.
    Read,
    /// A reading that may bring its text is on its way, or the editor's save notification
    /// may still come: it waits on.
    Goes,
    /// Nothing is sent: this is why.
    Refused(String),
}

fn hash_text_of(path: &std::path::Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let text = std::fs::read_to_string(path).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    Some(hasher.finish())
}

/// What is known about a request's file when its road asks.
#[derive(Debug, Clone, Copy, Default)]
struct SaveFacts {
    /// The saved text is not the text of the reading that is served.
    unread: bool,
    /// A save of it was announced and no reading was published for it yet.
    on_its_way: bool,
    /// The text on disk is one a published reading did not serve.
    failed_text: bool,
    /// The served reading is the older one, kept because the project does not compile.
    stale: bool,
    /// The project could not be read at all.
    unreadable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Read,
    Goes,
    NotCompiling,
    NotRead,
}

fn decide_wait(facts: SaveFacts, road: Road) -> Verdict {
    if !facts.unread {
        return Verdict::Read;
    }
    if facts.on_its_way {
        return match road {
            Road::TimeOut => Verdict::NotRead,
            _ => Verdict::Goes,
        };
    }
    let read_just_failed = match road {
        Road::ReadFailed => true,
        Road::Published | Road::TimeOut => facts.stale,
        Road::Asked => false,
    };
    if read_just_failed || facts.unreadable || facts.failed_text {
        return Verdict::NotCompiling;
    }
    match road {
        Road::TimeOut => Verdict::NotRead,
        Road::Asked | Road::Published | Road::ReadFailed => Verdict::Goes,
    }
}

fn find_wait(state: &State, uri: &str, road: Road) -> Wait {
    let Some(path) = path_from_uri(uri) else {
        return Wait::Read;
    };
    let facts = SaveFacts {
        unread: is_save_unread(state, &path),
        on_its_way: state.unread_saves.contains_key(&path),
        failed_text: state
            .failed_saves
            .get(&path)
            .is_some_and(|hash| Some(*hash) == hash_text_of(&path)),
        stale: state.analysis.as_ref().is_some_and(Analysis::is_stale),
        unreadable: state.phase == Some(StatusPhase::Error),
    };
    let shown = path.strip_prefix(&state.root).unwrap_or(&path);
    match decide_wait(facts, road) {
        Verdict::Read => Wait::Read,
        Verdict::Goes => Wait::Goes,
        Verdict::NotCompiling => Wait::Refused(format!(
            "Not sent: {} changed since dbt S2 last read the project, and the project \
             does not compile now. Fix what Problems shows, then try again.",
            shown.display()
        )),
        Verdict::NotRead => Wait::Refused(format!(
            "Not sent: {} changed since dbt S2 last read the project. Try again once it \
             is read.",
            shown.display()
        )),
    }
}

/// Previews, checks, explains and profiles that wait for a save: each is sent when its
/// save is read, refused when it will not be, and kept waiting while another reading is
/// on its way. Only the ones whose time is up go on a `Road::TimeOut`.
fn release_waiting(connection: &Connection, state: &mut State, road: Road) {
    let now = Instant::now();
    let decide = |state: &State, uri: &str, deadline: Instant| match road {
        Road::TimeOut if deadline > now => Wait::Goes,
        _ => find_wait(state, uri, road),
    };
    for waiting in std::mem::take(&mut state.waiting) {
        let uri = waiting.params.text_document.uri.clone();
        match decide(state, &uri, waiting.deadline) {
            Wait::Read => hand_to_live_worker(connection, state, waiting),
            Wait::Goes => state.waiting.push(waiting),
            Wait::Refused(sentence) => {
                send(connection, refuse_unread_save(waiting.id, sentence));
            }
        }
    }
    for (deadline, job) in std::mem::take(&mut state.checks.waiting) {
        match decide(state, &job.uri, deadline) {
            Wait::Read => hand_check_to_live_worker(state, job),
            Wait::Goes => state.checks.waiting.push((deadline, job)),
            Wait::Refused(sentence) => {
                send(connection, refuse_unread_save(job.id, sentence));
            }
        }
    }
    for (deadline, job) in std::mem::take(&mut state.waiting_plans) {
        let uri = job.params.text_document.uri.clone();
        match decide(state, &uri, deadline) {
            Wait::Read => send_plan_job(state, job),
            Wait::Goes => state.waiting_plans.push((deadline, job)),
            Wait::Refused(sentence) => {
                state.running.remove(&job.id);
                send(connection, refuse_unread_save(job.id, sentence));
            }
        }
    }
}

fn refuse_unread_save(id: RequestId, refusal: String) -> Response {
    Response::new_err(id, ErrorCode::RequestFailed as i32, refusal)
}

fn hand_check_to_live_worker(state: &mut State, job: CheckJob) {
    let job = match state.analysis.as_ref() {
        Some(analysis) => CheckJob {
            analysis: analysis.clone(),
            ..job
        },
        None => job,
    };
    state
        .checks
        .running
        .insert(job.id.clone(), (job.uri.clone(), job.token.clone()));
    let _ = state.live_commands.send(LiveCommand::Check(Box::new(job)));
}

/// Of one file, or of every file.
fn cancel_checks(connection: &Connection, state: &mut State, uri: Option<&str>) {
    let applies = |of: &str| uri.is_none_or(|uri| uri == of);
    for (of, token) in state.checks.running.values() {
        if applies(of) {
            token.cancel();
        }
    }
    let (cancelled, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut state.checks.waiting)
        .into_iter()
        .partition(|(_, job)| applies(&job.uri));
    state.checks.waiting = kept;
    for (_, job) in cancelled {
        send(connection, answer_check_cancelled(job.id));
    }
}

fn cancel_check(connection: &Connection, state: &mut State, id: &RequestId) {
    if let Some(position) = state
        .checks
        .waiting
        .iter()
        .position(|(_, job)| job.id == *id)
    {
        let (_, job) = state.checks.waiting.remove(position);
        return send(connection, answer_check_cancelled(job.id));
    }
    if let Some((_, token)) = state.checks.running.get(id) {
        token.cancel();
    }
}

fn answer_check_cancelled(id: RequestId) -> Response {
    Response::new_err(
        id,
        ErrorCode::RequestCanceled as i32,
        "A newer check of this file replaced this one.".to_string(),
    )
}

/// Keeps the engine's columns and problems, publishes them, and answers.
fn finish_check(connection: &Connection, state: &mut State, done: CheckDone) {
    state.checks.running.remove(&done.id);
    let current = describe_current_connection(state);
    let engine = done
        .engine
        .filter(|checked| current.as_deref() == Some(checked.connection.as_str()));
    if let Some(engine) = engine {
        let mut types = (*state.checks.engine).clone();
        types.insert(done.node.clone(), engine);
        state.checks.engine = Arc::new(types);
        state.analysis = state
            .analysis
            .as_ref()
            .map(|analysis| analysis.with_engine_types(state.checks.engine.clone()));
    }
    if let Some(diagnostics) = done.diagnostics {
        state.checks.problems.insert(
            done.uri.clone(),
            (done.node.clone(), done.sql_hash, diagnostics),
        );
        republish_diagnostics(connection, state, &done.uri);
    }
    send(connection, prepare_response(done.id, done.answer));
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

fn prepare_job(state: &State, waiting: &WaitingPreview) -> Option<PreviewJob> {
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
        token: waiting.token.clone(),
        full_reads: state.full_reads,
    })
}

fn hand_to_live_worker(
    connection: &Connection,
    state: &mut State,
    waiting: WaitingPreview,
) {
    let Some(job) = prepare_job(state, &waiting) else {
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

fn answer_cancelled(connection: &Connection, state: &State, waiting: WaitingPreview) {
    let target = state
        .connection
        .as_ref()
        .and_then(find_target)
        .unwrap_or_default();
    let response = match prepare_job(state, &waiting) {
        Some(job) => {
            let result = prepare_cancelled_before_start(&job, &target);
            respond_with(waiting.id, result)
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
    answer_cancelled_plans(connection, state);
}

fn cancel_previews(connection: &Connection, state: &mut State) {
    for token in state.running.values() {
        token.cancel();
    }
    for waiting in std::mem::take(&mut state.waiting) {
        answer_cancelled(connection, state, waiting);
    }
    answer_cancelled_plans(connection, state);
}

/// Explains and profiles cancelled while they wait for a save stop waiting.
fn answer_cancelled_plans(connection: &Connection, state: &mut State) {
    let (cancelled, waiting): (Vec<_>, Vec<_>) =
        std::mem::take(&mut state.waiting_plans)
            .into_iter()
            .partition(|(_, job)| job.token.is_cancelled());
    state.waiting_plans = waiting;
    let target = state
        .connection
        .as_ref()
        .and_then(find_target)
        .unwrap_or_default();
    for (_, job) in cancelled {
        state.running.remove(&job.id);
        let result = prepare_cancelled_plan(&job, &target);
        send(connection, respond_with(job.id, result));
    }
}

fn refresh_code_lenses(connection: &Connection, state: &mut State) {
    if state.refreshes.code_lenses == Refresh::Supported {
        ask_to_refresh(connection, state, "workspace/codeLens/refresh");
    }
}

/// Colours and hints follow the newest analysis.
fn refresh_reading_aids(connection: &Connection, state: &mut State) {
    if state.refreshes.colours == Refresh::Supported {
        ask_to_refresh(connection, state, "workspace/semanticTokens/refresh");
    }
    refresh_inlay_hints(connection, state);
}

fn refresh_inlay_hints(connection: &Connection, state: &mut State) {
    if state.refreshes.inlay_hints == Refresh::Supported {
        ask_to_refresh(connection, state, "workspace/inlayHint/refresh");
    }
}

fn ask_to_refresh(connection: &Connection, state: &mut State, method: &str) {
    state.requests_sent += 1;
    let id = RequestId::from(format!("dbt-s2-refresh-{}", state.requests_sent));
    send(
        connection,
        Request::new(id, method.to_string(), Value::Null),
    );
}

fn apply_editor_options(
    connection: &Connection,
    state: &mut State,
    commands: &crossbeam_channel::Sender<WorkerCommand>,
    options: EditorOptions,
) {
    let hints_changed = options.inlay_hints != state.editor.inlay_hints;
    let style_changed = options.style != state.editor.style;
    state.editor = options;
    if hints_changed {
        refresh_inlay_hints(connection, state);
    }
    if style_changed {
        let _ = commands.send(WorkerCommand::StyleEnabled(state.editor.style.enabled));
    }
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
    let kept = kept.find(params.result_id).ok_or_else(replaced)?;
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

/// `Run · Explain` above each statement of a scratch file, while live.
fn prepare_scratch_lenses(state: &State, uri: &str) -> Vec<CodeLens> {
    if state.live.phase != ConnectionPhase::Live {
        return Vec::new();
    }
    let text = read_text_on_screen(state, uri);
    let lens = |line: u32, character: u32, title: &str, name: &str| CodeLens {
        range: Range::new(Position::new(line, 0), Position::new(line, 0)),
        command: Some(Command {
            title: title.to_string(),
            command: name.to_string(),
            arguments: Some(vec![
                Value::String(uri.to_string()),
                Value::from(line),
                Value::from(character),
            ]),
        }),
        data: None,
    };
    gather_scratch_statements(&text, state.analysis.as_ref())
        .into_iter()
        .flat_map(|statement| {
            let Utf16Position { line, character } = statement.position;
            [
                lens(line, character, "Run", command::RUN_SCRATCH),
                lens(line, character, "Explain", command::EXPLAIN),
            ]
        })
        .collect()
}

/// `Preview · Explain` on the first line, `Preview <cte>` where each main-query CTE
/// starts.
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
    let mut lenses = vec![
        lens(
            0,
            "Preview".to_string(),
            command::PREVIEW_MODEL,
            vec![Value::String(uri.to_string())],
        ),
        lens(
            0,
            "Explain".to_string(),
            command::EXPLAIN,
            vec![Value::String(uri.to_string())],
        ),
    ];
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

/// One quick fix per fix a diagnostic carries, as an edit of the document version its
/// diagnostics were published for; none when the text moved on since.
fn prepare_fix_actions(
    state: &State,
    uri: &Uri,
    diagnostics: &[Diagnostic],
) -> Vec<CodeActionOrCommand> {
    let version = match state.documents.find(uri.as_str()) {
        Some(document) => {
            let published = state.published_versions.get(uri.as_str());
            if published != Some(&Some(document.version)) {
                return Vec::new();
            }
            Some(document.version)
        }
        None => None,
    };
    let mut actions = Vec::new();
    for diagnostic in diagnostics {
        let fixes = read_fix_data(diagnostic);
        let preferred = fixes.len() == 1;
        for fix in fixes {
            let edit = TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version,
                },
                edits: vec![OneOf::Left(TextEdit {
                    range: to_lsp_range(fix.range),
                    new_text: fix.new_text,
                })],
            };
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: fix.title,
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![diagnostic.clone()]),
                edit: Some(WorkspaceEdit {
                    document_changes: Some(DocumentChanges::Edits(vec![edit])),
                    ..WorkspaceEdit::default()
                }),
                is_preferred: preferred.then_some(true),
                ..CodeAction::default()
            }));
        }
    }
    actions
}

/// What a request on one file is answered from: the analysis of its text on screen
/// when there is one, and how the text that analysis read maps to the text on screen.
struct DocumentView {
    analysis: Analysis,
    /// `None` when nothing maps: the file is not open, or its text is the analysed one.
    texts: Option<(SqlText, SqlText)>,
    change: TextChange,
    uri: String,
    note: Option<Stale>,
}

fn prepare_view(state: &State, analysis: &Analysis, uri: &str) -> DocumentView {
    let saved = DocumentView {
        analysis: analysis.clone(),
        texts: None,
        change: TextChange::between("", ""),
        uri: uri.to_string(),
        note: None,
    };
    let Some(document) = state.documents.find(uri) else {
        return saved;
    };
    let buffer = state.buffers.get(uri);
    let analysed = buffer.and_then(|buffer| buffer.analysed.as_ref());
    let (overlaid, analysed_text) = match analysed {
        Some(analysed) => (
            analysis.with_buffer(analysed.buffer.clone()),
            analysed.text.clone(),
        ),
        None => {
            let Some(file) = find_file(analysis, uri) else {
                return saved;
            };
            (analysis.clone(), file.template.as_str().to_string())
        }
    };
    let change = TextChange::between(&analysed_text, &document.text);
    let blocked = buffer.is_some_and(|buffer| {
        buffer
            .blocked
            .as_ref()
            .is_some_and(|blocked| !matches!(blocked.reason, Blocked::Failed { .. }))
    });
    let incomplete = buffer.is_some_and(|buffer| buffer.incomplete.is_some());
    let note = match (change.is_none(), blocked, incomplete, state.reading_again) {
        (true, ..) => None,
        (false, true, _, _) => Some(Stale::JinjaIncomplete),
        (false, false, true, _) => Some(Stale::SqlIncomplete),
        (false, false, false, true) => Some(Stale::ProjectReading),
        (false, false, false, false) => None,
    };
    DocumentView {
        analysis: overlaid,
        texts: (!change.is_none())
            .then(|| (SqlText::new(&analysed_text), SqlText::new(&document.text))),
        change,
        uri: uri.to_string(),
        note,
    }
}

/// The analysis with the text on screen of the open file defining `node`, if any.
fn prepare_node_view(
    state: &State,
    analysis: &Analysis,
    node: &s2_project::NodeId,
) -> Analysis {
    let open = state.buffers.iter().find_map(|(uri, buffer)| {
        let analysed = buffer.analysed.as_ref()?;
        (analysed.buffer.node.id == *node && state.documents.find(uri).is_some())
            .then(|| analysed.buffer.clone())
    });
    match open {
        Some(buffer) => analysis.with_buffer(buffer),
        None => analysis.clone(),
    }
}

impl DocumentView {
    /// From the text on screen to the analysed text; `None` inside the change.
    fn position_back(&self, position: Position) -> Option<Position> {
        let Some((analysed, on_screen)) = &self.texts else {
            return Some(position);
        };
        let offset = on_screen.byte_offset_of_utf16(Utf16Position {
            line: position.line,
            character: position.character,
        })?;
        let moved = analysed.utf16_position(self.change.back(offset)?);
        Some(Position::new(moved.line, moved.character))
    }

    fn range_back(&self, range: TextRange) -> Option<TextRange> {
        let Some((analysed, on_screen)) = &self.texts else {
            return Some(range);
        };
        let span = span_of(on_screen, range)?;
        Some(range_of(analysed, self.change.back_span(span)?))
    }

    fn range_forward(&self, range: TextRange) -> Option<TextRange> {
        let Some((analysed, on_screen)) = &self.texts else {
            return Some(range);
        };
        let span = span_of(analysed, range)?;
        Some(range_of(on_screen, self.change.forward_span(span)?))
    }

    fn lsp_range_forward(&self, range: Range) -> Option<Range> {
        let Some((analysed, on_screen)) = &self.texts else {
            return Some(range);
        };
        move_range(&self.change, analysed, on_screen, range)
    }

    /// Places in this file move with the text; those on changed text are left out.
    fn locations_forward(&self, locations: Vec<FileLocation>) -> Vec<FileLocation> {
        locations
            .into_iter()
            .filter_map(|location| match location.uri == self.uri {
                true => Some(FileLocation {
                    range: self.range_forward(location.range)?,
                    ..location
                }),
                false => Some(location),
            })
            .collect()
    }

    fn symbols_forward(&self, symbols: Vec<DocumentSymbol>) -> Vec<DocumentSymbol> {
        symbols
            .into_iter()
            .filter_map(|symbol| {
                Some(DocumentSymbol {
                    range: self.lsp_range_forward(symbol.range)?,
                    selection_range: self.lsp_range_forward(symbol.selection_range)?,
                    ..symbol
                })
            })
            .collect()
    }

    fn lenses_forward(&self, lenses: Vec<CodeLens>) -> Vec<CodeLens> {
        lenses
            .into_iter()
            .filter_map(|lens| {
                Some(CodeLens {
                    range: self.lsp_range_forward(lens.range)?,
                    ..lens
                })
            })
            .collect()
    }

    fn chunk_plan_forward(&self, uri: &str, mut plan: ChunkPlanView) -> ChunkPlanView {
        for input in &mut plan.inputs {
            if input.uri != uri {
                continue;
            }
            if let Some(range) = self.range_forward(input.range) {
                input.range = range;
            }
        }
        plan
    }

    /// Links into this file move with the text; one into the change becomes plain
    /// text.
    fn links_forward(&self, markdown: String) -> String {
        match &self.texts {
            Some((analysed, on_screen)) => {
                move_links(markdown, &self.uri, analysed, on_screen, &self.change)
            }
            None => markdown,
        }
    }

    fn add_note(&self, markdown: String) -> String {
        match self.note {
            Some(why) => add_stale_line(&markdown, why),
            None => markdown,
        }
    }
}

fn span_of(text: &SqlText, range: TextRange) -> Option<s2_sourcemap::TextSpan> {
    let offset = |position: TextPosition| {
        text.byte_offset_of_utf16(Utf16Position {
            line: position.line,
            character: position.character,
        })
    };
    Some(s2_sourcemap::TextSpan::new(
        offset(range.start)?,
        offset(range.end)?,
    ))
}

/// Links into this file move with the text; one into the change becomes plain
/// text.
fn move_links(
    markdown: String,
    uri: &str,
    analysed: &SqlText,
    on_screen: &SqlText,
    change: &TextChange,
) -> String {
    let target = format!("]({uri}#L");
    let mut moved = String::with_capacity(markdown.len());
    let mut rest = markdown.as_str();
    while let Some(found) = rest.find(&target) {
        let Some(name_start) = rest[..found].rfind('[') else {
            break;
        };
        let after = &rest[found + target.len()..];
        let Some(close) = after.find(')') else {
            break;
        };
        let place = &after[..close];
        let (line, character) = match place.split_once(',') {
            Some((line, character)) => (line, character),
            None => (place, "1"),
        };
        let (Ok(line), Ok(character)) = (line.parse::<u32>(), character.parse::<u32>())
        else {
            break;
        };
        let name = &rest[name_start + 1..found];
        let offset = analysed.byte_offset_of_utf16(Utf16Position {
            line: line.saturating_sub(1),
            character: character.saturating_sub(1),
        });
        let point = offset.map(|offset| s2_sourcemap::TextSpan::new(offset, offset));
        let mapped = point.and_then(|point| change.forward_span(point));
        moved.push_str(&rest[..name_start]);
        match mapped {
            Some(point) => {
                let at = on_screen.utf16_position(point.start);
                let place = match at.character {
                    0 => format!("L{}", at.line + 1),
                    character => format!("L{},{}", at.line + 1, character + 1),
                };
                moved.push_str(&format!("[{name}]({uri}#{place})"));
            }
            None => moved.push_str(name),
        }
        rest = &after[close + 1..];
    }
    moved.push_str(rest);
    moved
}

/// The text the editor shows: the open document, else the file as saved.
fn read_text_on_screen(state: &State, uri: &str) -> String {
    if let Some(document) = state.documents.find(uri) {
        return document.text.clone();
    }
    if let Some(file) = state
        .analysis
        .as_ref()
        .and_then(|analysis| find_file(analysis, uri))
    {
        return file.template.as_str().to_string();
    }
    path_from_uri(uri)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
}

fn with_on_screen<T>(
    state: &State,
    uri: &str,
    answer: impl FnOnce(&OnScreen) -> T,
) -> T {
    with_view(state, uri, |on_screen, _| answer(on_screen))
}

/// As `with_on_screen`, with how the analysis of the file relates to the text.
fn with_view<T>(
    state: &State,
    uri: &str,
    answer: impl FnOnce(&OnScreen, Option<&DocumentView>) -> T,
) -> T {
    let project = state.analysis.as_ref();
    let view = project
        .filter(|analysis| find_file(analysis, uri).is_some())
        .map(|analysis| prepare_view(state, analysis, uri));
    let text = read_text_on_screen(state, uri);
    let model = view.as_ref().and_then(|view| {
        Some(ModelView {
            analysis: &view.analysis,
            file: find_file(&view.analysis, uri)?,
            change: &view.change,
        })
    });
    let macros_before_project = match project {
        Some(_) => None,
        None => Some(
            state
                .macros_before_project
                .get_or_init(|| read_macro_names(&state.root)),
        ),
    };
    answer(
        &OnScreen {
            text: &text,
            model,
            project,
            macros_before_project,
        },
        view.as_ref(),
    )
}

/// The problems of the text on screen, and the ones of them the editor shows.
fn find_problems(state: &State, uri: &str) -> (Vec<Diagnostic>, Vec<Diagnostic>) {
    let saved = state
        .saved_diagnostics
        .get(uri)
        .cloned()
        .unwrap_or_default();
    let Some(document) = state.documents.find(uri) else {
        return (saved.clone(), saved);
    };
    let on_screen = &document.text;
    let saved_text = state
        .analysis
        .as_ref()
        .and_then(|analysis| find_file(analysis, uri))
        .map(|file| file.template.as_str().to_string());
    let saved_moved = match &saved_text {
        Some(text) => move_diagnostics(&saved, text, on_screen),
        None => saved.clone(),
    };
    let found = compose_buffer_problems(state, uri)
        .map_or_else(|| saved_moved.clone(), |(found, _)| found);
    let published = state.buffers.get(uri).and_then(|buffer| {
        buffer
            .published
            .as_ref()
            .filter(|_| state.as_you_type == AsYouType::Diagnostics)
    });
    let shown = match published {
        Some((text, published)) => move_diagnostics(published, text, on_screen),
        None => saved_moved,
    };
    (found, shown)
}

/// The list at the cursor, on any file, from what the last analysis left.
fn answer_completion(state: &State, request: &Request) -> Answer {
    let params: CompletionParams = parse(request)?;
    let at = &params.text_document_position;
    let uri = at.text_document.uri.as_str();
    let trigger = match &params.context {
        Some(CompletionContext {
            trigger_kind: CompletionTriggerKind::TRIGGER_CHARACTER,
            trigger_character: Some(character),
        }) => character
            .chars()
            .next()
            .map_or(Trigger::Invoked, Trigger::Character),
        _ => Trigger::Invoked,
    };
    let path = path_from_uri(uri).unwrap_or_default();
    let unread: Vec<PathBuf> = state.unread_saves.keys().cloned().collect();
    let items = with_on_screen(state, uri, |on_screen| {
        let request = CompletionRequest {
            on_screen,
            position: at.position,
            file: &path,
            root: &state.root,
            trigger,
            models_as_ref: state.editor.completion.models_as_ref,
            unread: &unread,
        };
        let completion = gather_completion(&request);
        let text = on_screen.sql_text();
        completion
            .items
            .iter()
            .map(|(candidate, span)| prepare_item(candidate, *span, &text, uri))
            .collect::<Vec<CompletionItem>>()
    });
    reply(CompletionResponse::List(lsp_types::CompletionList {
        is_incomplete: false,
        items,
    }))
}

/// The card of an item, built as the hover of what it is.
fn answer_resolve(state: &State, request: &Request) -> Answer {
    let mut item: CompletionItem = parse(request)?;
    let Some((uri, thing)) = item.data.as_ref().and_then(read_subject) else {
        return reply(item);
    };
    let markdown = with_view(state, &uri, |on_screen, view| {
        if let CardOf::Declared { name, at } = &thing {
            let path = path_from_uri(&uri).unwrap_or_default();
            let card = describe_declared_name(on_screen.text, &path, name, *at)?;
            return Some(render_card(&card));
        }
        let context = CardContext {
            project: on_screen.project,
            model: on_screen.model.as_ref(),
            root: &state.root,
            vars: state.vars.as_deref(),
        };
        // The card is about the item, not about the text being typed: no stale line.
        let markdown = render_card(&describe_card(&thing, &context)?);
        Some(match view {
            Some(view) => view.links_forward(markdown),
            None => markdown,
        })
    });
    item.documentation = markdown.map(|value| {
        Documentation::MarkupContent(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        })
    });
    reply(item)
}

/// The parameters of the call around the cursor, the one being written marked.
fn answer_signature_help(state: &State, request: &Request) -> Answer {
    let params: SignatureHelpParams = parse(request)?;
    let at = &params.text_document_position_params;
    let uri = at.text_document.uri.as_str();
    let path = path_from_uri(uri).unwrap_or_default();
    let unread: Vec<PathBuf> = state.unread_saves.keys().cloned().collect();
    let help = with_on_screen(state, uri, |on_screen| {
        prepare_help(&CompletionRequest {
            on_screen,
            position: at.position,
            file: &path,
            root: &state.root,
            trigger: Trigger::Invoked,
            models_as_ref: state.editor.completion.models_as_ref,
            unread: &unread,
        })
    });
    reply(help.map(|help| {
        let units =
            |label: &str, byte: usize| label[..byte].encode_utf16().count() as u32;
        let documentation: Vec<&str> = help
            .purpose
            .iter()
            .chain(help.home.iter())
            .map(String::as_str)
            .collect();
        let active = help.active as u32;
        lsp_types::SignatureHelp {
            signatures: vec![SignatureInformation {
                parameters: Some(
                    help.parameters
                        .iter()
                        .map(|span| ParameterInformation {
                            label: ParameterLabel::LabelOffsets([
                                units(&help.label, span.start),
                                units(&help.label, span.end),
                            ]),
                            documentation: None,
                        })
                        .collect(),
                ),
                documentation: (!documentation.is_empty())
                    .then(|| Documentation::String(documentation.join("\n"))),
                active_parameter: Some(active),
                label: help.label.clone(),
            }],
            active_signature: Some(0),
            active_parameter: Some(active),
        }
    }))
}

/// Definition and references on the names of a routine, on any `.sql` file; `None` when
/// the name is none of those, and the other readings answer.
fn answer_routine_places(state: &State, request: &Request) -> Option<Answer> {
    let (uri, position, with_declaration) = match request.method.as_str() {
        GotoDefinition::METHOD => {
            let params: GotoDefinitionParams =
                serde_json::from_value(request.params.clone()).ok()?;
            let at = params.text_document_position_params;
            (at.text_document.uri.to_string(), at.position, None)
        }
        References::METHOD => {
            let params: ReferenceParams =
                serde_json::from_value(request.params.clone()).ok()?;
            let at = params.text_document_position;
            let declaration = params.context.include_declaration.into();
            (
                at.text_document.uri.to_string(),
                at.position,
                Some(declaration),
            )
        }
        _ => return None,
    };
    if !is_sql_uri(&uri) {
        return None;
    }
    let text = read_text_on_screen(state, &uri);
    let offset =
        s2_sql::SqlText::new(&text).byte_offset_of_utf16(s2_sql::Utf16Position {
            line: position.line,
            character: position.character,
        })?;
    let gather_routines = || state.routines.gather(&state.root, &state.documents);
    let found = find_routine_places(&PlacesAsk {
        text: &text,
        uri: &uri,
        offset,
        root: &state.root,
        documents: &state.documents,
        routines: &gather_routines,
        with_declaration,
    })?;
    Some(reply(found))
}

/// The card under the mouse, on any file; the editor shows a problem's own sentence
/// itself.
fn answer_hover(state: &State, request: &Request) -> Answer {
    let params: HoverParams = parse(request)?;
    let at = &params.text_document_position_params;
    let uri = at.text_document.uri.as_str();
    let (found, shown) = find_problems(state, uri);
    let placeholders = &state.placeholder_names;
    let path = path_from_uri(uri).unwrap_or_default();
    let routines = state.routines.gather(&state.root, &state.documents);
    let shown_card = with_view(state, uri, |on_screen, view| {
        let input = HoverInput {
            on_screen,
            position: at.position,
            file: &path,
            root: &state.root,
            vars: state.vars.as_deref(),
            placeholders,
            problems: Problems {
                found: &found,
                shown: &shown,
            },
            routines: &routines,
        };
        let found = find_card(&input)?;
        let markdown = render_card(&found.card);
        Some(match (found.from_analysis, view) {
            (true, Some(view)) => view.add_note(view.links_forward(markdown)),
            _ => markdown,
        })
    });
    let markdown = match (shown_card, state.analysis.as_ref()) {
        (Some(markdown), _) => Some(markdown),
        (None, Some(analysis)) => find_hover_reason(analysis, uri),
        (None, None) => {
            let not_ready =
                describe_project_not_ready(state.phase, &state.status_message);
            is_in_model_folder(uri).then_some(not_ready.message)
        }
    };
    reply(markdown.map(prepare_hover))
}

const READING_METHODS: [&str; 11] = [
    SemanticTokensFullRequest::METHOD,
    FoldingRangeRequest::METHOD,
    SelectionRangeRequest::METHOD,
    DocumentLinkRequest::METHOD,
    DocumentHighlightRequest::METHOD,
    InlayHintRequest::METHOD,
    WorkspaceSymbolRequest::METHOD,
    CallHierarchyPrepare::METHOD,
    CallHierarchyIncomingCalls::METHOD,
    CallHierarchyOutgoingCalls::METHOD,
    DocumentSymbolRequest::METHOD,
];

/// The reading aids, on any file and before the project is read; `None` for other
/// requests, and for the outline of a model, which the analysis answers.
fn answer_reading(state: &State, request: &Request) -> Option<Answer> {
    if !READING_METHODS.contains(&request.method.as_str()) {
        return None;
    }
    if request.method == DocumentSymbolRequest::METHOD {
        let uri = request.params["textDocument"]["uri"].as_str()?;
        let is_model = state
            .analysis
            .as_ref()
            .is_some_and(|analysis| find_file(analysis, uri).is_some());
        if is_model {
            return None;
        }
        let text = read_text_on_screen(state, uri);
        let mut symbols = gather_macro_symbols(&text);
        symbols.extend(gather_routine_symbols(&text));
        symbols.sort_by_key(|symbol| {
            (symbol.range.start.line, symbol.range.start.character)
        });
        return Some(reply(symbols));
    }
    Some(answer_reading_request(state, request))
}

fn is_sql_uri(uri: &str) -> bool {
    path_from_uri(uri).is_some_and(|path| is_sql_file(&path))
}

fn answer_reading_request(state: &State, request: &Request) -> Answer {
    match request.method.as_str() {
        SemanticTokensFullRequest::METHOD => {
            let params: SemanticTokensParams = parse(request)?;
            let uri = params.text_document.uri.as_str();
            if !is_sql_uri(uri) {
                return reply(lsp_types::SemanticTokens::default());
            }
            let key = (
                state.documents.find(uri).map(|document| document.version),
                state
                    .buffers
                    .get(uri)
                    .and_then(|buffer| buffer.analysed.as_ref())
                    .map(|analysed| analysed.version),
                state.analysis_epoch,
            );
            if let Some(kept) = state.colours.find(uri, key) {
                return Ok(kept);
            }
            let answer = reply(with_on_screen(state, uri, gather_colours));
            if let Ok(value) = &answer {
                state.colours.keep(uri, key, value.clone());
            }
            answer
        }
        FoldingRangeRequest::METHOD => {
            let params: FoldingRangeParams = parse(request)?;
            let uri = params.text_document.uri.as_str();
            match is_sql_uri(uri) {
                true => reply(gather_folding_ranges(&read_text_on_screen(state, uri))),
                false => reply(Vec::<lsp_types::FoldingRange>::new()),
            }
        }
        SelectionRangeRequest::METHOD => {
            let params: SelectionRangeParams = parse(request)?;
            let uri = params.text_document.uri.as_str();
            if !is_sql_uri(uri) {
                return Ok(Value::Null);
            }
            reply(with_on_screen(state, uri, |on_screen| {
                gather_selection_ranges(on_screen, &params.positions)
            }))
        }
        DocumentLinkRequest::METHOD => {
            let params: DocumentLinkParams = parse(request)?;
            let uri = params.text_document.uri.as_str();
            reply(with_on_screen(state, uri, gather_document_links))
        }
        DocumentHighlightRequest::METHOD => {
            let params: DocumentHighlightParams = parse(request)?;
            let at = &params.text_document_position_params;
            let uri = at.text_document.uri.as_str();
            reply(with_on_screen(state, uri, |on_screen| {
                gather_highlights(on_screen, at.position)
            }))
        }
        InlayHintRequest::METHOD => {
            let params: InlayHintParams = parse(request)?;
            if !state.editor.inlay_hints.star_columns {
                return reply(Vec::<lsp_types::InlayHint>::new());
            }
            let uri = params.text_document.uri.as_str();
            reply(with_on_screen(state, uri, |on_screen| {
                gather_star_hints(on_screen, params.range)
            }))
        }
        WorkspaceSymbolRequest::METHOD => {
            let params: WorkspaceSymbolParams = parse(request)?;
            let Some(analysis) = &state.analysis else {
                return reply(Vec::<lsp_types::SymbolInformation>::new());
            };
            let symbols = analysis.project_symbols();
            reply(answer_workspace_symbols(
                symbols,
                &analysis.root,
                &params.query,
            ))
        }
        CallHierarchyPrepare::METHOD => {
            let params: CallHierarchyPrepareParams = parse(request)?;
            let at = &params.text_document_position_params;
            let uri = at.text_document.uri.as_str();
            let Some(path) = path_from_uri(uri) else {
                return Ok(Value::Null);
            };
            let item = with_on_screen(state, uri, |on_screen| {
                prepare_model_item(on_screen, &path, at.position)
            });
            reply(item.map(|item| vec![item]))
        }
        CallHierarchyIncomingCalls::METHOD => {
            let params: CallHierarchyIncomingCallsParams = parse(request)?;
            let found = state
                .analysis
                .as_ref()
                .zip(node_of_item(&params.item))
                .map(|(analysis, node)| gather_readers(analysis, &node));
            reply(found.unwrap_or_default())
        }
        CallHierarchyOutgoingCalls::METHOD => {
            let params: CallHierarchyOutgoingCallsParams = parse(request)?;
            let text = read_text_on_screen(state, params.item.uri.as_str());
            let found = state
                .analysis
                .as_ref()
                .zip(node_of_item(&params.item))
                .map(|(analysis, node)| gather_reads(analysis, &node, &text));
            reply(found.unwrap_or_default())
        }
        other => Err(Refusal::Plain(
            ErrorCode::MethodNotFound,
            format!("unknown method {other}"),
        )),
    }
}

fn is_refactor_request(request: &Request) -> bool {
    [
        PrepareRenameRequest::METHOD,
        Rename::METHOD,
        WillRenameFiles::METHOD,
        CodeActionRequest::METHOD,
        method::REFACTOR_FILE,
        method::MISSING_SOURCES,
        method::PLAN_SOURCES,
        method::CONVERT_TO_MODEL,
        method::MODEL_DOCS,
        method::DESCRIBE,
    ]
    .contains(&request.method.as_str())
}

/// Hands a rename or a code action to the worker, which renders; answers at once what
/// needs no project. A newer rename cancels the older one; code actions are asked for
/// by several parts of the editor at once, and each cancels its own.
fn start_refactor(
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
    let id = request.id.clone();
    if state.shutdown_requested {
        let message = "shutting down".to_string();
        return Err(Response::new_err(
            id,
            ErrorCode::InvalidRequest as i32,
            message,
        ));
    }
    let invalid = |error: serde_json::Error| {
        let message = format!("invalid params for {}: {error}", request.method);
        Response::new_err(request.id.clone(), ErrorCode::InvalidParams as i32, message)
    };
    let params = request.params.clone();
    let ask = match request.method.as_str() {
        PrepareRenameRequest::METHOD => {
            let at: TextDocumentPositionParams =
                serde_json::from_value(params).map_err(invalid)?;
            RefactorAsk::PrepareRename {
                uri: at.text_document.uri.to_string(),
                position: at.position,
            }
        }
        Rename::METHOD => {
            let rename: RenameParams =
                serde_json::from_value(params).map_err(invalid)?;
            let at = rename.text_document_position;
            RefactorAsk::Rename {
                uri: at.text_document.uri.to_string(),
                position: at.position,
                new_name: rename.new_name,
            }
        }
        method::REFACTOR_FILE => {
            let file: RefactorFileParams =
                serde_json::from_value(params).map_err(invalid)?;
            RefactorAsk::File { uri: file.uri }
        }
        method::MISSING_SOURCES => RefactorAsk::MissingSources,
        method::PLAN_SOURCES => {
            RefactorAsk::PlanSources(serde_json::from_value(params).map_err(invalid)?)
        }
        method::CONVERT_TO_MODEL => {
            let asked: ConvertToModelParams =
                serde_json::from_value(params).map_err(invalid)?;
            let served = state.analysis.as_ref();
            RefactorAsk::Convert(crate::sources::find_convert_target(
                &state.documents,
                &state.root,
                served,
                asked.uri,
            ))
        }
        method::MODEL_DOCS => {
            RefactorAsk::ModelDocs(serde_json::from_value(params).map_err(invalid)?)
        }
        method::DESCRIBE => {
            RefactorAsk::Describe(serde_json::from_value(params).map_err(invalid)?)
        }
        WillRenameFiles::METHOD => {
            let renames: RenameFilesParams =
                serde_json::from_value(params).map_err(invalid)?;
            let files = forget_planned_renames(state, renames.files);
            if files.is_empty() {
                return Err(Response::new_ok(id, Value::Null));
            }
            RefactorAsk::RenameFiles(files)
        }
        _ => {
            let params: CodeActionParams =
                serde_json::from_value(params).map_err(invalid)?;
            let uri = &params.text_document.uri;
            let mut fixes =
                prepare_fix_actions(state, uri, &params.context.diagnostics);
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
    };
    let uri = match &ask {
        RefactorAsk::PrepareRename { uri, .. } | RefactorAsk::Rename { uri, .. } => {
            Some(uri.clone())
        }
        RefactorAsk::CodeActions { params, .. } => {
            Some(params.text_document.uri.to_string())
        }
        RefactorAsk::File { uri } => Some(uri.clone()),
        RefactorAsk::RenameFiles(_)
        | RefactorAsk::MissingSources
        | RefactorAsk::PlanSources(_)
        | RefactorAsk::Convert(_)
        | RefactorAsk::ModelDocs(_)
        | RefactorAsk::Describe(_) => None,
    };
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
    match uri.is_some_and(|uri| {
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
        RefactorAsk::MissingSources => {
            Response::new_err(id, ErrorCode::RequestFailed as i32, why)
        }
        RefactorAsk::PlanSources(_) => {
            respond_with(id, crate::sources::refuse_plan(why))
        }
        RefactorAsk::Convert(_) => {
            respond_with(id, crate::sources::refuse_convert(why))
        }
        RefactorAsk::ModelDocs(_) => {
            Response::new_err(id, ErrorCode::RequestFailed as i32, why)
        }
        RefactorAsk::Describe(_) => respond_with(id, crate::sources::refuse_plan(why)),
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

/// The places a change leaves go out before its answer, so that the client knows them
/// when the editor makes the change.
fn apply_refactored(
    connection: &Connection,
    state: &mut State,
    outcome: crate::refactor::RefactorOutcome,
) {
    state.refactors.remove(&outcome.response.id);
    state.planned_renames.extend(outcome.renamed_files);
    let kept = state
        .planned_renames
        .len()
        .saturating_sub(PLANNED_RENAMES_KEPT);
    state.planned_renames.drain(..kept);
    if let Some(places) = outcome.places {
        send(
            connection,
            Notification::new(method::CHANGE_PLACES.to_string(), places),
        );
    }
    for message in outcome.messages {
        let params = ShowMessageParams {
            typ: MessageType::WARNING,
            message,
        };
        send(
            connection,
            Notification::new(ShowMessage::METHOD.to_string(), params),
        );
    }
    send(connection, outcome.response);
}

const PLANNED_RENAMES_KEPT: usize = 32;
const PROJECT_NOT_READ: &str =
    "dbt S2 is still reading the project; try again when it is ready.";

fn is_format_request(request: &Request) -> bool {
    request.method == method::FORMAT_DOCUMENT || request.method == Formatting::METHOD
}

/// Hands the text on screen to `sqlfmt` on a thread of its own; the answer is sent
/// when it reports. A request for a file whose `sqlfmt` runs on the same text waits
/// for that run; on another text, that run is stopped.
fn start_format(connection: &Connection, state: &mut State, request: Request) {
    let id = request.id.clone();
    let parsed = match request.method.as_str() {
        method::FORMAT_DOCUMENT => serde_json::from_value::<FormatDocumentParams>(
            request.params,
        )
        .map(|params| {
            let occasion = match params.on_save {
                true => Occasion::OnSave,
                false => Occasion::ByHand,
            };
            (params.uri, occasion, FormatReply::Verdict)
        }),
        _ => serde_json::from_value::<DocumentFormattingParams>(request.params).map(
            |params| {
                let uri = params.text_document.uri.as_str().to_string();
                (uri, Occasion::ByHand, FormatReply::Edits)
            },
        ),
    };
    let (uri, occasion, reply) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            let message = format!("invalid params for {}: {error}", request.method);
            let response =
                Response::new_err(id, ErrorCode::InvalidParams as i32, message);
            return send(connection, response);
        }
    };
    if state.shutdown_requested {
        let response = Response::new_err(
            id,
            ErrorCode::InvalidRequest as i32,
            "shutting down".to_string(),
        );
        return send(connection, response);
    }
    let text = read_text_on_screen(state, &uri);
    if let Some(running) = state.formats.get_mut(&uri) {
        if running.text == text {
            running.waiting.push((id, reply));
            return;
        }
        let replaced = state.formats.remove(&uri);
        if let Some(replaced) = replaced {
            replaced.stop.store(true, Ordering::Relaxed);
            for (waiting, _) in replaced.waiting {
                send(connection, refuse_modified(waiting));
            }
        }
    }
    state.next_format_run += 1;
    let run = state.next_format_run;
    let stop = Arc::new(AtomicBool::new(false));
    let path = path_from_uri(&uri).unwrap_or_else(|| PathBuf::from(&uri));
    let command = prepare_sqlfmt_command(&state.editor.format, &state.root, occasion);
    let events = state.events.clone();
    let job_text = text.clone();
    let job_stop = stop.clone();
    let job_uri = uri.clone();
    let started = std::thread::Builder::new()
        .name("dbt-s2-sqlfmt".to_string())
        .stack_size(s2_sql::WORK_STACK_BYTES)
        .spawn(move || {
            let outcome = format_file_text(&path, &job_text, &command, &job_stop);
            let _ = events.send(WorkerEvent::Formatted {
                uri: job_uri,
                run,
                outcome,
            });
        });
    if let Err(error) = started {
        let message = format!("cannot start formatting: {error}");
        let response = Response::new_err(id, ErrorCode::InternalError as i32, message);
        return send(connection, response);
    }
    state.formats.insert(
        uri,
        RunningFormat {
            run,
            text,
            waiting: vec![(id, reply)],
            stop,
        },
    );
}

fn refuse_modified(id: RequestId) -> Response {
    Response::new_err(
        id,
        ErrorCode::ContentModified as i32,
        "The text changed while sqlfmt ran.".to_string(),
    )
}

/// Edits are only for the text `sqlfmt` was given.
fn answer_format(
    connection: &Connection,
    state: &mut State,
    uri: &str,
    run: u64,
    outcome: Option<s2_format::FormatOutcome>,
) {
    if state
        .formats
        .get(uri)
        .is_none_or(|running| running.run != run)
    {
        return;
    }
    let Some(running) = state.formats.remove(uri) else {
        return;
    };
    let unchanged = read_text_on_screen(state, uri) == running.text;
    for (id, reply) in running.waiting {
        let response = match (&outcome, unchanged) {
            (None, _) => Response::new_err(
                id,
                ErrorCode::RequestCanceled as i32,
                "cancelled".to_string(),
            ),
            (Some(_), false) => refuse_modified(id),
            (Some(outcome), true) => {
                let result = prepare_format_result(&running.text, outcome.clone());
                let value = match (reply, result) {
                    (FormatReply::Verdict, result) => serde_json::to_value(result),
                    (FormatReply::Edits, FormatDocumentResult::Formatted { edits }) => {
                        serde_json::to_value(edits)
                    }
                    (FormatReply::Edits, _) => Ok(Value::Array(Vec::new())),
                };
                Response::new_ok(id, value.unwrap_or_default())
            }
        };
        send(connection, response);
    }
}

/// `$/cancelRequest` for a format: that request is answered at once; with nobody
/// left waiting, `sqlfmt` is killed.
fn cancel_format(connection: &Connection, state: &mut State, id: &RequestId) {
    let Some(uri) = state
        .formats
        .iter()
        .find(|(_, running)| running.waiting.iter().any(|(waiting, _)| waiting == id))
        .map(|(uri, _)| uri.clone())
    else {
        return;
    };
    let Some(running) = state.formats.get_mut(&uri) else {
        return;
    };
    running.waiting.retain(|(waiting, _)| waiting != id);
    if running.waiting.is_empty() {
        running.stop.store(true, Ordering::Relaxed);
        state.formats.remove(&uri);
    }
    let response = Response::new_err(
        id.clone(),
        ErrorCode::RequestCanceled as i32,
        "cancelled".to_string(),
    );
    send(connection, response);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hover_link_into_the_change_becomes_plain_text() {
        let uri = "file:///p/models/a.sql";
        let analysed = "select a,\n  old_name\nfrom t\n";
        let on_screen = "select a,\n  new_name,\n  added\nfrom t\n";
        let change = TextChange::between(analysed, on_screen);
        let markdown = format!(
            "- [a.a]({uri}#L1,8)\n- [a.old]({uri}#L2,4)\n- [t]({uri}#L3,6)\n- [x.y](file:///p/x.sql#L2,1)\n"
        );
        let moved = move_links(
            markdown,
            uri,
            &SqlText::new(analysed),
            &SqlText::new(on_screen),
            &change,
        );
        assert_eq!(
            moved,
            format!(
                "- [a.a]({uri}#L1,8)\n- a.old\n- [t]({uri}#L4,6)\n- [x.y](file:///p/x.sql#L2,1)\n"
            )
        );
    }

    #[test]
    fn a_file_of_the_project_is_not_run_as_scratch_sql_before_the_project_is_read() {
        let root = std::path::Path::new("/p");
        let refuse = |uri: &str, phase: Option<StatusPhase>, message: &str| {
            refuse_scratch_path(root, None, (phase, message), uri)
        };
        let goldens = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/live/goldens/messages.md"),
        )
        .unwrap();
        let section = goldens
            .split("\n## run-statement-not-read\n")
            .nth(1)
            .unwrap();
        let reading = section.split("```\n").nth(1).unwrap().trim_end();
        let inside = "file:///p/models/stg_orders.sql";
        assert_eq!(refuse(inside, None, "").as_deref(), Some(reading));
        assert_eq!(
            refuse(inside, Some(StatusPhase::Indexing), "").as_deref(),
            Some(reading)
        );
        let failed = refuse(inside, Some(StatusPhase::Error), "No profile.").unwrap();
        assert!(failed.contains("could not read the project"), "{failed}");
        assert!(failed.ends_with("No profile."), "{failed}");
        assert_eq!(refuse("file:///elsewhere/x.sql", None, ""), None);
        assert_eq!(
            refuse("file:///p/notes.txt", None, "").as_deref(),
            Some(
                "notes.txt is not a SQL file: Run Statement runs statements of .sql files."
            )
        );
    }

    #[test]
    fn a_request_is_refused_as_not_compiling_only_when_nothing_can_still_read_its_save()
    {
        let facts = |more: fn(&mut SaveFacts)| {
            let mut facts = SaveFacts {
                unread: true,
                ..SaveFacts::default()
            };
            more(&mut facts);
            facts
        };
        let slow_read = facts(|facts| {
            facts.on_its_way = true;
            facts.stale = true;
        });
        assert_eq!(decide_wait(slow_read, Road::Published), Verdict::Goes);
        assert_eq!(
            decide_wait(slow_read, Road::TimeOut),
            Verdict::NotRead,
            "a reading still on its way is slow, it is not a project that does not compile"
        );
        let unannounced = facts(|_| {});
        assert_eq!(decide_wait(unannounced, Road::Asked), Verdict::Goes);
        assert_eq!(decide_wait(unannounced, Road::TimeOut), Verdict::NotRead);
        let broken_elsewhere = facts(|facts| facts.stale = true);
        assert_eq!(decide_wait(broken_elsewhere, Road::Asked), Verdict::Goes);
        assert_eq!(
            decide_wait(broken_elsewhere, Road::TimeOut),
            Verdict::NotCompiling
        );
        let failed = facts(|facts| {
            facts.stale = true;
            facts.failed_text = true;
        });
        assert_eq!(decide_wait(failed, Road::Asked), Verdict::NotCompiling);
        assert_eq!(
            decide_wait(SaveFacts::default(), Road::TimeOut),
            Verdict::Read,
            "a file that is read goes on"
        );
    }

    struct CannotBeWritten;

    impl Serialize for CannotBeWritten {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("no way to write this"))
        }
    }

    #[test]
    fn a_result_that_cannot_be_written_is_answered_as_an_error_not_as_null() {
        let response = respond_with(RequestId::from(5), CannotBeWritten);
        let error = response.response_result.expect_err("an error answer");
        assert_eq!(error.code, ErrorCode::InternalError as i32);
        assert!(error.message.contains("no way to write this"), "{error:?}");
    }

    #[test]
    fn a_result_that_can_be_written_is_answered_as_it_is() {
        let response = respond_with(RequestId::from(5), vec![1, 2]);
        let result = response.response_result.expect("an answer");
        assert_eq!(result, serde_json::json!([1, 2]));
    }
}
