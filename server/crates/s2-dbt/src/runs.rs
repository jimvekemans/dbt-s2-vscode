//! The last runs of a project, kept in its cache folder.

use std::path::Path;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

use crate::command::DbtCommand;

pub const KEPT_RUNS: usize = 20;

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
        String::new()
    }

    /// `1 failed, 1 skipped · 14:05`.
    pub fn description(&self) -> String {
        String::new()
    }
}

/// Newest first; empty when there is no list yet or it cannot be read.
pub fn read_runs(path: &Path) -> Vec<RunEntry> {
    let _ = path;
    Vec::new()
}

/// `runs` with `entry` first, at most [`KEPT_RUNS`].
pub fn keep_run(runs: Vec<RunEntry>, entry: RunEntry) -> Vec<RunEntry> {
    let _ = entry;
    runs
}

pub fn write_runs(path: &Path, runs: &[RunEntry]) -> std::io::Result<()> {
    let _ = (path, runs);
    Ok(())
}

/// One line per run: the label, then the description from the 42nd column.
pub fn write_runs_rows(runs: &[RunEntry]) -> String {
    let _ = runs;
    String::new()
}
