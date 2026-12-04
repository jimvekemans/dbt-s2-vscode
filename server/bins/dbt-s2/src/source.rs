//! Loading a project from `--project` (the embedded engine) or `--artifacts`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use miette::{IntoDiagnostic, miette};
use s2_catalog::Catalog;
use s2_engine::{
    EngineOptions, EngineProject, EngineStats, EnvPlaceholder, PackageInstall,
    gather_offline_environment, prepare_default_cache_dir,
};
use s2_graph::{IndexedProject, index_project};
use s2_project::{
    ArtifactProject, IntrospectedRelation, ProjectError, ProjectSnapshot,
    ProjectSource, SnapshotUpdate, SourceColumns,
};

use crate::cli::{
    Cli, Command, EngineArgs, InstallPackagesArg, SourceArgs, SourceColumnsArg,
};

pub struct LoadedProject {
    pub indexed: IndexedProject,
    /// Compiling (engine) or reading artifacts, re-renders included.
    pub source_time: Duration,
    pub trace_time: Duration,
    pub engine: Option<EngineStats>,
}

/// Sets an offline placeholder for every variable `--project` needs and the
/// environment lacks. The fork reads them from the process environment, and changing
/// the environment is only sound while no other thread runs: call first in `main`.
pub fn prepare_offline_environment(cli: &Cli) -> miette::Result<Vec<EnvPlaceholder>> {
    if let Command::Ping(args) = &cli.command {
        return apply_offline_environment(&prepare_engine_options(
            &args.engine,
            &args.project,
        ));
    }
    if let Command::Sync(args) = &cli.command {
        return apply_offline_environment(&prepare_engine_options(
            &args.engine,
            &args.project,
        ));
    }
    let Some(source) = cli.command.source() else {
        return Ok(Vec::new());
    };
    let Some(project) = &source.project else {
        return Ok(Vec::new());
    };
    apply_offline_environment(&prepare_engine_options(&source.engine, project))
}

/// Sets the placeholders `options` need. Only sound while no other thread runs.
pub fn apply_offline_environment(
    options: &EngineOptions,
) -> miette::Result<Vec<EnvPlaceholder>> {
    let placeholders = gather_offline_environment(options).into_diagnostic()?;
    for placeholder in &placeholders {
        // SAFETY: every caller runs before any thread exists.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    Ok(placeholders)
}

pub fn report_placeholders(placeholders: &[EnvPlaceholder]) {
    for placeholder in placeholders {
        kit_log::warn(
            "environment variable not set; using an offline placeholder",
            &[
                ("variable", &placeholder.name),
                ("needed_by", &placeholder.needed_by),
            ],
        );
    }
}

pub fn load_project(cli: &Cli, source: &SourceArgs) -> miette::Result<LoadedProject> {
    let source_columns = match source.source_columns {
        SourceColumnsArg::Auto => SourceColumns::Auto,
        SourceColumnsArg::Complete => SourceColumns::Complete,
        SourceColumnsArg::Partial => SourceColumns::Partial,
    };
    let started = Instant::now();
    let (indexed, source_time, engine) = match (&source.project, &source.artifacts) {
        (Some(project), _) => {
            let options = prepare_engine_options(&source.engine, project);
            let mut engine = EngineProject::open(options).into_diagnostic()?;
            let (indexed, source_time) = index_timed(&mut engine, source_columns)?;
            (indexed, source_time, Some(engine.stats()))
        }
        (None, Some(artifacts)) => {
            let mut artifact_project = ArtifactProject::open(artifacts);
            if cli.project_dir.join("dbt_project.yml").is_file() {
                artifact_project =
                    artifact_project.with_project_directory(&cli.project_dir);
            }
            let (indexed, source_time) =
                index_timed(&mut artifact_project, source_columns)?;
            (indexed, source_time, None)
        }
        (None, None) => {
            return Err(miette!("give --project <dir> or --artifacts <dir>"));
        }
    };
    let trace_time = started.elapsed().saturating_sub(source_time);
    kit_log::debug(
        "project loaded",
        &[
            ("nodes", &indexed.snapshot.nodes.len()),
            ("source_ms", &source_time.as_millis()),
            ("trace_ms", &trace_time.as_millis()),
        ],
    );
    Ok(LoadedProject {
        indexed,
        source_time,
        trace_time,
        engine,
    })
}

fn index_timed(
    source: &mut dyn ProjectSource,
    source_columns: SourceColumns,
) -> miette::Result<(IndexedProject, Duration)> {
    let mut timed = TimedSource {
        inner: source,
        spent: Duration::ZERO,
    };
    let indexed = index_project(&mut timed, source_columns).into_diagnostic()?;
    Ok((indexed, timed.spent))
}

/// Where the engine writes for this project: `--cache-dir`, or the default.
pub fn find_cache_dir(engine: &EngineArgs, project: &Path) -> PathBuf {
    engine
        .cache_dir
        .clone()
        .unwrap_or_else(|| prepare_default_cache_dir(project))
}

pub fn prepare_engine_options(engine: &EngineArgs, project: &Path) -> EngineOptions {
    let cache_dir = find_cache_dir(engine, project);
    let package_install = match engine.install_packages {
        InstallPackagesArg::Never => PackageInstall::Never,
        InstallPackagesArg::WhenMissing => PackageInstall::WhenMissing,
    };
    let mut options = EngineOptions::for_project(project)
        .cache_in(&cache_dir)
        .install_packages(package_install);
    if let Some(profiles_dir) = &engine.profiles_dir {
        options = options.profiles_in(profiles_dir);
    }
    if let Some(target) = &engine.target {
        options = options.target(target);
    }
    if let Some(vars) = &engine.vars {
        options = options.vars(vars);
    }
    options
}

/// Measures the time spent inside the source, so compiling and tracing are reported
/// apart.
struct TimedSource<'a> {
    inner: &'a mut dyn ProjectSource,
    spent: Duration,
}

impl TimedSource<'_> {
    fn measure<T>(&mut self, call: impl FnOnce(&mut dyn ProjectSource) -> T) -> T {
        let started = Instant::now();
        let result = call(self.inner);
        self.spent += started.elapsed();
        result
    }
}

impl ProjectSource for TimedSource<'_> {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError> {
        self.measure(|source| source.load_project())
    }

    fn refresh_changed_files(
        &mut self,
        changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError> {
        self.measure(|source| source.refresh_changed_files(changed_files))
    }

    fn refresh_introspection(
        &mut self,
        catalog: &Catalog,
    ) -> Result<Option<SnapshotUpdate>, ProjectError> {
        self.measure(|source| source.refresh_introspection(catalog))
    }

    fn gather_introspected_relations(&self) -> Vec<IntrospectedRelation> {
        self.inner.gather_introspected_relations()
    }
}
