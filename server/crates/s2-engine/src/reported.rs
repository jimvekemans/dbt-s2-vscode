//! Errors the fork reports on its tracing subscriber instead of returning them: a
//! template that does not parse, a properties file that is not valid YAML. The fork
//! drops the file and carries on, so these events are the only trace of the error.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use dbt_common::FsError;
use dbt_common::tracing::data_provider::DataProvider;
use dbt_common::tracing::fs_error_log::FsErrorLog;
use dbt_common::tracing::layer::TelemetryConsumer;
use dbt_tracing::{LogRecordInfo, SeverityNumber};

use s2_project::{LoadProblem, ProjectSnapshot};

/// An error the fork reported against a file, as it located it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportedError {
    /// Absolute, or relative to the project directory.
    pub file: PathBuf,
    /// 1-based; 0 when the fork gave none.
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// By trace id: each pass runs in a root span whose trace id is its invocation id.
static REPORTED: Mutex<Option<HashMap<u128, Vec<ReportedError>>>> = Mutex::new(None);

/// Collects every error event that names a file.
pub(crate) struct ReportedErrorCollector;

impl TelemetryConsumer for ReportedErrorCollector {
    fn is_span_enabled(&self, _span: &dbt_tracing::SpanStartInfo) -> bool {
        false
    }

    fn is_log_enabled(&self, log_record: &LogRecordInfo) -> bool {
        log_record.severity_number >= SeverityNumber::Error
    }

    fn on_log_record(&self, log_record: &LogRecordInfo, _: &mut DataProvider<'_>) {
        let Some(logged) = log_record.attributes.downcast_ref::<FsErrorLog>() else {
            return;
        };
        let errors = gather_located_errors(logged.get_fs_error());
        if errors.is_empty() {
            return;
        }
        let mut reported = REPORTED.lock().unwrap_or_else(PoisonError::into_inner);
        reported
            .get_or_insert_with(HashMap::new)
            .entry(log_record.trace_id)
            .or_default()
            .extend(errors);
    }
}

/// What the pass with this trace id reported; drops everything else reported so far.
pub(crate) fn take_reported_errors(trace_id: u128) -> Vec<ReportedError> {
    let mut reported = REPORTED.lock().unwrap_or_else(PoisonError::into_inner);
    reported
        .take()
        .and_then(|mut by_trace| by_trace.remove(&trace_id))
        .unwrap_or_default()
}

/// What a compile pass looked at again, so what it would have reported again.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Reparsed<'a> {
    Everything,
    /// An incremental compile: it does not parse again an unchanged file it dropped.
    ChangedFiles {
        now_loaded: &'a ProjectSnapshot,
    },
    /// A compile that failed: nothing it said about other files is known.
    Nothing,
}

/// The load problems in force, each with its file's modification time when reported.
#[derive(Debug, Default)]
pub(crate) struct ReportedProblems {
    stamped: Vec<(LoadProblem, Option<SystemTime>)>,
}

impl ReportedProblems {
    /// Earlier problems stay for unchanged files the pass did not look at again.
    pub fn update(
        &mut self,
        project_dir: &Path,
        fresh: Vec<ReportedError>,
        reparsed: Reparsed,
    ) -> Vec<LoadProblem> {
        let fresh: Vec<LoadProblem> = fresh
            .into_iter()
            .map(|reported| standardize_problem(project_dir, reported))
            .collect();
        let fresh_files: BTreeSet<&PathBuf> =
            fresh.iter().map(|problem| &problem.file).collect();
        let loaded_files: BTreeSet<&PathBuf> = match reparsed {
            Reparsed::ChangedFiles { now_loaded } => gather_node_files(now_loaded),
            Reparsed::Everything | Reparsed::Nothing => BTreeSet::new(),
        };
        let unchanged = |(problem, modified): &(LoadProblem, Option<SystemTime>)| {
            !matches!(reparsed, Reparsed::Everything)
                && !fresh_files.contains(&problem.file)
                && !loaded_files.contains(&problem.file)
                && find_modified_time(project_dir, &problem.file) == *modified
        };
        let mut stamped: Vec<(LoadProblem, Option<SystemTime>)> = self
            .stamped
            .iter()
            .filter(|entry| unchanged(entry))
            .cloned()
            .collect();
        for problem in fresh {
            let modified = find_modified_time(project_dir, &problem.file);
            stamped.push((problem, modified));
        }
        stamped.sort_by(|(a, _), (b, _)| {
            (&a.file, a.line, a.column, &a.message)
                .cmp(&(&b.file, b.line, b.column, &b.message))
        });
        stamped.dedup_by(|(a, _), (b, _)| a == b);
        self.stamped = stamped;
        self.problems()
    }

    pub fn problems(&self) -> Vec<LoadProblem> {
        self.stamped
            .iter()
            .map(|(problem, _)| problem.clone())
            .collect()
    }
}

/// The files nodes come from: templates, and the YAML of sources.
fn gather_node_files(snapshot: &ProjectSnapshot) -> BTreeSet<&PathBuf> {
    snapshot
        .nodes
        .values()
        .filter_map(|node| node.file_path.as_ref())
        .collect()
}

fn standardize_problem(project_dir: &Path, reported: ReportedError) -> LoadProblem {
    let file = match reported.file.strip_prefix(project_dir) {
        Ok(relative) => relative.to_path_buf(),
        Err(_) => reported.file,
    };
    LoadProblem {
        file,
        line: reported.line,
        column: reported.column,
        message: reported.message,
    }
}

fn find_modified_time(project_dir: &Path, file: &Path) -> Option<SystemTime> {
    std::fs::metadata(project_dir.join(file))
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// An `FsError` may chain several; each one with a file becomes one entry.
pub(crate) fn gather_located_errors(error: &FsError) -> Vec<ReportedError> {
    error
        .clone_without_backtrace()
        .flatten()
        .into_iter()
        .filter_map(|error| {
            let location = error.location.as_ref()?;
            Some(ReportedError {
                file: location.file.as_ref().clone(),
                line: location.line,
                column: location.col,
                message: error.to_string(),
            })
        })
        .collect()
}
