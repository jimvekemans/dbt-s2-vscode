//! `dbt-s2 sweep`: every request the editor sends, at places spread over a project,
//! answered by the language server inside this process. Prints counts and times only,
//! never a name of the project.

mod client;
mod panics;
mod place;
mod report;
mod sample;
mod tally;

use std::collections::BTreeMap;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lsp_types::request::{
    CallHierarchyIncomingCalls, CallHierarchyOutgoingCalls, CallHierarchyPrepare,
    CodeActionRequest, CodeLensRequest, Completion, DocumentHighlightRequest,
    DocumentLinkRequest, DocumentSymbolRequest, FoldingRangeRequest, GotoDefinition,
    HoverRequest, InlayHintRequest, PrepareRenameRequest, References, Request as _,
    ResolveCompletionItem, SelectionRangeRequest, SemanticTokensFullRequest,
    SignatureHelpRequest, WorkspaceSymbolRequest,
};
use miette::{IntoDiagnostic, miette};
use s2_engine::EXPERIMENTAL_ADAPTERS_VARIABLE;
use s2_lsp::protocol::{StatusPhase, method};
use s2_lsp::{ConnectRequest, WarehouseConnector};
use s2_warehouse::{Warehouse, WarehouseError};
use serde_json::{Value, json};

use crate::cli::{Cli, InstallPackagesArg, OutputFormat, SweepArgs};
use crate::source::{PreparedEnvironment, find_cache_dir};
use client::{Client, Stopped};
use panics::{PanicLog, count_caught, count_panics_quietly};
use place::{Place, find_place};
use report::{EditTimes, Report, find_peak_memory, render_report, report_to_json};
use sample::{
    FileKind, ProjectFile, SeededRandom, choose_files, find_end_position, find_word_at,
    gather_files, pick_position,
};
use tally::{Kind, Outcome, Tallies, classify};

/// How long a request, or the reading of a file, may take before it counts as not
/// answered.
const ANSWER_LIMIT: Duration = Duration::from_secs(60);
const INDEXING_LIMIT: Duration = Duration::from_secs(30 * 60);
/// Requests in a row that go unanswered before the sweep gives up on the server.
const MOST_TIMEOUTS_IN_A_ROW: u32 = 3;
const SERVER_END_LIMIT: Duration = Duration::from_secs(10);
const EDIT_RUNS: usize = 5;

/// The sweep never goes live.
struct NoWarehouse;

impl WarehouseConnector for NoWarehouse {
    fn connect(
        &self,
        _request: &ConnectRequest,
    ) -> Result<Arc<dyn Warehouse>, WarehouseError> {
        Err(WarehouseError::Unreachable {
            address: "none".to_string(),
            reason: "a sweep stays offline".to_string(),
        })
    }
}

/// Why the sweep ended before it was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    /// The server ended.
    Stopped,
    /// Three requests in a row got no answer.
    Silent,
}

impl Halt {
    pub fn describe(self) -> &'static str {
        match self {
            Halt::Stopped => "the server ended",
            Halt::Silent => "the server stopped answering",
        }
    }
}

impl From<Stopped> for Halt {
    fn from(_: Stopped) -> Halt {
        Halt::Stopped
    }
}

pub fn run_sweep(
    cli: &Cli,
    args: &SweepArgs,
    environment: &PreparedEnvironment,
) -> miette::Result<ExitCode> {
    count_panics_quietly();
    let root = args
        .project
        .canonicalize()
        .map_err(|_| miette!("the project folder cannot be read"))?;
    let cache_dir = find_cache_dir(&args.engine, &root);
    let files = gather_files(&root, &[cache_dir]);
    if files.is_empty() {
        return Err(miette!("the project has no .sql or .yml file"));
    }

    let started = Instant::now();
    let mut session = start_session(args, &root, environment)?;
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        sweep_project(&mut session.client, args, &root, &files, started)
    }));
    finish_session(session);
    let report = outcome.unwrap_or_else(|_| Err(miette!("the sweep itself failed")))?;
    match cli.format {
        OutputFormat::Text => say!("{}", render_report(&report)),
        OutputFormat::Json => sayln!("{:#}", report_to_json(&report)),
    }
    match report.count_failures() {
        0 => Ok(ExitCode::SUCCESS),
        _ => Ok(ExitCode::from(1)),
    }
}

/// The language server in a thread of this process, and the editor's side of the
/// socket they talk over.
struct Session {
    client: Client,
    server: JoinHandle<()>,
    folder: PathBuf,
}

fn start_session(
    args: &SweepArgs,
    root: &Path,
    environment: &PreparedEnvironment,
) -> miette::Result<Session> {
    let folder =
        std::env::temp_dir().join(format!("dbt-s2-sweep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&folder)
        .map_err(|_| miette!("cannot make a folder for the server's socket"))?;
    let socket = folder.join("lsp.sock");
    let listener = UnixListener::bind(&socket)
        .map_err(|_| miette!("cannot open the server's socket"))?;
    let placeholders: Vec<_> = environment
        .placeholders
        .iter()
        .filter(|placeholder| placeholder.name != EXPERIMENTAL_ADAPTERS_VARIABLE)
        .cloned()
        .collect();
    let server = std::thread::Builder::new()
        .name("dbt-s2-sweep-server".to_string())
        .stack_size(s2_sql::WORK_STACK_BYTES)
        .spawn(move || {
            if let Ok(session) = s2_lsp::connect_to_pipe(&socket) {
                let _ = session.serve(&placeholders, Arc::new(NoWarehouse));
            }
        })
        .into_diagnostic()?;
    let (stream, _) = listener
        .accept()
        .map_err(|_| miette!("the server did not connect"))?;
    let mut client = Client::start(stream).into_diagnostic()?;

    let absolute =
        |path: &Path| std::path::absolute(path).unwrap_or(path.to_path_buf());
    let mut options = json!({"projectDir": root.display().to_string()});
    if let Some(dir) = &args.engine.profiles_dir {
        options["profilesDir"] = json!(absolute(dir).display().to_string());
    }
    if let Some(dir) = &args.engine.cache_dir {
        options["cacheDir"] = json!(absolute(dir).display().to_string());
    }
    if let Some(target) = &args.engine.target {
        options["target"] = json!(target);
    }
    if let Some(vars) = &args.engine.vars {
        options["vars"] = json!(vars);
    }
    let initialize = json!({
        "processId": null,
        "rootUri": null,
        "capabilities": {},
        "initializationOptions": options,
    });
    let answered = client
        .ask("initialize", initialize, ANSWER_LIMIT)
        .map_err(|_| miette!("the server ended before it was initialized"))?;
    if answered.is_none_or(|reply| reply.result.is_err()) {
        return Err(miette!("the server did not accept the project"));
    }
    client
        .tell("initialized", json!({}))
        .map_err(|_| miette!("the server ended before it was initialized"))?;
    Ok(Session {
        client,
        server,
        folder,
    })
}

/// A server that does not end in time is left to the end of the process.
fn finish_session(mut session: Session) {
    let _ = session
        .client
        .ask("shutdown", Value::Null, Duration::from_secs(10));
    let _ = session.client.tell("exit", Value::Null);
    let deadline = Instant::now() + SERVER_END_LIMIT;
    while !session.server.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if session.server.is_finished() {
        let _ = session.server.join();
    }
    let _ = std::fs::remove_dir_all(&session.folder);
}

fn sweep_project(
    client: &mut Client,
    args: &SweepArgs,
    root: &Path,
    files: &[ProjectFile],
    started: Instant,
) -> miette::Result<Report> {
    let status = read_project(client, args)?;
    let indexing = started.elapsed();
    let peak_after_indexing = find_peak_memory();

    let mut sweeper = Sweeper {
        client,
        root,
        tallies: Tallies::default(),
        positions: SeededRandom::new(args.seed.wrapping_add(1)),
        picks: SeededRandom::new(args.seed.wrapping_add(2)),
        timeouts_in_a_row: 0,
        panic_log: PanicLog::default(),
        place: None,
        files_swept: 0,
        positions_swept: 0,
        positions_by_kind: BTreeMap::new(),
    };
    let chosen = choose_files(files, args.positions as usize, args.seed);
    let mut halt = sweeper.sweep_files(files, &chosen).err();
    let mut edit = None;
    if halt.is_none() {
        match sweeper.measure_edit(files) {
            Ok(measured) => edit = measured,
            Err(reason) => halt = Some(reason),
        }
    }
    let panic_groups = sweeper.panic_log.find_groups();
    let count_files = |kind: FileKind| files.iter().filter(|f| f.kind == kind).count();
    Ok(Report {
        seed: args.seed,
        positions: sweeper.positions_swept,
        models: status.models,
        columns: status.columns,
        indexing,
        peak_after_indexing,
        peak_at_end: find_peak_memory(),
        files_in_project: FileKind::ALL
            .iter()
            .map(|kind| (*kind, count_files(*kind)))
            .collect(),
        files_swept: sweeper.files_swept,
        positions_by_kind: FileKind::ALL
            .iter()
            .map(|kind| {
                let count = sweeper.positions_by_kind.get(kind).copied();
                (*kind, count.unwrap_or_default())
            })
            .collect(),
        panics_outside_requests: panic_groups
            .iter()
            .filter(|group| group.request.is_none())
            .map(|group| group.count)
            .sum(),
        panic_groups,
        tallies: sweeper.tallies,
        edit,
        stopped: halt.map(Halt::describe),
    })
}

/// Waits until the server has read the project, installing its packages when asked to.
fn read_project(
    client: &mut Client,
    args: &SweepArgs,
) -> miette::Result<s2_lsp::protocol::StatusParams> {
    let unread = || miette!("the server ended before it had read the project");
    let mut status = client
        .wait_until_read(INDEXING_LIMIT)
        .map_err(|_| unread())?;
    let may_install = args.engine.install_packages == InstallPackagesArg::WhenMissing;
    if may_install
        && status
            .as_ref()
            .is_some_and(|found| found.phase == StatusPhase::PackagesMissing)
    {
        client.forget_status();
        let asked = client
            .ask(method::INSTALL_PACKAGES, Value::Null, ANSWER_LIMIT)
            .map_err(|_| unread())?;
        if asked.is_none() {
            return Err(miette!("the server did not answer the request to install"));
        }
        status = client
            .wait_until_read(INDEXING_LIMIT)
            .map_err(|_| unread())?;
    }
    let Some(status) = status else {
        return Err(miette!("the server did not read the project in time"));
    };
    match status.phase {
        StatusPhase::Error => Err(miette!("the project did not load")),
        StatusPhase::PackagesMissing => Err(miette!(
            "the project needs packages that are not installed; \
             try --install-packages when-missing"
        )),
        _ => Ok(status),
    }
}

/// A place in an open file.
struct Spot {
    line: u32,
    character: u32,
    /// The name around it, to search symbols with.
    word: String,
}

/// What an open file offers the requests.
struct OpenFile<'a> {
    uri: &'a str,
    /// After the last character, for a request over the whole text.
    end: (u32, u32),
}

struct Sweeper<'a> {
    client: &'a mut Client,
    root: &'a Path,
    tallies: Tallies,
    /// Where in a file.
    positions: SeededRandom,
    /// Which item of a list is resolved.
    picks: SeededRandom,
    timeouts_in_a_row: u32,
    /// The panics that were caught while a request or a reading was waiting.
    panic_log: PanicLog,
    /// Where the requests are asked.
    place: Option<Place>,
    files_swept: usize,
    positions_swept: usize,
    positions_by_kind: BTreeMap<FileKind, usize>,
}

impl Sweeper<'_> {
    /// `chosen` holds a file's index once for each place asked in it, in order.
    fn sweep_files(
        &mut self,
        files: &[ProjectFile],
        chosen: &[usize],
    ) -> Result<(), Halt> {
        let mut at = 0;
        while at < chosen.len() {
            let index = chosen[at];
            let places = chosen[at..]
                .iter()
                .take_while(|&&next| next == index)
                .count();
            at += places;
            self.sweep_file(&files[index], places)?;
        }
        Ok(())
    }

    fn sweep_file(&mut self, file: &ProjectFile, places: usize) -> Result<(), Halt> {
        let path = self.root.join(&file.relative);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Ok(());
        };
        let uri = s2_lsp::uri_from_path(&path);
        let language = match file.kind.is_sql() {
            true => "jinja-sql",
            false => "yaml",
        };
        let panics_before = count_caught();
        self.place = Some(Place::File(file.kind));
        let opened = Instant::now();
        self.client.open(&uri, language, &text)?;
        if file.kind.is_sql() {
            self.measure_diagnostics(&uri, opened, panics_before)?;
        }
        let open = OpenFile {
            uri: &uri,
            end: find_end_position(&text),
        };
        for _ in 0..places {
            let (line, character) = pick_position(&text, &mut self.positions);
            let spot = Spot {
                line,
                character,
                word: find_word_at(&text, line, character),
            };
            self.place = Some(find_place(&text, line, character, file.kind));
            self.ask_everything(&open, &spot)?;
            self.positions_swept += 1;
            *self.positions_by_kind.entry(file.kind).or_default() += 1;
        }
        self.client.close(&uri)?;
        self.files_swept += 1;
        Ok(())
    }

    /// The problems the server publishes for a file when it is opened.
    fn measure_diagnostics(
        &mut self,
        uri: &str,
        opened: Instant,
        panics_before: usize,
    ) -> Result<(), Halt> {
        let arrived = self.client.wait_for_diagnostics(uri, 1, ANSWER_LIMIT)?;
        let panics = self
            .panic_log
            .claim(panics_before, Kind::Diagnostics, self.place);
        let (outcome, took) = match arrived {
            None => (Outcome::Timeout, Duration::ZERO),
            Some(at) => {
                let found = Value::Array(self.client.find_diagnostics(uri));
                (
                    classify(&Ok(found), panics),
                    at.saturating_duration_since(opened),
                )
            }
        };
        self.note(Kind::Diagnostics, outcome, took)
    }

    fn note(
        &mut self,
        kind: Kind,
        outcome: Outcome,
        took: Duration,
    ) -> Result<(), Halt> {
        self.tallies.record(kind, outcome, took);
        match outcome {
            Outcome::Timeout => self.timeouts_in_a_row += 1,
            _ => self.timeouts_in_a_row = 0,
        }
        match self.timeouts_in_a_row >= MOST_TIMEOUTS_IN_A_ROW {
            true => Err(Halt::Silent),
            false => Ok(()),
        }
    }

    /// The answer when there was one that was no refusal.
    fn ask(
        &mut self,
        kind: Kind,
        method: &str,
        params: Value,
    ) -> Result<Option<Value>, Halt> {
        let panics_before = count_caught();
        let reply = self.client.ask(method, params, ANSWER_LIMIT)?;
        let panics = self.panic_log.claim(panics_before, kind, self.place);
        let Some(reply) = reply else {
            self.note(kind, Outcome::Timeout, Duration::ZERO)?;
            return Ok(None);
        };
        self.note(kind, classify(&reply.result, panics), reply.took)?;
        Ok(reply.result.ok())
    }

    /// Every request the server advertises, at one place of an open file.
    fn ask_everything(&mut self, file: &OpenFile, spot: &Spot) -> Result<(), Halt> {
        let document = json!({"uri": file.uri});
        let at = json!({"line": spot.line, "character": spot.character});
        let whole = json!({"textDocument": document});
        let position = json!({"textDocument": document, "position": at});
        let with = |extra: (&str, Value)| {
            let mut params = position.clone();
            params[extra.0] = extra.1;
            params
        };

        self.ask(Kind::Hover, HoverRequest::METHOD, position.clone())?;
        let listed = self.ask(
            Kind::Completion,
            Completion::METHOD,
            with(("context", json!({"triggerKind": 1}))),
        )?;
        if let Some(item) = self.pick_completion_item(listed.as_ref()) {
            self.ask(Kind::CompletionResolve, ResolveCompletionItem::METHOD, item)?;
        }
        let signature = json!({"triggerKind": 1, "isRetrigger": false});
        self.ask(
            Kind::SignatureHelp,
            SignatureHelpRequest::METHOD,
            with(("context", signature)),
        )?;
        self.ask(Kind::Definition, GotoDefinition::METHOD, position.clone())?;
        let declaration = json!({"includeDeclaration": true});
        self.ask(
            Kind::References,
            References::METHOD,
            with(("context", declaration)),
        )?;
        self.ask(
            Kind::Highlights,
            DocumentHighlightRequest::METHOD,
            position.clone(),
        )?;
        self.ask(
            Kind::DocumentSymbols,
            DocumentSymbolRequest::METHOD,
            whole.clone(),
        )?;
        self.ask(
            Kind::WorkspaceSymbols,
            WorkspaceSymbolRequest::METHOD,
            json!({"query": spot.word}),
        )?;
        self.ask(Kind::CodeLens, CodeLensRequest::METHOD, whole.clone())?;
        let problems = self.find_problems_on_line(file.uri, spot.line);
        self.ask(
            Kind::CodeActions,
            CodeActionRequest::METHOD,
            json!({
                "textDocument": document,
                "range": {"start": at, "end": at},
                "context": {"diagnostics": problems},
            }),
        )?;
        let everything = json!({
            "start": {"line": 0, "character": 0},
            "end": {"line": file.end.0, "character": file.end.1},
        });
        self.ask(
            Kind::InlayHints,
            InlayHintRequest::METHOD,
            json!({"textDocument": document, "range": everything}),
        )?;
        self.ask(
            Kind::DocumentLinks,
            DocumentLinkRequest::METHOD,
            whole.clone(),
        )?;
        self.ask(
            Kind::SemanticTokens,
            SemanticTokensFullRequest::METHOD,
            whole.clone(),
        )?;
        self.ask(Kind::FoldingRanges, FoldingRangeRequest::METHOD, whole)?;
        self.ask(
            Kind::SelectionRanges,
            SelectionRangeRequest::METHOD,
            json!({"textDocument": document, "positions": [at]}),
        )?;
        self.ask(
            Kind::PrepareRename,
            PrepareRenameRequest::METHOD,
            position.clone(),
        )?;
        let prepared =
            self.ask(Kind::CallHierarchy, CallHierarchyPrepare::METHOD, position)?;
        let item = prepared
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|items| items.first());
        if let Some(item) = item {
            let item = json!({"item": item});
            self.ask(
                Kind::IncomingCalls,
                CallHierarchyIncomingCalls::METHOD,
                item.clone(),
            )?;
            self.ask(
                Kind::OutgoingCalls,
                CallHierarchyOutgoingCalls::METHOD,
                item,
            )?;
        }
        Ok(())
    }

    /// The problems the server published for the file that reach the line.
    fn find_problems_on_line(&self, uri: &str, line: u32) -> Vec<Value> {
        let reaches = |problem: &Value| {
            let first = problem["range"]["start"]["line"].as_u64();
            let last = problem["range"]["end"]["line"].as_u64();
            matches!((first, last), (Some(first), Some(last))
                if first <= u64::from(line) && u64::from(line) <= last)
        };
        self.client
            .find_diagnostics(uri)
            .into_iter()
            .filter(reaches)
            .collect()
    }

    /// An item of the list, as the editor sends it back to be resolved.
    fn pick_completion_item(&mut self, listed: Option<&Value>) -> Option<Value> {
        let listed = listed?;
        let items = listed.as_array().or_else(|| listed["items"].as_array())?;
        match items.is_empty() {
            true => None,
            false => Some(items[self.picks.below(items.len())].clone()),
        }
    }

    /// Five edits of one character to the largest model, each until its diagnostics.
    fn measure_edit(
        &mut self,
        files: &[ProjectFile],
    ) -> Result<Option<EditTimes>, Halt> {
        let largest = |kind: Option<FileKind>| {
            files
                .iter()
                .filter(|file| {
                    file.kind.is_sql() && kind.is_none_or(|k| file.kind == k)
                })
                .max_by_key(|file| file.bytes)
        };
        let Some(file) = largest(Some(FileKind::Model)).or_else(|| largest(None))
        else {
            return Ok(None);
        };
        let path = self.root.join(&file.relative);
        let Ok(mut text) = std::fs::read_to_string(&path) else {
            return Ok(None);
        };
        let uri = s2_lsp::uri_from_path(&path);
        self.client.open(&uri, "jinja-sql", &text)?;
        self.client.wait_for_diagnostics(&uri, 1, ANSWER_LIMIT)?;
        self.place = Some(Place::File(file.kind));
        let mut times = Vec::new();
        for run in 0..EDIT_RUNS {
            // Blank at the end: the text is the same SQL, and the server reads it all.
            text.push(' ');
            let version = run as i32 + 2;
            let panics_before = count_caught();
            let started = Instant::now();
            self.client.change(&uri, version, &text)?;
            let arrived =
                self.client
                    .wait_for_diagnostics(&uri, version, ANSWER_LIMIT)?;
            self.panic_log
                .claim(panics_before, Kind::Diagnostics, self.place);
            times.extend(arrived.map(|at| at.saturating_duration_since(started)));
        }
        self.client.close(&uri)?;
        Ok(Some(EditTimes {
            bytes: file.bytes,
            runs: EDIT_RUNS,
            times,
        }))
    }
}
