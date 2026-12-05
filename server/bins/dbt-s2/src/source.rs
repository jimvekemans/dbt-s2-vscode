//! Loading a project from `--project` (the embedded engine) or `--artifacts`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use miette::{IntoDiagnostic, miette};
use s2_catalog::Catalog;
use s2_engine::{
    COLUMNS_UNKNOWN_CODE, ConnectionStatus, EXPERIMENTAL_ADAPTERS_VARIABLE,
    EngineMessages, EngineOptions, EngineProject, EngineStats, EnvPlaceholder,
    NoteLevel, PackageInstall, gather_offline_environment, prepare_default_cache_dir,
    take_engine_notes,
};
use s2_graph::{IndexedProject, index_project};
use s2_live::{
    WarehouseAddress, apply_snapshot_to_project, describe_relation_without_columns,
    gather_relations_without_columns, prepare_snapshot_path, read_warehouse_snapshot,
};
use s2_project::{
    ArtifactProject, IntrospectedRelation, ProjectError, ProjectSnapshot,
    ProjectSource, SnapshotUpdate, SourceColumns,
};

use crate::cli::{
    Cli, Command, EngineArgs, InstallPackagesArg, SourceArgs, SourceColumnsArg,
    WarehouseColumnsArg,
};

pub struct LoadedProject {
    pub indexed: IndexedProject,
    /// Compiling (engine) or reading artifacts, re-renders included.
    pub source_time: Duration,
    pub trace_time: Duration,
    pub engine: Option<EngineStats>,
    /// Where live mode would connect; `--project` only.
    pub connection: Option<ConnectionStatus>,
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
    if let Command::Preview(args) = &cli.command {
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

/// The variable the fork needs to accept SingleStore is set by dbt-s2 itself and
/// not worth a word.
pub fn report_placeholders(placeholders: &[EnvPlaceholder], output: EngineOutput) {
    let worth_saying: Vec<&EnvPlaceholder> = placeholders
        .iter()
        .filter(|placeholder| placeholder.name != EXPERIMENTAL_ADAPTERS_VARIABLE)
        .collect();
    if output == EngineOutput::Nothing {
        if !worth_saying.is_empty() {
            eprintln!(
                "{} environment variables are not set; offline placeholders stand in.",
                worth_saying.len()
            );
        }
        return;
    }
    for placeholder in worth_saying {
        kit_log::warn(
            "environment variable not set; using an offline placeholder",
            &[
                ("variable", &placeholder.name),
                ("needed_by", &placeholder.needed_by),
            ],
        );
    }
}

/// With `Kept`, a `--project` uses the warehouse columns kept for its connection, and
/// says so once on stderr.
pub fn load_project(
    cli: &Cli,
    source: &SourceArgs,
    warehouse_columns: WarehouseColumnsArg,
    output: EngineOutput,
) -> miette::Result<LoadedProject> {
    let mut connection = None;
    let source_columns = match source.source_columns {
        SourceColumnsArg::Auto => SourceColumns::Auto,
        SourceColumnsArg::Complete => SourceColumns::Complete,
        SourceColumnsArg::Partial => SourceColumns::Partial,
    };
    let started = Instant::now();
    let (indexed, source_time, engine) = match (&source.project, &source.artifacts) {
        (Some(project), _) => {
            let options = prepare_engine_options(&source.engine, project)
                .messages(engine_messages(cli));
            let mut engine = EngineProject::open(options).into_diagnostic()?;
            let (mut indexed, mut source_time) =
                index_timed(&mut engine, source_columns)?;
            if warehouse_columns == WarehouseColumnsArg::Kept {
                let cache_dir = find_cache_dir(&source.engine, project);
                let started = Instant::now();
                if let Some(note) =
                    apply_kept_columns(&mut indexed, &mut engine, &cache_dir)?
                {
                    eprintln!("{note}");
                }
                source_time += started.elapsed();
            }
            report_engine_output(
                cli,
                &indexed,
                &engine.gather_introspected_relations(),
                output,
            );
            connection = engine.connection_details().ok();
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
        connection,
    })
}

/// Applies the kept file that matches the resolved connection; `None` when there is
/// none (or the profile cannot connect), and nothing changes.
fn apply_kept_columns(
    indexed: &mut IndexedProject,
    engine: &mut EngineProject,
    cache_dir: &Path,
) -> miette::Result<Option<String>> {
    let Ok(ConnectionStatus::Ready(details)) = engine.connection_details() else {
        return Ok(None);
    };
    let address = WarehouseAddress::of(&details);
    let path = prepare_snapshot_path(cache_dir, &address);
    if !path.exists() {
        return Ok(None);
    }
    let snapshot = match read_warehouse_snapshot(&path, &address) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            kit_log::warn("kept warehouse columns not used", &[("reason", &error)]);
            return Ok(None);
        }
    };
    apply_snapshot_to_project(indexed, engine, &snapshot).into_diagnostic()?;
    let read_at = chrono::DateTime::<chrono::Local>::from(snapshot.read_at);
    Ok(Some(format!(
        "Warehouse columns as of {} ({}@{}).",
        read_at.format("%Y-%m-%d %H:%M"),
        address.user,
        details.address()
    )))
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

/// What of the engine's findings a command prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineOutput {
    /// Relations without known columns, and with --verbose the fork's notes.
    Everything,
    NotesOnly,
    /// Nothing that could name the project's relations.
    Nothing,
}

/// Our line for each relation a macro asked about without known columns, and with
/// --verbose the fork's other warnings and errors, one line each.
pub fn report_engine_output(
    cli: &Cli,
    indexed: &IndexedProject,
    asked_by_macros: &[IntrospectedRelation],
    output: EngineOutput,
) {
    let notes = take_engine_notes();
    if output == EngineOutput::Nothing {
        return;
    }
    if output == EngineOutput::Everything {
        for relation in
            gather_relations_without_columns(&indexed.catalog, asked_by_macros)
        {
            eprintln!("{}", describe_relation_without_columns(&relation));
        }
    }
    for note in notes {
        if !cli.verbose || note.code == Some(COLUMNS_UNKNOWN_CODE) {
            continue;
        }
        let level = match note.level {
            NoteLevel::Warning => "warning",
            NoteLevel::Error => "error",
        };
        let code = note
            .code
            .map(|code| format!(" dbt{code}"))
            .unwrap_or_default();
        eprintln!("dbt engine {level}{code}: {}", note.message);
    }
}

/// `corpus --shadow-ddl` and `--explain-previews` may run on a project whose names
/// must not reach the terminal.
pub fn engine_output_of(cli: &Cli) -> EngineOutput {
    match &cli.command {
        Command::Corpus(args) if args.shadow_ddl.is_some() || args.explain_previews => {
            EngineOutput::Nothing
        }
        _ => EngineOutput::Everything,
    }
}

/// The engine's own output names the project's relations in its words: never
/// shown; `report_engine_output` says what matters.
pub fn engine_messages(_cli: &Cli) -> EngineMessages {
    EngineMessages::Hidden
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
