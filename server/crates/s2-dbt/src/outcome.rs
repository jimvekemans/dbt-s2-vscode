//! What a run did to each model, read from its target folder.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

use crate::files::{
    ManifestFile, ManifestNode, NodeResult, ResultsFile, read_manifest, read_results,
};
use crate::message::{reduce_model_error, reduce_test_message};
use crate::yaml_place::{find_test_place, find_unit_test_place};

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
    let results = read_results(target_dir)
        .filter(|results| is_written_during(results, end) && is_of_verb(results, verb));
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
        statuses: index_statuses(&node_results),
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

/// How long after the run's end a results file may say it was written: the run's end is
/// taken when the editor hears of dbt's exit, so a file is never later; this covers a clock
/// that was set back, and the file's own rounding.
const END_MARGIN: chrono::TimeDelta = chrono::TimeDelta::seconds(2);

/// Written between the start and the end of the run.
fn is_written_during(results: &ResultsFile, end: &RunEnd) -> bool {
    DateTime::parse_from_rfc3339(&results.metadata.generated_at).is_ok_and(|written| {
        written >= end.started && written <= end.ended + END_MARGIN
    })
}

/// Written by the command that was started; any file will do when it is not known.
fn is_of_verb(results: &ResultsFile, verb: Option<&str>) -> bool {
    let Some(verb) = verb else {
        return true;
    };
    let said = results
        .args
        .as_ref()
        .and_then(|args| args.which.as_deref().or(args.command.as_deref()));
    said == Some(verb)
}

const SUCCEEDED: i32 = 0;
const NOT_FOUND: i32 = 127;
const CANCELLED: i32 = 130;

struct RunFacts<'a> {
    verb: Option<&'a str>,
    manifest: &'a ManifestFile,
    results: &'a [NodeResult],
    /// By unique id; the first result of an id.
    statuses: HashMap<&'a str, &'a str>,
    project_dir: &'a Path,
    locator: &'a dyn NameLocator,
}

fn index_statuses(results: &[NodeResult]) -> HashMap<&str, &str> {
    let mut statuses = HashMap::new();
    for result in results {
        statuses
            .entry(result.unique_id.as_str())
            .or_insert(result.status.as_str());
    }
    statuses
}

/// The nearest failure upstream of a model, and how many steps away it is.
#[derive(Clone)]
struct Reach {
    cause: SkipCause,
    steps: usize,
}

fn is_test(unique_id: &str) -> bool {
    unique_id.starts_with("test.") || unique_id.starts_with("unit_test.")
}

/// Where a problem goes when its node is not in the manifest.
const PROJECT_FILE: &str = "dbt_project.yml";

/// The last part of `model.package.name`; for a test, the one before the hash that ends a
/// generic test's id: `test.shop.not_null_orders_id.81cfe2fe64`.
fn name_from_id(unique_id: &str) -> String {
    let mut parts: Vec<&str> = unique_id.split('.').collect();
    let hashed = |last: &str| {
        last.len() == 10 && last.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    if unique_id.starts_with("test.")
        && parts.len() > 3
        && parts.last().is_some_and(|last| hashed(last))
    {
        parts.pop();
    }
    parts.last().copied().unwrap_or(unique_id).to_string()
}

impl<'a> RunFacts<'a> {
    fn node(&self, unique_id: &str) -> Option<&'a ManifestNode> {
        self.manifest
            .nodes
            .get(unique_id)
            .or_else(|| self.manifest.unit_tests.get(unique_id))
    }

    fn name_of(&self, unique_id: &str) -> String {
        self.node(unique_id)
            .map(|node| node.name.clone())
            .unwrap_or_else(|| name_from_id(unique_id))
    }

    /// The model a test belongs to.
    fn attached_model(&self, test: &str) -> Option<String> {
        let node = self.node(test)?;
        let tested = node
            .attached_node
            .as_ref()
            .or(node.tested_node_unique_id.as_ref());
        tested.cloned().or_else(|| {
            node.parents()
                .iter()
                .find(|parent| parent.starts_with("model."))
                .cloned()
        })
    }

    /// The model a test is counted under: itself when the manifest does not know it.
    fn find_counting_model(&self, test: &str) -> Option<String> {
        match self.node(test) {
            Some(_) => self.attached_model(test),
            None => Some(test.to_string()),
        }
    }

    fn status_of(&self, unique_id: &str) -> Option<&str> {
        self.statuses.get(unique_id).copied()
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
        let mut listed: HashSet<String> = HashSet::new();
        let mut reached: HashMap<&str, Option<Reach>> = HashMap::new();
        let mut states: BTreeMap<String, ModelState> = BTreeMap::new();
        let mut tests: BTreeMap<String, TestCounts> = BTreeMap::new();
        let mut files: BTreeMap<String, String> = BTreeMap::new();
        let failed_tests = self.models_with_failed_tests();
        for result in self.results {
            let id = &result.unique_id;
            if is_test(id) {
                let Some(model) = self.find_counting_model(id) else {
                    continue;
                };
                let counts = tests.entry(model.clone()).or_default();
                match result.status.as_str() {
                    "pass" => counts.passed += 1,
                    "warn" => counts.warned += 1,
                    "fail" | "error" => counts.failed += 1,
                    _ => continue,
                }
                if listed.insert(model.clone()) {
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
                "skipped" => ModelState::Skipped(self.find_skip_cause(
                    id,
                    &failed_tests,
                    &mut reached,
                )),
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
            if listed.insert(id.clone()) {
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
        model: &'a str,
        failed_tests: &BTreeSet<String>,
        reached: &mut HashMap<&'a str, Option<Reach>>,
    ) -> SkipCause {
        self.reach_failure(model, failed_tests, reached)
            .map_or(SkipCause::Unknown, |reach| reach.cause)
    }

    /// What `model` is first stopped by upstream, found once for every model on the way:
    /// the nearest failure, the earlier parent first among equals.
    fn reach_failure(
        &self,
        model: &'a str,
        failed_tests: &BTreeSet<String>,
        reached: &mut HashMap<&'a str, Option<Reach>>,
    ) -> Option<Reach> {
        let failure = |id: &str| match self.status_of(id) {
            Some("error" | "fail") => Some(SkipCause::ModelFailed(self.name_of(id))),
            _ if failed_tests.contains(id) => {
                Some(SkipCause::TestFailed(self.name_of(id)))
            }
            _ => None,
        };
        let mut stack = vec![model];
        let mut open: HashSet<&str> = HashSet::new();
        while let Some(&current) = stack.last() {
            if reached.contains_key(current) {
                stack.pop();
                continue;
            }
            let parents = self.node(current).map_or(&[][..], ManifestNode::parents);
            let waiting: Vec<&'a str> = parents
                .iter()
                .map(String::as_str)
                .filter(|parent| {
                    !reached.contains_key(parent)
                        && !open.contains(parent)
                        && failure(parent).is_none()
                })
                .collect();
            if !waiting.is_empty() {
                open.insert(current);
                stack.extend(waiting);
                continue;
            }
            let nearest = parents
                .iter()
                .filter_map(|parent| match failure(parent) {
                    Some(cause) => Some(Reach { cause, steps: 1 }),
                    None => reached.get(parent.as_str())?.as_ref().map(|found| Reach {
                        cause: found.cause.clone(),
                        steps: found.steps + 1,
                    }),
                })
                .min_by_key(|reach| reach.steps);
            reached.insert(current, nearest);
            open.remove(current);
            stack.pop();
        }
        reached.get(model)?.clone()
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
        let reduced =
            reduce_test_message(result.message.as_deref().unwrap_or_default());
        let Some(node) = self.node(&result.unique_id) else {
            return Some(Problem {
                model: result.unique_id.clone(),
                file: PROJECT_FILE.to_string(),
                place: Place::at(0, 0),
                severity,
                code: ProblemCode::TestFailed,
                message: format!(
                    "{} {said}: {reduced}",
                    self.name_of(&result.unique_id)
                ),
            });
        };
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
        let place = match result.unique_id.starts_with("unit_test.") {
            true => find_unit_test_place(&yaml, &node.name),
            false => find_test_place(
                &yaml,
                &self.name_of(&model),
                node.column_name.as_deref(),
                &written,
            ),
        };
        let subject = match &node.column_name {
            Some(column) => format!("{test_name} on {column}"),
            None => test_name,
        };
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
