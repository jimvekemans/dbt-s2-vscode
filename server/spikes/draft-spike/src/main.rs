//! Throwaway spike: how close the engine's re-render of unsaved text (R) and the
//! transfer draft (T) come to the truth. Standard output carries counts and timings
//! only; names go to `--details`.

mod env_files;
mod literal;
mod measure;

use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::Parser;
use s2_engine::{
    EXPERIMENTAL_ADAPTERS_VARIABLE, EngineMessages, EngineOptions, EngineProject,
    gather_offline_environment, prepare_default_cache_dir,
};
use s2_graph::index_project;
use s2_project::{NodeKind, RenderVariant, SourceColumns};

use crate::env_files::{Env, gather_env_file_candidates, read_env_files};
use crate::measure::{Details, Model, measure_models, print_summary};

#[derive(Parser)]
#[command(about = "Re-render (R) against transfer draft (T) on a dbt project, offline")]
struct Cli {
    project: PathBuf,
    /// Engine cache directory (default: as dbt-s2).
    #[arg(long)]
    cache: Option<PathBuf>,
    /// Only the first n models by node id.
    #[arg(long)]
    limit: Option<usize>,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Named details (model names, error messages) go here, never to stdout.
    #[arg(long)]
    details: Option<PathBuf>,
    #[arg(long)]
    profiles_dir: Option<PathBuf>,
    #[arg(long)]
    target: Option<String>,
    #[arg(long)]
    vars: Option<String>,
    /// One more `.env` file, as `dbt-s2 --env-file`.
    #[arg(long)]
    env_file: Option<PathBuf>,
}

fn main() {
    let cli = Cli::parse();
    let options = prepare_options(&cli);
    let placeholders = prepare_environment(&cli, &options);
    let mut details = Details::open(cli.details.as_deref());

    let rss_at_start = read_resident_kib();
    let started = Instant::now();
    let mut engine = match EngineProject::open(options) {
        Ok(engine) => engine,
        Err(error) => fail(&mut details, "the engine did not open", &error),
    };
    let indexed = match index_project(&mut engine, SourceColumns::Auto) {
        Ok(indexed) => indexed,
        Err(error) => fail(&mut details, "the project did not load", &error),
    };
    let load_time = started.elapsed();

    let snapshot = &indexed.snapshot;
    let project_dir = engine.project_dir().to_path_buf();
    let models = snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Model)
        .collect::<Vec<_>>();
    let mut measured: Vec<Model> = Vec::new();
    let mut skipped = 0;
    for node in &models {
        let own = node.id.0.split('.').nth(1) == Some(snapshot.project_name.as_str());
        let template = node
            .file_path
            .as_ref()
            .filter(|_| own)
            .and_then(|file| std::fs::read_to_string(project_dir.join(file)).ok());
        let render = node.find_render(RenderVariant::Normal);
        match (template, render) {
            (Some(template), Some(render)) => measured.push(Model {
                node,
                template,
                render,
            }),
            _ => skipped += 1,
        }
    }
    if let Some(limit) = cli.limit {
        measured.truncate(limit);
    }

    println!("draft-spike: SQL for unsaved text, offline");
    println!(
        "  project        {:>6} nodes, {:>5} enabled models, {:>5} measured, {:>5} skipped (package, no template or no render)",
        snapshot.nodes.len(),
        models.len(),
        measured.len(),
        skipped
    );
    println!(
        "  method         R = in-memory re-render (EngineProject::render_unsaved), T = transfer draft from the stored render"
    );
    println!(
        "  load           {:>8.1} s (open + index), {} offline placeholders, seed {}",
        load_time.as_secs_f64(),
        placeholders,
        cli.seed
    );
    println!("  memory         VmRSS {:>8} KiB at start", rss_at_start);

    let summary = measure_models(&engine, &measured, cli.seed, &mut details);
    print_summary(&summary);
    details.finish();
}

fn prepare_options(cli: &Cli) -> EngineOptions {
    let cache = cli
        .cache
        .clone()
        .unwrap_or_else(|| prepare_default_cache_dir(&cli.project));
    let mut options = EngineOptions::for_project(&cli.project)
        .cache_in(&cache)
        .messages(EngineMessages::Hidden);
    if let Some(profiles_dir) = &cli.profiles_dir {
        options = options.profiles_in(profiles_dir);
    }
    if let Some(target) = &cli.target {
        options = options.target(target);
    }
    if let Some(vars) = &cli.vars {
        options = options.vars(vars);
    }
    options
}

/// As `dbt-s2`'s `prepare_environment`: env files, the adapter switch, offline
/// placeholders. Before any thread exists.
fn prepare_environment(cli: &Cli, options: &EngineOptions) -> usize {
    let files = gather_env_file_candidates(
        Path::new("."),
        &cli.project,
        cli.env_file.as_deref(),
    );
    let shell: Env = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        })
        .collect();
    for (name, (value, _)) in read_env_files(&files, &shell) {
        set_variable(&name, &value);
    }
    set_variable(EXPERIMENTAL_ADAPTERS_VARIABLE, "true");
    let placeholders = gather_offline_environment(options).unwrap_or_else(|error| {
        eprintln!(
            "cannot prepare the environment ({})",
            classify_open_error(&error.to_string())
        );
        std::process::exit(1);
    });
    for placeholder in &placeholders {
        set_variable(&placeholder.name, &placeholder.value);
    }
    placeholders.len()
}

fn set_variable(name: &str, value: &str) {
    // SAFETY: called from `main` before any thread exists.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var(name, value)
    };
}

fn fail(details: &mut Details, what: &str, error: &dyn std::fmt::Display) -> ! {
    let message = error.to_string();
    details.write(&format!("fatal\t{what}\t{message}"));
    details.finish();
    eprintln!("{what} ({}); see --details", classify_open_error(&message));
    std::process::exit(1);
}

fn classify_open_error(message: &str) -> &'static str {
    match message {
        m if m.contains("environment variable") => "missing environment variable",
        m if m.contains("packages") => "packages not installed",
        m if m.contains("dbt_project.yml") => "not a dbt project",
        _ => "other",
    }
}

pub fn read_resident_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|kib| kib.parse().ok())
        .unwrap_or(0)
}
