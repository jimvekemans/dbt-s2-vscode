//! Loading a project from `--project` (the embedded engine) or `--artifacts`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use miette::{IntoDiagnostic, miette};
use s2_catalog::{Catalog, ConversionLevel};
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
use crate::env_files::{
    Env, IgnoredNames, Origin, gather_env_file_candidates, read_env_files,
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

/// What `main` set up before the command read anything from the environment.
#[derive(Debug, Default)]
pub struct PreparedEnvironment {
    pub placeholders: Vec<EnvPlaceholder>,
    /// Variables a file set, and from which file.
    pub from_files: BTreeMap<String, Origin>,
    pub ignored: Vec<IgnoredNames>,
}

impl PreparedEnvironment {
    /// Where a variable's value came from; `None` when it is not set.
    pub fn find_origin(&self, name: &str) -> Option<Origin> {
        if let Some(origin) = self.from_files.get(name) {
            return Some(origin.clone());
        }
        let placeholder = self.placeholders.iter().any(|known| known.name == name);
        (!placeholder && std::env::var_os(name).is_some()).then_some(Origin::Shell)
    }
}

/// For a command with `--project`: the variables of the env files the editor reads,
/// then an offline placeholder for every variable the project still lacks. The fork
/// reads them from the process environment, and changing it is only sound while no
/// other thread reads it: call first in the command, where only its thread and the one
/// that waits for Ctrl-C exist, and that one never reads the environment.
pub fn prepare_environment(cli: &Cli) -> miette::Result<PreparedEnvironment> {
    let Some((engine, project)) = find_project(cli) else {
        return Ok(PreparedEnvironment::default());
    };
    if let Some(file) = engine
        .env_file
        .as_deref()
        .filter(|file| !file.as_os_str().is_empty())
    {
        std::fs::read_to_string(file).map_err(|error| {
            miette::miette!("cannot read the env file {}: {error}", file.display())
        })?;
    }
    let files =
        gather_env_file_candidates(Path::new("."), project, engine.env_file.as_deref());
    let shell: Env = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        })
        .collect();
    let read = read_env_files(&files, &shell);
    for (name, (value, _)) in &read.variables {
        // SAFETY: called first in the command: only its thread and the one that waits
        // for Ctrl-C exist, and that one never reads the environment.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    // SAFETY: as above. The editor sets it too: the fork refuses SingleStore without.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var(EXPERIMENTAL_ADAPTERS_VARIABLE, "true")
    };
    let placeholders =
        apply_offline_environment(&prepare_engine_options(engine, project))?;
    Ok(PreparedEnvironment {
        placeholders,
        from_files: read
            .variables
            .into_iter()
            .map(|(name, (_, origin))| (name, origin))
            .collect(),
        ignored: read.ignored,
    })
}

/// The engine settings and project folder of a command that compiles a `--project`.
fn find_project(cli: &Cli) -> Option<(&EngineArgs, &Path)> {
    match &cli.command {
        Command::Ping(args) => Some((&args.engine, args.project.as_path())),
        Command::Preview(args) => Some((&args.engine, args.project.as_path())),
        Command::Sync(args) => Some((&args.engine, args.project.as_path())),
        Command::Diagnose(args) => Some((&args.engine, args.project.as_path())),
        Command::Hover(args) | Command::Complete(args) => {
            Some((&args.engine, args.project.as_path()))
        }
        Command::Rename(args) => Some((&args.engine, args.project.as_path())),
        Command::Style(args) => Some((&args.engine, args.project.as_path())),
        Command::Sweep(args) => Some((&args.engine, args.project.as_path())),
        Command::Outcome(args) => Some((&args.engine, args.project.as_path())),
        command => {
            let source = command.source()?;
            Some((&source.engine, source.project.as_deref()?))
        }
    }
}

/// Sets the placeholders `options` need. Only sound while no other thread reads the
/// environment: call first in the command (see `prepare_environment`).
pub fn apply_offline_environment(
    options: &EngineOptions,
) -> miette::Result<Vec<EnvPlaceholder>> {
    let placeholders = gather_offline_environment(options).into_diagnostic()?;
    for placeholder in &placeholders {
        // SAFETY: every caller runs first in the command, see `prepare_environment`.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    Ok(placeholders)
}

/// One line per file, naming what it set that only the shell sets; never a value. Where
/// no name may reach the terminal, one line with the count.
pub fn report_ignored_variables(ignored: &[IgnoredNames], output: EngineOutput) {
    if output == EngineOutput::Nothing {
        if !ignored.is_empty() {
            eprintln!(
                "{} env files set variables that only your shell sets; they are ignored.",
                ignored.len()
            );
        }
        return;
    }
    for file in ignored {
        kit_log::warn(
            "env file variables ignored: only your shell sets PATH and names that start with LD_",
            &[
                ("file", &file.file.display()),
                ("variables", &file.names.join(",")),
            ],
        );
    }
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
pub fn apply_kept_columns(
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

/// How the warehouse converts values, as the kept warehouse columns of the resolved
/// connection say; `None` when none are kept or they do not say.
pub fn read_kept_conversion_level(
    engine: &EngineProject,
    cache_dir: &Path,
) -> Option<ConversionLevel> {
    let Ok(ConnectionStatus::Ready(details)) = engine.connection_details() else {
        return None;
    };
    let address = WarehouseAddress::of(&details);
    let path = prepare_snapshot_path(cache_dir, &address);
    read_warehouse_snapshot(&path, &address)
        .ok()?
        .conversion_level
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

/// `corpus --shadow-ddl`, `--explain-previews` and `sweep` may run on a project whose
/// names must not reach the terminal.
pub fn engine_output_of(cli: &Cli) -> EngineOutput {
    match &cli.command {
        Command::Corpus(args) if args.shadow_ddl.is_some() || args.explain_previews => {
            EngineOutput::Nothing
        }
        Command::Diagnose(args) if args.all => EngineOutput::Nothing,
        Command::Sweep(_) => EngineOutput::Nothing,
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
