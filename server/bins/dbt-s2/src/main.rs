//! `dbt-s2`: column lineage for dbt v2 + SingleStore, as a CLI and a language server.

#[macro_use]
mod console;

mod actual;
mod check;
mod cli;
mod commands;
mod complete;
mod diagnose;
mod env_files;
mod exit;
mod explain;
mod format;
mod guard_report;
mod hover;
mod lint;
mod live;
mod output;
mod plan;
mod preview;
mod relations;
mod rename;
mod rules;
mod runs;
mod shadow;
mod source;
mod style;
mod sweep;
mod sync;

use std::io::IsTerminal;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::process::ExitCode;
use std::sync::mpsc;

use miette::IntoDiagnostic;
use signal_hook::consts::SIGINT;
use signal_hook::iterator::Signals;

use cli::Command;
use exit::Exit;

/// Every way a run ends comes here and gets its code here.
fn main() -> ExitCode {
    ExitCode::from(wait_for_end().code())
}

enum End {
    Command(std::thread::Result<miette::Result<Exit>>),
    CtrlC,
}

/// Ctrl-C stops the process as soon as it did before, but as an `Exit`: the command
/// is left on its thread when the process ends. The thread that waits for the signal
/// touches nothing else, the environment least of all.
fn wait_for_end() -> Exit {
    // Before the command starts, so that no Ctrl-C finds the default handler.
    let mut signals = match Signals::new([SIGINT]) {
        Ok(signals) => signals,
        Err(error) => {
            eprintln!("Error: cannot watch for Ctrl-C: {error}");
            return Exit::NotDone;
        }
    };
    let (sender, ends) = mpsc::channel();
    let ctrl_c = sender.clone();
    let watching = std::thread::Builder::new().spawn(move || {
        if signals.forever().next().is_some() {
            let _ = ctrl_c.send(End::CtrlC);
        }
    });
    if let Err(error) = watching {
        eprintln!("Error: cannot watch for Ctrl-C: {error}");
        return Exit::NotDone;
    }
    let started = std::thread::Builder::new()
        .name("dbt-s2-command".to_string())
        .spawn(move || {
            let ended = catch_unwind(AssertUnwindSafe(|| {
                let done = s2_sql::run_with_large_stack(run);
                console::flush();
                done
            }));
            let _ = sender.send(End::Command(ended));
        });
    if let Err(error) = started {
        eprintln!("Error: cannot start the command: {error}");
        return Exit::NotDone;
    }
    match ends.recv() {
        Ok(End::Command(Ok(Ok(exit)))) => exit,
        Ok(End::Command(Ok(Err(report)))) => {
            eprintln!("Error: {report:?}");
            Exit::NotDone
        }
        Ok(End::Command(Err(panic))) if panic.is::<console::OutputEnded>() => {
            Exit::NotDone
        }
        Ok(End::Command(Err(panic))) => resume_unwind(panic),
        Ok(End::CtrlC) => Exit::Interrupted,
        Err(_) => Exit::NotDone,
    }
}

fn run() -> miette::Result<Exit> {
    // Piped or logged, a wrapped error would split paths across lines.
    if !std::io::stderr().is_terminal() {
        let _ = miette::set_hook(Box::new(|_| {
            Box::new(miette::MietteHandlerOpts::new().wrap_lines(false).build())
        }));
    }
    let cli = match cli::read_arguments(std::env::args_os()) {
        Ok(cli) => cli,
        Err(error) => return Ok(Exit::tell_usage(error)),
    };
    // First, while no other thread runs: the embedded engine reads environment
    // variables, and setting them once other threads run is undefined behaviour.
    let environment = source::prepare_environment(&cli)?;

    let log_settings = kit_log::LogSettings {
        min_level: match cli.verbose {
            true => kit_log::Level::Debug,
            false => kit_log::Level::Info,
        },
        json_lines_file: cli.log_file.clone(),
    };
    kit_log::init(log_settings).into_diagnostic()?;
    let engine_output = source::engine_output_of(&cli);
    source::report_ignored_variables(&environment.ignored, engine_output);
    source::report_placeholders(&environment.placeholders, engine_output);

    let done = match &cli.command {
        Command::Lsp(args) => commands::run_lsp(&cli, args),
        Command::Lineage(args) => commands::export_lineage(&cli, args),
        Command::Trace(args) => commands::show_trace(&cli, args),
        Command::Impact(args) => commands::show_impact(&cli, args),
        Command::Corpus(args) => return commands::summarize_corpus(&cli, args),
        Command::Compiled(args) => commands::show_compiled(&cli, args),
        Command::Lint(args) => return lint::run_lint(&cli, args),
        Command::Chunks(args) => return lint::show_chunk_plan(&cli, args),
        Command::Style(args) => return style::run_style(&cli, args),
        Command::Rules(args) => return rules::run_rules(&cli, args),
        Command::Ping(args) => return live::run_ping(&cli, args, &environment),
        Command::Sync(args) => return sync::run_sync(&cli, args),
        Command::Preview(args) => return preview::run_preview(&cli, args),
        Command::Relations(args) => return relations::run_relations(&cli, args),
        Command::Check(args) => return check::run_check(&cli, args),
        Command::Explain(args) => {
            return plan::run_plan(&cli, args, plan::PlanAsk::Explain);
        }
        Command::Profile(args) => {
            let ask = match args.yes {
                true => plan::PlanAsk::ProfileConfirmed,
                false => plan::PlanAsk::ProfileUnconfirmed,
            };
            return plan::run_plan(&cli, &args.plan, ask);
        }
        Command::Diagnose(args) => return diagnose::run_diagnose(&cli, args),
        Command::Format(args) => return format::run_format(args),
        Command::Hover(args) => return hover::run_hover(&cli, args, &environment),
        Command::Complete(args) => return complete::run_complete(&cli, args),
        Command::Rename(args) => return rename::run_rename(&cli, args),
        Command::Sweep(args) => return sweep::run_sweep(&cli, args, &environment),
        Command::Functions(args) => return complete::run_functions(args),
        Command::Runs(args) => return runs::show_runs(args),
        Command::Outcome(args) => return runs::show_outcome(&cli, args),
    };
    done.map(|()| Exit::Done)
}
