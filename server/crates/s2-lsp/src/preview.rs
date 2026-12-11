//! The live worker: runs one preview at a time on the interactive channel and answers
//! its request when the rows are in, the statement was refused or failed, or the
//! request was cancelled. The main thread never waits on it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use lsp_server::RequestId;
use lsp_types::MessageType;
use s2_draft::FilledCall;
use s2_live::{
    CannotResolve, HeaderFacts, INLINE_LIMIT, OnTheFly, PreviewEnd, ResolvedStatement,
    SavedState, SharedBuild, StatementRequest, StatementScope, TemplateSpot,
    UpstreamPolicy, VariantChoice, WarehouseTables, describe_rejection,
    render_result_header, resolve_statement, shape_preview_statement,
    shape_result_page, shape_statement,
};
use s2_project::NodeId;
use s2_warehouse::{
    Channel, ConnectionDetails, QueryLimits, QueryResult, ReadOnlySql, Warehouse,
    WarehouseError,
};

use crate::analysis::Analysis;
use crate::buffer::describe_panic;
use crate::check::{CheckDone, CheckJob, run_check};
use crate::errors::{LiveError, SharedBuildError};
use crate::live::{describe_connection_target, prepare_response};
use crate::locks::lock;
use crate::plan::{PlanJob, run_plan};
use crate::protocol::{
    CellKind, PreviewOutcome, PreviewParams, PreviewProblem, PreviewResult,
    PreviewScope, RenderVariantName, ResultCell, ResultColumn, ResultPage,
};
use crate::reports::name_of_variant;
use crate::run_target::{OtherTarget, ReadCount, RunTargets};
use crate::scratch_file_run::{RunContext, RunPlan, run_statements};
use crate::scratch_run::ScratchStatement;
use crate::worker::WorkerEvent;
use crate::{SharedBuildRequest, WarehouseConnector};
use s2_warehouse::prepare_read_only_statement;

/// When a cancel is sent again while the statement has not ended: a cancel that
/// arrives before the statement reaches the server finds nothing to stop. After the
/// last step, every second.
const CANCEL_BACKOFF: [Duration; 4] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
];
const CANCEL_REPEAT: Duration = Duration::from_secs(1);

/// The wait before the cancel after the `sent`-th one.
fn wait_before_resending(sent: usize) -> Duration {
    CANCEL_BACKOFF
        .get(sent.saturating_sub(1))
        .copied()
        .unwrap_or(CANCEL_REPEAT)
}

/// The connection the metadata worker opened, shared with the live worker.
pub struct LiveConnection {
    pub warehouse: Arc<dyn Warehouse>,
    pub details: ConnectionDetails,
}

pub type ConnectionSlot = Arc<Mutex<Option<Arc<LiveConnection>>>>;

/// The rows of a preview, so a shortened cell can be read whole.
pub struct KeptResult {
    pub result_id: u32,
    pub result: QueryResult,
}

/// The rows of the last preview, or of every statement of the last run.
#[derive(Default)]
pub struct KeptResults {
    results: Vec<KeptResult>,
}

impl KeptResults {
    /// Only this one stays: a newer preview replaces what was kept.
    pub fn keep_alone(&mut self, kept: KeptResult) {
        self.results = vec![kept];
    }

    /// Stays beside the others of the run.
    pub fn keep_with_run(&mut self, kept: KeptResult) {
        self.results.push(kept);
    }

    pub fn forget_all(&mut self) {
        self.results.clear();
    }

    pub fn find(&self, result_id: u32) -> Option<&KeptResult> {
        self.results.iter().find(|kept| kept.result_id == result_id)
    }

    pub fn held_bytes(&self) -> usize {
        self.results.iter().map(|kept| kept.result.bytes).sum()
    }
}

pub type KeptSlot = Arc<Mutex<KeptResults>>;

/// Whether a statement's rows replace what was kept or stay beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keeping {
    Alone,
    WithRun,
}

/// Whose limit `max_bytes` is: the statement's own, or what is left of its run's 64 MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SizeLimit {
    Own,
    Run,
}

/// Set by the main thread; watched while the statement runs.
#[derive(Default)]
pub struct CancelToken {
    state: Mutex<TokenState>,
    wake: Condvar,
}

#[derive(Default)]
struct TokenState {
    cancelled: bool,
    finished: bool,
}

impl CancelToken {
    pub fn cancel(&self) {
        lock(&self.state).cancelled = true;
        self.wake.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        lock(&self.state).cancelled
    }

    pub(crate) fn finish(&self) {
        lock(&self.state).finished = true;
        self.wake.notify_all();
    }

    /// Runs `work` while a second thread cancels it on the server once the token is
    /// cancelled; the watch ends however `work` ends, a panic included.
    pub(crate) fn run_watched<T>(
        &self,
        warehouse: &dyn Warehouse,
        work: impl FnOnce() -> T,
    ) -> T {
        struct Finish<'a>(&'a CancelToken);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.finish();
            }
        }
        // A run watches one statement after another with the same token.
        lock(&self.state).finished = false;
        std::thread::scope(|scope| {
            let watcher = scope.spawn(|| self.watch(warehouse));
            let outcome = {
                let _finish = Finish(self);
                work()
            };
            let _ = watcher.join();
            outcome
        })
    }

    /// Until the statement ends: once cancelled, cancels it on the server, again and
    /// again.
    fn watch(&self, warehouse: &dyn Warehouse) {
        let mut state = lock(&self.state);
        let mut sent = 0;
        while !state.finished {
            if state.cancelled {
                drop(state);
                let _ = warehouse.cancel_running(Channel::Interactive);
                sent += 1;
                state = lock(&self.state);
                if state.finished {
                    break;
                }
                state = wait(&self.wake, state, wait_before_resending(sent));
                continue;
            }
            state = self
                .wake
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

/// Where models live under the fallback target: asked once per target, a failure
/// included, again after the project was read whole.
pub struct SharedBuilds {
    pub connector: Arc<dyn WarehouseConnector>,
    /// `target` is filled in per request.
    pub ask: SharedBuildRequest,
    kept: Mutex<Option<KeptSharedBuild>>,
}

struct KeptSharedBuild {
    target: String,
    full_reads: u64,
    answer: Result<SharedBuild, SharedBuildError>,
}

/// Whether the answer was asked for now or kept from before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Now,
    Before,
    /// The request was cancelled: nothing is kept, nothing is logged.
    Cancelled,
}

impl SharedBuilds {
    pub fn new(
        connector: Arc<dyn WarehouseConnector>,
        ask: SharedBuildRequest,
    ) -> Self {
        SharedBuilds {
            connector,
            ask,
            kept: Mutex::new(None),
        }
    }

    fn read(
        &self,
        target: &str,
        full_reads: u64,
        token: &CancelToken,
    ) -> (Result<SharedBuild, SharedBuildError>, Asked) {
        if let Some(kept) = lock(&self.kept).as_ref()
            && kept.target == target
            && kept.full_reads == full_reads
        {
            return (kept.answer.clone(), Asked::Before);
        }
        let cancelled = || token.is_cancelled();
        if cancelled() {
            return (Err(SharedBuildError::Cancelled), Asked::Cancelled);
        }
        let ask = SharedBuildRequest {
            target: target.to_string(),
            ..self.ask.clone()
        };
        let answer = self.connector.read_shared_build(&ask, &cancelled);
        if answer.is_err() && cancelled() {
            return (answer, Asked::Cancelled);
        }
        *lock(&self.kept) = Some(KeptSharedBuild {
            target: target.to_string(),
            full_reads,
            answer: answer.clone(),
        });
        (answer, Asked::Now)
    }
}

pub struct PreviewJob {
    pub id: RequestId,
    pub result_id: u32,
    pub params: PreviewParams,
    pub analysis: Analysis,
    pub node: NodeId,
    pub template: String,
    pub token: Arc<CancelToken>,
    /// How often the project was read whole: the shared build is read again after.
    pub full_reads: u64,
}

pub enum LiveCommand {
    Preview(Box<PreviewJob>),
    Check(Box<CheckJob>),
    Scratch(Box<ScratchJob>),
    ScratchRun(Box<ScratchRunJob>),
    Plan(Box<PlanJob>),
    DescribeTarget(Box<DescribeTargetJob>),
    Shutdown,
}

/// Where a run on another target would connect, for the consent prompt.
pub struct DescribeTargetJob {
    pub id: RequestId,
    pub target: String,
    pub full_reads: ReadCount,
    pub token: Arc<CancelToken>,
}

/// A statement of a scratch file to run.
pub struct ScratchJob {
    pub id: RequestId,
    pub result_id: u32,
    /// The file's name, for the header.
    pub name: String,
    /// The text the statement was read from, to fill in `ref` and `source` again with
    /// another target's names.
    pub text: String,
    /// As the editor's target names the models.
    pub statement: ScratchStatement,
    pub run_on: RunOn,
    pub row_limit: u32,
    pub timeout_seconds: u32,
    pub token: Arc<CancelToken>,
}

/// The statements of a selection or a whole scratch file, to run one after another.
pub struct ScratchRunJob {
    pub id: RequestId,
    /// Names the run in the notifications that tell its progress.
    pub progress_token: String,
    /// The result of the statement with index `n` is `first_result_id + n`.
    pub first_result_id: u32,
    pub name: String,
    pub plan: RunPlan,
    pub run_on: RunOn,
    pub row_limit: u32,
    pub timeout_seconds: u32,
    pub token: Arc<CancelToken>,
}

/// Where a scratch statement runs.
pub enum RunOn {
    /// The editor's live connection, under the editor's target.
    Editor {
        target: String,
    },
    Elsewhere(OtherTarget),
}

impl RunOn {
    pub fn target(&self) -> &str {
        match self {
            RunOn::Editor { target } => target,
            RunOn::Elsewhere(other) => &other.target,
        }
    }
}

impl ScratchJob {
    /// The job's statement, or `statement`: that of another target's names.
    pub(crate) fn step<'a>(
        &'a self,
        statement: &'a ScratchStatement,
    ) -> StatementStep<'a> {
        StatementStep {
            name: &self.name,
            target: self.run_on.target(),
            result_id: self.result_id,
            statement,
            row_limit: self.row_limit,
            max_bytes: QueryLimits::preview().max_bytes,
            size_limit: SizeLimit::Own,
            keeping: Keeping::Alone,
            timeout_seconds: self.timeout_seconds,
            token: &self.token,
        }
    }
}

/// What sending one statement of a scratch file needs, alone or in a run.
pub(crate) struct StatementStep<'a> {
    /// The file's name, for the header.
    pub name: &'a str,
    pub target: &'a str,
    pub result_id: u32,
    pub statement: &'a ScratchStatement,
    pub row_limit: u32,
    /// Rows are read up to this size.
    pub max_bytes: usize,
    pub size_limit: SizeLimit,
    pub keeping: Keeping,
    pub timeout_seconds: u32,
    pub token: &'a CancelToken,
}

impl StatementStep<'_> {
    /// `scratch.sql · line 3 · default`, then how it ended.
    fn facts(&self) -> HeaderFacts {
        HeaderFacts {
            model: format!("{} · line {}", self.name, self.statement.position.line + 1),
            cte: None,
            target: self.target.to_string(),
            variant: None,
            substitutions: None,
            saved: SavedState::Saved,
        }
    }

    fn empty_result(&self) -> PreviewResult {
        PreviewResult {
            result_id: self.result_id,
            outcome: PreviewOutcome::NotSent,
            header: String::new(),
            model: self.name.to_string(),
            node: None,
            cte: None,
            target: self.target.to_string(),
            variant: RenderVariantName::Normal,
            variants: Vec::new(),
            row_limit: self.row_limit,
            page: None,
            more_rows: false,
            problem: None,
            sql: Some(self.statement.sql.clone()),
        }
    }

    /// The answer for a statement that is not sent, and why.
    pub(crate) fn describe_not_sent(&self, message: String) -> PreviewResult {
        let mut result = self.empty_result();
        result.header = render_result_header(&self.facts(), &PreviewEnd::NotSent);
        result.problem = Some(problem(message));
        result
    }

    /// The answer for a statement of a run that stopped before it, and why.
    pub(crate) fn describe_not_run(&self, message: String) -> PreviewResult {
        let mut result = self.describe_not_sent(message);
        result.outcome = PreviewOutcome::NotRun;
        result.header = render_result_header(&self.facts(), &PreviewEnd::NotRun);
        result
    }
}

/// The file name of a URI, as the header shows it.
pub fn describe_scratch_file(uri: &str) -> String {
    let path = uri.split(['?', '#']).next().unwrap_or(uri);
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.rsplit(':').next().unwrap_or(name);
    match name.is_empty() {
        true => uri.to_string(),
        false => name.replace("%20", " "),
    }
}

/// The answer when the statement is not sent: other Jinja, or the guard refused it.
pub(crate) fn refuse_scratch_statement(step: &StatementStep) -> Option<PreviewResult> {
    let message = match prepare_read_only_statement(&step.statement.sql) {
        _ if step.statement.has_other_jinja => {
            "Not sent: a scratch file fills in only \
            ref() and source(); this statement holds other Jinja."
                .to_string()
        }
        Ok(_) => return None,
        Err(refusal) => format!("Not sent: {refusal}"),
    };
    Some(step.describe_not_sent(message))
}

pub fn spawn_live_worker(
    connection: ConnectionSlot,
    kept: KeptSlot,
    shared_builds: SharedBuilds,
    run_targets: RunTargets,
    events: Sender<WorkerEvent>,
) -> std::io::Result<(Sender<LiveCommand>, JoinHandle<()>)> {
    let (commands, received) = crossbeam_channel::unbounded();
    let handle = std::thread::Builder::new()
        .name("dbt-s2-live".to_string())
        .stack_size(s2_sql::WORK_STACK_BYTES)
        .spawn(move || {
            let worker = LiveWorker {
                connection,
                kept,
                shared_builds,
                run_targets,
                events,
            };
            worker.run(&received)
        })?;
    Ok((commands, handle))
}

struct LiveWorker {
    connection: ConnectionSlot,
    kept: KeptSlot,
    shared_builds: SharedBuilds,
    run_targets: RunTargets,
    events: Sender<WorkerEvent>,
}

impl LiveWorker {
    fn run(&self, commands: &Receiver<LiveCommand>) {
        for command in commands {
            let (id, check) = match &command {
                LiveCommand::Preview(job) => (job.id.clone(), None),
                LiveCommand::Check(job) => (job.id.clone(), Some(job.as_ref())),
                LiveCommand::Scratch(job) => (job.id.clone(), None),
                LiveCommand::ScratchRun(job) => (job.id.clone(), None),
                LiveCommand::Plan(job) => (job.id.clone(), None),
                LiveCommand::DescribeTarget(job) => (job.id.clone(), None),
                LiveCommand::Shutdown => return,
            };
            let answered = catch_unwind(AssertUnwindSafe(|| match &command {
                LiveCommand::Preview(job) => self.answer_preview(job),
                LiveCommand::Check(job) => self.answer_check(job),
                LiveCommand::Scratch(job) => self.answer_scratch(job),
                LiveCommand::ScratchRun(job) => self.answer_scratch_run(job),
                LiveCommand::Plan(job) => self.answer_plan(job),
                LiveCommand::DescribeTarget(job) => self.answer_describe_target(job),
                LiveCommand::Shutdown => {}
            }));
            if let Err(panic) = answered {
                self.answer_crash(id, check, &describe_panic(panic.as_ref()));
            }
        }
    }

    /// One request failed inside dbt S2: it is answered, the log says why.
    fn answer_crash(&self, id: RequestId, check: Option<&CheckJob>, reason: &str) {
        let message = format!("A live request failed unexpectedly: {reason}");
        let _ = self
            .events
            .send(WorkerEvent::Log(MessageType::ERROR, message));
        let event = match check {
            Some(job) => WorkerEvent::Checked(Box::new(CheckDone {
                id,
                uri: job.uri.clone(),
                node: job.node.clone(),
                answer: Err(LiveError::Crashed),
                diagnostics: None,
                engine: None,
                sql_hash: 0,
            })),
            None => WorkerEvent::Answer(LiveError::Crashed.into_response(id)),
        };
        let _ = self.events.send(event);
    }

    fn answer_plan(&self, job: &PlanJob) {
        let live = lock(&self.connection).clone();
        let answer = match live {
            Some(live) => {
                let shared = self.find_shared_build(
                    job.params.fallback_target.as_deref(),
                    job.full_reads,
                    &job.token,
                );
                run_plan(job, &live, prepare_upstream(None, shared))
            }
            None => Err(LiveError::Offline),
        };
        let response = prepare_response(job.id.clone(), answer);
        let _ = self.events.send(WorkerEvent::Answer(response));
    }

    fn answer_scratch(&self, job: &ScratchJob) {
        let live = lock(&self.connection).clone();
        let answer = match (live, &job.run_on) {
            (None, _) => Err(LiveError::Offline),
            (Some(live), RunOn::Editor { .. }) => {
                let step = job.step(&job.statement);
                run_scratch(&step, &live, &self.kept)
            }
            (Some(_), RunOn::Elsewhere(other)) => {
                match self.run_targets.prepare(job, other) {
                    Ok((live, statement)) => {
                        let step = job.step(&statement);
                        run_scratch(&step, &live, &self.kept)
                    }
                    Err(_) if job.token.is_cancelled() => {
                        Ok(cancel_scratch(&job.step(&job.statement)))
                    }
                    Err(error) => Err(error),
                }
            }
        };
        let response = prepare_response(job.id.clone(), answer);
        let _ = self.events.send(WorkerEvent::Answer(response));
    }

    fn answer_scratch_run(&self, job: &ScratchRunJob) {
        let context = RunContext {
            connection: &self.connection,
            kept: &self.kept,
            run_targets: &self.run_targets,
            events: &self.events,
        };
        let answer = run_statements(job, &context);
        let response = prepare_response(job.id.clone(), answer);
        let _ = self.events.send(WorkerEvent::Answer(response));
    }

    fn answer_describe_target(&self, job: &DescribeTargetJob) {
        let answer = self
            .run_targets
            .resolve(&job.target, job.full_reads, &job.token)
            .map(|resolved| describe_connection_target(&resolved.connection))
            .map_err(LiveError::TargetNotResolved);
        let response = prepare_response(job.id.clone(), answer);
        let _ = self.events.send(WorkerEvent::Answer(response));
    }

    fn answer_check(&self, job: &CheckJob) {
        let live = lock(&self.connection).clone();
        let done = match live {
            Some(live) => {
                let shared = self.find_shared_build(
                    job.params.fallback_target.as_deref(),
                    job.full_reads,
                    &job.token,
                );
                let upstream = prepare_upstream(None, shared);
                run_check(job, &live, upstream)
            }
            None => CheckDone {
                id: job.id.clone(),
                uri: job.uri.clone(),
                node: job.node.clone(),
                answer: Err(LiveError::Offline),
                diagnostics: None,
                engine: None,
                sql_hash: 0,
            },
        };
        let _ = self.events.send(WorkerEvent::Checked(Box::new(done)));
    }

    /// The fallback target's names, when the request names one and they can be read.
    fn find_shared_build(
        &self,
        target: Option<&str>,
        full_reads: u64,
        token: &CancelToken,
    ) -> Option<SharedBuild> {
        let target = target.filter(|target| !target.trim().is_empty())?;
        match self.shared_builds.read(target, full_reads, token) {
            (Ok(shared), _) => Some(shared),
            (Err(_), Asked::Before | Asked::Cancelled) => None,
            (Err(reason), Asked::Now) => {
                let message = format!(
                    "The shared build is not used: {reason}. Missing upstream models are \
                     computed on the fly. dbt S2 asks again when dbt_project.yml or a \
                     profiles.yml is saved in the editor, when the project is read again \
                     in full (dbt S2: Reindex Project, which also reads a profiles.yml \
                     outside the project) or when dbtS2.live.fallbackTarget changes."
                );
                let _ = self
                    .events
                    .send(WorkerEvent::Log(MessageType::WARNING, message));
                None
            }
        }
    }

    fn answer_preview(&self, job: &PreviewJob) {
        let (connection, kept, events) = (&self.connection, &self.kept, &self.events);
        let live = lock(connection).clone();
        let response = match live {
            Some(live) => {
                let shared = self.find_shared_build(
                    job.params.fallback_target.as_deref(),
                    job.full_reads,
                    &job.token,
                );
                let upstream = prepare_upstream(job.params.inline_limit, shared);
                run_preview(job, &live, kept, upstream)
            }
            None => Err(LiveError::Offline),
        };
        let response = prepare_response(job.id.clone(), response);
        let _ = events.send(WorkerEvent::Answer(response));
    }
}

/// The answer to a run cancelled before its statement was sent.
pub(crate) fn cancel_scratch(step: &StatementStep) -> PreviewResult {
    let mut result = step.empty_result();
    result.outcome = PreviewOutcome::Cancelled;
    let end = PreviewEnd::Cancelled {
        after: Duration::ZERO,
    };
    result.header = render_result_header(&step.facts(), &end);
    result
}

/// Sends the statement through the read-only guard, unless the job was cancelled first.
pub(crate) fn run_scratch(
    step: &StatementStep,
    live: &LiveConnection,
    kept: &KeptSlot,
) -> Result<PreviewResult, LiveError> {
    if step.token.is_cancelled() {
        return Ok(cancel_scratch(step));
    }
    let result = step.empty_result();
    let statement = prepare_read_only_statement(&step.statement.sql)
        .map_err(LiveError::NotReadOnly)?;
    let row_limit = step.row_limit as usize;
    let shaped = shape_statement(&statement, row_limit).statement;
    let sending = Sending {
        statement: &shaped,
        facts: step.facts(),
        row_limit,
        max_bytes: step.max_bytes,
        size_limit: step.size_limit,
        keeping: step.keeping,
        timeout_seconds: u64::from(step.timeout_seconds),
        token: step.token,
        result_id: step.result_id,
        filled: &step.statement.filled,
    };
    Ok(send_statement(&sending, live, kept, result))
}

pub(crate) fn prepare_upstream(
    inline_limit: Option<u32>,
    shared: Option<SharedBuild>,
) -> UpstreamPolicy {
    let on_the_fly = match inline_limit {
        Some(0) => OnTheFly::Off,
        Some(limit) => OnTheFly::UpTo(limit.min(100) as usize),
        None => OnTheFly::UpTo(INLINE_LIMIT),
    };
    UpstreamPolicy::default()
        .shared(shared)
        .on_the_fly(on_the_fly)
}

pub const PREVIEW_OFFLINE: &str =
    "dbt S2 is offline. Go live first: the warehouse is only read while live.";

fn run_preview(
    job: &PreviewJob,
    live: &LiveConnection,
    kept: &KeptSlot,
    upstream: UpstreamPolicy,
) -> Result<PreviewResult, LiveError> {
    let started = Instant::now();
    let project_node = job
        .analysis
        .find_project_node(&job.node)
        .ok_or(LiveError::NotAModel)?;
    let mut result = prepare_result(job, &project_node.name, live.details.target());
    if job.token.is_cancelled() {
        return Ok(cancelled(result, &job.params, Duration::ZERO));
    }
    let request = StatementRequest {
        project: &job.analysis.project.snapshot,
        model: job.node.clone(),
        variant: choose_variant(job.params.variant),
        scope: prepare_scope(&job.params.scope, &job.template),
        session_database: Some(live.details.database()),
        target: live.details.target().to_string(),
        user: live.details.user(),
        upstream,
    };
    let tables = WarehouseTables {
        warehouse: live.warehouse.as_ref(),
    };
    let resolved =
        match resolve_statement(&request, &job.analysis.project.lineage, &tables) {
            Ok(resolved) => resolved,
            Err(_) if job.token.is_cancelled() => {
                return Ok(cancelled(result, &job.params, started.elapsed()));
            }
            Err(refused) => {
                return describe_refusal(result, &job.params, &live.details, refused);
            }
        };
    fill_resolved(&mut result, &resolved);
    if job.token.is_cancelled() {
        return Ok(cancelled(result, &job.params, started.elapsed()));
    }
    let row_limit = job.params.row_limit.clamp(1, 5_000) as usize;
    let statement = shape_preview_statement(&resolved, row_limit);
    let sending = Sending {
        statement: &statement,
        facts: header_facts(&result, &resolved, &job.params),
        row_limit,
        max_bytes: QueryLimits::preview().max_bytes,
        size_limit: SizeLimit::Own,
        keeping: Keeping::Alone,
        timeout_seconds: timeout_seconds(&job.params),
        token: &job.token,
        result_id: job.result_id,
        filled: &[],
    };
    Ok(send_statement(&sending, live, kept, result))
}

/// A statement with its row limit, and what its header says.
pub(crate) struct Sending<'a> {
    pub statement: &'a ReadOnlySql,
    pub facts: HeaderFacts,
    pub row_limit: usize,
    /// Rows are read up to this size.
    pub max_bytes: usize,
    pub size_limit: SizeLimit,
    pub keeping: Keeping,
    pub timeout_seconds: u64,
    pub token: &'a CancelToken,
    pub result_id: u32,
    /// The `ref` and `source` of a scratch statement, as filled in.
    pub filled: &'a [(String, FilledCall)],
}

/// Sends it on the interactive channel, cancelled on the server when the token is,
/// and fills in the result: its rows, or how it ended.
pub(crate) fn send_statement(
    sending: &Sending,
    live: &LiveConnection,
    kept: &KeptSlot,
    mut result: PreviewResult,
) -> PreviewResult {
    let Sending {
        statement,
        facts,
        row_limit,
        max_bytes,
        size_limit,
        keeping,
        timeout_seconds,
        token,
        result_id,
        filled,
    } = sending;
    let row_limit = *row_limit;
    result.sql = Some(statement.as_str().to_string());
    let limits = QueryLimits::preview()
        .max_rows(row_limit + 1)
        .max_bytes(*max_bytes)
        .timeout(Duration::from_secs(*timeout_seconds));
    let sent = Instant::now();
    let outcome = token.run_watched(live.warehouse.as_ref(), || {
        live.warehouse
            .query(statement, Channel::Interactive, &limits)
    });
    match outcome {
        Ok(rows) => {
            let end = PreviewEnd::of_rows(&rows, row_limit, limits.max_bytes);
            result.outcome = PreviewOutcome::Rows;
            result.header = render_result_header(facts, &end);
            result.page = Some(convert_page(shape_result_page(&rows, row_limit)));
            result.more_rows = matches!(
                end,
                PreviewEnd::Rows {
                    more: s2_live::MoreRows::Exist,
                    ..
                } | PreviewEnd::SizeLimit { .. }
            );
            if let PreviewEnd::SizeLimit { max_bytes, .. } = end {
                result.problem = Some(describe_size_limit(max_bytes, *size_limit));
            }
            let kept_rows = KeptResult {
                result_id: *result_id,
                result: rows,
            };
            match keeping {
                Keeping::Alone => lock(kept).keep_alone(kept_rows),
                Keeping::WithRun => lock(kept).keep_with_run(kept_rows),
            }
            result
        }
        Err(_) if token.is_cancelled() => {
            let plain = HeaderFacts {
                variant: None,
                substitutions: None,
                ..facts.clone()
            };
            result.outcome = PreviewOutcome::Cancelled;
            result.header = render_result_header(
                &plain,
                &PreviewEnd::Cancelled {
                    after: sent.elapsed(),
                },
            );
            result.page = None;
            result.more_rows = false;
            result
        }
        Err(error) => {
            let end = PreviewEnd::of_error(&error, sent.elapsed(), *timeout_seconds);
            result.header = render_result_header(facts, &end);
            result.outcome = match end {
                PreviewEnd::Cancelled { .. } => PreviewOutcome::Cancelled,
                PreviewEnd::TimeLimit { .. } => PreviewOutcome::TimedOut,
                PreviewEnd::Rejected { .. } => PreviewOutcome::Rejected,
                _ => PreviewOutcome::ConnectionLost,
            };
            result.problem = match end {
                PreviewEnd::Cancelled { .. } => None,
                PreviewEnd::TimeLimit { timeout_seconds } => {
                    Some(describe_time_limit(timeout_seconds))
                }
                PreviewEnd::Rejected { .. } => Some(name_filled_table(
                    describe_error(&error),
                    &error,
                    filled,
                    facts,
                )),
                _ => Some(describe_lost_connection(&live.details)),
            };
            result
        }
    }
}

fn describe_size_limit(max_bytes: usize, size_limit: SizeLimit) -> PreviewProblem {
    match size_limit {
        SizeLimit::Own => problem(format!(
            "Stopped at {} of rows: the page shows the rows read until then.",
            s2_live::describe_size(max_bytes)
        )),
        SizeLimit::Run => problem(
            "This run holds 64 MiB of results: this statement's rows stop here."
                .to_string(),
        ),
    }
}

fn describe_time_limit(timeout_seconds: u64) -> PreviewProblem {
    problem(format!(
        "Stopped after {timeout_seconds} s, the time limit in dbtS2.live.timeoutSeconds. \
         The statement was cancelled on the server."
    ))
}

fn describe_lost_connection(details: &ConnectionDetails) -> PreviewProblem {
    problem(format!(
        "The connection to {} was lost while the statement ran.",
        details.address()
    ))
}

fn timeout_seconds(params: &PreviewParams) -> u64 {
    u64::from(params.timeout_seconds.clamp(1, 600))
}

fn choose_variant(name: Option<RenderVariantName>) -> VariantChoice {
    match name {
        None => VariantChoice::Auto,
        Some(RenderVariantName::Normal) => VariantChoice::Incremental,
        Some(RenderVariantName::FullRefresh) => VariantChoice::FullRefresh,
    }
}

pub(crate) fn prepare_scope(scope: &PreviewScope, template: &str) -> StatementScope {
    match scope {
        PreviewScope::Model => StatementScope::Model,
        PreviewScope::Cte { name } => StatementScope::Cte(name.clone()),
        PreviewScope::At { position } => {
            let text = s2_sql::SqlText::new(template);
            let offset = text.byte_offset_of_utf16(s2_sql::Utf16Position {
                line: position.line,
                character: position.character,
            });
            match offset {
                Some(offset) => StatementScope::At(TemplateSpot {
                    template: template.to_string(),
                    offset,
                }),
                None => StatementScope::Model,
            }
        }
    }
}

/// Before anything ran: the request's own facts.
fn prepare_result(job: &PreviewJob, model: &str, target: &str) -> PreviewResult {
    let variants: Vec<RenderVariantName> = job
        .analysis
        .find_project_node(&job.node)
        .map(|node| {
            node.renders
                .iter()
                .map(|render| name_of_variant(render.variant))
                .collect()
        })
        .unwrap_or_default();
    let cte = match &job.params.scope {
        PreviewScope::Cte { name } => Some(name.clone()),
        _ => None,
    };
    PreviewResult {
        result_id: job.result_id,
        outcome: PreviewOutcome::NotSent,
        header: String::new(),
        model: model.to_string(),
        node: cte.is_none().then(|| job.node.0.clone()),
        cte,
        target: target.to_string(),
        variant: job.params.variant.unwrap_or(RenderVariantName::Normal),
        variants,
        row_limit: job.params.row_limit,
        page: None,
        more_rows: false,
        problem: None,
        sql: None,
    }
}

fn fill_resolved(result: &mut PreviewResult, resolved: &ResolvedStatement) {
    result.cte = resolved.cte.clone();
    result.node = match resolved.cte {
        Some(_) => None,
        None => Some(resolved.model.0.clone()),
    };
    result.variant = name_of_variant(resolved.variant);
    result.sql = Some(resolved.statement.as_str().to_string());
}

fn header_facts(
    result: &PreviewResult,
    resolved: &ResolvedStatement,
    params: &PreviewParams,
) -> HeaderFacts {
    HeaderFacts {
        model: result.model.clone(),
        cte: result.cte.clone(),
        target: result.target.clone(),
        variant: resolved.describe_variant().map(str::to_string),
        substitutions: resolved.describe_substitutions(),
        saved: saved_state(params),
    }
}

fn saved_state(params: &PreviewParams) -> SavedState {
    match params.unsaved {
        true => SavedState::UnsavedChanges,
        false => SavedState::Saved,
    }
}

/// Header facts known before resolution.
fn plain_facts(result: &PreviewResult, params: &PreviewParams) -> HeaderFacts {
    HeaderFacts {
        model: result.model.clone(),
        cte: result.cte.clone(),
        target: result.target.clone(),
        variant: None,
        substitutions: None,
        saved: saved_state(params),
    }
}

/// A preview answered as cancelled, before or while it ran.
pub fn cancelled(
    mut result: PreviewResult,
    params: &PreviewParams,
    after: Duration,
) -> PreviewResult {
    result.outcome = PreviewOutcome::Cancelled;
    result.header = render_result_header(
        &plain_facts(&result, params),
        &PreviewEnd::Cancelled { after },
    );
    result.page = None;
    result.more_rows = false;
    result
}

/// The answer to a preview cancelled before it reached the live worker.
pub fn prepare_cancelled_before_start(job: &PreviewJob, target: &str) -> PreviewResult {
    let model = job
        .analysis
        .find_project_node(&job.node)
        .map(|node| node.name.clone())
        .unwrap_or_default();
    cancelled(
        prepare_result(job, &model, target),
        &job.params,
        Duration::ZERO,
    )
}

fn describe_refusal(
    mut result: PreviewResult,
    params: &PreviewParams,
    details: &ConnectionDetails,
    refused: CannotResolve,
) -> Result<PreviewResult, LiveError> {
    let outcome = match &refused {
        CannotResolve::NotReadOnly { .. } => PreviewOutcome::NotSent,
        CannotResolve::TableMissing(_) => PreviewOutcome::TableMissing,
        CannotResolve::Lookup(error @ WarehouseError::Rejected { .. }) => {
            result.outcome = PreviewOutcome::Rejected;
            result.header = render_result_header(
                &plain_facts(&result, params),
                &PreviewEnd::Rejected {
                    after: Duration::ZERO,
                },
            );
            result.problem = Some(describe_error(error));
            return Ok(result);
        }
        CannotResolve::Lookup(_) => {
            result.outcome = PreviewOutcome::ConnectionLost;
            result.header = render_result_header(
                &plain_facts(&result, params),
                &PreviewEnd::ConnectionLost {
                    after: Duration::ZERO,
                },
            );
            result.problem = Some(describe_lost_connection(details));
            return Ok(result);
        }
        _ => return Err(LiveError::CannotResolve(refused)),
    };
    result.outcome = outcome;
    result.header =
        render_result_header(&plain_facts(&result, params), &PreviewEnd::NotSent);
    result.sql = refused.sql().map(str::to_string);
    result.problem = Some(PreviewProblem {
        message: refused.message(),
        code: None,
        command: refused.command().map(str::to_string),
    });
    Ok(result)
}

fn describe_error(error: &WarehouseError) -> PreviewProblem {
    match error {
        WarehouseError::Rejected { code, message, .. } => PreviewProblem {
            message: describe_rejection(*code, message),
            code: u32::try_from(*code).ok().filter(|code| *code > 0),
            command: None,
        },
        other => problem(sentence(other.to_string())),
    }
}

/// A table SingleStore says is not there (1146) that is one a `ref` or `source` of the
/// statement was filled in as: which model or source it is, and that it is not there.
fn name_filled_table(
    mut problem: PreviewProblem,
    error: &WarehouseError,
    filled: &[(String, FilledCall)],
    facts: &HeaderFacts,
) -> PreviewProblem {
    let WarehouseError::Rejected {
        code: 1146,
        message,
        ..
    } = error
    else {
        return problem;
    };
    let Some(table) = message
        .split_once("Table '")
        .and_then(|(_, rest)| rest.split_once('\''))
        .map(|(table, _)| table)
    else {
        return problem;
    };
    let reads_it = |relation: &str| {
        let plain = unquote_relation(relation);
        plain.eq_ignore_ascii_case(table)
            || plain
                .to_ascii_lowercase()
                .ends_with(&format!(".{}", table.to_ascii_lowercase()))
    };
    let Some((_, call)) = filled.iter().find(|(relation, _)| reads_it(relation)) else {
        return problem;
    };
    let target = &facts.target;
    let which = match call {
        FilledCall::Ref { model } => {
            format!("model {model}, which is not built on target {target}")
        }
        FilledCall::Source { source, table } => {
            format!("source {source}.{table}, which was not found on target {target}")
        }
    };
    problem.message = format!("{}. It is the table of {which}.", problem.message);
    problem
}

/// `` `db`.`table` `` as `db.table`.
fn unquote_relation(relation: &str) -> String {
    let inside = relation
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .unwrap_or(relation);
    inside
        .split("`.`")
        .map(|part| part.replace("``", "`"))
        .collect::<Vec<_>>()
        .join(".")
}

fn sentence(text: String) -> String {
    let mut characters = text.chars();
    let mut sentence: String = match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => return text,
    };
    if !sentence.ends_with('.') {
        sentence.push('.');
    }
    sentence
}

fn problem(message: String) -> PreviewProblem {
    PreviewProblem {
        message,
        code: None,
        command: None,
    }
}

/// The page s2-live shapes, as the protocol sends it.
pub fn convert_page(page: s2_live::ResultPage) -> ResultPage {
    ResultPage {
        columns: page
            .columns
            .into_iter()
            .map(|column| ResultColumn {
                name: column.name,
                type_name: column.type_name,
                kind: match column.kind {
                    s2_live::CellKind::Number => CellKind::Number,
                    s2_live::CellKind::Text => CellKind::Text,
                    s2_live::CellKind::Time => CellKind::Time,
                    s2_live::CellKind::Json => CellKind::Json,
                    s2_live::CellKind::Binary => CellKind::Binary,
                },
            })
            .collect(),
        rows: page
            .rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| match cell {
                        s2_live::ResultCell::Null => ResultCell::Null,
                        s2_live::ResultCell::Text(text) => ResultCell::Text(text),
                        s2_live::ResultCell::Long { text, length } => {
                            ResultCell::Long { text, length }
                        }
                    })
                    .collect()
            })
            .collect(),
    }
}

fn wait<'a, T>(
    wake: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
) -> MutexGuard<'a, T> {
    wake.wait_timeout(guard, timeout)
        .map(|(guard, _)| guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner().0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_golden_page_converts_to_the_same_json() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/live/goldens/result_page_type_probe.json");
        let golden = std::fs::read_to_string(path).unwrap();
        let page: s2_live::ResultPage = serde_json::from_str(&golden).unwrap();
        let converted = convert_page(page);
        assert_eq!(s2_live::render_page_json(&converted), golden);
        let read_back: ResultPage = serde_json::from_str(&golden).unwrap();
        assert_eq!(read_back, converted);
    }

    fn golden(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/live/goldens/messages.md");
        let text = std::fs::read_to_string(path).unwrap();
        let section = text.split(&format!("\n## {name}\n")).nth(1).unwrap();
        section
            .split("```\n")
            .nth(1)
            .unwrap()
            .trim_end()
            .to_string()
    }

    #[test]
    fn limit_and_connection_problems_match_their_golden_texts() {
        assert_eq!(
            describe_time_limit(60).message,
            golden("preview-time-limit")
        );
        assert_eq!(
            describe_size_limit(16 * 1024 * 1024, SizeLimit::Own).message,
            golden("preview-size-limit")
        );
        assert_eq!(
            describe_size_limit(8 * 1024 * 1024, SizeLimit::Run).message,
            golden("run-size-limit-statement")
        );
        let details = ConnectionDetails::for_target("live_shop", "default")
            .with_setting("host", s2_warehouse::SettingValue::Text("127.0.0.1".into()))
            .with_setting("port", s2_warehouse::SettingValue::Number("3306".into()));
        assert_eq!(
            describe_lost_connection(&details).message,
            golden("preview-connection-lost")
        );
    }

    #[test]
    fn a_scratch_file_is_named_by_its_file_name() {
        assert_eq!(
            describe_scratch_file("file:///work/shop/scratch.sql"),
            "scratch.sql"
        );
        assert_eq!(describe_scratch_file("untitled:Untitled-1"), "Untitled-1");
        assert_eq!(
            describe_scratch_file("file:///work/my%20query.sql"),
            "my query.sql"
        );
    }

    /// Counts the cancels it is asked to send.
    #[derive(Default)]
    struct CancelCounter {
        cancels: std::sync::atomic::AtomicUsize,
    }

    impl Warehouse for CancelCounter {
        fn query(
            &self,
            _statement: &ReadOnlySql,
            _channel: Channel,
            _limits: &QueryLimits,
        ) -> Result<QueryResult, WarehouseError> {
            Err(WarehouseError::Cancelled)
        }

        fn describe(
            &self,
            _statement: &ReadOnlySql,
            _channel: Channel,
        ) -> Result<s2_warehouse::ResultShape, WarehouseError> {
            Err(WarehouseError::Cancelled)
        }

        fn cancel_running(
            &self,
            _channel: Channel,
        ) -> Result<s2_warehouse::CancelOutcome, WarehouseError> {
            self.cancels
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(s2_warehouse::CancelOutcome::Cancelled)
        }

        fn close(&self) -> Result<(), WarehouseError> {
            Ok(())
        }
    }

    #[test]
    fn a_token_watches_every_statement_of_a_run() {
        let warehouse = CancelCounter::default();
        let token = CancelToken::default();
        token.run_watched(&warehouse, || ());
        let cancelled_by = std::thread::scope(|scope| {
            let cancel = scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                token.cancel();
            });
            token.run_watched(&warehouse, || {
                let started = Instant::now();
                while warehouse.cancels.load(std::sync::atomic::Ordering::SeqCst) == 0
                    && started.elapsed() < Duration::from_secs(5)
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            cancel.join().unwrap();
            warehouse.cancels.load(std::sync::atomic::Ordering::SeqCst)
        });
        assert!(cancelled_by >= 1, "the second statement was not watched");
    }

    #[test]
    fn cancels_are_sent_again_ever_more_slowly() {
        let waits: Vec<u128> = (1..=6)
            .map(|sent| wait_before_resending(sent).as_millis())
            .collect();
        assert_eq!(waits, [50, 100, 200, 400, 1_000, 1_000]);
    }

    #[test]
    fn engine_errors_read_as_sentences() {
        let lost = WarehouseError::Lost {
            reason: "broken pipe".to_string(),
        };
        assert_eq!(
            describe_error(&lost).message,
            "The connection to SingleStore was lost (broken pipe); the next statement \
             reconnects."
        );
        let rejected = WarehouseError::Rejected {
            code: 1054,
            sqlstate: "42S22".to_string(),
            message: "Unknown column 'o.statuss' in 'field list'".to_string(),
        };
        let described = describe_error(&rejected);
        assert_eq!(
            described.message,
            "Unknown column 'o.statuss' in 'field list' (SingleStore 1054)"
        );
        assert_eq!(described.code, Some(1054));
    }
}
