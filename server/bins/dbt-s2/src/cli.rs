use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

const ROOT_EXAMPLES: &str = "\
Examples:
  dbt-s2 lineage target/compiled/my_project/models/marts/dim_customer.sql
  dbt-s2 trace --artifacts target --model dim_customer --column customer_name
  dbt-s2 impact --artifacts target --model hub_customer --column customer_key
  dbt-s2 corpus --artifacts target --report coverage.json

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
        dbt-s2 trace --artifacts target --model dim_customer --column customer_name\n  \
        dbt-s2 trace --artifacts target --model hub_customer --column customer_key \
        --direction down --depth 2")]
    Trace(TraceArgs),

    /// List everything a change to these columns affects downstream, by database
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 impact --artifacts target --model hub_customer --column customer_key\n  \
        dbt-s2 impact --artifacts target --model sat_customer --column name \
        --column email --format json\n\n\
        Value flow: columns whose values are computed from the changed columns.\n\
        Row use: models whose rows depend on them through a filter, join, grouping \
        or sort.")]
    Impact(ImpactArgs),

    /// Trace every model of a project from its dbt artifacts and report coverage
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 corpus --artifacts target\n  \
        dbt-s2 corpus --artifacts target --project-dir . --report coverage.json\n\n\
        The summary goes to stdout; --report writes every node, untraced column \
        and lineage issue as JSON.\n\
        \"Documented columns inferred\" is the share of models whose YAML columns \
        all appear in the inferred output.")]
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
    #[value(alias = "up")]
    Upstream,
    #[value(alias = "down")]
    Downstream,
}

/// Where the project comes from: the output of `dbt compile`.
#[derive(Debug, Args)]
pub struct ArtifactArgs {
    /// dbt target directory with manifest.json and compiled/ (from dbt compile);
    /// --project-dir adds source maps and seed CSV headers
    #[arg(long, env = "DBT_S2_ARTIFACTS")]
    pub artifacts: PathBuf,

    /// Whether the columns a source declares in YAML are all it has
    #[arg(long, env = "DBT_S2_SOURCE_COLUMNS", default_value = "complete")]
    pub source_columns: SourceColumnsArg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SourceColumnsArg {
    /// The declared columns are all the table has
    Complete,
    /// The table may have more columns than declared
    Partial,
}

#[derive(Debug, Args)]
pub struct TraceArgs {
    #[command(flatten)]
    pub artifacts: ArtifactArgs,

    /// Model to start from: its name or unique id
    #[arg(long, env = "DBT_S2_MODEL")]
    pub model: String,

    /// Column of that model to start from
    #[arg(long)]
    pub column: String,

    /// Follow the column towards its sources (up) or towards its uses (down)
    #[arg(long, env = "DBT_S2_DIRECTION", default_value = "upstream")]
    pub direction: Direction,

    /// How many models to cross: a number, or "all"
    #[arg(long, env = "DBT_S2_DEPTH", default_value = "all")]
    pub depth: String,
}

#[derive(Debug, Args)]
pub struct ImpactArgs {
    #[command(flatten)]
    pub artifacts: ArtifactArgs,

    /// Model whose columns change: its name or unique id
    #[arg(long, env = "DBT_S2_MODEL")]
    pub model: String,

    /// Column that changes; repeat for several
    #[arg(long = "column", required = true)]
    pub columns: Vec<String>,
}

#[derive(Debug, Args)]
pub struct CorpusArgs {
    #[command(flatten)]
    pub artifacts: ArtifactArgs,

    /// Write the full detail as JSON to this file
    #[arg(long, env = "DBT_S2_REPORT")]
    pub report: Option<PathBuf>,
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
