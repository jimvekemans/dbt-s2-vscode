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
mod runs;
mod shadow;
mod source;
mod sweep;
mod sync;

use std::io::IsTerminal;
use std::process::ExitCode;

use miette::IntoDiagnostic;

use cli::Command;

fn main() -> miette::Result<ExitCode> {
    let done = s2_sql::run_with_large_stack(run);
    console::flush();
    done
}

fn run() -> miette::Result<ExitCode> {
    // Piped or logged, a wrapped error would split paths across lines.
    if !std::io::stderr().is_terminal() {
        let _ = miette::set_hook(Box::new(|_| {
            Box::new(miette::MietteHandlerOpts::new().wrap_lines(false).build())
        }));
    }
    let cli = match cli::read_arguments(std::env::args_os()) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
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
    done.map(|()| ExitCode::SUCCESS)
}
