//! The last runs of a project, kept in its cache folder.

use std::path::Path;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

use crate::command::{DbtCommand, Refresh, RunChoice, quote_shown};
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
    /// The command and its selection, from [`write_kept_command_line`]; the settings and
    /// arguments it ran with are not kept.
    pub command_line: String,
    /// What a run of the modified nodes selected, as [`crate::ModifiedStep::write_selection`]
    /// gave it, without the state flags (`--state`, `--defer`): they name a folder of the
    /// user's, and are not kept. None for the commands of one model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
    /// A full refresh, which Run Again repeats; absent from the file for a normal run.
    #[serde(default, skip_serializing_if = "Refresh::is_normal")]
    pub refresh: Refresh,
    /// From [`crate::write_run_summary`].
    pub summary: String,
    pub ended: DateTime<FixedOffset>,
}

/// `dbt build --select +stg_orders`, or `dbt build` for the whole project; with
/// `--full-refresh` after it for a full refresh.
pub fn write_kept_command_line(
    choice: impl Into<RunChoice>,
    model: Option<&str>,
) -> String {
    let RunChoice { command, refresh } = choice.into();
    let verb = command.verb();
    let line = match model.and_then(|model| command.selection(model)) {
        Some(selection) => format!("dbt {verb} --select {}", quote_shown(&selection)),
        None => format!("dbt {verb}"),
    };
    match refresh {
        Refresh::Normal => line,
        Refresh::Full => format!("{line} --full-refresh"),
    }
}

/// `dbt build --select a b c`, or `dbt clone --select +a --exclude a`.
pub fn write_modified_command_line(command: DbtCommand, selection: &str) -> String {
    format!("dbt {} --select {selection}", command.verb())
}

impl RunEntry {
    pub fn new(
        choice: impl Into<RunChoice>,
        model: Option<String>,
        selection: Option<String>,
        summary: String,
        ended: DateTime<FixedOffset>,
    ) -> RunEntry {
        let choice = choice.into();
        RunEntry {
            command: choice.command,
            command_line: write_entry_command_line(
                choice,
                model.as_deref(),
                &selection,
            ),
            model,
            selection,
            refresh: choice.refresh,
            summary,
            ended,
        }
    }

    pub fn choice(&self) -> RunChoice {
        RunChoice {
            command: self.command,
            refresh: self.refresh,
        }
    }

    /// `Build Model stg_orders`, `Build Model stg_orders (full refresh)`.
    pub fn label(&self) -> String {
        self.choice().write_title(self.model.as_deref())
    }

    /// `1 failed, 1 skipped · 14:05`.
    pub fn description(&self) -> String {
        format!("{} · {}", self.summary, write_time_of_day(&self.ended))
    }
}

fn write_entry_command_line(
    choice: RunChoice,
    model: Option<&str>,
    selection: &Option<String>,
) -> String {
    match selection {
        Some(selection) => write_modified_command_line(choice.command, selection),
        None => write_kept_command_line(choice, model),
    }
}

/// Newest first; empty when there is no list yet or it cannot be read. The command line
/// of an entry is made again from its command, model and selection: an older list kept
/// the whole line, and none had a selection.
pub fn read_runs(path: &Path) -> Vec<RunEntry> {
    let runs: Vec<RunEntry> = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    runs.into_iter()
        .map(|run| RunEntry {
            command_line: write_entry_command_line(
                run.choice(),
                run.model.as_deref(),
                &run.selection,
            ),
            ..run
        })
        .collect()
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
