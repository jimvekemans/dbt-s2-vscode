//! `dbt-s2 runs` and `dbt-s2 outcome`: the runs of dbt the editor started, and what
//! the editor puts on each model after one.

use std::cell::OnceCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use chrono::{DateTime, FixedOffset, Local};
use s2_dbt::{NameLocator, Place, RunEnd, Severity, Since};
use s2_engine::prepare_default_cache_dir;

use crate::cli::{Cli, OutcomeArgs, RunsArgs, WarehouseColumnsArg};
use crate::diagnose::{Opened, open_project_of};

pub fn show_runs(args: &RunsArgs) -> miette::Result<ExitCode> {
    let cache_dir = args
        .cache_dir
        .clone()
        .unwrap_or_else(|| prepare_default_cache_dir(&args.project));
    let runs = s2_dbt::read_runs(&cache_dir.join(s2_dbt::RUNS_FILE));
    let _ = std::io::stdout().write_all(s2_dbt::write_runs_rows(&runs).as_bytes());
    Ok(ExitCode::SUCCESS)
}

/// Compiles the project the first time a name has to be placed.
struct ProjectLocator<'a> {
    cli: &'a Cli,
    args: &'a OutcomeArgs,
    opened: OnceCell<Option<Opened>>,
}

impl NameLocator for ProjectLocator<'_> {
    fn locate_name(&self, model_file: &str, name: &str) -> Option<Place> {
        let opened = self.opened.get_or_init(|| {
            let opened = open_project_of(
                self.cli,
                &self.args.engine,
                &self.args.project,
                WarehouseColumnsArg::Kept,
                true,
            );
            opened
                .map_err(|error| eprintln!("cannot place the problem: {error:?}"))
                .ok()
        });
        opened
            .as_ref()?
            .diagnoser
            .locate_refused_name(Path::new(model_file), name)
    }
}

pub fn show_outcome(cli: &Cli, args: &OutcomeArgs) -> miette::Result<ExitCode> {
    let local = |time: DateTime<FixedOffset>| time.with_timezone(&Local).fixed_offset();
    let ended = args
        .ended
        .or_else(|| read_results_time(&args.target_path))
        .unwrap_or_else(|| Local::now().fixed_offset());
    let end = RunEnd {
        started: args.started,
        ended: local(ended),
        exit_code: args.exit_code,
    };
    let locator = ProjectLocator {
        cli,
        args,
        opened: OnceCell::new(),
    };
    let project = args
        .project
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&args.project));
    let run = s2_dbt::read_run(&args.target_path, &project, &end, None, &locator);
    let mut printed = String::new();
    let width = run
        .models
        .iter()
        .map(|model| model.name.chars().count())
        .max()
        .unwrap_or_default();
    for model in &run.models {
        let lens = s2_dbt::write_lens(model, &run.ended, Since::Unchanged);
        printed.push_str(&format!("{:<width$}  {lens}\n", model.name));
    }
    for problem in &run.problems {
        let severity = match problem.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        printed.push_str(&format!(
            "{}:{} {severity} {} {}\n",
            problem.file,
            s2_dbt::write_place(&problem.place),
            problem.code.as_str(),
            problem.message
        ));
    }
    if let Some(message) = s2_dbt::write_end_message(&run) {
        printed.push_str(&message.text);
        printed.push('\n');
    }
    let _ = std::io::stdout().write_all(printed.as_bytes());
    Ok(ExitCode::SUCCESS)
}

/// `generated_at` of the results file.
fn read_results_time(target_path: &Path) -> Option<DateTime<FixedOffset>> {
    let text = std::fs::read_to_string(target_path.join("run_results.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    DateTime::parse_from_rfc3339(value["metadata"]["generated_at"].as_str()?).ok()
}
