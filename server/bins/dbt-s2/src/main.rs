//! `dbt-s2`: column lineage for dbt v2 + SingleStore, as a CLI and a language server.

mod cli;
mod commands;
mod output;

use clap::Parser;
use miette::IntoDiagnostic;

use cli::{Cli, Command};

fn main() -> miette::Result<()> {
    let cli = Cli::parse();

    let log_settings = kit_log::LogSettings {
        min_level: match cli.verbose {
            true => kit_log::Level::Debug,
            false => kit_log::Level::Info,
        },
        json_lines_file: cli.log_file.clone(),
    };
    kit_log::init(log_settings).into_diagnostic()?;

    match &cli.command {
        Command::Lsp(args) => commands::run_lsp(&cli, args),
        Command::Lineage(args) => commands::show_lineage(&cli, args),
        Command::Trace(args) => commands::show_trace(&cli, args),
        Command::Impact(args) => commands::show_impact(&cli, args),
        Command::Corpus(args) => commands::summarize_corpus(&cli, args),
        Command::Compiled(args) => commands::show_compiled(&cli, args),
    }
}
