use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

const ROOT_EXAMPLES: &str = "\
Examples:
  dbt-s2 trace --project . --model dim_customer --column customer_name
  dbt-s2 impact --project . --model hub_customer --column customer_key
  dbt-s2 corpus --project . --report coverage.json
  dbt-s2 lineage --project . --output lineage.json
  dbt-s2 compiled --project . dim_customer
  dbt-s2 trace --artifacts target --model dim_customer --column customer_name

Where the project comes from:
  --project <dir>    compile the project offline, in-process, with the embedded dbt
                     engine; no database connection, hooks never run. Environment
                     variables profiles.yml needs without a default get an offline
                     placeholder (logged as a warning).
  --artifacts <dir>  read the output of `dbt compile` (manifest.json, compiled/).

Exit codes:
  0  success
  1  error (the message names the file, node, relation or variable)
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
    /// dbt project root for --artifacts: adds source maps and seed CSV headers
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
    #[command(
        after_long_help = "Examples:\n  dbt-s2 lsp --pipe /tmp/dbt-s2.sock\n\n\
        The project and its settings come from the client's initializationOptions \
        (projectDir, profilesDir, target, vars, cacheDir, sourceColumns, debounceMs). \
        Never stdio: the embedded dbt engine may print to stdout."
    )]
    Lsp(LspArgs),

    /// Export the column lineage of the whole project as JSON
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 lineage --project . --output lineage.json\n  \
        dbt-s2 lineage --artifacts target > lineage.json\n\n\
        The file holds every node (layer, colour, materialization, columns with \
        their coverage), every column edge (role, transform, confidence, render \
        variants) and every row dependency (filter, join key, grouping, sort).")]
    Lineage(LineageArgs),

    /// Trace a column upstream to its sources or downstream to its uses
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 trace --project . --model dim_customer --column customer_name\n  \
        dbt-s2 trace --artifacts target --model hub_customer --column customer_key \
        --direction down --depth 2")]
    Trace(TraceArgs),

    /// List everything a change to these columns affects downstream, by database
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 impact --project . --model hub_customer --column customer_key\n  \
        dbt-s2 impact --artifacts target --model sat_customer --column name \
        --column email --format json\n\n\
        Value flow: columns whose values are computed from the changed columns.\n\
        Row use: models whose rows depend on them through a filter, join, grouping \
        or sort.")]
    Impact(ImpactArgs),

    /// Trace every model of a project and report coverage
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 corpus --project . --report coverage.json\n  \
        dbt-s2 corpus --artifacts target --project-dir . --report coverage.json\n\n\
        The summary goes to stdout; --report writes every node, untraced column \
        and lineage issue as JSON.\n\
        \"Documented columns inferred\" is the share of models whose YAML columns \
        all appear in the inferred output.\n\n\
        --actual-columns checks the inferred names and order of every model and seed \
        against the relations the database created. Make the dump with:\n  \
        singlestore --batch -e \"select table_schema, table_name, column_name, \
        ordinal_position from information_schema.columns \
        where table_schema = '<database>'\" > columns.tsv\n  \
        dbt-s2 corpus --project . --actual-columns columns.tsv")]
    Corpus(CorpusArgs),

    /// Print the compiled SQL of one model
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 compiled --project . dim_customer\n  \
        dbt-s2 compiled --project . fct_orders --variant full-refresh")]
    Compiled(CompiledArgs),
}

#[derive(Debug, Args)]
pub struct LspArgs {
    /// Unix socket the client listens on; the server connects to it and speaks LSP
    #[arg(long, env = "DBT_S2_PIPE")]
    pub pipe: PathBuf,
}

/// Where the project comes from.
#[derive(Debug, Args)]
#[group(id = "source", required = true, multiple = false)]
pub struct SourceArgs {
    /// dbt project to compile offline with the embedded engine (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", group = "source")]
    pub project: Option<PathBuf>,

    /// dbt target directory with manifest.json and compiled/ (from dbt compile);
    /// --project-dir adds source maps and seed CSV headers
    #[arg(long, env = "DBT_S2_ARTIFACTS", group = "source")]
    pub artifacts: Option<PathBuf>,

    /// Whether the columns a source declares in YAML are all it has
    #[arg(long, env = "DBT_S2_SOURCE_COLUMNS", default_value = "auto")]
    pub source_columns: SourceColumnsArg,

    #[command(flatten)]
    pub engine: EngineArgs,
}

/// How the embedded engine compiles a --project.
#[derive(Debug, Args)]
pub struct EngineArgs {
    /// Folder with profiles.yml for --project (default: the project folder)
    #[arg(long, env = "DBT_S2_PROFILES_DIR")]
    pub profiles_dir: Option<PathBuf>,

    /// Target in profiles.yml for --project (default: the profile's own)
    #[arg(long, env = "DBT_S2_TARGET")]
    pub target: Option<String>,

    /// Project variables for --project, as YAML, like dbt --vars
    #[arg(long, env = "DBT_S2_VARS")]
    pub vars: Option<String>,

    /// Where the engine writes compiled SQL and logs
    /// (default: ~/.cache/dbt-s2/projects/<project>-<hash>)
    #[arg(long, env = "DBT_S2_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,

    /// Whether the engine may install missing packages (network; writes dbt_packages/
    /// and package-lock.yml in the project)
    #[arg(long, env = "DBT_S2_INSTALL_PACKAGES", default_value = "never")]
    pub install_packages: InstallPackagesArg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum InstallPackagesArg {
    /// Stop with a message naming the missing packages
    Never,
    /// Install them, as `dbt deps` would
    WhenMissing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SourceColumnsArg {
    /// Complete until a model reads a column the YAML does not list; that source is
    /// then partial, and the corpus report lists the columns its YAML is missing
    Auto,
    /// The declared columns are all the table has
    Complete,
    /// The table may have more columns than declared
    Partial,
}

#[derive(Debug, Args)]
pub struct LineageArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Write the JSON to this file instead of stdout
    #[arg(long, env = "DBT_S2_OUTPUT")]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Direction {
    #[value(alias = "up")]
    Upstream,
    #[value(alias = "down")]
    Downstream,
}

#[derive(Debug, Args)]
pub struct TraceArgs {
    #[command(flatten)]
    pub source: SourceArgs,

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
    pub source: SourceArgs,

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
    pub source: SourceArgs,

    /// Write the full detail as JSON to this file
    #[arg(long, env = "DBT_S2_REPORT")]
    pub report: Option<PathBuf>,

    /// Compare the inferred output columns with this dump of
    /// information_schema.columns (tab-separated, with a header); exit 1 if any differ
    #[arg(long, env = "DBT_S2_ACTUAL_COLUMNS")]
    pub actual_columns: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VariantArg {
    /// As a normal run renders it (`is_incremental()` true for incremental models)
    Normal,
    /// As `--full-refresh` renders it (incremental models only)
    FullRefresh,
}

#[derive(Debug, Args)]
pub struct CompiledArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Model name or unique id, e.g. dim_customer
    pub model: String,

    /// Which render of an incremental model
    #[arg(long, env = "DBT_S2_VARIANT", default_value = "normal")]
    pub variant: VariantArg,
}

impl Command {
    /// The project source, for every command that reads a project.
    pub fn source(&self) -> Option<&SourceArgs> {
        match self {
            Command::Lsp(_) => None,
            Command::Lineage(args) => Some(&args.source),
            Command::Trace(args) => Some(&args.source),
            Command::Impact(args) => Some(&args.source),
            Command::Corpus(args) => Some(&args.source),
            Command::Compiled(args) => Some(&args.source),
        }
    }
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
