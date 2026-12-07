//! What a run did to each model, read from its target folder.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

use crate::files::{
    ManifestFile, ManifestNode, NodeResult, read_manifest, read_results,
};
use crate::message::{reduce_model_error, reduce_test_message};
use crate::yaml_place::find_test_place;

/// When a run started and ended, and how dbt exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnd {
    pub started: DateTime<FixedOffset>,
    /// Its offset is the one the time of day is shown in.
    pub ended: DateTime<FixedOffset>,
    pub exit_code: i32,
}

impl RunEnd {
    pub fn took(&self) -> Duration {
        (self.ended - self.started).to_std().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DbtRun {
    /// dbt's subcommand: `build`, `run`, `test`; `None` when nothing says.
    pub verb: Option<String>,
    pub stop: RunStop,
    pub ended: DateTime<FixedOffset>,
    /// In the order dbt reported them.
    pub models: Vec<ModelOutcome>,
    pub problems: Vec<Problem>,
}

/// How the run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RunStop {
    /// Its results hold what each model did.
    Finished,
    /// Exit 130, after Ctrl+C or Terminate Task.
    Cancelled { after: Duration },
    /// No results file written after the start, or one without results and an
    /// exit that says dbt failed.
    BeforeAnyModel,
    /// Exit 0 and a results file without results: dbt selected nothing.
    NothingToDo,
    /// Exit 127.
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelOutcome {
    pub unique_id: String,
    pub name: String,
    /// Project-relative; `None` when neither the manifest nor dbt's message names it.
    pub file: Option<String>,
    pub state: ModelState,
    pub tests: TestCounts,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ModelState {
    Built {
        seconds: f64,
    },
    BuiltWithWarning,
    Reused,
    Failed {
        seconds: f64,
    },
    Skipped(SkipCause),
    /// Only its tests ran.
    Tested,
}

/// What failed before a skipped model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkipCause {
    ModelFailed(String),
    TestFailed(String),
    Unknown,
}

/// Of the tests attached to a model that ran; skipped tests are not counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCounts {
    pub passed: usize,
    pub failed: usize,
    pub warned: usize,
}

impl TestCounts {
    pub fn total(&self) -> usize {
        self.passed + self.failed + self.warned
    }
}

/// A problem to publish, with `dbt` as its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// The model it belongs to: a newer run that includes it takes it away.
    pub model: String,
    /// Project-relative.
    pub file: String,
    pub place: Place,
    pub severity: Severity,
    pub code: ProblemCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProblemCode {
    BuildFailed,
    TestFailed,
}

impl ProblemCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ProblemCode::BuildFailed => "build-failed",
            ProblemCode::TestFailed => "test-failed",
        }
    }
}

/// From 0; characters in UTF-16 units, as LSP counts them.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct Point {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub start: Point,
    pub end: Point,
}

impl Place {
    pub fn at(line: u32, character: u32) -> Place {
        let point = Point { line, character };
        Place {
            start: point,
            end: point,
        }
    }
}

/// Where a name the engine refused stands in a model's template: found by the
/// caller, who has the compiled SQL and its source map.
pub trait NameLocator {
    /// `model_file` is project-relative.
    fn locate_name(&self, model_file: &str, name: &str) -> Option<Place>;
}

/// Reads the run that `end` describes from `target_dir`; files of the project are
/// read from `project_dir` to place problems. `verb` is the command's, when known.
pub fn read_run(
    target_dir: &Path,
    project_dir: &Path,
    end: &RunEnd,
    verb: Option<&str>,
    locator: &dyn NameLocator,
) -> DbtRun {
    let results = read_results(target_dir).filter(|results| {
        DateTime::parse_from_rfc3339(&results.metadata.generated_at)
            .is_ok_and(|written| written >= end.started)
    });
    let verb = verb.map(str::to_string).or_else(|| {
        results
            .as_ref()
            .and_then(|results| results.args.as_ref()?.command.clone())
    });
    let wrote_no_results = results
        .as_ref()
        .is_some_and(|results| results.results.is_empty());
    let node_results: Vec<NodeResult> = match end.exit_code {
        NOT_FOUND => Vec::new(),
        _ => results.map(|results| results.results).unwrap_or_default(),
    };
    let stop = match end.exit_code {
        NOT_FOUND => RunStop::NotFound,
        CANCELLED => RunStop::Cancelled { after: end.took() },
        SUCCEEDED if wrote_no_results => RunStop::NothingToDo,
        _ if node_results.is_empty() => RunStop::BeforeAnyModel,
        _ => RunStop::Finished,
    };
    let manifest = read_manifest(target_dir);
    let run = RunFacts {
        verb: verb.as_deref(),
        manifest: &manifest,
        results: &node_results,
        project_dir,
        locator,
    };
    let models = run.gather_models();
    let problems = run.gather_problems();
    DbtRun {
        verb,
        stop,
        ended: end.ended,
        models,
        problems,
    }
}

const SUCCEEDED: i32 = 0;
const NOT_FOUND: i32 = 127;
const CANCELLED: i32 = 130;

struct RunFacts<'a> {
    verb: Option<&'a str>,
    manifest: &'a ManifestFile,
    results: &'a [NodeResult],
    project_dir: &'a Path,
    locator: &'a dyn NameLocator,
}

fn is_test(unique_id: &str) -> bool {
    unique_id.starts_with("test.") || unique_id.starts_with("unit_test.")
}

/// The last part of `model.package.name`.
fn name_from_id(unique_id: &str) -> String {
    unique_id
        .rsplit('.')
        .next()
        .unwrap_or(unique_id)
        .to_string()
}

impl RunFacts<'_> {
    fn node(&self, unique_id: &str) -> Option<&ManifestNode> {
        self.manifest.nodes.get(unique_id)
    }

    fn name_of(&self, unique_id: &str) -> String {
        self.node(unique_id)
            .map(|node| node.name.clone())
            .unwrap_or_else(|| name_from_id(unique_id))
    }

    /// The model a test belongs to.
    fn attached_model(&self, test: &str) -> Option<String> {
        let node = self.node(test)?;
        node.attached_node.clone().or_else(|| {
            node.parents()
                .iter()
                .find(|parent| parent.starts_with("model."))
                .cloned()
        })
    }

    fn status_of(&self, unique_id: &str) -> Option<&str> {
        self.results
            .iter()
            .find(|result| result.unique_id == unique_id)
            .map(|result| result.status.as_str())
    }

    /// Models whose tests failed in this run.
    fn models_with_failed_tests(&self) -> BTreeSet<String> {
        self.results
            .iter()
            .filter(|result| is_test(&result.unique_id))
            .filter(|result| matches!(result.status.as_str(), "fail" | "error"))
            .filter_map(|result| self.attached_model(&result.unique_id))
            .collect()
    }

    fn gather_models(&self) -> Vec<ModelOutcome> {
        let mut order: Vec<String> = Vec::new();
        let mut states: BTreeMap<String, ModelState> = BTreeMap::new();
        let mut tests: BTreeMap<String, TestCounts> = BTreeMap::new();
        let mut files: BTreeMap<String, String> = BTreeMap::new();
        let failed_tests = self.models_with_failed_tests();
        for result in self.results {
            let id = &result.unique_id;
            if is_test(id) {
                let Some(model) = self.attached_model(id) else {
                    continue;
                };
                let counts = tests.entry(model.clone()).or_default();
                match result.status.as_str() {
                    "pass" => counts.passed += 1,
                    "warn" => counts.warned += 1,
                    "fail" | "error" => counts.failed += 1,
                    _ => continue,
                }
                if !order.contains(&model) {
                    order.push(model);
                }
                continue;
            }
            let seconds = result.execution_time.unwrap_or_default();
            let state = match result.status.as_str() {
                "success" => ModelState::Built { seconds },
                "warn" => ModelState::BuiltWithWarning,
                "reused" => ModelState::Reused,
                "error" | "fail" => ModelState::Failed { seconds },
                "skipped" => {
                    ModelState::Skipped(self.find_skip_cause(id, &failed_tests))
                }
                _ => continue,
            };
            if matches!(state, ModelState::Failed { .. })
                && let Some((file, _, _)) = result
                    .message
                    .as_deref()
                    .and_then(|message| reduce_model_error(message).named_place)
            {
                files.insert(id.clone(), file);
            }
            states.insert(id.clone(), state);
            if !order.contains(id) {
                order.push(id.clone());
            }
        }
        order
            .into_iter()
            .map(|id| ModelOutcome {
                name: self.name_of(&id),
                file: self
                    .node(&id)
                    .and_then(|node| node.original_file_path.clone())
                    .or_else(|| files.get(&id).cloned()),
                state: states.get(&id).cloned().unwrap_or(ModelState::Tested),
                tests: tests.get(&id).copied().unwrap_or_default(),
                unique_id: id,
            })
            .collect()
    }

    /// The nearest step upstream that failed: a model, or a test of a model.
    fn find_skip_cause(
        &self,
        model: &str,
        failed_tests: &BTreeSet<String>,
    ) -> SkipCause {
        let mut queue: VecDeque<String> = self
            .node(model)
            .map(|node| node.parents().to_vec())
            .unwrap_or_default()
            .into();
        let mut seen = BTreeSet::new();
        while let Some(parent) = queue.pop_front() {
            if !seen.insert(parent.clone()) {
                continue;
            }
            if matches!(self.status_of(&parent), Some("error" | "fail")) {
                return SkipCause::ModelFailed(self.name_of(&parent));
            }
            if failed_tests.contains(&parent) {
                return SkipCause::TestFailed(self.name_of(&parent));
            }
            if let Some(node) = self.node(&parent) {
                queue.extend(node.parents().iter().cloned());
            }
        }
        SkipCause::Unknown
    }

    /// Errors first, then by file and place.
    fn gather_problems(&self) -> Vec<Problem> {
        let mut problems: Vec<Problem> = self
            .results
            .iter()
            .filter_map(|result| match is_test(&result.unique_id) {
                true => self.describe_test_problem(result),
                false => self.describe_model_problem(result),
            })
            .collect();
        problems.sort_by(|left, right| {
            let key = |problem: &Problem| {
                (
                    problem.severity == Severity::Warning,
                    problem.file.clone(),
                    problem.place.start,
                )
            };
            key(left).cmp(&key(right))
        });
        problems
    }

    fn describe_model_problem(&self, result: &NodeResult) -> Option<Problem> {
        if !matches!(result.status.as_str(), "error" | "fail") {
            return None;
        }
        let error = reduce_model_error(result.message.as_deref().unwrap_or_default());
        let manifest_file = self
            .node(&result.unique_id)
            .and_then(|node| node.original_file_path.clone());
        let (file, place) = match (&error.named_place, manifest_file) {
            (Some((file, line, column)), _) => (
                file.clone(),
                Place::at(line.saturating_sub(1), column.saturating_sub(1)),
            ),
            (None, Some(file)) => {
                let located = error
                    .refused_name
                    .as_deref()
                    .and_then(|name| self.locator.locate_name(&file, name));
                (file, located.unwrap_or(Place::at(0, 0)))
            }
            (None, None) => return None,
        };
        let command = match self.verb {
            Some(verb) => format!("dbt {verb}"),
            None => "dbt".to_string(),
        };
        Some(Problem {
            model: result.unique_id.clone(),
            file,
            place,
            severity: Severity::Error,
            code: ProblemCode::BuildFailed,
            message: format!("{command} failed here: {}", error.sentence),
        })
    }

    fn describe_test_problem(&self, result: &NodeResult) -> Option<Problem> {
        let (severity, said) = match result.status.as_str() {
            "fail" | "error" => (Severity::Error, "failed"),
            "warn" => (Severity::Warning, "warned"),
            _ => return None,
        };
        let node = self.node(&result.unique_id)?;
        let model = self.attached_model(&result.unique_id)?;
        let file = node.original_file_path.clone()?;
        let test_name = node
            .test_metadata
            .as_ref()
            .map(|metadata| metadata.name.clone())
            .unwrap_or_else(|| node.name.clone());
        let mut written = vec![test_name.clone()];
        if let Some(namespace) = node
            .test_metadata
            .as_ref()
            .and_then(|metadata| metadata.namespace.clone())
        {
            written.push(format!("{namespace}.{test_name}"));
        }
        let yaml =
            std::fs::read_to_string(self.project_dir.join(&file)).unwrap_or_default();
        let place = find_test_place(
            &yaml,
            &self.name_of(&model),
            node.column_name.as_deref(),
            &written,
        );
        let subject = match &node.column_name {
            Some(column) => format!("{test_name} on {column}"),
            None => test_name,
        };
        let reduced =
            reduce_test_message(result.message.as_deref().unwrap_or_default());
        Some(Problem {
            model,
            file,
            place,
            severity,
            code: ProblemCode::TestFailed,
            message: format!("{subject} {said}: {reduced}"),
        })
    }
}
