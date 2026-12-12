//! `dbt-s2 style`: what *Refactor File* would change in each model of a project, what
//! it would leave and why, and what is the author's to decide. Writes nothing, but the
//! refactored models under `--out`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use miette::{IntoDiagnostic, miette};
use s2_engine::EngineProject;
use s2_graph::{IndexedProject, index_project};
use s2_lsp::refactor::{EditorFiles, EngineRenderer};
use s2_project::{NodeId, NodeKind, ProjectNode, SourceColumns};
use s2_refactor::{
    ChangeSet, Connectivity, DecidePlace, FileOutcome, FileRefactoring, LeftClass,
    LeftPlace, PlaceKind, PlaceRules, ProjectFiles, RenderFailure, RenderModel,
    RulePlaces, StyleOptions, StyleRuleRef, World, apply_edits, describe_count,
    refactor_file,
};
use serde_json::{Map, Value, json};

use crate::atomic::write_atomically;
use crate::cli::{Cli, OutputFormat, StyleArgs, WarehouseColumnsArg};
use crate::exit::Exit;
use crate::rules::{RulesRead, read_rules};
use crate::source::{
    apply_kept_columns, engine_messages, find_cache_dir, prepare_engine_options,
    read_kept_conversion_level,
};

/// Said under the totals when a model that changes lists a place.
const LINES_AFTER_THE_CHANGES: &str =
    "Lines are those of each model after its changes: the text --out writes.";

/// The models read at once when `--threads` says nothing: what tracing uses.
pub const DEFAULT_THREADS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ModelOutcome {
    Changed,
    Nothing,
    NothingProven,
    DoesNotCompile,
    Failed,
}

impl ModelOutcome {
    const ALL: [ModelOutcome; 5] = [
        ModelOutcome::Changed,
        ModelOutcome::Nothing,
        ModelOutcome::NothingProven,
        ModelOutcome::DoesNotCompile,
        ModelOutcome::Failed,
    ];

    fn id(self) -> &'static str {
        match self {
            ModelOutcome::Changed => "changed",
            ModelOutcome::Nothing => "nothing",
            ModelOutcome::NothingProven => "nothing_proven",
            ModelOutcome::DoesNotCompile => "does_not_compile",
            ModelOutcome::Failed => "failed",
        }
    }

    /// As the totals of the text say it.
    fn describe(self) -> &'static str {
        match self {
            ModelOutcome::Changed => "changed",
            ModelOutcome::Nothing => "nothing to change",
            ModelOutcome::NothingProven => "nothing proven",
            ModelOutcome::DoesNotCompile => "do not compile",
            ModelOutcome::Failed => "failed",
        }
    }
}

/// What *Refactor File* found for one model.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelStyle {
    path: PathBuf,
    outcome: ModelOutcome,
    changed: Vec<RulePlaces>,
    left: Vec<LeftPlace>,
    decide: Vec<DecidePlace>,
    /// Why nothing was made of the model, when that is so.
    reason: Option<String>,
    millis: u64,
    /// The edits of the file, for `--out`, and the text of the file they were proven on.
    changes: Option<ChangeSet>,
    proven_on: Option<String>,
}

/// What reading one model gave: the refactoring, and the text of the model's file that
/// it ran on (what `--out` writes is made from that text, not from the file read again).
struct Refactored {
    refactoring: FileRefactoring,
    proven_on: Option<String>,
}

impl From<FileRefactoring> for Refactored {
    fn from(refactoring: FileRefactoring) -> Refactored {
        Refactored {
            refactoring,
            proven_on: None,
        }
    }
}

impl ModelStyle {
    fn of(path: &Path, read: Refactored, taken: Duration) -> ModelStyle {
        let Refactored {
            refactoring,
            proven_on,
        } = read;
        let outcome = match refactoring.outcome {
            FileOutcome::Changes => ModelOutcome::Changed,
            FileOutcome::NothingToDo => ModelOutcome::Nothing,
            FileOutcome::NothingProven => ModelOutcome::NothingProven,
            FileOutcome::NotCompiling => ModelOutcome::DoesNotCompile,
            FileOutcome::NotAModel => ModelOutcome::Failed,
        };
        let reason = match refactoring.outcome {
            FileOutcome::NothingProven => refactoring
                .left_places
                .first()
                .map(|place| place.reason.clone()),
            FileOutcome::NotAModel => Some(refactoring.message.clone()),
            _ => refactoring.reason.clone(),
        };
        ModelStyle {
            path: path.to_path_buf(),
            outcome,
            changed: refactoring.changed_by_rule,
            left: refactoring.left_places,
            decide: refactoring.decide_places,
            reason,
            millis: millis_of(taken),
            changes: refactoring.changes,
            proven_on,
        }
    }

    fn failed(path: &Path, reason: String, taken: Duration) -> ModelStyle {
        ModelStyle {
            path: path.to_path_buf(),
            outcome: ModelOutcome::Failed,
            changed: Vec::new(),
            left: Vec::new(),
            decide: Vec::new(),
            reason: Some(reason),
            millis: millis_of(taken),
            changes: None,
            proven_on: None,
        }
    }

    fn count_places(&self) -> usize {
        self.changed.iter().map(|rule| rule.places).sum()
    }

    /// Whether a place it lists has the line it has in the text the changes leave.
    fn lists_a_place_after_its_changes(&self) -> bool {
        self.outcome == ModelOutcome::Changed
            && (!self.left.is_empty() || !self.decide.is_empty())
    }

    /// A model with nothing to say is not listed in the text.
    fn has_something(&self) -> bool {
        self.outcome != ModelOutcome::Nothing
            || !self.left.is_empty()
            || !self.decide.is_empty()
    }
}

/// A problem of a file of the project, on its line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileProblem {
    file: String,
    line: u64,
    column: u64,
    message: String,
}

/// Everything the command found.
struct StyleRun {
    /// The rules that were read, with the problems of `dbt_s2.yml` and of the settings,
    /// printed first.
    rules: RulesRead,
    /// Files of the project that did not load.
    load_problems: Vec<FileProblem>,
    models: Vec<ModelStyle>,
    /// The models `--out` was to write and did not.
    write_failures: Vec<WriteFailure>,
    load_time: Duration,
    time: Duration,
}

pub fn run_style(cli: &Cli, args: &StyleArgs) -> miette::Result<Exit> {
    if let Some(out) = &args.out
        && let Err(refused) = check_out(out, &[&args.project])
    {
        eprintln!("{}", refused.describe(out));
        return Ok(Exit::Usage);
    }
    let started = Instant::now();
    let read = read_rules(
        Some(&args.project),
        args.settings.settings.as_ref(),
        &PlaceRules::of(PlaceKind::CommandLine),
    )?;
    let options = prepare_engine_options(&args.engine, &args.project)
        .messages(engine_messages(cli));
    let mut engine = EngineProject::open(options).into_diagnostic()?;
    let mut indexed =
        index_project(&mut engine, SourceColumns::Auto).into_diagnostic()?;
    let mut conversion_level = None;
    if args.warehouse_columns == WarehouseColumnsArg::Kept {
        let cache_dir = find_cache_dir(&args.engine, &args.project);
        if let Some(note) = apply_kept_columns(&mut indexed, &mut engine, &cache_dir)? {
            eprintln!("{note}");
        }
        conversion_level = read_kept_conversion_level(&engine, &cache_dir);
    }
    let load_time = started.elapsed();
    let root = engine.project_dir().to_path_buf();
    let out = match &args.out {
        Some(out) => match check_out(out, &[&args.project, &root]) {
            Ok(resolved) => Some(resolved),
            Err(refused) => {
                eprintln!("{}", refused.describe(out));
                return Ok(Exit::Usage);
            }
        },
        None => None,
    };
    let jobs = choose_models(&indexed, &args.models)?;
    let options = StyleOptions {
        rules: &read.in_force,
        connectivity: Connectivity::Offline,
        conversion_level,
    };
    let renderer = EngineRenderer {
        engine: &engine,
        project: &indexed,
        cancel: None,
    };
    let folders = engine.gather_project_folders();
    let one_at_a_time = OneAtATime {
        renderer: &renderer,
        turn: Mutex::new(()),
    };
    let files_of = || EditorFiles::new(&root, Vec::new(), folders.as_ref());
    let models = refactor_models(
        &jobs,
        args.threads
            .map_or(DEFAULT_THREADS, |threads| threads as usize),
        |files: &EditorFiles, job: &Job| {
            let world = World {
                project: &indexed,
                files,
                render: &one_at_a_time,
                open: None,
                unsaved: &[],
            };
            let refactoring = refactor_file(&world, &job.path, &options);
            // Read once for the proof, kept by `files`: the text it ran on.
            let proven_on = files.read_file(&job.path);
            Refactored {
                refactoring,
                proven_on,
            }
        },
        files_of,
    );
    let models = name_what_the_project_says(models, &jobs, &indexed);
    let write_failures = match &out {
        Some(out) => write_refactored(&models, out),
        None => Vec::new(),
    };
    for failure in &write_failures {
        eprintln!("{}", failure.describe());
    }
    let run = StyleRun {
        rules: read,
        load_problems: describe_load_problems(&indexed),
        models,
        write_failures,
        load_time,
        time: started.elapsed().saturating_sub(load_time),
    };
    match cli.format {
        OutputFormat::Text => say!("{}", describe_run(&run)),
        OutputFormat::Json => sayln!("{:#}", run_to_json(&run)),
    }
    let check = match args.check {
        true => CheckMode::FailWhenAModelWouldChange,
        false => CheckMode::Report,
    };
    let written = match run.write_failures.is_empty() {
        true => WriteOutcome::Complete,
        false => WriteOutcome::SomeNotWritten,
    };
    Ok(decide_exit(&run, check, written))
}

/// What `--check` asks of the exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckMode {
    /// Exit 0 whatever would change.
    Report,
    /// Exit 1 when a model would change.
    FailWhenAModelWouldChange,
}

/// Whether `--out` wrote every model it was to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteOutcome {
    Complete,
    SomeNotWritten,
}

/// Exit 1 for a run that could not read everything or write what `--out` asked for, and
/// with `--check` for a model that would change.
fn decide_exit(run: &StyleRun, check: CheckMode, written: WriteOutcome) -> Exit {
    let count = |outcome: ModelOutcome| {
        run.models
            .iter()
            .filter(|model| model.outcome == outcome)
            .count()
    };
    let unread = count(ModelOutcome::Failed) > 0
        || !run.load_problems.is_empty()
        || written == WriteOutcome::SomeNotWritten;
    let would_change = check == CheckMode::FailWhenAModelWouldChange
        && count(ModelOutcome::Changed) > 0;
    match unread || would_change {
        true => Exit::NotDone,
        false => Exit::Done,
    }
}

// ---- which models --------------------------------------------------------------

/// A model to read: its file, project-relative.
struct Job {
    path: PathBuf,
    node: NodeId,
}

/// The project's own models by file, or the ones named.
fn choose_models(
    indexed: &IndexedProject,
    named: &[String],
) -> miette::Result<Vec<Job>> {
    let snapshot = &indexed.snapshot;
    let own = |node: &&ProjectNode| {
        node.kind == NodeKind::Model
            && node.config.enabled
            && node.id.0.split('.').nth(1) == Some(snapshot.project_name.as_str())
    };
    let chosen: Vec<&ProjectNode> = match named.is_empty() {
        true => snapshot.nodes.values().filter(own).collect(),
        false => named
            .iter()
            .map(|name| {
                snapshot.find_node(name).filter(own).ok_or_else(|| {
                    miette!("model {name:?} is not in the project (or is disabled)")
                })
            })
            .collect::<miette::Result<_>>()?,
    };
    let mut jobs: Vec<Job> = chosen
        .into_iter()
        .filter_map(|node| {
            let path = node.file_path.clone()?;
            Some(Job {
                path,
                node: node.id.clone(),
            })
        })
        .collect();
    jobs.sort_by(|left, right| left.path.cmp(&right.path));
    jobs.dedup_by(|left, right| left.path == right.path);
    Ok(jobs)
}

/// A model that does not compile gets the reason the project's own compile gave, when it
/// gave one.
fn name_what_the_project_says(
    models: Vec<ModelStyle>,
    jobs: &[Job],
    indexed: &IndexedProject,
) -> Vec<ModelStyle> {
    let snapshot = &indexed.snapshot;
    models
        .into_iter()
        .zip(jobs)
        .map(|(mut model, job)| {
            if model.outcome == ModelOutcome::DoesNotCompile {
                let said = snapshot
                    .problems
                    .iter()
                    .find(|problem| problem.node == job.node)
                    .map(|problem| problem.message.as_str())
                    .or_else(|| {
                        let load = snapshot
                            .load_problems
                            .iter()
                            .find(|problem| problem.file == job.path);
                        load.map(|problem| problem.message.as_str())
                    });
                if let Some(message) = said {
                    model.reason = message.lines().next().map(str::to_string);
                }
            }
            model
        })
        .collect()
}

fn describe_load_problems(indexed: &IndexedProject) -> Vec<FileProblem> {
    indexed
        .snapshot
        .load_problems
        .iter()
        .map(|problem| FileProblem {
            file: problem.file.display().to_string(),
            line: u64::from(problem.line.max(1)),
            column: u64::from(problem.column.max(1)),
            message: problem.message.clone(),
        })
        .collect()
}

// ---- --out ----------------------------------------------------------------------

/// Why `--out` may not be used.
enum OutRefused {
    /// It is the project's folder or lies in it.
    InsideTheProject,
    /// Some part of it cannot be followed.
    NotResolved,
}

impl OutRefused {
    fn describe(&self, out: &Path) -> String {
        match self {
            OutRefused::InsideTheProject => "Error: --out names a folder inside the \
                 project; the refactored models would be read as models of the project. \
                 Give a folder outside it."
                .to_string(),
            OutRefused::NotResolved => {
                format!("Error: dbt S2 cannot tell where --out lies: {}", out.display())
            }
        }
    }
}

/// The folder `--out` names, resolved, unless it is or leads into one of the project's
/// folders; nothing is made on disk. The project is given as written and as the engine
/// opened it.
fn check_out(out: &Path, projects: &[&Path]) -> Result<PathBuf, OutRefused> {
    let resolved = resolve_folder(out).ok_or(OutRefused::NotResolved)?;
    for project in projects {
        let project = resolve_folder(project).ok_or(OutRefused::NotResolved)?;
        if resolved.starts_with(&project) {
            return Err(OutRefused::InsideTheProject);
        }
    }
    Ok(resolved)
}

/// The folder as an absolute path, read part by part from the root: the links of a part
/// that exists are followed before the next part is read, and a `..` takes the last part
/// back, whether that part exists or not. `None` when a part cannot be read.
fn resolve_folder(folder: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(folder).ok()?;
    let mut resolved = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => resolved.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                resolved.push(name);
                match std::fs::symlink_metadata(&resolved) {
                    Ok(found) if found.file_type().is_symlink() => {
                        resolved = std::fs::canonicalize(&resolved).ok()?;
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
        }
    }
    Some(resolved)
}

/// A model `--out` was to write and did not, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WriteFailure {
    path: PathBuf,
    reason: String,
}

impl WriteFailure {
    fn describe(&self) -> String {
        format!(
            "not written under --out: {}: {}",
            self.path.display(),
            self.reason
        )
    }
}

/// The text Refactor File would leave, for each model that changes, under `out`: the
/// text each model was proven on with its edits, written whole or not at all. A model that
/// cannot be written is a failure of its own and the others are still written.
fn write_refactored(models: &[ModelStyle], out: &Path) -> Vec<WriteFailure> {
    let mut failures = Vec::new();
    for model in models {
        let Some(changes) = model
            .changes
            .as_ref()
            .filter(|_| model.outcome == ModelOutcome::Changed)
        else {
            continue;
        };
        if let Err(reason) = write_model(model, changes, out) {
            failures.push(WriteFailure {
                path: model.path.clone(),
                reason,
            });
        }
    }
    failures
}

fn write_model(
    model: &ModelStyle,
    changes: &ChangeSet,
    out: &Path,
) -> Result<(), String> {
    let leaves_the_project = model.path.is_absolute()
        || model
            .path
            .components()
            .any(|part| matches!(part, Component::ParentDir));
    if leaves_the_project {
        return Err("it lies outside the project's folders".to_string());
    }
    let proven_on = model
        .proven_on
        .as_deref()
        .ok_or("the text the changes were proven on is not known")?;
    let edits: Vec<_> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == model.path)
        .cloned()
        .collect();
    let fits = |edit: &s2_refactor::Edit| {
        proven_on.get(edit.span.start..edit.span.end) == Some(edit.old.as_str())
    };
    if edits.len() != changes.edits.len() || !edits.iter().all(fits) {
        return Err("an edit does not fit the text it was proven on".to_string());
    }
    let target = out.join(&model.path);
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("cannot make {}: {error}", folder.display()))?;
    }
    write_atomically(&target, &apply_edits(proven_on, &edits))
        .map_err(|error| format!("cannot write {}: {error}", target.display()))
}

// ---- reading the models ----------------------------------------------------------

/// One render at a time: the engine keeps the variant it renders in, so two renders at
/// once could read each other's.
struct OneAtATime<'a> {
    renderer: &'a EngineRenderer<'a>,
    turn: Mutex<()>,
}

impl RenderModel for OneAtATime<'_> {
    fn render_model(
        &self,
        model: &NodeId,
        text: &str,
    ) -> Result<Vec<s2_project::CompiledRender>, RenderFailure> {
        let _turn = self
            .turn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.renderer.render_model(model, text)
    }
}

thread_local! {
    /// Where the last panic of this thread happened.
    static PANIC_AT: RefCell<Option<String>> = const { RefCell::new(None) };
}

type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send + 'static>;

/// A panic of a model's refactoring is recorded and not printed while this is held.
struct QuietPanics {
    previous: Option<PanicHook>,
}

impl QuietPanics {
    fn hold() -> QuietPanics {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|info| {
            let at = info.location().map_or_else(
                || "an unknown place".to_string(),
                |at| format!("{}:{}", at.file(), at.line()),
            );
            PANIC_AT.with(|last| *last.borrow_mut() = Some(at));
        }));
        QuietPanics {
            previous: Some(previous),
        }
    }
}

impl Drop for QuietPanics {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            std::panic::set_hook(previous);
        }
    }
}

/// Each model once, on up to `threads` threads, in the order of `jobs`. A crash in the
/// refactoring of one model is that model's failure: the run goes on. `files` makes
/// what one thread reads the project's files through.
fn refactor_models<W>(
    jobs: &[Job],
    threads: usize,
    refactor: impl Fn(&W, &Job) -> Refactored + Sync,
    files: impl Fn() -> W + Sync,
) -> Vec<ModelStyle> {
    let _quiet = QuietPanics::hold();
    let next = AtomicUsize::new(0);
    let read_next = || -> Vec<(usize, ModelStyle)> {
        let files = files();
        let mut read = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(at) else {
                return read;
            };
            read.push((at, refactor_without_stopping(&files, job, &refactor)));
        }
    };
    // What a worker read before it stopped is lost with it; the jobs it did not take stay
    // for the others, and what nobody read is a failure below.
    let read_what_it_can =
        || catch_unwind(AssertUnwindSafe(read_next)).unwrap_or_default();
    let workers = threads.clamp(1, jobs.len().max(1));
    let read: Vec<(usize, ModelStyle)> = match workers {
        1 => read_what_it_can(),
        _ => std::thread::scope(|scope| {
            let started: Vec<_> = (0..workers)
                .map(|_| {
                    std::thread::Builder::new()
                        .stack_size(s2_sql::WORK_STACK_BYTES)
                        .spawn_scoped(scope, read_what_it_can)
                })
                .collect();
            started
                .into_iter()
                .flat_map(|worker| match worker.map(|worker| worker.join()) {
                    Ok(Ok(read)) => read,
                    _ => Vec::new(),
                })
                .collect()
        }),
    };
    let mut by_job: Vec<Option<ModelStyle>> = jobs.iter().map(|_| None).collect();
    for (at, model) in read {
        by_job[at] = Some(model);
    }
    by_job
        .into_iter()
        .zip(jobs)
        .map(|(model, job)| {
            model.unwrap_or_else(|| {
                let reason =
                    "dbt S2 could not read this model: the thread that had it stopped";
                ModelStyle::failed(&job.path, reason.to_string(), Duration::ZERO)
            })
        })
        .collect()
}

/// The refactoring of one model; a panic in it is the model's failure.
fn refactor_without_stopping<W>(
    files: &W,
    job: &Job,
    refactor: &impl Fn(&W, &Job) -> Refactored,
) -> ModelStyle {
    let started = Instant::now();
    let attempt = catch_unwind(AssertUnwindSafe(|| refactor(files, job)));
    match attempt {
        Ok(refactoring) => ModelStyle::of(&job.path, refactoring, started.elapsed()),
        Err(_) => {
            let at = PANIC_AT
                .with(|last| last.borrow_mut().take())
                .unwrap_or_else(|| "an unknown place".to_string());
            ModelStyle::failed(
                &job.path,
                format!("dbt S2 stopped while reading this model (an error at {at})"),
                started.elapsed(),
            )
        }
    }
}

// ---- the text ---------------------------------------------------------------------

fn describe_run(run: &StyleRun) -> String {
    let mut text = run.rules.describe_places_read();
    let problems_at = text.len();
    for problem in &run.load_problems {
        text.push_str(&describe_problem(problem, "error", "load"));
    }
    text.push_str(&run.rules.describe_problems());
    if text.len() > problems_at {
        text.push('\n');
    }
    for model in run.models.iter().filter(|model| model.has_something()) {
        text.push_str(&describe_model(model));
    }
    if run.models.iter().any(ModelStyle::has_something) {
        text.push('\n');
    }
    text.push_str(&describe_totals(run));
    text
}

fn describe_problem(problem: &FileProblem, severity: &str, code: &str) -> String {
    format!(
        "{}:{}:{}  {severity}  {code}\n    {}\n",
        problem.file, problem.line, problem.column, problem.message
    )
}

/// The rule a place was left for, or the whole model.
fn left_id(place: &LeftPlace) -> &str {
    place
        .rule
        .as_ref()
        .map_or("(whole model)", StyleRuleRef::id)
}

fn describe_model(model: &ModelStyle) -> String {
    let mut text = format!("{}  {}\n", model.path.display(), describe_headline(model));
    let (project, built_in): (Vec<&RulePlaces>, Vec<&RulePlaces>) = model
        .changed
        .iter()
        .partition(|rule| matches!(rule.rule, StyleRuleRef::Custom(_)));
    for (label, rules) in [("changes", built_in), ("project", project)] {
        if rules.is_empty() {
            continue;
        }
        let per_rule: Vec<String> = rules
            .iter()
            .map(|rule| format!("{} {}", rule.rule.id(), rule.places))
            .collect();
        text.push_str(&format!("    {label:<8} {}\n", per_rule.join(", ")));
    }
    // The usual 16, or the longest id of the model when that is more, so that the text
    // after an id stays in its column.
    let id_width = model
        .left
        .iter()
        .map(left_id)
        .chain(model.decide.iter().map(|place| place.rule.id()))
        .map(|id| id.chars().count())
        .fold(16, usize::max);
    for place in &model.left {
        text.push_str(&format!(
            "    left     line {:<4} {:<id_width$} {}\n",
            place.line,
            left_id(place),
            place.reason
        ));
    }
    for place in &model.decide {
        text.push_str(&format!(
            "    decide   line {:<4} {:<id_width$} {}\n",
            place.line,
            place.rule.id(),
            place.what
        ));
    }
    text
}

fn describe_headline(model: &ModelStyle) -> String {
    let reason = model.reason.as_deref().unwrap_or("no reason is known");
    let mut parts = match model.outcome {
        ModelOutcome::Changed => vec![format!(
            "{} by {}",
            describe_count(model.count_places(), "change", "changes"),
            describe_count(model.changed.len(), "rule", "rules"),
        )],
        ModelOutcome::Nothing => vec!["nothing to change".to_string()],
        ModelOutcome::NothingProven => vec![format!("nothing proven: {reason}")],
        ModelOutcome::DoesNotCompile => vec![format!("does not compile: {reason}")],
        ModelOutcome::Failed => vec![format!("failed: {reason}")],
    };
    if !model.left.is_empty() {
        parts.push(format!("{} left", model.left.len()));
    }
    if !model.decide.is_empty() {
        parts.push(format!("{} to decide", model.decide.len()));
    }
    parts.join(" · ")
}

fn describe_totals(run: &StyleRun) -> String {
    let totals = count_totals(run);
    let mut lines = vec![describe_models_total(run, &totals)];
    let (project, built_in) = split_project_defined(&totals.places);
    for (label, places) in
        [("Changes", built_in), ("By project-defined rules", project)]
    {
        if places.is_empty() {
            continue;
        }
        let count: usize = places.values().sum();
        lines.push(format!(
            "{label}: {} by {} ({})",
            describe_count(count, "place", "places"),
            describe_count(places.len(), "rule", "rules"),
            describe_per_rule(&places),
        ));
    }
    if !totals.left.is_empty() {
        let left: usize = totals.left.values().sum();
        let per_class: Vec<String> = totals
            .left
            .iter()
            .map(|(class, count)| format!("{} {count}", class.describe()))
            .collect();
        lines.push(format!("Left as it was: {left} ({})", per_class.join(", ")));
    }
    if !totals.decide.is_empty() {
        let decide: usize = totals.decide.values().sum();
        lines.push(format!(
            "To decide: {decide} ({})",
            describe_per_rule(&totals.decide)
        ));
    }
    if !run.load_problems.is_empty() {
        lines.push(format!(
            "Files that did not load: {}",
            run.load_problems.len()
        ));
    }
    if !run.write_failures.is_empty() {
        lines.push(format!(
            "Not written under --out: {} (the lines on the error output say why)",
            run.write_failures.len()
        ));
    }
    lines.push(format!(
        "Time: {} ms ({} ms to read the project)",
        run.time.as_millis(),
        run.load_time.as_millis()
    ));
    if run
        .models
        .iter()
        .any(ModelStyle::lists_a_place_after_its_changes)
    {
        lines.push(LINES_AFTER_THE_CHANGES.to_string());
    }
    lines.join("\n") + "\n"
}

fn describe_models_total(run: &StyleRun, totals: &Totals) -> String {
    let per_outcome: Vec<String> = ModelOutcome::ALL
        .iter()
        .filter_map(|outcome| {
            let count = totals.outcomes.get(outcome).copied().unwrap_or(0);
            (count > 0).then(|| format!("{count} {}", outcome.describe()))
        })
        .collect();
    match per_outcome.is_empty() {
        true => format!("{}.", describe_count(run.models.len(), "model", "models")),
        false => format!(
            "{}: {}.",
            describe_count(run.models.len(), "model", "models"),
            per_outcome.join(", ")
        ),
    }
}

/// The counts of the rules the project defines, and those of the built-in rules.
fn split_project_defined(
    counts: &BTreeMap<StyleRuleRef, usize>,
) -> (BTreeMap<StyleRuleRef, usize>, BTreeMap<StyleRuleRef, usize>) {
    counts
        .iter()
        .map(|(rule, count)| (rule.clone(), *count))
        .partition(|(rule, _)| matches!(rule, StyleRuleRef::Custom(_)))
}

fn describe_per_rule(counts: &BTreeMap<StyleRuleRef, usize>) -> String {
    counts
        .iter()
        .map(|(rule, count)| format!("{} {count}", rule.id()))
        .collect::<Vec<_>>()
        .join(", ")
}

// ---- the totals ------------------------------------------------------------------

struct Totals {
    outcomes: BTreeMap<ModelOutcome, usize>,
    places: BTreeMap<StyleRuleRef, usize>,
    left: BTreeMap<LeftClass, usize>,
    decide: BTreeMap<StyleRuleRef, usize>,
}

fn count_totals(run: &StyleRun) -> Totals {
    let mut totals = Totals {
        outcomes: BTreeMap::new(),
        places: BTreeMap::new(),
        left: BTreeMap::new(),
        decide: BTreeMap::new(),
    };
    for model in &run.models {
        *totals.outcomes.entry(model.outcome).or_default() += 1;
        for rule in &model.changed {
            *totals.places.entry(rule.rule.clone()).or_default() += rule.places;
        }
        for place in &model.left {
            *totals.left.entry(place.class()).or_default() += 1;
        }
        for place in &model.decide {
            *totals.decide.entry(place.rule.clone()).or_default() += 1;
        }
    }
    totals
}

// ---- the JSON --------------------------------------------------------------------

fn run_to_json(run: &StyleRun) -> Value {
    let models: Vec<Value> = run.models.iter().map(model_to_json).collect();
    json!({
        "rules_from": run.rules.rules_from,
        "problems": run.rules.problems_to_json(),
        "load_problems": run.load_problems.iter().map(problem_to_json).collect::<Vec<_>>(),
        "models": models,
        "write_failures": run.write_failures.iter().map(write_failure_to_json).collect::<Vec<_>>(),
        "totals": totals_to_json(run),
    })
}

fn write_failure_to_json(failure: &WriteFailure) -> Value {
    json!({
        "path": failure.path.display().to_string(),
        "reason": failure.reason,
    })
}

fn millis_of(taken: Duration) -> u64 {
    u64::try_from(taken.as_millis()).unwrap_or(u64::MAX)
}

fn problem_to_json(problem: &FileProblem) -> Value {
    json!({
        "file": problem.file,
        "line": problem.line,
        "column": problem.column,
        "message": problem.message,
    })
}

fn model_to_json(model: &ModelStyle) -> Value {
    let changed: Map<String, Value> = model
        .changed
        .iter()
        .map(|rule| (rule.rule.id().to_string(), json!(rule.places)))
        .collect();
    let left: Vec<Value> = model
        .left
        .iter()
        .map(|place| {
            json!({
                "rule": place.rule.as_ref().map(StyleRuleRef::id),
                "line": place.line,
                "class": place.class().id(),
                "reason": place.reason,
            })
        })
        .collect();
    let decide: Vec<Value> = model
        .decide
        .iter()
        .map(|place| {
            json!({
                "rule": place.rule.id(),
                "line": place.line,
                "what": place.what,
            })
        })
        .collect();
    let project_defined: Map<String, Value> = model
        .changed
        .iter()
        .filter(|rule| matches!(rule.rule, StyleRuleRef::Custom(_)))
        .map(|rule| (rule.rule.id().to_string(), json!(rule.places)))
        .collect();
    json!({
        "path": model.path.display().to_string(),
        "outcome": model.outcome.id(),
        "changed": changed,
        "changed_by_project_rules": project_defined,
        "left": left,
        "decide": decide,
        "reason": model.reason,
        "ms": model.millis,
    })
}

fn totals_to_json(run: &StyleRun) -> Value {
    let totals = count_totals(run);
    let models: Map<String, Value> = ModelOutcome::ALL
        .iter()
        .map(|outcome| {
            let count = totals.outcomes.get(outcome).copied().unwrap_or(0);
            (outcome.id().to_string(), json!(count))
        })
        .collect();
    let places = count_per_rule_to_json(&totals.places);
    let (project, _) = split_project_defined(&totals.places);
    let project_defined = count_per_rule_to_json(&project);
    let decide = count_per_rule_to_json(&totals.decide);
    let left: Map<String, Value> = LeftClass::ALL
        .iter()
        .map(|class| {
            let count = totals.left.get(class).copied().unwrap_or(0);
            (class.id().to_string(), json!(count))
        })
        .collect();
    json!({
        "models": models,
        "places": places,
        "places_by_project_rules": project_defined,
        "left": left,
        "decide": decide,
        "load_problems": run.load_problems.len(),
        "load_ms": millis_of(run.load_time),
        "ms": millis_of(run.time),
    })
}

fn count_per_rule_to_json(
    counts: &BTreeMap<StyleRuleRef, usize>,
) -> Map<String, Value> {
    counts
        .iter()
        .map(|(rule, count)| (rule.id().to_string(), json!(count)))
        .collect()
}

#[cfg(test)]
mod tests {
    use s2_refactor::StyleRule;

    use super::*;

    /// The panic hook belongs to the process: tests that read models take turns.
    static ONE_RUN_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn take_the_turn() -> std::sync::MutexGuard<'static, ()> {
        ONE_RUN_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn job(path: &str) -> Job {
        Job {
            path: PathBuf::from(path),
            node: NodeId(format!("model.shop.{path}")),
        }
    }

    fn follows_the_style() -> FileRefactoring {
        FileRefactoring {
            outcome: FileOutcome::NothingToDo,
            message: String::new(),
            report: String::new(),
            changes: None,
            places: 0,
            rules: 0,
            to_decide: 0,
            changed_by_rule: Vec::new(),
            left_places: Vec::new(),
            decide_places: Vec::new(),
            reason: None,
        }
    }

    fn outcomes_of(models: &[ModelStyle]) -> Vec<ModelOutcome> {
        models.iter().map(|model| model.outcome).collect()
    }

    #[test]
    fn a_crash_in_one_models_refactoring_is_that_models_failure_and_the_others_are_read()
     {
        let _turn = take_the_turn();
        let jobs = [job("a.sql"), job("b.sql"), job("c.sql"), job("d.sql")];
        for threads in [1, 3] {
            let models = refactor_models(
                &jobs,
                threads,
                |_: &(), job: &Job| {
                    if job.path == Path::new("b.sql") {
                        panic!("a model the rules cannot read");
                    }
                    follows_the_style().into()
                },
                || (),
            );
            assert_eq!(
                outcomes_of(&models),
                [
                    ModelOutcome::Nothing,
                    ModelOutcome::Failed,
                    ModelOutcome::Nothing,
                    ModelOutcome::Nothing
                ],
                "{threads} threads"
            );
            let reason = models[1].reason.as_deref().unwrap();
            assert!(
                reason.starts_with(
                    "dbt S2 stopped while reading this model (an error at "
                ) && reason.contains("style.rs:"),
                "{reason}"
            );
            assert!(
                !reason.contains("cannot read"),
                "what the panic said is not repeated: {reason}"
            );
            let paths: Vec<&Path> =
                models.iter().map(|model| model.path.as_path()).collect();
            assert_eq!(
                paths,
                [
                    Path::new("a.sql"),
                    Path::new("b.sql"),
                    Path::new("c.sql"),
                    Path::new("d.sql")
                ]
            );
        }
    }

    #[test]
    fn the_panic_hook_is_the_one_the_process_had_once_the_models_are_read() {
        let _turn = take_the_turn();
        let jobs = [job("a.sql")];
        refactor_models(
            &jobs,
            1,
            |_: &(), _: &Job| follows_the_style().into(),
            || (),
        );
        PANIC_AT.with(|last| *last.borrow_mut() = None);
        let _ = catch_unwind(|| panic!("after the run"));
        assert_eq!(PANIC_AT.with(|last| last.borrow().clone()), None);
    }

    #[test]
    fn a_model_nobody_could_read_is_a_failure_that_says_so() {
        let _turn = take_the_turn();
        let jobs = [job("a.sql"), job("b.sql")];
        for threads in [1, 2] {
            let models = refactor_models(
                &jobs,
                threads,
                |_: &(), _: &Job| follows_the_style().into(),
                || -> () { panic!("no files") },
            );
            assert_eq!(
                outcomes_of(&models),
                [ModelOutcome::Failed, ModelOutcome::Failed],
                "{threads} threads"
            );
            assert_eq!(
                models[0].reason.as_deref(),
                Some(
                    "dbt S2 could not read this model: the thread that had it stopped"
                )
            );
        }
    }

    fn run_of(models: Vec<ModelStyle>) -> StyleRun {
        StyleRun {
            rules: RulesRead::only_built_in(),
            load_problems: Vec::new(),
            models,
            write_failures: Vec::new(),
            load_time: Duration::ZERO,
            time: Duration::ZERO,
        }
    }

    fn model(outcome: ModelOutcome) -> ModelStyle {
        ModelStyle {
            outcome,
            ..ModelStyle::failed(Path::new("m.sql"), String::new(), Duration::ZERO)
        }
    }

    #[test]
    fn the_exit_code_is_1_for_a_model_that_failed_and_with_check_for_one_that_would_change()
     {
        let changes = run_of(vec![model(ModelOutcome::Changed)]);
        let (report, fail) = (CheckMode::Report, CheckMode::FailWhenAModelWouldChange);
        let (complete, partial) =
            (WriteOutcome::Complete, WriteOutcome::SomeNotWritten);
        assert_eq!(decide_exit(&changes, report, complete), Exit::Done);
        assert_eq!(decide_exit(&changes, fail, complete), Exit::NotDone);
        assert_eq!(decide_exit(&changes, report, partial), Exit::NotDone);
        let failed = run_of(vec![model(ModelOutcome::Failed)]);
        assert_eq!(decide_exit(&failed, report, complete), Exit::NotDone);
        for outcome in [
            ModelOutcome::Nothing,
            ModelOutcome::NothingProven,
            ModelOutcome::DoesNotCompile,
        ] {
            let run = run_of(vec![model(outcome)]);
            assert_eq!(decide_exit(&run, fail, complete), Exit::Done, "{outcome:?}");
        }
    }

    // ---- the type check on the local warehouse ----------------------------------------

    /// The engine opens one project at a time in a process.
    static ONE_PROJECT_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn copy_directory(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            match entry.file_type().unwrap().is_dir() {
                true => copy_directory(&entry.path(), &target),
                false => {
                    std::fs::copy(entry.path(), &target).unwrap();
                }
            }
        }
    }

    /// *Refactor File*, live, on one more model of `live_shop`, asking the local
    /// warehouse as the profile's user (`ro` through the wrapper).
    fn refactor_on_the_warehouse(
        name: &str,
        model: &str,
        decided: &[StyleRule],
    ) -> FileRefactoring {
        use s2_adbc::{AdbcWarehouse, locate_driver};
        use s2_engine::ConnectionStatus;
        use s2_lsp::refactor::WarehouseTypes;
        use s2_refactor::refactor_file_on_warehouse;
        use s2_warehouse::{SessionSetup, Warehouse};

        assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
        let _one = ONE_PROJECT_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-style-live-{}-{name}", std::process::id()));
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop");
        let project = root.join("project");
        copy_directory(&fixture, &project);
        let path = Path::new("models/marts/style_types.sql");
        std::fs::write(project.join(path), model).unwrap();
        let options = s2_engine::EngineOptions::for_project(&project)
            .cache_in(&root.join("cache"));
        let mut engine = EngineProject::open(options).unwrap();
        let ConnectionStatus::Ready(details) = engine.connection_details().unwrap()
        else {
            panic!("the profile does not resolve");
        };
        let indexed = index_project(&mut engine, SourceColumns::Auto).unwrap();
        let driver_path = PathBuf::from(std::env::var("DBT_S2_DRIVER").unwrap());
        let driver =
            locate_driver(Some(&driver_path), Path::new("/nonexistent/x")).unwrap();
        let warehouse =
            AdbcWarehouse::connect(&details, &driver, &SessionSetup::default())
                .unwrap();
        let renderer = EngineRenderer {
            engine: &engine,
            project: &indexed,
            cancel: None,
        };
        let folders = engine.gather_project_folders();
        let files =
            EditorFiles::new(engine.project_dir(), Vec::new(), folders.as_ref());
        let world = World {
            project: &indexed,
            files: &files,
            render: &renderer,
            open: None,
            unsaved: &[],
        };
        let decided = decided.iter().fold(
            s2_refactor::PlaceRules::of(s2_refactor::PlaceKind::CommandLine),
            |place, rule| {
                place.name(
                    s2_refactor::ProjectRule::Style(*rule),
                    s2_refactor::RuleState::Fix,
                )
            },
        );
        let rules = s2_refactor::RulesInForce::built_in()
            .then(&decided)
            .finalize();
        let options = StyleOptions {
            rules: &rules,
            connectivity: Connectivity::Live,
            conversion_level: warehouse.conversion_level(),
        };
        let types = WarehouseTypes {
            project: &indexed,
            warehouse: &warehouse,
            details: &details,
        };
        let refactoring = refactor_file_on_warehouse(&world, path, &options, &types);
        let _ = warehouse.close();
        refactoring
    }

    fn changed_rules(refactoring: &FileRefactoring) -> Vec<(StyleRule, usize)> {
        refactoring
            .changed_by_rule
            .iter()
            .map(|rule| (rule.rule.built_in().expect("a built-in rule"), rule.places))
            .collect()
    }

    /// `live_shop` declares no types, so offline the `if` waits for SingleStore.
    #[test]
    #[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
    fn the_engine_gives_the_same_types_after_the_refactor() {
        let refactoring = refactor_on_the_warehouse(
            "same",
            "select o.order_id,\n       if(o.status = 'x', o.status, 'none') as s\nfrom {{ ref('stg_orders') }} o\n",
            &[],
        );
        assert_eq!(
            refactoring.outcome,
            FileOutcome::Changes,
            "{}",
            refactoring.report
        );
        assert_eq!(
            changed_rules(&refactoring),
            [
                (StyleRule::ImportsFirst, 1),
                (StyleRule::FinalCte, 1),
                (StyleRule::CaseOverIf, 1),
                (StyleRule::AliasAs, 1),
            ],
            "{}",
            refactoring.report
        );
        assert!(
            refactoring.report.ends_with(
                "\n  SingleStore gives every column the same type as before."
            ),
            "{}",
            refactoring.report
        );
    }

    /// The project decided `pipes-concat`, but the fixture's `sql_mode` lacks
    /// `PIPES_AS_CONCAT`: there `||` is OR, a number, and `concat` a text.
    #[test]
    #[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
    fn a_step_is_dropped_when_the_engine_gives_its_column_another_type() {
        let refactoring = refactor_on_the_warehouse(
            "other",
            "select o.order_id,\n       o.status || 'x' as a\nfrom {{ ref('stg_orders') }} o\n",
            &[StyleRule::PipesConcat],
        );
        assert_eq!(
            changed_rules(&refactoring),
            [
                (StyleRule::ImportsFirst, 1),
                (StyleRule::FinalCte, 1),
                (StyleRule::AliasAs, 1),
            ],
            "{}",
            refactoring.report
        );
        let [left] = refactoring.left_places.as_slice() else {
            panic!("{}", refactoring.report);
        };
        assert_eq!(left.rule, Some(StyleRule::PipesConcat.into()));
        assert!(
            left.reason.starts_with(
                "this place was not changed: SingleStore gives the column `a` the type `"
            ),
            "{}",
            left.reason
        );
        assert!(
            refactoring.report.contains(
                "\n  SingleStore gives every column the same type as before."
            ),
            "{}",
            refactoring.report
        );
    }

    fn changed_model(path: &str) -> ModelStyle {
        let mut changes =
            ChangeSet::new("a change".to_string(), s2_refactor::Proof::SameResult);
        changes.edits.push(s2_refactor::Edit {
            file: PathBuf::from(path),
            span: s2_sql::TextSpan::new(0, 0),
            at: s2_sql::LineColumn { line: 1, column: 1 },
            old: String::new(),
            text: "-- changed\n".to_string(),
            reason: None,
        });
        ModelStyle {
            path: PathBuf::from(path),
            outcome: ModelOutcome::Changed,
            changed: Vec::new(),
            left: Vec::new(),
            decide: Vec::new(),
            reason: None,
            millis: 0,
            changes: Some(changes),
            proven_on: Some("select 1\n".to_string()),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-style-unit-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_model_whose_path_leaves_the_project_is_not_written_under_out() {
        let root = scratch("leaves");
        std::fs::write(root.join("outside.sql"), "select 2\n").unwrap();
        let absolute = root.join("outside.sql");
        let models = [
            changed_model("models/a.sql"),
            changed_model("../outside.sql"),
            changed_model("models/../../outside.sql"),
            changed_model(absolute.to_str().unwrap()),
        ];
        let out = root.join("out");
        let failures = write_refactored(&models, &out);
        let paths: Vec<&Path> =
            failures.iter().map(|found| found.path.as_path()).collect();
        assert_eq!(
            paths,
            [
                Path::new("../outside.sql"),
                Path::new("models/../../outside.sql"),
                absolute.as_path(),
            ]
        );
        assert_eq!(
            failures[0].describe(),
            "not written under --out: ../outside.sql: it lies outside the project's folders"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("models/a.sql")).unwrap(),
            "-- changed\nselect 1\n"
        );
        assert!(!root.join("outside.sql.sql").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("outside.sql")).unwrap(),
            "select 2\n",
            "nothing outside --out was written"
        );
        let written: Vec<_> = std::fs::read_dir(&out).unwrap().collect();
        assert_eq!(written.len(), 1, "only the one model's folder was made");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_is_written_is_the_text_the_changes_were_proven_on_and_not_the_file_as_it_is_now()
     {
        let root = scratch("proven");
        // The proof ran on `select 1`; the file on disk was saved over since.
        std::fs::create_dir_all(root.join("project/models")).unwrap();
        std::fs::write(root.join("project/models/a.sql"), "select 999\n").unwrap();
        let out = root.join("out");
        let failures = write_refactored(&[changed_model("models/a.sql")], &out);
        assert_eq!(failures, []);
        assert_eq!(
            std::fs::read_to_string(out.join("models/a.sql")).unwrap(),
            "-- changed\nselect 1\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("project/models/a.sql")).unwrap(),
            "select 999\n",
            "the project is not written"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_edit_that_does_not_fit_the_proven_text_is_that_models_failure_and_not_a_skipped_edit()
     {
        let root = scratch("unfit");
        let mut shifted = changed_model("models/a.sql");
        // The text the edit replaces is not the text there.
        let changes = shifted.changes.as_mut().unwrap();
        changes.edits[0].span = s2_sql::TextSpan::new(0, 6);
        changes.edits[0].old = "select".to_string();
        shifted.proven_on = Some("insert 1\n".to_string());
        let mut other_file = changed_model("models/c.sql");
        other_file.changes.as_mut().unwrap().edits[0].file =
            PathBuf::from("models/z.sql");
        let mut unknown = changed_model("models/d.sql");
        unknown.proven_on = None;
        let models = [shifted, changed_model("models/b.sql"), other_file, unknown];
        let failures = write_refactored(&models, &root);
        let reasons: Vec<(&Path, &str)> = failures
            .iter()
            .map(|found| (found.path.as_path(), found.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            [
                (
                    Path::new("models/a.sql"),
                    "an edit does not fit the text it was proven on"
                ),
                (
                    Path::new("models/c.sql"),
                    "an edit does not fit the text it was proven on"
                ),
                (
                    Path::new("models/d.sql"),
                    "the text the changes were proven on is not known"
                ),
            ]
        );
        assert!(!root.join("models/a.sql").exists());
        assert!(root.join("models/b.sql").exists(), "the others are written");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_model_that_cannot_be_written_does_not_stop_the_ones_after_it() {
        let root = scratch("blocked");
        // A file where the folder of two of the models belongs.
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("blocked"), "in the way").unwrap();
        let models = [
            changed_model("blocked/a.sql"),
            changed_model("free/b.sql"),
            changed_model("blocked/c.sql"),
        ];
        let failures = write_refactored(&models, &out);
        let paths: Vec<&Path> =
            failures.iter().map(|found| found.path.as_path()).collect();
        assert_eq!(
            paths,
            [Path::new("blocked/a.sql"), Path::new("blocked/c.sql")]
        );
        assert!(
            failures[0].reason.starts_with("cannot make "),
            "{failures:?}"
        );
        assert!(out.join("free/b.sql").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_write_that_failed_is_a_failure_of_the_run_in_the_json_the_text_and_the_exit_code()
     {
        let failure = WriteFailure {
            path: PathBuf::from("models/a.sql"),
            reason: "cannot make out/models: no".to_string(),
        };
        let mut run = run_of(vec![model(ModelOutcome::Changed)]);
        run.write_failures = vec![failure];
        assert_eq!(
            run_to_json(&run)["write_failures"],
            json!([{"path": "models/a.sql", "reason": "cannot make out/models: no"}])
        );
        assert!(describe_totals(&run).contains("Not written under --out: 1"));
        let written = WriteOutcome::SomeNotWritten;
        assert_eq!(decide_exit(&run, CheckMode::Report, written), Exit::NotDone);
    }

    #[test]
    fn a_folder_is_read_part_by_part_from_the_root() {
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-style-unit-{}-parts", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("project/models")).unwrap();
        std::fs::create_dir_all(root.join("outside")).unwrap();
        std::os::unix::fs::symlink(root.join("project"), root.join("outside/link"))
            .unwrap();
        let real = std::fs::canonicalize(&root).unwrap();
        let project = real.join("project");
        for (written, resolved) in [
            ("outside/missing/../../project/x", "project/x"),
            ("outside/link/x", "project/x"),
            ("outside/link/../outside/y", "outside/y"),
            ("outside/./a//b", "outside/a/b"),
            ("outside/a/b/../../../project", "project"),
        ] {
            assert_eq!(
                resolve_folder(&root.join(written)),
                Some(real.join(resolved)),
                "{written}"
            );
        }
        assert!(
            check_out(&root.join("outside/missing/../../project/x"), &[&project])
                .is_err()
        );
        assert!(check_out(&root.join("outside/gone"), &[&project]).is_ok());
        assert!(
            !root.join("outside/missing").exists(),
            "the check makes nothing"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
