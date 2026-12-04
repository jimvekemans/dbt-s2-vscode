//! Times a warm refresh: index a project, then edit one model file and let the
//! engine recompile it and the lineage graph re-trace what changed.
//!
//! cargo run --release -p s2-engine --example warm_refresh -- \
//!     <project dir> <model file> <cache dir> [rounds]
//!
//! Each round appends a comment line to the model file and refreshes; the file is
//! restored (and refreshed once more) at the end.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use s2_catalog::Catalog;
use s2_engine::{EngineOptions, EngineProject, gather_offline_environment};
use s2_graph::index_project;
use s2_project::{
    ProjectError, ProjectSnapshot, ProjectSource, SnapshotUpdate, SourceColumns,
};

/// The engine, with the time spent compiling counted apart from tracing.
struct TimedEngine {
    engine: EngineProject,
    compiling: Duration,
}

impl TimedEngine {
    fn measure<T>(&mut self, call: impl FnOnce(&mut EngineProject) -> T) -> T {
        let started = Instant::now();
        let result = call(&mut self.engine);
        self.compiling += started.elapsed();
        result
    }
}

impl ProjectSource for TimedEngine {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError> {
        self.measure(|engine| engine.load_project())
    }

    fn refresh_changed_files(
        &mut self,
        changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError> {
        self.measure(|engine| engine.refresh_changed_files(changed_files))
    }

    fn refresh_introspection(
        &mut self,
        catalog: &Catalog,
    ) -> Result<Option<SnapshotUpdate>, ProjectError> {
        self.measure(|engine| engine.refresh_introspection(catalog))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [project, model_file, cache_dir, rest @ ..] = arguments.as_slice() else {
        return Err("give <project dir> <model file> <cache dir> [rounds]".into());
    };
    let rounds: u32 = rest.first().map_or(Ok(3), |text| text.parse())?;
    let model_file = PathBuf::from(model_file);
    let options =
        EngineOptions::for_project(Path::new(project)).cache_in(Path::new(cache_dir));
    for placeholder in gather_offline_environment(&options)? {
        // SAFETY: before any other thread exists.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }

    let started = Instant::now();
    let mut engine = TimedEngine {
        engine: EngineProject::open(options)?,
        compiling: Duration::ZERO,
    };
    let mut indexed = index_project(&mut engine, SourceColumns::Auto)?;
    println!(
        "cold: {:.2?} for {} nodes ({:.2?} compiling)",
        started.elapsed(),
        indexed.snapshot.nodes.len(),
        engine.compiling
    );

    let original = std::fs::read_to_string(&model_file)?;
    let mut timings = Vec::new();
    for round in 1..=rounds {
        std::fs::write(
            &model_file,
            format!("{original}\n-- warm refresh {round}\n"),
        )?;
        engine.compiling = Duration::ZERO;
        let started = Instant::now();
        let report = indexed
            .refresh_changed_files(&mut engine, std::slice::from_ref(&model_file))?;
        let elapsed = started.elapsed();
        println!(
            "round {round}: {elapsed:.2?} ({:.2?} compiling), {} nodes retraced",
            engine.compiling,
            report.retraced.len()
        );
        timings.push(elapsed);
    }
    std::fs::write(&model_file, &original)?;
    let started = Instant::now();
    indexed.refresh_changed_files(&mut engine, &[model_file])?;
    println!("restore: {:.2?}", started.elapsed());
    println!("warm median: {:.2?}", median(timings));
    Ok(())
}

fn median(mut timings: Vec<Duration>) -> Duration {
    timings.sort();
    timings.get(timings.len() / 2).copied().unwrap_or_default()
}
