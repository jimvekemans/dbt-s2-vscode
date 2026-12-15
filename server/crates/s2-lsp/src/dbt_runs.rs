//! Runs of dbt the editor started: their command lines, and what each run left on the
//! models: a lens, problems with `dbt` as their source, a row of Show Runs.

mod tasks;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, Local};
use lsp_types::{
    CodeLens, Command, Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range,
};
use s2_dbt::{
    DbtCommand, EndSeverity, ModelOutcome, NameLocator, Place, Point, ProjectSettings,
    Refresh, RunChoice, RunEnd, RunEntry, Severity, Since,
};
use s2_project::NodeKind;
use s2_sql::sqlparser::tokenizer::Token;

use crate::ServerOptions;
use crate::analysis::Analysis;
use crate::errors::DbtRunError;
use crate::paths::{path_from_uri, uri_from_path};
use crate::protocol::{
    DbtCommandKind, DbtCommandLine, DbtCommandParams, DbtMessageSeverity, DbtRefresh,
    DbtRunEnded, DbtRunEndedParams, DbtRunRow, DbtRuns, ModifiedCommandParams,
    ModifiedCommandResult, ModifiedScope, ModifiedStateMode, ModifiedStepLine,
    ModifiedVerb, command,
};

const SOURCE: &str = "dbt";
const DEFAULT_TARGET_PATH: &str = "target";

/// What dbt reads from the environment of its task. The server runs in the environment the
/// extension gives the task, so its own is the same.
#[derive(Debug, Clone, Default)]
struct DbtEnvironment {
    target: Option<String>,
    profiles_dir: Option<PathBuf>,
    target_path: Option<String>,
}

impl DbtEnvironment {
    fn read_process() -> DbtEnvironment {
        let read =
            |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        DbtEnvironment {
            target: read("DBT_TARGET"),
            profiles_dir: read("DBT_PROFILES_DIR").map(PathBuf::from),
            target_path: read("DBT_TARGET_PATH"),
        }
    }
}

pub struct DbtRunState {
    root: PathBuf,
    environment: DbtEnvironment,
    target: Option<String>,
    profiles_dir: Option<PathBuf>,
    vars: Option<String>,
    runs_path: PathBuf,
    /// By URI of the model's file.
    outcomes: BTreeMap<String, KeptOutcome>,
    problems: Vec<KeptProblem>,
    outcomes_path: PathBuf,
    /// Files whose problems were read back from the last session and not yet published.
    restored: BTreeSet<String>,
}

/// What the end of a run changed.
pub struct EndedRun {
    pub ended: DbtRunEnded,
    /// The URIs whose problems changed.
    pub touched: BTreeSet<String>,
    /// Files of the cache folder that could not be written: they only keep what a restart
    /// reads back.
    pub unkept: Vec<String>,
}

struct KeptOutcome {
    /// Project-relative.
    file: String,
    outcome: ModelOutcome,
    ended: DateTime<FixedOffset>,
    since: Since,
}

struct KeptProblem {
    model: String,
    uri: String,
    diagnostic: Diagnostic,
    problem: s2_dbt::Problem,
}

impl DbtRunState {
    pub fn new(
        options: &ServerOptions,
        root: PathBuf,
        cache_dir: &Path,
    ) -> DbtRunState {
        let mut state = DbtRunState {
            root,
            environment: DbtEnvironment::read_process(),
            target: options.target.clone(),
            profiles_dir: options.profiles_dir.clone(),
            vars: options.vars.clone(),
            runs_path: cache_dir.join(s2_dbt::RUNS_FILE),
            outcomes: BTreeMap::new(),
            problems: Vec::new(),
            outcomes_path: cache_dir.join(s2_dbt::OUTCOMES_FILE),
            restored: BTreeSet::new(),
        };
        state.restore_outcomes();
        state
    }

    /// The outcomes the last session kept; a file saved since its run has `changed
    /// since` on its lens and none of its problems.
    fn restore_outcomes(&mut self) {
        let saved_after = |file: &str, ended: &DateTime<FixedOffset>| {
            std::fs::metadata(self.root.join(file))
                .and_then(|found| found.modified())
                .is_ok_and(|modified| DateTime::<Local>::from(modified) > *ended)
        };
        for kept in s2_dbt::read_outcomes(&self.outcomes_path) {
            let since = match saved_after(&kept.file, &kept.ended) {
                true => Since::Changed,
                false => Since::Unchanged,
            };
            let problems: Vec<KeptProblem> = kept
                .problems
                .iter()
                .filter(|problem| !saved_after(&problem.file, &kept.ended))
                .map(|problem| self.keep_problem(problem))
                .collect();
            self.restored
                .extend(problems.iter().map(|problem| problem.uri.clone()));
            self.problems.extend(problems);
            let uri = uri_from_path(&self.root.join(&kept.file));
            let outcome = KeptOutcome {
                file: kept.file,
                outcome: kept.outcome,
                ended: kept.ended,
                since,
            };
            self.outcomes.insert(uri, outcome);
        }
    }

    /// The files whose problems were read back, once: published with the project.
    pub fn take_restored(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.restored)
    }

    fn keep_problem(&self, problem: &s2_dbt::Problem) -> KeptProblem {
        KeptProblem {
            model: problem.model.clone(),
            uri: uri_from_path(&self.root.join(&problem.file)),
            diagnostic: convert_problem(problem),
            problem: problem.clone(),
        }
    }

    fn write_outcomes(&self) -> std::io::Result<()> {
        let models: Vec<s2_dbt::KeptModel> = self
            .outcomes
            .values()
            .map(|kept| s2_dbt::KeptModel {
                file: kept.file.clone(),
                outcome: kept.outcome.clone(),
                ended: kept.ended,
                problems: self
                    .problems
                    .iter()
                    .filter(|problem| problem.model == kept.outcome.unique_id)
                    .map(|problem| problem.problem.clone())
                    .collect(),
            })
            .collect();
        s2_dbt::write_outcomes(&self.outcomes_path, &models)
    }

    /// `profile_target` is the default target live mode found, for the question.
    pub fn compose(
        &self,
        analysis: Option<&Analysis>,
        profile_target: Option<String>,
        params: DbtCommandParams,
    ) -> Result<DbtCommandLine, DbtRunError> {
        let command = convert_command(params.command);
        let model = match (command, &params.uri) {
            (DbtCommand::BuildProject, _) => None,
            (_, Some(uri)) => Some(name_model_of(analysis, uri)?),
            (_, None) => match &params.model {
                Some(model) => Some(model.clone()),
                None => {
                    return Err(DbtRunError::NeedsModel {
                        command: command.title(),
                    });
                }
            },
        };
        let choice = choose_run(command, params.refresh);
        let arguments = s2_dbt::compose_arguments(
            choice,
            model.as_deref(),
            &self.read_settings(),
            &params.build_args,
        )
        .map_err(DbtRunError::Arguments)?;
        let project = self.name_project(analysis);
        let question = (command == DbtCommand::BuildProject).then(|| {
            let target = self.find_run_target(&arguments, profile_target);
            s2_dbt::write_build_project_question(&project, target.as_deref())
        });
        let target_path = self.find_target_path(&arguments);
        Ok(DbtCommandLine {
            command_line: s2_dbt::show_command_line("dbt", &arguments),
            title: choice.write_title(model.as_deref()),
            arguments,
            model,
            project,
            target_path,
            question,
        })
    }

    /// The target dbt runs with for these arguments, found where dbt looks: the flag,
    /// `DBT_TARGET`, the default of the profile in the profiles folder given, the one live
    /// mode found, the default of the profile where dbt looks without a folder.
    fn find_run_target(
        &self,
        arguments: &[String],
        profile_target: Option<String>,
    ) -> Option<String> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let profiles_dir = find_flag_value(arguments, &["--profiles-dir"])
            .map(PathBuf::from)
            .or_else(|| self.environment.profiles_dir.clone())
            .map(|dir| self.root.join(dir));
        let named_profile = || {
            let dir = profiles_dir.as_deref()?;
            s2_dbt::find_default_target(&self.root, Some(dir), home.as_deref())
        };
        find_flag_value(arguments, &["--target", "-t"])
            .or_else(|| self.environment.target.clone())
            .or_else(named_profile)
            .or(profile_target)
            .or_else(|| s2_dbt::find_default_target(&self.root, None, home.as_deref()))
    }

    /// The name the project gives itself; its folder's while it is being read.
    fn name_project(&self, analysis: Option<&Analysis>) -> String {
        analysis
            .map(|analysis| analysis.project.snapshot.project_name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| name_folder(&self.root))
    }

    fn read_settings(&self) -> ProjectSettings {
        ProjectSettings {
            target: self.target.clone(),
            profiles_dir: self
                .profiles_dir
                .as_deref()
                .map(|dir| s2_dbt::show_profiles_dir(&self.root, dir)),
            vars: self.vars.clone(),
        }
    }

    /// Where dbt writes `run_results.json` for these arguments: absolute.
    fn find_target_path(&self, arguments: &[String]) -> String {
        let target_path = find_flag_value(arguments, &["--target-path"])
            .or_else(|| self.environment.target_path.clone())
            .or_else(|| read_target_path_of(&self.root))
            .unwrap_or_else(|| DEFAULT_TARGET_PATH.to_string());
        self.root.join(target_path).display().to_string()
    }

    /// The runs of dbt for the modified nodes. A plan that reads state is refused when
    /// the state folder holds no `manifest.json`.
    pub fn compose_modified(
        &self,
        analysis: Option<&Analysis>,
        params: ModifiedCommandParams,
    ) -> Result<ModifiedCommandResult, DbtRunError> {
        let steps = s2_dbt::plan_modified_steps(
            convert_scope(params.scope),
            convert_mode(params.mode),
            convert_verb(params.verb),
            &params.selection,
            params.state_path.as_deref(),
        )
        .map_err(DbtRunError::Arguments)?;
        if let Some(path) = params.state_path.as_deref().filter(|path| !path.is_empty())
        {
            let reads_state = params.scope == ModifiedScope::Chain
                || params.mode != ModifiedStateMode::None;
            if reads_state && !self.root.join(path).join("manifest.json").is_file() {
                return Err(DbtRunError::NoState {
                    path: path.to_string(),
                });
            }
        }
        let settings = self.read_settings();
        let lines = steps
            .iter()
            .map(|step| {
                let arguments = step.compose(&settings, &params.build_args);
                ModifiedStepLine {
                    command: convert_kind(step.command),
                    title: step.command.title().to_string(),
                    command_line: s2_dbt::show_command_line("dbt", &arguments),
                    selection: step.write_selection(),
                    target_path: self.find_target_path(&arguments),
                    arguments,
                }
            })
            .collect();
        let project = analysis
            .map(|analysis| analysis.project.snapshot.project_name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| name_folder(&self.root));
        Ok(ModifiedCommandResult {
            steps: lines,
            project,
        })
    }

    /// Reads the run; the outcomes and problems of the models it includes are
    /// replaced.
    pub fn end_run(
        &mut self,
        analysis: Option<&Analysis>,
        params: DbtRunEndedParams,
    ) -> Result<EndedRun, DbtRunError> {
        let read_time = |text: &str| {
            DateTime::parse_from_rfc3339(text)
                .map(|time| time.with_timezone(&Local).fixed_offset())
                .map_err(|reason| DbtRunError::NotATime {
                    text: text.to_string(),
                    reason,
                })
        };
        let end = RunEnd {
            started: read_time(&params.started)?,
            ended: read_time(&params.ended)?,
            exit_code: params.exit_code,
        };
        let command = convert_command(params.command);
        let locator = AnalysisLocator { analysis };
        let run = s2_dbt::read_run(
            Path::new(&params.target_path),
            &self.root,
            &end,
            Some(command.verb()),
            &locator,
        );
        let included: BTreeSet<&str> = run
            .models
            .iter()
            .map(|model| model.unique_id.as_str())
            .collect();
        let mut touched: BTreeSet<String> = BTreeSet::new();
        self.problems.retain(|kept| {
            let stays = !included.contains(kept.model.as_str());
            if !stays {
                touched.insert(kept.uri.clone());
            }
            stays
        });
        for model in &run.models {
            let Some(uri) = self.find_model_uri(analysis, model) else {
                continue;
            };
            let Some(file) = path_from_uri(&uri).and_then(|path| {
                Some(path.strip_prefix(&self.root).ok()?.to_path_buf())
            }) else {
                continue;
            };
            let kept = KeptOutcome {
                file: file.display().to_string(),
                outcome: model.clone(),
                ended: run.ended,
                since: Since::Unchanged,
            };
            self.outcomes.insert(uri, kept);
        }
        for problem in &run.problems {
            let kept = self.keep_problem(problem);
            touched.insert(kept.uri.clone());
            self.problems.push(kept);
        }
        let entry = RunEntry::new(
            choose_run(command, params.refresh),
            params.model,
            params.selection,
            s2_dbt::write_run_summary(&run),
            run.ended,
        );
        let runs = s2_dbt::keep_run(s2_dbt::read_runs(&self.runs_path), entry);
        let unkept: Vec<String> = [
            s2_dbt::write_runs(&self.runs_path, &runs)
                .err()
                .map(|error| {
                    format!("cannot write {}: {error}", self.runs_path.display())
                }),
            self.write_outcomes().err().map(|error| {
                format!("cannot write {}: {error}", self.outcomes_path.display())
            }),
        ]
        .into_iter()
        .flatten()
        .collect();
        let message = s2_dbt::write_end_message(&run);
        let ended = DbtRunEnded {
            severity: match message.as_ref().map(|message| message.severity) {
                Some(EndSeverity::Warning) => DbtMessageSeverity::Warning,
                _ => DbtMessageSeverity::Error,
            },
            show_runs: message.as_ref().is_some_and(|message| message.show_runs),
            message: message.map(|message| message.text),
        };
        Ok(EndedRun {
            ended,
            touched,
            unkept,
        })
    }

    fn find_model_uri(
        &self,
        analysis: Option<&Analysis>,
        model: &ModelOutcome,
    ) -> Option<String> {
        if let Some(file) = &model.file {
            return Some(uri_from_path(&self.root.join(file)));
        }
        let analysis = analysis?;
        let node = analysis.find_node_named(&model.unique_id)?;
        Some(analysis.node_location(&node)?.uri)
    }

    /// The lens of the file says `changed since`, and its problems go; `true` when
    /// anything changed.
    pub fn mark_saved(&mut self, uri: &str) -> bool {
        if self.problems.is_empty() && self.outcomes.is_empty() {
            return false;
        }
        let uri = self.normalize_uri(uri);
        let had_problems = self.problems.iter().any(|kept| kept.uri == uri);
        self.problems.retain(|kept| kept.uri != uri);
        let outcome = self.outcomes.get_mut(&uri);
        let marked = outcome.is_some_and(|kept| {
            let fresh = kept.since == Since::Unchanged;
            kept.since = Since::Changed;
            fresh
        });
        had_problems || marked
    }

    /// The URI as the problems and outcomes are kept under.
    fn normalize_uri(&self, uri: &str) -> String {
        path_from_uri(uri)
            .and_then(|path| path.canonicalize().ok())
            .map(|path| uri_from_path(&path))
            .unwrap_or_else(|| uri.to_string())
    }

    pub fn problems_of(&self, uri: &str) -> Vec<Diagnostic> {
        let uri = self.normalize_uri(uri);
        self.problems
            .iter()
            .filter(|kept| kept.uri == uri)
            .map(|kept| kept.diagnostic.clone())
            .collect()
    }

    /// `Build`, and the outcome of the last run that included the model.
    pub fn prepare_lenses(&self, uri: &str) -> Vec<CodeLens> {
        let lens = |title: String, name: &str, arguments| CodeLens {
            range: Range::new(Position::new(0, 0), Position::new(0, 0)),
            command: Some(Command {
                title,
                command: name.to_string(),
                arguments,
            }),
            data: None,
        };
        let build = lens(
            "Build".to_string(),
            command::BUILD_MODEL,
            Some(vec![serde_json::Value::String(uri.to_string())]),
        );
        let outcome = self
            .outcome_text(uri)
            .map(|title| lens(title, command::SHOW_RUNS, None));
        std::iter::once(build).chain(outcome).collect()
    }

    /// What the lens of the file says about the last run that included the model; the
    /// rows of the Modified tab take their text from here too, so that they cannot
    /// differ from the lens.
    pub fn outcome_text(&self, uri: &str) -> Option<String> {
        self.outcomes
            .get(&self.normalize_uri(uri))
            .map(|kept| s2_dbt::write_lens(&kept.outcome, &kept.ended, kept.since))
    }

    pub fn list_runs(&self) -> DbtRuns {
        let runs = s2_dbt::read_runs(&self.runs_path)
            .into_iter()
            .map(|entry| DbtRunRow {
                command: convert_kind(entry.command),
                refresh: match entry.refresh {
                    Refresh::Normal => DbtRefresh::Normal,
                    Refresh::Full => DbtRefresh::Full,
                },
                label: entry.label(),
                description: entry.description(),
                detail: entry.command_line,
                model: entry.model,
            })
            .collect();
        DbtRuns { runs }
    }
}

/// The `target-path:` of `dbt_project.yml`, when it is a plain text on a line of its own at
/// the top (a value that holds Jinja is read by dbt only).
fn read_target_path_of(root: &Path) -> Option<String> {
    let text = crate::paths::read_project_text(root, Path::new("dbt_project.yml"))?;
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("target-path:"))?;
    let value = line.split(" #").next().unwrap_or_default().trim();
    let value = value.trim_matches(['"', '\'']);
    (!value.is_empty() && !value.contains("{{")).then(|| value.to_string())
}

/// The model's name in the project; its file's when the project has not read a new file
/// in a folder of models yet. A seed or snapshot goes by its own name.
fn name_model_of(
    analysis: Option<&Analysis>,
    uri: &str,
) -> Result<String, DbtRunError> {
    let path = path_from_uri(uri).ok_or_else(|| DbtRunError::NotAFile {
        uri: uri.to_string(),
    })?;
    let stem = || {
        path.file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .ok_or(DbtRunError::NotAModel)
    };
    let Some(analysis) = analysis else {
        // Still reading the project: only a file that can be a model has its stem for a name.
        let is_sql = path.extension().is_some_and(|extension| extension == "sql");
        return if is_sql {
            stem()
        } else {
            Err(DbtRunError::NotAModel)
        };
    };
    let node = analysis
        .node_of_any_file(&path)
        .and_then(|node| analysis.find_project_node(&node));
    match node {
        Some(found) if found.kind != NodeKind::Source => Ok(found.name.clone()),
        Some(_) => Err(DbtRunError::NotAModel),
        None if is_in_model_folder(analysis, &path) => stem(),
        None => Err(DbtRunError::NotAModel),
    }
}

/// A `.sql` file under the project's folders of models.
fn is_in_model_folder(analysis: &Analysis, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(&analysis.root) else {
        return false;
    };
    let folders = match analysis.project_folders() {
        Some(folders) => folders.models.clone(),
        None => vec![PathBuf::from("models")],
    };
    path.extension().is_some_and(|extension| extension == "sql")
        && folders.iter().any(|folder| {
            let folder = folder.strip_prefix(&analysis.root).unwrap_or(folder);
            !folder.as_os_str().is_empty() && relative.starts_with(folder)
        })
}

fn name_folder(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// The value of the last of `flags` in the arguments, given apart, with `=`, or right
/// after a short flag.
fn find_flag_value(arguments: &[String], flags: &[&str]) -> Option<String> {
    let mut found = None;
    for (index, argument) in arguments.iter().enumerate() {
        for flag in flags {
            if argument == flag {
                found = arguments.get(index + 1).cloned();
            } else if let Some(value) = argument.strip_prefix(&format!("{flag}=")) {
                found = Some(value.to_string());
            } else if !flag.starts_with("--")
                && let Some(value) = argument
                    .strip_prefix(flag)
                    .filter(|value| !value.is_empty())
            {
                found = Some(value.to_string());
            }
        }
    }
    found
}

fn convert_command(kind: DbtCommandKind) -> DbtCommand {
    match kind {
        DbtCommandKind::BuildModel => DbtCommand::BuildModel,
        DbtCommandKind::BuildWithUpstream => DbtCommand::BuildWithUpstream,
        DbtCommandKind::BuildWithDownstream => DbtCommand::BuildWithDownstream,
        DbtCommandKind::BuildWithBoth => DbtCommand::BuildWithBoth,
        DbtCommandKind::RunModel => DbtCommand::RunModel,
        DbtCommandKind::TestModel => DbtCommand::TestModel,
        DbtCommandKind::BuildProject => DbtCommand::BuildProject,
        DbtCommandKind::ModifiedBuild => DbtCommand::ModifiedBuild,
        DbtCommandKind::ModifiedRun => DbtCommand::ModifiedRun,
        DbtCommandKind::ModifiedTest => DbtCommand::ModifiedTest,
        DbtCommandKind::ModifiedSeed => DbtCommand::ModifiedSeed,
        DbtCommandKind::ModifiedSnapshot => DbtCommand::ModifiedSnapshot,
        DbtCommandKind::ModifiedCompile => DbtCommand::ModifiedCompile,
        DbtCommandKind::ModifiedClone => DbtCommand::ModifiedClone,
    }
}

/// The command with the refresh the editor asked for; normal when it asked for none.
fn choose_run(command: DbtCommand, refresh: Option<DbtRefresh>) -> RunChoice {
    let refresh = match refresh.unwrap_or_default() {
        DbtRefresh::Normal => Refresh::Normal,
        DbtRefresh::Full => Refresh::Full,
    };
    RunChoice { command, refresh }
}

fn convert_kind(command: DbtCommand) -> DbtCommandKind {
    match command {
        DbtCommand::BuildModel => DbtCommandKind::BuildModel,
        DbtCommand::BuildWithUpstream => DbtCommandKind::BuildWithUpstream,
        DbtCommand::BuildWithDownstream => DbtCommandKind::BuildWithDownstream,
        DbtCommand::BuildWithBoth => DbtCommandKind::BuildWithBoth,
        DbtCommand::RunModel => DbtCommandKind::RunModel,
        DbtCommand::TestModel => DbtCommandKind::TestModel,
        DbtCommand::BuildProject => DbtCommandKind::BuildProject,
        DbtCommand::ModifiedBuild => DbtCommandKind::ModifiedBuild,
        DbtCommand::ModifiedRun => DbtCommandKind::ModifiedRun,
        DbtCommand::ModifiedTest => DbtCommandKind::ModifiedTest,
        DbtCommand::ModifiedSeed => DbtCommandKind::ModifiedSeed,
        DbtCommand::ModifiedSnapshot => DbtCommandKind::ModifiedSnapshot,
        DbtCommand::ModifiedCompile => DbtCommandKind::ModifiedCompile,
        DbtCommand::ModifiedClone => DbtCommandKind::ModifiedClone,
    }
}

fn convert_scope(scope: ModifiedScope) -> s2_dbt::ModifiedScope {
    match scope {
        ModifiedScope::All => s2_dbt::ModifiedScope::All,
        ModifiedScope::One => s2_dbt::ModifiedScope::One,
        ModifiedScope::Chain => s2_dbt::ModifiedScope::Chain,
    }
}

fn convert_mode(mode: ModifiedStateMode) -> s2_dbt::StateMode {
    match mode {
        ModifiedStateMode::None => s2_dbt::StateMode::None,
        ModifiedStateMode::Defer => s2_dbt::StateMode::Defer,
        ModifiedStateMode::Clone => s2_dbt::StateMode::Clone,
    }
}

fn convert_verb(verb: ModifiedVerb) -> s2_dbt::ModifiedVerb {
    match verb {
        ModifiedVerb::Build => s2_dbt::ModifiedVerb::Build,
        ModifiedVerb::Run => s2_dbt::ModifiedVerb::Run,
        ModifiedVerb::Test => s2_dbt::ModifiedVerb::Test,
        ModifiedVerb::Seed => s2_dbt::ModifiedVerb::Seed,
        ModifiedVerb::Snapshot => s2_dbt::ModifiedVerb::Snapshot,
        ModifiedVerb::Compile => s2_dbt::ModifiedVerb::Compile,
    }
}

fn convert_problem(problem: &s2_dbt::Problem) -> Diagnostic {
    let position = |point: Point| Position::new(point.line, point.character);
    Diagnostic {
        range: Range::new(position(problem.place.start), position(problem.place.end)),
        severity: Some(match problem.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
        }),
        code: Some(NumberOrString::String(problem.code.as_str().to_string())),
        source: Some(SOURCE.to_string()),
        message: problem.message.clone(),
        ..Diagnostic::default()
    }
}

struct AnalysisLocator<'a> {
    analysis: Option<&'a Analysis>,
}

impl NameLocator for AnalysisLocator<'_> {
    fn locate_name(&self, model_file: &str, name: &str) -> Option<Place> {
        locate_name_in(self.analysis?, Path::new(model_file), name)
    }
}

/// The first place in the compiled SQL where `name` stands as a word, in the
/// template: the macro call when a macro wrote it.
pub fn locate_name_in(
    analysis: &Analysis,
    relative: &Path,
    name: &str,
) -> Option<Place> {
    let file = analysis.file_index_of_path(&analysis.root.join(relative))?;
    let render = file.renders.first()?;
    let tokens = s2_sql::locate_tokens(render.compiled.as_str())?;
    let location = tokens
        .iter()
        .filter(|located| {
            matches!(&located.token, Token::Word(word) if word.value.eq_ignore_ascii_case(name))
        })
        .find_map(|located| analysis.location_in_file(file, render, located.span))?;
    let point = |line, character| Point { line, character };
    Some(Place {
        start: point(location.range.start.line, location.range.start.character),
        end: point(location.range.end.line, location.range.end.character),
    })
}
