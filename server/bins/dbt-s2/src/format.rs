//! `dbt-s2 format`: the editor's Format Document for files on disk.

use crate::exit::Exit;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use s2_format::{FormatOutcome, describe_refusal};
use s2_lsp::format::{Occasion, format_file_text, prepare_sqlfmt_command};
use s2_lsp::protocol::FormatOptions;

use crate::atomic::write_atomically;
use crate::cli::FormatArgs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writing {
    Write,
    Check,
    Diff,
}

pub fn run_format(args: &FormatArgs) -> miette::Result<Exit> {
    let writing = match (args.check, args.diff) {
        (true, _) => Writing::Check,
        (false, true) => Writing::Diff,
        (false, false) => Writing::Write,
    };
    let options = FormatOptions {
        sqlfmt_path: args
            .sqlfmt
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        sqlfmt_args: args.sqlfmt_args.clone(),
        time_limits_ms: None,
    };
    let command = prepare_sqlfmt_command(&options, &args.project, Occasion::ByHand);
    let never = AtomicBool::new(false);
    let mut failed = false;
    for file in &args.files {
        let path = find_file(file, &args.project);
        let shown = file.display().to_string();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                report(writing, &format!("{shown}: cannot be read: {error}"));
                failed = true;
                continue;
            }
        };
        let outcome = format_file_text(&path, &text, &command, &never)
            .unwrap_or(FormatOutcome::Unchanged);
        match outcome {
            FormatOutcome::Unchanged => report(writing, &format!("unchanged {shown}")),
            FormatOutcome::Formatted(written) => {
                match writing {
                    Writing::Write => {
                        if let Err(error) = write_atomically(&path, &written) {
                            report(
                                writing,
                                &format!("{shown}: cannot be written: {error}"),
                            );
                            failed = true;
                            continue;
                        }
                    }
                    Writing::Check => failed = true,
                    Writing::Diff => {
                        say!("{}", describe_diff(&shown, &text, &written))
                    }
                }
                report(writing, &format!("formatted {shown}"));
            }
            FormatOutcome::NotFormatted(reason) => {
                report(writing, &format!("{shown}: {}", describe_refusal(&reason)));
                failed = true;
            }
        }
    }
    Ok(match failed {
        true => Exit::NotDone,
        false => Exit::Done,
    })
}

/// From the current folder, else from the project.
fn find_file(file: &Path, project: &Path) -> PathBuf {
    match file.is_absolute() || file.exists() {
        true => file.to_path_buf(),
        false => project.join(file),
    }
}

/// With --diff, standard output holds the diff alone.
fn report(writing: Writing, line: &str) {
    match writing {
        Writing::Diff => eprintln!("{line}"),
        Writing::Write | Writing::Check => sayln!("{line}"),
    }
}

fn describe_diff(shown: &str, before: &str, after: &str) -> String {
    similar::TextDiff::from_lines(before, after)
        .unified_diff()
        .header(&format!("a/{shown}"), &format!("b/{shown}"))
        .to_string()
}
