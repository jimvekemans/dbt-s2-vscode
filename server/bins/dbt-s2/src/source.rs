//! Loading a project from `--project` (the embedded engine) or `--artifacts`.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use miette::{IntoDiagnostic, miette};
use s2_catalog::Catalog;
use s2_engine::{
    EngineOptions, EngineProject, EngineStats, EnvPlaceholder, PackageInstall,
    gather_offline_environment,
};
use s2_graph::{IndexedProject, index_project};
use s2_project::{
    ArtifactProject, ProjectError, ProjectSnapshot, ProjectSource, SnapshotUpdate,
    SourceColumns,
};

use crate::cli::{Cli, InstallPackagesArg, SourceArgs, SourceColumnsArg};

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
    let Some(source) = cli.command.source() else {
        return Ok(Vec::new());
    };
    let Some(project) = &source.project else {
        return Ok(Vec::new());
    };
    let placeholders =
        gather_offline_environment(&prepare_engine_options(source, project))
            .into_diagnostic()?;
    for placeholder in &placeholders {
        // SAFETY: called at the start of `main`, before any thread exists.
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
            let options = prepare_engine_options(source, project);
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

fn prepare_engine_options(source: &SourceArgs, project: &Path) -> EngineOptions {
    let engine = &source.engine;
    let cache_dir = engine
        .cache_dir
        .clone()
        .unwrap_or_else(|| prepare_default_cache_dir(project));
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

/// `~/.cache/dbt-s2/projects/<folder>-<hash of the full path>`.
fn prepare_default_cache_dir(project: &Path) -> PathBuf {
    let full_path = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let mut hasher = DefaultHasher::new();
    full_path.hash(&mut hasher);
    let folder = full_path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".to_string());
    let cache_root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache"))
        })
        .unwrap_or_else(std::env::temp_dir);
    cache_root
        .join("dbt-s2/projects")
        .join(format!("{folder}-{:016x}", hasher.finish()))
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
}
