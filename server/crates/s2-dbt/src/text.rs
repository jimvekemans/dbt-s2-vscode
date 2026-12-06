//! Every text the user reads about a run.

use chrono::{DateTime, FixedOffset};

use crate::outcome::{DbtRun, ModelOutcome, Place};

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

/// One decimal; `under 0.1 s` below that; `1 min 4 s` from a minute on.
pub fn write_duration(seconds: f64) -> String {
    let _ = seconds;
    String::new()
}

/// Local `HH:MM`, in the offset of `at`.
pub fn write_time_of_day(at: &DateTime<FixedOffset>) -> String {
    let _ = at;
    String::new()
}

/// The lens beside `Build`.
pub fn write_lens(
    model: &ModelOutcome,
    ended: &DateTime<FixedOffset>,
    since: Since,
) -> String {
    let _ = (model, ended, since);
    String::new()
}

/// `None` when every model built and every test passed.
pub fn write_end_message(run: &DbtRun) -> Option<EndMessage> {
    let _ = run;
    None
}

/// The outcome of a row of Show Runs, without its time.
pub fn write_run_summary(run: &DbtRun) -> String {
    let _ = run;
    String::new()
}

/// `line:column-line:column`, from 1.
pub fn write_place(place: &Place) -> String {
    let _ = place;
    String::new()
}

pub fn write_build_project_question(project: &str, target: Option<&str>) -> String {
    let _ = (project, target);
    String::new()
}
