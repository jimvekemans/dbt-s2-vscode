//! Runs the gate and decides how the run ends.

use std::io::Write;
use std::process::ExitCode;

use crate::analyze::analyze_tree;
use crate::baseline::Baseline;
use crate::cli::{Command, Mode, Options, OutputFormat, parse_args};
use crate::compare::compare;
use crate::errors::GateError;
use crate::help::render_help;
use crate::json::render_json;
use crate::judge::gather_violations;
use crate::model::Violation;
use crate::report::render_text;

/// How a run ends: 0 passed, 1 the code is worse than the baseline, 2 no verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Pass,
    Failed,
    Usage,
}

impl Exit {
    pub fn code(self) -> u8 {
        match self {
            Exit::Pass => 0,
            Exit::Failed => 1,
            Exit::Usage => 2,
        }
    }
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> ExitCode {
        ExitCode::from(exit.code())
    }
}

/// `args` are the arguments after the program name.
pub fn run(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> Exit {
    match execute(args, stdout) {
        Ok(exit) => exit,
        Err(error) => {
            let _ = writeln!(stderr, "quality-gate: {error}");
            Exit::Usage
        }
    }
}

fn execute(args: &[String], stdout: &mut dyn Write) -> Result<Exit, GateError> {
    match parse_args(args)? {
        Command::Help => {
            let _ = stdout.write_all(render_help().as_bytes());
            Ok(Exit::Pass)
        }
        Command::Run(options) => match options.mode {
            Mode::Verify => verify(&options, stdout),
            Mode::UpdateBaseline => update_baseline(&options, stdout),
        },
    }
}

fn gather_current(options: &Options) -> Result<Vec<Violation>, GateError> {
    Ok(gather_violations(&analyze_tree(&options.root)?))
}

fn verify(options: &Options, stdout: &mut dyn Write) -> Result<Exit, GateError> {
    let baseline = Baseline::read(&options.baseline_path())?;
    let verdict = compare(&baseline, &gather_current(options)?);
    let report = match options.format {
        OutputFormat::Text => render_text(&verdict),
        OutputFormat::Json => render_json(&verdict),
    };
    let _ = stdout.write_all(report.as_bytes());
    Ok(if verdict.passed() {
        Exit::Pass
    } else {
        Exit::Failed
    })
}

/// The baseline becomes the code as it is: never a merge with what was there.
fn update_baseline(
    options: &Options,
    stdout: &mut dyn Write,
) -> Result<Exit, GateError> {
    let path = options.baseline_path();
    let before = Baseline::read(&path).unwrap_or_default();
    let now = Baseline::of_violations(&gather_current(options)?);
    now.write(&path)?;
    let _ = writeln!(
        stdout,
        "{}",
        describe_update(&path.display().to_string(), &before, &now)
    );
    Ok(Exit::Pass)
}

fn describe_update(path: &str, before: &Baseline, now: &Baseline) -> String {
    let added = now
        .entries()
        .iter()
        .filter(|e| before.value_of(&e.key).is_none())
        .count();
    let removed = before
        .entries()
        .iter()
        .filter(|e| now.value_of(&e.key).is_none())
        .count();
    let changed = now
        .entries()
        .iter()
        .filter(|e| before.value_of(&e.key).is_some_and(|was| was != e.value))
        .count();
    let noun = if now.len() == 1 { "entry" } else { "entries" };
    format!(
        "baseline written to {path}: {} {noun} ({added} added, {removed} removed, {changed} changed)",
        now.len()
    )
}
