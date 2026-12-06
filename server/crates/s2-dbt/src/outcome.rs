//! What a run did to each model, read from its target folder.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};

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
    /// No results file written after the start, or one without results.
    BeforeAnyModel,
    /// Exit 127.
    NotFound,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelOutcome {
    pub unique_id: String,
    pub name: String,
    /// Project-relative; `None` when neither the manifest nor dbt's message names it.
    pub file: Option<String>,
    pub state: ModelState,
    pub tests: TestCounts,
}

#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipCause {
    ModelFailed(String),
    TestFailed(String),
    Unknown,
}

/// Of the tests attached to a model that ran; skipped tests are not counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    let _ = (target_dir, project_dir, locator);
    DbtRun {
        verb: verb.map(str::to_string),
        stop: RunStop::BeforeAnyModel,
        ended: end.ended,
        models: Vec::new(),
        problems: Vec::new(),
    }
}
