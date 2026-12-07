//! The last runs of a project, kept in its cache folder.

use std::path::Path;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

use crate::command::DbtCommand;
use crate::outcome::{ModelOutcome, Problem};
use crate::text::write_time_of_day;

pub const KEPT_RUNS: usize = 20;

/// The list's file in the project's cache folder.
pub const RUNS_FILE: &str = "dbt-runs.json";

/// The last outcome of each model, beside the list.
pub const OUTCOMES_FILE: &str = "dbt-outcomes.json";

/// What the last run that included a model left on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptModel {
    /// The model's file, project-relative.
    pub file: String,
    pub outcome: ModelOutcome,
    pub ended: DateTime<FixedOffset>,
    pub problems: Vec<Problem>,
}

/// Empty when there is none yet or it cannot be read.
pub fn read_outcomes(path: &Path) -> Vec<KeptModel> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn write_outcomes(path: &Path, models: &[KeptModel]) -> std::io::Result<()> {
    write_whole(
        path,
        &serde_json::to_string(models).map_err(std::io::Error::other)?,
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEntry {
    pub command: DbtCommand,
    #[serde(default)]
    pub model: Option<String>,
    /// As shown.
    pub command_line: String,
    /// From [`crate::write_run_summary`].
    pub summary: String,
    pub ended: DateTime<FixedOffset>,
}

impl RunEntry {
    /// `Build Model stg_orders`.
    pub fn label(&self) -> String {
        match &self.model {
            Some(model) => format!("{} {model}", self.command.title()),
            None => self.command.title().to_string(),
        }
    }

    /// `1 failed, 1 skipped · 14:05`.
    pub fn description(&self) -> String {
        format!("{} · {}", self.summary, write_time_of_day(&self.ended))
    }
}

/// Newest first; empty when there is no list yet or it cannot be read.
pub fn read_runs(path: &Path) -> Vec<RunEntry> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// `runs` with `entry` first, at most [`KEPT_RUNS`].
pub fn keep_run(runs: Vec<RunEntry>, entry: RunEntry) -> Vec<RunEntry> {
    std::iter::once(entry).chain(runs).take(KEPT_RUNS).collect()
}

pub fn write_runs(path: &Path, runs: &[RunEntry]) -> std::io::Result<()> {
    write_whole(
        path,
        &serde_json::to_string_pretty(runs).map_err(std::io::Error::other)?,
    )
}

/// Written to a file beside it, then moved over it.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let fresh = path.with_extension("json.new");
    std::fs::write(&fresh, text)?;
    std::fs::rename(&fresh, path)
}

/// One line per run: the label, then the description from the 42nd column.
pub fn write_runs_rows(runs: &[RunEntry]) -> String {
    runs.iter()
        .map(|run| format!("{:<40} {}\n", run.label(), run.description()))
        .collect()
}
