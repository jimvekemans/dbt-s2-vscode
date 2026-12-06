//! Throwaway spike (L0): does completion on half-typed SQL hold on real models, and can
//! a formatter's output be checked token by token? Stdout carries counts and timings
//! only; names go to `--details`.

mod keyword_gate;
mod keyword_run;
mod keywords;
mod load;
mod marker;
mod replay;
mod skeleton;
mod stats;
mod template;
mod tokens_run;
mod types_run;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "typing-spike",
    about = "Measurements for completion on half-typed SQL"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct ProjectArgs {
    /// The dbt target directory with manifest.json and compiled/.
    #[arg(long)]
    artifacts: PathBuf,
    /// The project folder, for templates and seed headers.
    #[arg(long)]
    project: Option<PathBuf>,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Named cases for a human: never printed on stdout.
    #[arg(long)]
    details: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Replay name positions forward and in place through s2-complete.
    Replay {
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long, default_value_t = 20_000)]
        positions: usize,
    },
    /// Keywords the parser accepts at token boundaries of the largest model.
    Keywords {
        /// The dbt target directory; the model with the most tokens is measured.
        #[arg(long, required_unless_present = "sql")]
        artifacts: Option<PathBuf>,
        /// Measure this one SQL file instead (synthetic queries).
        #[arg(long, conflicts_with = "artifacts")]
        sql: Option<PathBuf>,
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long)]
        details: Option<PathBuf>,
        #[arg(long, default_value_t = 300)]
        positions: usize,
        /// What way 4 is compared with.
        #[arg(long, value_enum, default_value = "way1")]
        reference: keyword_run::Reference,
    },
    /// Self-checks of the template tokeniser on the project's model, macro and test SQL.
    Tokens {
        #[arg(long)]
        project: PathBuf,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long)]
        details: Option<PathBuf>,
    },
    /// How many columns of models have a type offline, and why the others have none.
    Types {
        /// The dbt target directory with manifest.json and compiled/.
        #[arg(long)]
        artifacts: PathBuf,
        /// The project folder, for templates and seed headers.
        #[arg(long)]
        project: Option<PathBuf>,
        /// One line per column without a type: never printed on stdout.
        #[arg(long)]
        details: Option<PathBuf>,
    },
    /// Over every model: the keywords offered from the skeleton against the whole prefix.
    KeywordGate {
        /// The dbt target directory with manifest.json and compiled/.
        #[arg(long)]
        artifacts: PathBuf,
        /// The project folder, for templates and seed headers.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Places sampled in each model, where a next word starts.
        #[arg(long, default_value_t = 10)]
        places: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Each difference with its model and place: never printed on stdout.
        #[arg(long)]
        details: Option<PathBuf>,
    },
    /// Pairs of the same .sql files in two trees: identical, same tokens or not.
    Compare {
        before: PathBuf,
        after: PathBuf,
        #[arg(long)]
        details: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    std::panic::set_hook(Box::new(|_| {}));
    let result = load::run_with_large_stack(move || run_command(cli.command));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("typing-spike: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run_command(command: Command) -> Result<(), String> {
    match command {
        Command::Replay { project, positions } => {
            let started = std::time::Instant::now();
            let indexed =
                load::load_artifacts(&project.artifacts, project.project.as_deref())?;
            println!("loaded and traced in {} ms", started.elapsed().as_millis());
            let options = replay::ReplayOptions {
                positions,
                seed: project.seed,
                details: project.details.as_deref(),
                project: project.project.as_deref(),
            };
            replay::run_replay(&indexed, &options)
        }
        Command::Keywords {
            artifacts,
            sql,
            project,
            seed,
            details,
            positions,
            reference,
        } => {
            let (name, text) = match (sql, artifacts) {
                (Some(path), _) => {
                    let text = std::fs::read_to_string(&path)
                        .map_err(|error| format!("cannot read --sql: {error}"))?;
                    (path.display().to_string(), text)
                }
                (None, Some(artifacts)) => {
                    let indexed = load::load_artifacts(&artifacts, project.as_deref())?;
                    let (name, text) = keyword_run::find_model_sql(&indexed)?;
                    (name, text)
                }
                (None, None) => return Err("give --artifacts or --sql".into()),
            };
            let options = keyword_run::KeywordOptions {
                positions,
                seed,
                details: details.as_deref(),
                reference,
            };
            keyword_run::run_keywords(&text, &name, &options)
        }
        Command::Tokens {
            project,
            seed,
            details,
        } => tokens_run::run_tokens(&project, seed, details.as_deref()),
        Command::Types {
            artifacts,
            project,
            details,
        } => types_run::run_types(&types_run::TypesOptions {
            artifacts: &artifacts,
            project: project.as_deref(),
            details: details.as_deref(),
        }),
        Command::KeywordGate {
            artifacts,
            project,
            places,
            seed,
            details,
        } => keyword_gate::run_keyword_gate(&keyword_gate::GateOptions {
            artifacts: &artifacts,
            project: project.as_deref(),
            places_per_model: places,
            seed,
            details: details.as_deref(),
        }),
        Command::Compare {
            before,
            after,
            details,
        } => tokens_run::run_compare(&before, &after, details.as_deref()),
    }
}
