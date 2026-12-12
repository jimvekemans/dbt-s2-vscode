//! The one background thread: owns the engine, loads and refreshes the project, and
//! hands the main thread a new snapshot when one is ready.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use lsp_server::{RequestId, Response};
use lsp_types::{Diagnostic, MessageType};
use s2_engine::{ConnectionStatus, EngineError, EngineProject, PackageInstall};
use s2_graph::{IndexedProject, NodeStatus, index_project};
use s2_lint::Rule;
use s2_live::{
    CertainShare, RelationToSync, ReportContext, WarehouseAddress, WarehouseSnapshot,
    apply_snapshot_to_project, compare_declared_with_warehouse,
    gather_relations_to_sync, measure_certain_share, prepare_snapshot_path,
    read_warehouse_snapshot, render_sync_report,
};
use s2_project::{
    NodeId, ProjectError, ProjectSource, SourceColumns, gather_declared_schemas,
};
use s2_refactor::{
    ExtendsRoot, PlaceKind, ProjectFileRead, RulesInForce,
    describe_what_changes_nothing, read_project_file_in, read_project_name,
    read_settings_scope_in,
};
use s2_warehouse::ConnectionDetails;

use crate::ServerOptions;
use crate::analysis::{Analysis, EngineFacts, Staleness};
use crate::buffer::{
    Blocked, BufferContext, BufferOutcome, Scratch, analyse_buffer_safely,
    describe_panic,
};
use crate::diagnostics::{gather_diagnostics, gather_load_diagnostics};
use crate::errors::LiveError;
use crate::lint::{merge_diagnostics, run_lint};
use crate::live::{LiveState, prepare_response};
use crate::paths::{read_text_prefix, shorten_paths};
use crate::protocol::RulesOptions;
use crate::protocol::{
    ConnectionState, GoLiveResult, PlaceholderInfo, StatusParams, StatusPhase,
    SyncCatalogResult,
};
use crate::refactor::{RefactorJob, RefactorKind, RefactorOutcome, answer_refactor};
use crate::reports::{count_columns, describe_counts, share};
use crate::scratch::{
    FileRole, check_macro_text, check_scratch_text, check_turned_off_text,
    find_file_role,
};
use crate::style::{RulesShown, StyleState, describe_project_file_problems};

/// How much of a second project file is read to place its one problem on the first line.
const FIRST_LINE_SEARCH: u64 = 256 * 1024;

pub enum WorkerCommand {
    FilesChanged(Vec<PathBuf>),
    /// The text on screen of an open file, newest version.
    BufferChanged(BufferText),
    BufferClosed(String),
    Reindex,
    InstallPackages,
    /// Columns the metadata worker read; boxed, as they can be many.
    ApplyWarehouseColumns(Box<ApplyRequest>),
    /// Deletes the kept warehouse columns of this connection and reads the project
    /// again from YAML alone.
    ForgetWarehouseColumns,
    /// What each scope of the settings names of the rules and values, after a change.
    RulesSettings(RulesOptions),
    /// The project file was saved, created or deleted.
    StyleFileChanged,
    /// `dbtS2.style.enabled`.
    StyleEnabled(bool),
    /// A rename or another change to plan and prove with the engine.
    Refactor(Box<RefactorJob>),
    Shutdown,
}

/// A check of an open file's own text.
type CheckText = fn(&BufferText, Option<&Analysis>) -> Vec<Diagnostic>;

fn check_turned_off(text: &BufferText, served: Option<&Analysis>) -> Vec<Diagnostic> {
    served
        .map(|served| check_turned_off_text(&text.text, &text.path, served))
        .unwrap_or_default()
}

fn check_macro_text_of(
    text: &BufferText,
    _served: Option<&Analysis>,
) -> Vec<Diagnostic> {
    check_macro_text(&text.text)
}

fn check_scratch(text: &BufferText, served: Option<&Analysis>) -> Vec<Diagnostic> {
    check_scratch_text(&text.text, &text.uri, served)
}

/// Quiet time after a change of an open file before its text is analysed.
pub const BUFFER_DEBOUNCE: Duration = Duration::from_millis(120);

enum Received {
    Command(WorkerCommand),
    BuffersDue,
    Disconnected,
}

pub struct ApplyRequest {
    pub snapshot: WarehouseSnapshot,
    pub relations: Vec<RelationToSync>,
    pub details: ConnectionDetails,
    pub reply: SyncReply,
}

/// Which request waits for the report.
pub enum SyncReply {
    SyncCatalog(RequestId),
    GoLive(RequestId, ConnectionState),
}

/// One version of an open file's text.
#[derive(Debug, Clone)]
pub struct BufferText {
    pub uri: String,
    pub path: PathBuf,
    pub version: i32,
    pub text: String,
    pub changed_at: Instant,
}

/// The analysis of one version of an open file.
pub struct BufferReport {
    pub uri: String,
    pub version: i32,
    pub text: String,
    pub outcome: BufferOutcome,
}

pub enum WorkerEvent {
    Status(StatusParams),
    /// A run of `sqlfmt` for a file ended; `None` when it was stopped.
    Formatted {
        uri: String,
        run: u64,
        outcome: Option<s2_format::FormatOutcome>,
    },
    BufferAnalysed(Box<BufferReport>),
    /// Serve this; when given, these are all the diagnostics (by file URI).
    Published {
        analysis: Analysis,
        diagnostics: Option<BTreeMap<String, Vec<Diagnostic>>>,
        /// How many `FilesChanged` commands the worker had taken when it read: the
        /// saves they announce are read, or failed, in this one.
        saves_read: u64,
    },
    /// All the diagnostics, with nothing to serve.
    Diagnostics(BTreeMap<String, Vec<Diagnostic>>),
    Log(MessageType, String),
    /// Where live mode would connect, and what a sync would read; after every load
    /// and refresh.
    LiveContext {
        connection: Option<ConnectionStatus>,
        relations: Vec<RelationToSync>,
    },
    /// From the metadata worker.
    Connection(LiveState),
    /// The answer to a request the main thread handed on.
    Answer(Response),
    /// A statement of a run started or ended; told to the client before the answer.
    ScratchProgress(crate::protocol::ScratchRunProgress),
    /// A check of a model ended: its problems to publish, its answer to send.
    Checked(Box<crate::check::CheckDone>),
    /// The answer to a rename or another change, with what the client is told besides.
    Refactored(Box<RefactorOutcome>),
    /// The rules in force, read again.
    Rules(Box<RulesShown>),
}

pub fn spawn_worker(
    options: ServerOptions,
    placeholders: Vec<PlaceholderInfo>,
    events: Sender<WorkerEvent>,
) -> std::io::Result<(Sender<WorkerCommand>, JoinHandle<()>)> {
    let (commands, received) = crossbeam_channel::unbounded();
    let handle = std::thread::Builder::new()
        .name("dbt-s2-index".to_string())
        .stack_size(s2_sql::WORK_STACK_BYTES)
        .spawn(move || {
            let mut worker = Worker {
                options,
                placeholders,
                events,
                engine: None,
                current: None,
                last_good: None,
                broken_files: BTreeSet::new(),
                columns_read_at: None,
                from_yaml: None,
                named_without_columns: BTreeSet::new(),
                skipped_rules: BTreeSet::new(),
                style: StyleState::default(),
                project_file: ProjectFileRead::default(),
                problems_logged: BTreeSet::new(),
                rules_loaded: false,
                lint_base: None,
                buffers: BTreeMap::new(),
                served_lint: std::sync::Mutex::new(BTreeMap::new()),
                saves_read: 0,
            };
            worker.run(&received);
        })?;
    Ok((commands, handle))
}

struct Worker {
    options: ServerOptions,
    placeholders: Vec<PlaceholderInfo>,
    events: Sender<WorkerEvent>,
    engine: Option<EngineProject>,
    current: Option<IndexedProject>,
    last_good: Option<Analysis>,
    /// Project-relative: the files the last read of the project found broken.
    broken_files: BTreeSet<PathBuf>,
    /// When the warehouse columns in use were read.
    columns_read_at: Option<SystemTime>,
    /// Measured when the project was indexed, before kept warehouse columns.
    from_yaml: Option<CertainShare>,
    /// Relations already named in the log as having no known columns.
    named_without_columns: BTreeSet<s2_catalog::RelationKey>,
    /// The checks that are off where it counts: `style.rules.checks_off()`.
    skipped_rules: BTreeSet<Rule>,
    /// The rules in force, and whether this editor shows the style's findings.
    style: StyleState,
    /// The project file as it is saved, under the name it was read by.
    project_file: ProjectFileRead,
    /// Problems of the settings already written to the log.
    problems_logged: BTreeSet<String>,
    /// The project file was read once: what changes from now on is somebody's change.
    rules_loaded: bool,
    /// The last index run: what was linted, and the diagnostics besides the lint's.
    lint_base: Option<(Analysis, BTreeMap<String, Vec<Diagnostic>>)>,
    /// Open files by URI: the newest text, and whether it still waits for analysis.
    buffers: BTreeMap<String, OpenBuffer>,
    /// The lint's diagnostics of the last index run, by file URI.
    served_lint: std::sync::Mutex<BTreeMap<String, Vec<Diagnostic>>>,
    /// `FilesChanged` commands taken so far.
    saves_read: u64,
}

struct OpenBuffer {
    text: BufferText,
    due: Option<Instant>,
}

impl Worker {
    fn run(&mut self, commands: &Receiver<WorkerCommand>) {
        self.style.enabled = self.options.editor.style.enabled;
        self.apply_rules();
        self.guard(|worker| worker.load(PackageInstall::Never));
        let mut pending: Option<WorkerCommand> = None;
        loop {
            let command = match pending.take() {
                Some(command) => command,
                None => match self.receive(commands) {
                    Received::Command(command) => command,
                    Received::BuffersDue => {
                        pending = self.absorb_buffer_changes(commands);
                        if pending.is_none() {
                            self.guard(|worker| worker.analyse_due_buffers());
                        }
                        continue;
                    }
                    Received::Disconnected => return,
                },
            };
            match command {
                WorkerCommand::BufferChanged(text) => self.update_buffer(text),
                WorkerCommand::BufferClosed(uri) => {
                    self.buffers.remove(&uri);
                }
                WorkerCommand::FilesChanged(mut files) => {
                    self.saves_read += 1;
                    pending = self.collect_more_changes(commands, &mut files);
                    self.guard(|worker| worker.refresh(&files));
                }
                WorkerCommand::Reindex => {
                    self.guard(|worker| worker.load(PackageInstall::Never))
                }
                WorkerCommand::InstallPackages => {
                    self.guard(|worker| worker.load(PackageInstall::WhenMissing))
                }
                WorkerCommand::ApplyWarehouseColumns(request) => {
                    self.guard(|worker| worker.apply_warehouse_columns(*request))
                }
                WorkerCommand::ForgetWarehouseColumns => {
                    self.guard(|worker| worker.forget_warehouse_columns())
                }
                WorkerCommand::RulesSettings(settings) => {
                    self.options.rules = settings;
                    self.apply_rules();
                    self.guard(|worker| worker.relint());
                }
                WorkerCommand::StyleFileChanged => {
                    self.reload_style_file();
                    self.guard(|worker| worker.relint());
                }
                WorkerCommand::StyleEnabled(enabled) => {
                    self.style.enabled = enabled;
                    self.mark_buffers_due();
                }
                WorkerCommand::Refactor(job) => self.answer_refactor(&job),
                WorkerCommand::Shutdown => return,
            }
        }
    }

    /// The next command, or word that an open file's analysis is due.
    fn receive(&self, commands: &Receiver<WorkerCommand>) -> Received {
        let due = self.buffers.values().filter_map(|buffer| buffer.due).min();
        let received = match due {
            Some(due) => commands.recv_deadline(due),
            None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match received {
            Ok(command) => Received::Command(command),
            Err(RecvTimeoutError::Timeout) => Received::BuffersDue,
            Err(RecvTimeoutError::Disconnected) => Received::Disconnected,
        }
    }

    /// Takes the changes already waiting, so that only the newest version of each
    /// file is analysed; returns the first other command.
    fn absorb_buffer_changes(
        &mut self,
        commands: &Receiver<WorkerCommand>,
    ) -> Option<WorkerCommand> {
        while let Ok(command) = commands.try_recv() {
            match command {
                WorkerCommand::BufferChanged(text) => self.update_buffer(text),
                WorkerCommand::BufferClosed(uri) => {
                    self.buffers.remove(&uri);
                }
                other => return Some(other),
            }
        }
        None
    }

    fn update_buffer(&mut self, text: BufferText) {
        let due = Some(text.changed_at + BUFFER_DEBOUNCE);
        let newer = self
            .buffers
            .get(&text.uri)
            .is_none_or(|known| known.text.version <= text.version);
        if newer {
            let uri = text.uri.clone();
            self.buffers.insert(uri, OpenBuffer { text, due });
        }
    }

    /// Every open file is analysed again at once: the project it is read against
    /// changed.
    fn mark_buffers_due(&mut self) {
        let now = Instant::now();
        for buffer in self.buffers.values_mut() {
            buffer.due = Some(now);
        }
    }

    fn analyse_due_buffers(&mut self) {
        let now = Instant::now();
        let due: Vec<String> = self
            .buffers
            .iter()
            .filter(|(_, buffer)| buffer.due.is_some_and(|due| due <= now))
            .map(|(uri, _)| uri.clone())
            .collect();
        for uri in due {
            let Some(buffer) = self.buffers.get_mut(&uri) else {
                continue;
            };
            buffer.due = None;
            let text = buffer.text.clone();
            self.analyse_buffer(text);
        }
    }

    /// Nothing is sent while there is no project to read the text against; the next
    /// load or refresh marks the file due again.
    fn analyse_buffer(&mut self, text: BufferText) {
        let root = self.options.project_root();
        let served = self.lint_base.as_ref().map(|(analysis, _)| analysis);
        let text_only = match find_file_role(&text.path, &text.text, &root, served) {
            FileRole::Yaml => return,
            FileRole::Model => None,
            FileRole::Definitions => {
                Some((Scratch::MacroFile, check_macro_text_of as CheckText))
            }
            FileRole::TurnedOff => {
                Some((Scratch::MacroFile, check_turned_off as CheckText))
            }
            // The project has read it and reported on it: the saved problems stand.
            FileRole::UnknownProjectFile
                if served.is_none()
                    || self
                        .broken_files
                        .contains(&self.relative_path_of(&text.path)) =>
            {
                None
            }
            FileRole::UnknownProjectFile | FileRole::Scratch => {
                Some((Scratch::Sql, check_scratch as CheckText))
            }
        };
        if let Some((scratch, check)) = text_only {
            let checked = catch_unwind(AssertUnwindSafe(|| check(&text, served)));
            let outcome = match checked {
                Ok(diagnostics) => BufferOutcome::TextOnly {
                    diagnostics,
                    scratch,
                },
                Err(panic) => BufferOutcome::Blocked(Blocked::Failed {
                    message: describe_panic(panic.as_ref()),
                }),
            };
            let report = BufferReport {
                uri: text.uri,
                version: text.version,
                text: text.text,
                outcome,
            };
            let _ = self
                .events
                .send(WorkerEvent::BufferAnalysed(Box::new(report)));
            return;
        }
        let relative = self.relative_path_of(&text.path);
        let (Some(engine), Some(project), Some((served, _))) =
            (&self.engine, self.current.as_mut(), &self.lint_base)
        else {
            let report = BufferReport {
                uri: text.uri,
                version: text.version,
                text: text.text,
                outcome: BufferOutcome::WaitingForProject,
            };
            let _ = self
                .events
                .send(WorkerEvent::BufferAnalysed(Box::new(report)));
            return;
        };
        let served_lint = self
            .served_lint
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&served.file_uri(&relative))
            .cloned()
            .unwrap_or_default();
        let mut context = BufferContext {
            engine,
            project,
            served,
            skipped_rules: &self.skipped_rules,
            served_lint: &served_lint,
            style: &self.style,
        };
        let analysis = analyse_buffer_safely(&mut context, &text.path, &text.text);
        if let BufferOutcome::Blocked(Blocked::Failed { message }) = &analysis.outcome {
            let file = self.relative(&text.path);
            let line = format!(
                "the analysis of the text on screen of {file} failed: {message}"
            );
            let _ = self.events.send(WorkerEvent::Log(MessageType::ERROR, line));
        }
        let report = BufferReport {
            uri: text.uri,
            version: text.version,
            text: text.text,
            outcome: analysis.outcome,
        };
        let _ = self
            .events
            .send(WorkerEvent::BufferAnalysed(Box::new(report)));
    }

    /// A panic costs this answer only; the project stays.
    fn answer_refactor(&self, job: &RefactorJob) {
        let started = Instant::now();
        let cancelled = job.cancel.load(std::sync::atomic::Ordering::Relaxed);
        let outcome = match (&self.engine, cancelled) {
            (_, true) => RefactorOutcome::cancelled(job.id.clone()),
            (None, false) => RefactorOutcome::refuse_with(
                job.id.clone(),
                "dbt S2 is still reading the project; try again when it is ready."
                    .to_string(),
            ),
            (Some(engine), false) => catch_unwind(AssertUnwindSafe(|| {
                answer_refactor(engine, job, &self.style)
            }))
            .unwrap_or_else(|panic| {
                let message = describe_panic(panic.as_ref());
                self.log(
                    MessageType::ERROR,
                    format!("a rename or code action failed: {message}"),
                );
                RefactorOutcome::fail(job.id.clone())
            }),
        };
        if job.ask.kind() != RefactorKind::CodeActions {
            let line = format!(
                "{} answered in {} ms",
                job.ask.describe(),
                started.elapsed().as_millis()
            );
            self.log(MessageType::LOG, line);
        }
        let _ = self.events.send(WorkerEvent::Refactored(Box::new(outcome)));
    }

    /// Waits for the debounce to pass without a new change; returns any other command
    /// that arrived meanwhile.
    fn collect_more_changes(
        &mut self,
        commands: &Receiver<WorkerCommand>,
        files: &mut Vec<PathBuf>,
    ) -> Option<WorkerCommand> {
        loop {
            match commands.recv_timeout(self.options.debounce) {
                Ok(WorkerCommand::FilesChanged(more)) => {
                    self.saves_read += 1;
                    files.extend(more);
                }
                Ok(other) => return Some(other),
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => {
                    return Some(WorkerCommand::Shutdown);
                }
            }
        }
    }

    /// A panic in the engine or the tracer becomes a status and a log line.
    fn guard(&mut self, step: impl FnOnce(&mut Worker)) {
        let outcome = catch_unwind(AssertUnwindSafe(|| step(self)));
        let Err(payload) = outcome else {
            return;
        };
        let reason = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
            .unwrap_or_else(|| "no reason given".to_string());
        self.engine = None;
        self.current = None;
        self.log(
            MessageType::ERROR,
            format!("indexing stopped unexpectedly: {reason}"),
        );
        let message = "Reading the project stopped unexpectedly. Run dbt S2: Reindex \
                       Project to try again.";
        self.report_failure(message.to_string(), Vec::new());
    }

    fn load(&mut self, package_install: PackageInstall) {
        self.engine = None;
        self.current = None;
        self.lint_base = None;
        self.columns_read_at = None;
        self.style.conversion_level = None;
        self.from_yaml = None;
        self.send_status(StatusPhase::Indexing, "Reading the project…".to_string());
        let options = self
            .options
            .engine_options()
            .install_packages(package_install);
        let mut engine = match EngineProject::open(options) {
            Ok(engine) => engine,
            Err(error) => return self.report_open_error(error),
        };
        let started = std::time::Instant::now();
        let project = match index_project(&mut engine, self.options.source_columns) {
            Ok(project) => project,
            Err(error) => {
                let message = format!("The project could not be read: {error}");
                self.log(MessageType::ERROR, message.clone());
                self.send_reported_problems(&error);
                return self.report_failure(message, Vec::new());
            }
        };
        self.log(
            MessageType::INFO,
            format!("indexed in {} ms", started.elapsed().as_millis()),
        );
        self.from_yaml = Some(measure_certain_share(&project.lineage));
        self.reload_style_file();
        self.engine = Some(engine);
        self.current = Some(project);
        self.last_good = None;
        self.apply_kept_columns();
        self.named_without_columns.clear();
        self.log_engine_output();
        self.send_live_context();
        self.publish_current();
    }

    /// Our line for each relation without known columns, once per load; the fork's
    /// other warnings and errors as they are, one log line each.
    fn log_engine_output(&mut self) {
        for note in s2_engine::take_engine_notes() {
            if note.code == Some(s2_engine::COLUMNS_UNKNOWN_CODE) {
                continue;
            }
            let code = note
                .code
                .map(|code| format!(" dbt{code}"))
                .unwrap_or_default();
            self.log(
                MessageType::LOG,
                format!("dbt engine{code}: {}", note.message),
            );
        }
        let (Some(engine), Some(current)) = (&self.engine, &self.current) else {
            return;
        };
        let unknown = s2_live::gather_relations_without_columns(
            &current.catalog,
            &engine.gather_introspected_relations(),
        );
        for relation in unknown {
            if self.named_without_columns.insert(relation.clone()) {
                let line = s2_live::describe_relation_without_columns(&relation);
                self.log(MessageType::LOG, line);
            }
        }
    }

    /// Warehouse columns kept for this connection are used at once, also offline.
    fn apply_kept_columns(&mut self) {
        let Some(ConnectionStatus::Ready(details)) = self.find_connection_status()
        else {
            return;
        };
        let address = WarehouseAddress::of(&details);
        let path = prepare_snapshot_path(&self.options.cache_dir(), &address);
        if !path.exists() {
            return;
        }
        let snapshot = match read_warehouse_snapshot(&path, &address) {
            Ok(snapshot) => snapshot,
            Err(error) => return self.log(MessageType::WARNING, error.to_string()),
        };
        let (Some(engine), Some(current)) =
            (self.engine.as_mut(), self.current.as_mut())
        else {
            return;
        };
        match apply_snapshot_to_project(current, engine, &snapshot) {
            Ok(_) => {
                self.columns_read_at = Some(snapshot.read_at);
                self.style.conversion_level = snapshot.conversion_level;
            }
            Err(error) => self.log(
                MessageType::WARNING,
                format!("The kept warehouse columns could not be used: {error}"),
            ),
        }
    }

    fn forget_warehouse_columns(&mut self) {
        let Some(ConnectionStatus::Ready(details)) = self.find_connection_status()
        else {
            let message = "No warehouse columns are kept: the profile names no \
                           connection yet.";
            return self.log(MessageType::INFO, message.to_string());
        };
        let address = WarehouseAddress::of(&details);
        let path = prepare_snapshot_path(&self.options.cache_dir(), &address);
        match std::fs::remove_file(&path) {
            Ok(()) => self.log(
                MessageType::INFO,
                format!("warehouse columns forgotten: {}", path.display()),
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                let message = format!("Cannot delete {}: {error}", path.display());
                return self.log(MessageType::ERROR, message);
            }
        }
        self.load(PackageInstall::Never);
    }

    fn find_connection_status(&self) -> Option<ConnectionStatus> {
        self.engine.as_ref()?.connection_details().ok()
    }

    fn send_live_context(&self) {
        let (Some(engine), Some(current)) = (&self.engine, &self.current) else {
            return;
        };
        let relations = gather_relations_to_sync(
            &current.snapshot,
            &engine.gather_introspected_relations(),
        );
        let _ = self.events.send(WorkerEvent::LiveContext {
            connection: self.find_connection_status(),
            relations,
        });
    }

    fn apply_warehouse_columns(&mut self, request: ApplyRequest) {
        let (Some(engine), Some(current)) =
            (self.engine.as_mut(), self.current.as_mut())
        else {
            let not_read = Err(LiveError::ProjectNotRead);
            return answer_sync(&self.events, request.reply, not_read);
        };
        let from_yaml = self
            .from_yaml
            .unwrap_or_else(|| measure_certain_share(&current.lineage));
        let declared =
            gather_declared_schemas(&current.snapshot, SourceColumns::Complete);
        if let Err(error) =
            apply_snapshot_to_project(current, engine, &request.snapshot)
        {
            let error = LiveError::NotApplied(error);
            self.log(MessageType::ERROR, error.to_string());
            return answer_sync(&self.events, request.reply, Err(error));
        }
        let drift = compare_declared_with_warehouse(
            &request.relations,
            &declared,
            &request.snapshot,
            &current.lineage,
        );
        let now = measure_certain_share(&current.lineage);
        let context = ReportContext {
            project: current.snapshot.project_name.clone(),
            address: request.details.address(),
            user: request.details.user(),
            target: request.details.target().to_string(),
            read_at: chrono::DateTime::<chrono::Local>::from(request.snapshot.read_at)
                .fixed_offset(),
            from_yaml,
            with_warehouse: now,
        };
        let result = SyncCatalogResult {
            markdown: render_sync_report(&drift, &context),
            tables_asked: drift.asked as u32,
            found: drift.found as u32,
            not_found: drift.not_found.len() as u32,
            declared_but_absent: drift.declared_but_absent.len() as u32,
            undeclared: drift.undeclared.len() as u32,
            certain_from_yaml: share_of(from_yaml),
            certain_with_warehouse: share_of(now),
        };
        self.columns_read_at = Some(request.snapshot.read_at);
        self.style.conversion_level = request.snapshot.conversion_level;
        self.log(
            MessageType::INFO,
            format!(
                "warehouse columns read: {} of {} tables found",
                drift.found, drift.asked
            ),
        );
        self.send_live_context();
        self.publish_current();
        answer_sync(&self.events, request.reply, Ok(result));
    }

    fn refresh(&mut self, files: &[PathBuf]) {
        let (Some(engine), Some(current)) =
            (self.engine.as_mut(), self.current.as_mut())
        else {
            return self.load(PackageInstall::Never);
        };
        match current.refresh_changed_files(engine, files) {
            Ok(report) => {
                self.mark_buffers_due();
                let retraced = report.retraced.len();
                self.log(MessageType::INFO, format!("refreshed {retraced} nodes"));
                self.log_engine_output();
                self.send_live_context();
                self.publish_current();
            }
            Err(error) => {
                let message = format!("The last save could not be compiled: {error}");
                self.log(MessageType::ERROR, message.clone());
                let files = files
                    .iter()
                    .map(|file| self.relative(file))
                    .collect::<Vec<_>>();
                self.report_failure(message, files);
            }
        }
    }

    /// Serves the current project, unless it broke models that the last good one had
    /// working: then the last good lineage stays, marked stale, and so do the lint's
    /// findings.
    fn publish_current(&mut self) {
        let Some(current) = &self.current else {
            return;
        };
        let root = self.options.project_root();
        let macro_names = self
            .engine
            .as_ref()
            .map(EngineProject::gather_macro_names)
            .unwrap_or_default();
        let folders = self
            .engine
            .as_ref()
            .and_then(EngineProject::gather_project_folders);
        let macros = self
            .engine
            .as_ref()
            .map(EngineProject::gather_macro_facts)
            .unwrap_or_default();
        let facts = EngineFacts {
            macro_names,
            macros,
            folders,
            previous: self
                .lint_base
                .as_ref()
                .map(|(served, _)| served.completion_arc()),
        };
        let fresh = Analysis::build(current.clone(), root, Staleness::default(), facts);
        let base = gather_diagnostics(&fresh);
        self.broken_files = gather_broken_files(&fresh);
        let newly_broken: BTreeSet<PathBuf> = match &self.last_good {
            Some(last_good) => {
                let before = gather_broken_files(last_good);
                self.broken_files
                    .iter()
                    .filter(|file| !before.contains(*file))
                    .cloned()
                    .collect()
            }
            None => BTreeSet::new(),
        };
        let served = match (&self.last_good, newly_broken.is_empty()) {
            (Some(last_good), false) => {
                let files: Vec<String> = newly_broken
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect();
                let message = format!(
                    "{} did not compile; showing lineage from before the last save.",
                    files.join(", ")
                );
                last_good.marked_stale(Staleness {
                    message: Some(message),
                    files,
                })
            }
            _ => {
                self.last_good = Some(fresh.clone());
                fresh
            }
        };
        let diagnostics = self.add_lint_diagnostics(&served, base.clone());
        self.lint_base = Some((served.clone(), base));
        self.send_published(served, Some(diagnostics));
        self.mark_buffers_due();
    }

    /// The rules in force from the settings and the project file, the least specific
    /// place first; a problem of the settings is logged once.
    fn apply_rules(&mut self) {
        let settings = &self.options.rules;
        // The files that a scope's `extends` names are read from the project's folder,
        // inside its repository.
        let root = ExtendsRoot::of_project(&self.options.project_root());
        let mut in_force = RulesInForce::built_in()
            .then(&read_settings_scope_in(
                &settings.user,
                PlaceKind::UserSettings,
                &root,
            ))
            .then(&self.project_file.file.rules)
            .then(&read_settings_scope_in(
                &settings.workspace,
                PlaceKind::WorkspaceSettings,
                &root,
            ));
        if let Some(folder) = &settings.folder {
            in_force = in_force.then(&read_settings_scope_in(
                folder,
                PlaceKind::FolderSettings,
                &root,
            ));
        }
        // The rules the project defines and the names that no place defines are known
        // once every place is read.
        let in_force = in_force.finalize();
        let settings_problems: Vec<String> = in_force
            .problems()
            .iter()
            .filter(|problem| problem.place.line().is_none())
            .map(|problem| problem.describe())
            .collect();
        for problem in settings_problems {
            if self.problems_logged.insert(problem.clone()) {
                self.log(MessageType::WARNING, problem);
            }
        }
        self.skipped_rules = in_force.checks_off();
        let project = read_project_name(&self.options.project_root());
        // Only once the project file was read, the changes that follow are somebody's.
        let changes_nothing = match self.rules_loaded {
            true => {
                describe_what_changes_nothing(&self.style.rules, &in_force, &project)
            }
            false => Vec::new(),
        };
        self.style.rules = in_force.clone();
        let shown = RulesShown {
            in_force,
            project,
            changes_nothing,
        };
        let _ = self.events.send(WorkerEvent::Rules(Box::new(shown)));
    }

    fn add_lint_diagnostics(
        &self,
        analysis: &Analysis,
        diagnostics: BTreeMap<String, Vec<Diagnostic>>,
    ) -> BTreeMap<String, Vec<Diagnostic>> {
        let run = run_lint(analysis, &self.skipped_rules);
        self.log(MessageType::LOG, run.describe());
        *self
            .served_lint
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = run.diagnostics.clone();
        let mut merged = merge_diagnostics(diagnostics, run.diagnostics);
        let read = &self.project_file;
        if let Some(name) = read.name.filter(|_| !read.file.problems.is_empty()) {
            let uri = analysis.file_uri(std::path::Path::new(name.as_str()));
            let text = s2_sql::SqlText::new(&read.text);
            let found = describe_project_file_problems(&read.file.problems, &text);
            merged.entry(uri).or_default().extend(found);
        }
        for other in &read.not_read {
            let uri = analysis.file_uri(std::path::Path::new(other.name.as_str()));
            // Only the first line is shown, and the file may be anything.
            let text = read_text_prefix(
                &self.options.project_root().join(other.name.as_str()),
                FIRST_LINE_SEARCH,
            )
            .unwrap_or_default();
            let found = describe_project_file_problems(
                std::slice::from_ref(&other.problem),
                &s2_sql::SqlText::new(&text),
            );
            merged.entry(uri).or_default().extend(found);
        }
        merged
    }

    /// The project file as it is saved, under the first of its four names; no file
    /// names nothing.
    fn reload_style_file(&mut self) {
        self.project_file = read_project_file_in(&self.options.project_root());
        self.apply_rules();
        self.rules_loaded = true;
    }

    /// The lint again on the last index run, without compiling anything.
    fn relint(&mut self) {
        let Some((analysis, base)) = &self.lint_base else {
            return;
        };
        let diagnostics = self.add_lint_diagnostics(analysis, base.clone());
        let _ = self.events.send(WorkerEvent::Diagnostics(diagnostics));
        self.mark_buffers_due();
    }

    /// Errors the engine reported against files before it gave up on the project.
    fn send_reported_problems(&self, error: &ProjectError) {
        let ProjectError::Source(source) = error else {
            return;
        };
        let Some(EngineError::Reported { problems, .. }) = source.downcast_ref() else {
            return;
        };
        let root = self.options.project_root();
        let diagnostics = gather_load_diagnostics(&root, problems);
        let _ = self.events.send(WorkerEvent::Diagnostics(diagnostics));
    }

    fn report_open_error(&mut self, error: EngineError) {
        let (phase, message) = match &error {
            EngineError::PackagesMissing { missing, .. } => (
                StatusPhase::PackagesMissing,
                format!(
                    "Packages not installed: {}. Install them to trace this project \
                     (dbt S2: Install Packages).",
                    missing.join(", ")
                ),
            ),
            _ => (StatusPhase::Error, error.to_string()),
        };
        self.log(MessageType::ERROR, error.to_string());
        self.send_status(phase, message);
    }

    /// Keeps serving the last good lineage, marked stale; an error when there is none.
    fn report_failure(&mut self, message: String, files: Vec<String>) {
        match &self.last_good {
            Some(last_good) => {
                let root = self.options.project_root();
                let stale = last_good.marked_stale(Staleness {
                    message: Some(shorten_paths(&message, &root, None)),
                    files,
                });
                self.send_published(stale, None);
            }
            None => self.send_status(StatusPhase::Error, message),
        }
    }

    fn send_published(
        &self,
        analysis: Analysis,
        diagnostics: Option<BTreeMap<String, Vec<Diagnostic>>>,
    ) {
        let status = self.prepare_status(&analysis);
        let _ = self.events.send(WorkerEvent::Published {
            analysis,
            diagnostics,
            saves_read: self.saves_read,
        });
        let _ = self.events.send(WorkerEvent::Status(status));
    }

    fn prepare_status(&self, analysis: &Analysis) -> StatusParams {
        let (models, columns, untraced) = count_columns(analysis);
        let (phase, message) = match &analysis.stale.message {
            Some(message) => (StatusPhase::Stale, message.clone()),
            None => (
                StatusPhase::Ready,
                format!("Lineage ready: {}.", describe_counts(models, columns)),
            ),
        };
        StatusParams {
            phase,
            models: models as u32,
            columns: columns as u32,
            traced_share: share(columns - untraced, columns),
            certain_share: share_of(measure_certain_share(&analysis.project.lineage)),
            connection: self.describe_columns(),
            placeholders: self.placeholders.clone(),
            message,
            stale_files: analysis.stale.files.clone(),
        }
    }

    fn send_status(&self, phase: StatusPhase, message: String) {
        let root = self.options.project_root();
        let message = shorten_paths(&message, &root, None);
        let _ = self.events.send(WorkerEvent::Status(StatusParams {
            phase,
            models: 0,
            columns: 0,
            traced_share: 0.0,
            certain_share: 0.0,
            connection: self.describe_columns(),
            placeholders: self.placeholders.clone(),
            message,
            stale_files: Vec::new(),
        }));
    }

    /// Offline as far as this worker knows; the main thread fills in the connection.
    fn describe_columns(&self) -> ConnectionState {
        let mut state = ConnectionState::offline();
        if let Some(read_at) = self.columns_read_at {
            let local = chrono::DateTime::<chrono::Local>::from(read_at);
            state.columns_read_at = Some(local.format("%Y-%m-%d %H:%M").to_string());
            let age = SystemTime::now()
                .duration_since(read_at)
                .unwrap_or_default();
            state.columns_age_seconds = Some(age.as_secs_f64().floor());
        }
        state.conversion_level =
            self.style.conversion_level.map(|level| level.to_string());
        state
    }

    fn log(&self, level: MessageType, message: String) {
        let _ = self.events.send(WorkerEvent::Log(level, message));
    }

    fn relative_path_of(&self, file: &std::path::Path) -> PathBuf {
        let root = self.options.project_root();
        file.strip_prefix(&root).unwrap_or(file).to_path_buf()
    }

    fn relative(&self, file: &std::path::Path) -> String {
        let root = self.options.project_root();
        file.strip_prefix(&root)
            .unwrap_or(file)
            .display()
            .to_string()
    }
}

/// A failed sync after going live still answers that the connection is live.
pub fn answer_sync(
    events: &Sender<WorkerEvent>,
    reply: SyncReply,
    result: Result<SyncCatalogResult, LiveError>,
) {
    let response = match reply {
        SyncReply::SyncCatalog(id) => prepare_response(id, result),
        SyncReply::GoLive(id, connection) => {
            let (sync, sync_error) = match result {
                Ok(sync) => (Some(sync), None),
                Err(error) => (None, Some(error.to_string())),
            };
            let result = GoLiveResult {
                connection,
                sync,
                sync_error,
            };
            prepare_response(id, Ok::<_, LiveError>(result))
        }
    };
    let _ = events.send(WorkerEvent::Answer(response));
}

fn share_of(certain: CertainShare) -> f64 {
    share(certain.certain, certain.total)
}

/// Project-relative: the files of models that do not trace, and the files the engine
/// reported errors against while loading.
fn gather_broken_files(analysis: &Analysis) -> BTreeSet<PathBuf> {
    let broken_statuses = [
        NodeStatus::NotCompiled,
        NodeStatus::ParseFailed,
        NodeStatus::NoModelQuery,
        NodeStatus::TraceFailed,
    ];
    let broken_nodes: Vec<&NodeId> = analysis
        .project
        .lineage
        .nodes()
        .filter(|node| broken_statuses.contains(&node.status))
        .map(|node| &node.summary.id)
        .collect();
    let node_files = broken_nodes
        .into_iter()
        .filter_map(|node| analysis.find_project_node(node)?.file_path.clone());
    let reported_files = analysis
        .project
        .snapshot
        .load_problems
        .iter()
        .map(|problem| problem.file.clone());
    node_files.chain(reported_files).collect()
}
