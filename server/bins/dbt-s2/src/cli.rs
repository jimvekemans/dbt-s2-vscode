use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

const ROOT_EXAMPLES: &str = "\
Examples:
  dbt-s2 lineage target/compiled/my_project/models/marts/dim_customer.sql
  dbt-s2 trace dim_customer.customer_name --direction downstream --depth 2
  dbt-s2 impact hub_customer.customer_key --format json

Exit codes:
  0  success
  1  error (the message names the file, node or relation)
  2  usage error (unknown flag or missing argument)";

#[derive(Debug, Parser)]
#[command(
    name = "dbt-s2",
    version,
    about = "Column lineage for dbt v2 projects on SingleStore.",
    long_about = "Column lineage for dbt v2 projects on SingleStore.\n\n\
        Runs as the language server behind the dbt S2 VS Code extension, and as a \
        command-line tool that traces columns through a project's compiled SQL.",
    after_long_help = ROOT_EXAMPLES
)]
pub struct Cli {
    /// dbt project root, the folder that holds dbt_project.yml
    #[arg(long, env = "DBT_S2_PROJECT_DIR", global = true, default_value = ".")]
    pub project_dir: PathBuf,

    /// Output as human-readable text or as JSON
    #[arg(long, env = "DBT_S2_FORMAT", global = true, default_value = "text")]
    pub format: OutputFormat,

    /// Also write every log event as one JSON object per line to this file
    #[arg(long, env = "DBT_S2_LOG_FILE", global = true)]
    pub log_file: Option<PathBuf>,

    /// Log debug events too (stderr and the log file)
    #[arg(long, env = "DBT_S2_VERBOSE", global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the language server (the VS Code extension starts this)
    #[command(after_long_help = "Examples:\n  dbt-s2 lsp --pipe /tmp/dbt-s2.sock")]
    Lsp(LspArgs),

    /// Show the column lineage of one compiled SQL file
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 lineage target/compiled/my_project/models/marts/dim_customer.sql\n  \
        dbt-s2 lineage model.sql --schemas schemas.json --format json")]
    Lineage(LineageArgs),

    /// Trace a column upstream to its sources or downstream to its uses
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 trace dim_customer.customer_name\n  \
        dbt-s2 trace hub_customer.customer_key --direction downstream --depth all")]
    Trace(TraceArgs),

    /// List everything a change to these columns affects downstream
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 impact hub_customer.customer_key\n  \
        dbt-s2 impact sat_customer.name sat_customer.email --format json")]
    Impact(ImpactArgs),

    /// Parse and trace every compiled model in a folder and report coverage
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 corpus target/compiled/my_project/models")]
    Corpus(CorpusArgs),

    /// Print the compiled SQL of one model
    #[command(after_long_help = "Examples:\n  dbt-s2 compiled dim_customer")]
    Compiled(CompiledArgs),
}

#[derive(Debug, Args)]
pub struct LspArgs {
    /// Unix socket to serve LSP on (created by the client)
    #[arg(long, env = "DBT_S2_PIPE")]
    pub pipe: PathBuf,
}

#[derive(Debug, Args)]
pub struct LineageArgs {
    /// Compiled SQL file of one model
    pub sql_file: PathBuf,

    /// JSON file with the columns of the relations the query reads
    #[arg(long, env = "DBT_S2_SCHEMAS")]
    pub schemas: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Direction {
    Upstream,
    Downstream,
}

#[derive(Debug, Args)]
pub struct TraceArgs {
    /// Column to start from, as <model>.<column>
    pub column: String,

    /// Follow the column towards its sources or towards its uses
    #[arg(long, env = "DBT_S2_DIRECTION", default_value = "upstream")]
    pub direction: Direction,

    /// How many models to cross: a number, or "all"
    #[arg(long, env = "DBT_S2_DEPTH", default_value = "all")]
    pub depth: String,
}

#[derive(Debug, Args)]
pub struct ImpactArgs {
    /// Columns that change, as <model>.<column>
    #[arg(required = true)]
    pub columns: Vec<String>,
}

#[derive(Debug, Args)]
pub struct CorpusArgs {
    /// Folder of compiled SQL files, searched recursively
    pub compiled_dir: PathBuf,
}

#[derive(Debug, Args)]
pub struct CompiledArgs {
    /// Model name, e.g. dim_customer
    pub model: String,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn every_level() -> Vec<(String, clap::Command)> {
        let root = Cli::command();
        let mut levels = vec![("dbt-s2".to_string(), root.clone())];
        for sub in root.get_subcommands() {
            levels.push((format!("dbt-s2 {}", sub.get_name()), sub.clone()));
        }
        levels
    }

    #[test]
    fn every_flag_appears_in_help() {
        for (level, mut command) in every_level() {
            let help = command.render_long_help().to_string();
            for arg in command.get_arguments() {
                let id = arg.get_id().as_str();
                assert!(arg.get_help().is_some(), "{level}: {id} has no help text");
                if let Some(long) = arg.get_long() {
                    assert!(help.contains(&format!("--{long}")), "{level}: --{long}");
                }
                if let Some(env) = arg.get_env() {
                    let env = env.to_string_lossy();
                    assert!(help.contains(&format!("env: {env}")), "{level}: {env}");
                }
            }
        }
    }

    #[test]
    fn help_exists_at_every_level() {
        let root = Cli::command();
        let mut names = vec![vec!["dbt-s2", "--help"]];
        for sub in root.get_subcommands() {
            names.push(vec!["dbt-s2", sub.get_name(), "--help"]);
        }
        assert_eq!(names.len(), 7);
        for argv in names {
            let error = Cli::try_parse_from(&argv).unwrap_err();
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp,
                "{argv:?}"
            );
            assert!(error.to_string().contains("Examples:"), "{argv:?}");
        }
    }
}
