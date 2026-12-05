//! Throwaway spike (L0): does completion on half-typed SQL hold on real models, and can
//! a formatter's output be checked token by token? Stdout carries counts and timings
//! only; names go to `--details`.

mod keyword_run;
mod keywords;
mod load;
mod marker;
mod replay;
mod stats;
mod template;
mod tokens_run;
mod visible;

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
    /// Replay name positions forward and in place through the cursor marker.
    Replay {
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long, default_value_t = 20_000)]
        positions: usize,
    },
    /// Keywords the parser accepts at token boundaries of the largest model.
    Keywords {
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long, default_value_t = 300)]
        positions: usize,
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
            };
            replay::run_replay(&indexed, &options)
        }
        Command::Keywords { project, positions } => {
            let indexed =
                load::load_artifacts(&project.artifacts, project.project.as_deref())?;
            let options = keyword_run::KeywordOptions {
                positions,
                seed: project.seed,
                details: project.details.as_deref(),
            };
            keyword_run::run_keywords(&indexed, &options)
        }
        Command::Tokens {
            project,
            seed,
            details,
        } => tokens_run::run_tokens(&project, seed, details.as_deref()),
        Command::Compare {
            before,
            after,
            details,
        } => tokens_run::run_compare(&before, &after, details.as_deref()),
    }
}
