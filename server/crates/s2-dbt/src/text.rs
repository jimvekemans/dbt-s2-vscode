//! Every text the user reads about a run.

use chrono::{DateTime, FixedOffset};

use crate::outcome::{
    DbtRun, ModelOutcome, ModelState, Place, RunStop, SkipCause, TestCounts,
};

/// Whether the model's file was saved after the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    Unchanged,
    Changed,
}

/// The one message at the end of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndMessage {
    pub text: String,
    pub severity: EndSeverity,
    /// The message offers `Show Runs`.
    pub show_runs: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndSeverity {
    Error,
    Warning,
}

const NOT_FOUND: &str =
    "dbt not found. dbt S2 runs dbt from your PATH, or from dbtS2.dbt.path.";
const BEFORE_ANY_MODEL: &str =
    "dbt stopped before any model ran. Its terminal says why.";

/// One decimal; `under 0.1 s` below that; `1 min 4 s` from a minute on.
pub fn write_duration(seconds: f64) -> String {
    if seconds < 0.1 {
        return "under 0.1 s".to_string();
    }
    let tenths = (seconds * 10.0).round() / 10.0;
    if tenths < 60.0 {
        return format!("{tenths:.1} s");
    }
    let whole = seconds.round() as u64;
    format!("{} min {} s", whole / 60, whole % 60)
}

/// `HH:MM`, in the offset of `at`.
pub fn write_time_of_day(at: &DateTime<FixedOffset>) -> String {
    at.format("%H:%M").to_string()
}

/// The lens beside `Build`.
pub fn write_lens(
    model: &ModelOutcome,
    ended: &DateTime<FixedOffset>,
    since: Since,
) -> String {
    let tests = write_tests(&model.tests);
    let with_tests = |done: String| match &tests {
        Some(tests) => format!("{done}, {tests}"),
        None => done,
    };
    let said = match &model.state {
        ModelState::Built { seconds } => {
            with_tests(format!("built in {}", write_duration(*seconds)))
        }
        ModelState::BuiltWithWarning => with_tests("built with a warning".to_string()),
        ModelState::Reused => with_tests("not rebuilt: nothing changed".to_string()),
        ModelState::Failed { seconds } if *seconds >= 0.1 => {
            format!("failed after {}", write_duration(*seconds))
        }
        ModelState::Failed { .. } => "failed".to_string(),
        ModelState::Skipped(SkipCause::ModelFailed(name)) => {
            format!("skipped: {name} failed")
        }
        ModelState::Skipped(SkipCause::TestFailed(name)) => {
            format!("skipped: a test of {name} failed")
        }
        ModelState::Skipped(SkipCause::Unknown) => "skipped".to_string(),
        ModelState::Tested => tests.unwrap_or_default(),
    };
    let time = write_time_of_day(ended);
    match since {
        Since::Unchanged => format!("{said} · {time}"),
        Since::Changed => format!("{said} · {time} · changed since"),
    }
}

fn count_of(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        _ => format!("{count} {many}"),
    }
}

/// `3 tests passed`, `1 of 2 tests failed`, `1 of 3 tests passed, 1 failed, 1 warned`;
/// `None` when no test ran.
fn write_tests(tests: &TestCounts) -> Option<String> {
    let total = tests.total();
    let all = count_of(total, "test", "tests");
    let of = |count: usize| match count == total {
        true => all.clone(),
        false => format!("{count} of {all}"),
    };
    let text = match (tests.passed, tests.failed, tests.warned) {
        (0, 0, 0) => return None,
        (_, 0, 0) => format!("{all} passed"),
        (_, failed, 0) => format!("{} failed", of(failed)),
        (_, 0, warned) => format!("{} warned", of(warned)),
        (0, failed, warned) => format!("{} failed, {warned} warned", of(failed)),
        (passed, failed, warned) => {
            format!("{} passed, {failed} failed, {warned} warned", of(passed))
        }
    };
    Some(text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Noun {
    Model,
    Test,
}

/// What went wrong in a finished run, in the order it is told.
fn gather_counts(run: &DbtRun) -> Vec<(usize, Noun, &'static str)> {
    let models = |wanted: fn(&ModelState) -> bool| {
        run.models
            .iter()
            .filter(|model| wanted(&model.state))
            .count()
    };
    let tests = |count: fn(&TestCounts) -> usize| {
        run.models
            .iter()
            .map(|model| count(&model.tests))
            .sum::<usize>()
    };
    [
        (
            models(|state| matches!(state, ModelState::Failed { .. })),
            Noun::Model,
            "failed",
        ),
        (tests(|counts| counts.failed), Noun::Test, "failed"),
        (tests(|counts| counts.warned), Noun::Test, "warned"),
        (
            models(|state| matches!(state, ModelState::Skipped(_))),
            Noun::Model,
            "skipped",
        ),
    ]
    .into_iter()
    .filter(|(count, _, _)| *count > 0)
    .collect()
}

/// A noun where it changes; none at the start when `bare_models`.
fn write_counts(counts: &[(usize, Noun, &str)], bare_models: bool) -> String {
    let mut previous = match bare_models {
        true => Some(Noun::Model),
        false => None,
    };
    let mut parts = Vec::new();
    for (count, noun, said) in counts {
        let part = match previous == Some(*noun) {
            true => format!("{count} {said}"),
            false => match noun {
                Noun::Model => {
                    format!("{} {said}", count_of(*count, "model", "models"))
                }
                Noun::Test => format!("{} {said}", count_of(*count, "test", "tests")),
            },
        };
        parts.push(part);
        previous = Some(*noun);
    }
    parts.join(", ")
}

fn name_command(run: &DbtRun) -> String {
    match &run.verb {
        Some(verb) => format!("dbt {verb}"),
        None => "dbt".to_string(),
    }
}

fn only_tests_ran(run: &DbtRun) -> bool {
    run.models
        .iter()
        .all(|model| model.state == ModelState::Tested)
}

fn sum_tests(run: &DbtRun) -> TestCounts {
    run.models
        .iter()
        .fold(TestCounts::default(), |sum, model| TestCounts {
            passed: sum.passed + model.tests.passed,
            failed: sum.failed + model.tests.failed,
            warned: sum.warned + model.tests.warned,
        })
}

/// `None` when every model built and every test passed.
pub fn write_end_message(run: &DbtRun) -> Option<EndMessage> {
    let plain = |text: String, severity| EndMessage {
        text,
        severity,
        show_runs: false,
    };
    match &run.stop {
        RunStop::NotFound => Some(plain(NOT_FOUND.to_string(), EndSeverity::Error)),
        RunStop::BeforeAnyModel => {
            Some(plain(BEFORE_ANY_MODEL.to_string(), EndSeverity::Error))
        }
        RunStop::NothingToDo => {
            let why = match run.verb.as_deref() {
                Some("test") => "This model has no tests.",
                _ => "No model was selected.",
            };
            let text = format!("{}: nothing to do. {why}", name_command(run));
            Some(plain(text, EndSeverity::Warning))
        }
        RunStop::Cancelled { after } => {
            let finished = run
                .models
                .iter()
                .filter(|model| !matches!(model.state, ModelState::Skipped(_)))
                .count();
            let finished = match finished {
                0 => "No model finished.".to_string(),
                count => format!("{} finished.", count_of(count, "model", "models")),
            };
            let text = format!(
                "{} was stopped after {}. {finished}",
                name_command(run),
                write_duration(after.as_secs_f64())
            );
            Some(plain(text, EndSeverity::Warning))
        }
        RunStop::Finished => {
            let counts = gather_counts(run);
            if counts.is_empty() {
                return None;
            }
            let failed = counts.iter().any(|(_, _, said)| *said != "warned");
            Some(EndMessage {
                text: format!(
                    "{}: {}. See Problems.",
                    name_command(run),
                    write_counts(&counts, false)
                ),
                severity: match failed {
                    true => EndSeverity::Error,
                    false => EndSeverity::Warning,
                },
                show_runs: true,
            })
        }
    }
}

/// The outcome of a row of Show Runs, without its time.
pub fn write_run_summary(run: &DbtRun) -> String {
    match &run.stop {
        RunStop::NotFound => "dbt not found".to_string(),
        RunStop::BeforeAnyModel => "stopped before any model ran".to_string(),
        RunStop::NothingToDo => "nothing to do".to_string(),
        RunStop::Cancelled { after } => {
            format!("stopped after {}", write_duration(after.as_secs_f64()))
        }
        RunStop::Finished if only_tests_ran(run) => {
            write_tests(&sum_tests(run)).unwrap_or_else(|| "no test ran".to_string())
        }
        RunStop::Finished => {
            let counts = gather_counts(run);
            match counts.is_empty() {
                true => "built".to_string(),
                false => write_counts(&counts, true),
            }
        }
    }
}

/// `line:column-line:column`, from 1.
pub fn write_place(place: &Place) -> String {
    format!(
        "{}:{}-{}:{}",
        place.start.line + 1,
        place.start.character + 1,
        place.end.line + 1,
        place.end.character + 1
    )
}

pub fn write_build_project_question(project: &str, target: Option<&str>) -> String {
    match target {
        Some(target) => format!("Build every model of {project} with target {target}?"),
        None => format!("Build every model of {project}?"),
    }
}
