//! `EngineProject`: the `ProjectSource` adapter over the in-process fork.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dbt_clap_core::{CliParser, CliParserFactory as _, from_lib};
use dbt_common::FsError;
use dbt_common::cancellation::CancellationTokenSource;
use dbt_compilation::traits::{CompilationCache, CompiledProject};
use dbt_features::cli::DefaultCliParserFactory;
use dbt_features::feature_stack::{FeatureStack, FeatureStackConfig};
use dbt_features::feature_stack_builder::FeatureStackBuilder;
use dbt_jinja_utils::listener::DefaultJinjaTypeCheckEventListenerFactory;

use s2_catalog::Catalog;
use s2_project::{
    IntrospectedRelation, LoadProblem, Materialization, NodeId, NodeKind, ProjectError,
    ProjectSnapshot, ProjectSource, RenderVariant, SnapshotUpdate, SourceColumns,
    gather_changed_nodes, gather_declared_schemas,
};

use crate::buffer::{
    BufferFailure, BufferSpanFactory, describe_render_failure, render_buffer_text,
};
use crate::client::{CatalogAdapterFactory, CatalogClient};
use crate::connection::{
    ConnectionStatus, ProfileCapture, ResolvedProfile, gather_target_names,
    prepare_connection_status,
};
use crate::driver::{
    CompiledPass, Driver, PassArgs, RenderedPass, Schedule, evict_renders,
    is_cache_error, is_no_files_changed,
};
use crate::environment::{
    NamedValues, NamedVariables, check_environment, check_gitignore,
    gather_environment_variables, gather_package_variables, gather_shown_names,
    read_properties_reading_environment,
};
use crate::packages::{check_packages, find_install_path};
use crate::reads::{
    ReachingMacros, mentions_env_var, mentions_node_attribute, reaches_environment,
};
use crate::reported::{
    Reparsed, ReportedProblems, gather_located_errors, take_reported_errors,
};
use crate::runtime::{prepare_tracing, run_on_engine};
use crate::snapshot::{
    NO_SQL, RenderStore, find_template_path, gather_changed_schedule,
    gather_ephemeral_dependents, gather_rendered_nodes, gather_schedule,
    has_incremental_models, prepare_base_snapshot, prepare_compiled_path,
    prepare_render,
};
use crate::spans::{Selection, SpanCtxFactory, SpanRecordingFactory};
use crate::{
    BufferRender, CannotRender, EngineError, EngineOptions, ProjectFolders,
    RelationNames,
};

const NORMAL_TARGET: &str = "target";
const FULL_REFRESH_TARGET: &str = "target_full_refresh";
const LOG_DIRECTORY: &str = "logs";
/// An explicit selection also sets aside a `default: true` selector from
/// selectors.yml, which may leave models out.
const EVERY_MODEL: [&str; 5] = [
    "--select",
    "resource_type:model",
    "resource_type:snapshot",
    "--indirect-selection",
    "empty",
];
const INCREMENTAL_MODELS: [&str; 5] = [
    "--full-refresh",
    "--select",
    "config.materialized:incremental",
    "--indirect-selection",
    "empty",
];

/// A macro the project can call, as the engine read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroFact {
    pub name: String,
    /// `dbt` for what dbt itself defines, else the package's or the project's name.
    pub package: String,
    pub kind: MacroFactKind,
    /// As the header writes them: `model_name`, `key='a'`.
    pub parameters: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroFactKind {
    Macro,
    Materialization,
    Test,
}

/// What the engine did, for reports and the status bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EngineStats {
    pub full_loads: usize,
    pub incremental_compiles: usize,
    pub introspection_renders: usize,
    pub questions_answered: usize,
    /// Changed answers to questions asked outside any render: no node to re-render.
    pub unattributed_changed_answers: usize,
    /// Statements the fork tried to execute (hooks, `run_query`); none ran.
    pub statements_received: usize,
    pub last_compile_time: Duration,
}

struct Loaded {
    compiled: Arc<CompiledPass>,
    normal_cache: Arc<dyn CompilationCache>,
    full_refresh_cache: Option<Arc<dyn CompilationCache>>,
    /// Nodes without renders, as last resolved.
    base: ProjectSnapshot,
    store: RenderStore,
    snapshot: ProjectSnapshot,
}

pub struct EngineProject {
    project_dir: PathBuf,
    environment_names: Option<BTreeSet<String>>,
    profiles_path: PathBuf,
    profile: Arc<ProfileCapture>,
    install_path: PathBuf,
    normal_args: Arc<PassArgs>,
    full_refresh_args: Arc<PassArgs>,
    driver: Arc<Driver>,
    client: Arc<CatalogClient>,
    spans: Arc<SpanRecordingFactory>,
    loaded: Option<Loaded>,
    stats: EngineStats,
    last_rendered: Vec<(RenderVariant, PathBuf)>,
    reported: ReportedProblems,
    _cancellation: CancellationTokenSource,
}

impl EngineProject {
    /// Checks the project, environment and packages, and wires the fork; compiles
    /// nothing yet. Hooks are always skipped, usage statistics and the version check
    /// are off, and the fork writes only under the cache directory (plus the one
    /// `.gitignore` line its loader adds to an existing `.gitignore`).
    pub fn open(options: EngineOptions) -> Result<EngineProject, EngineError> {
        let project_dir = standardize_project_dir(options.project_dir())?;
        let cache_dir = prepare_cache_dir(options.cache_dir.as_deref())?;
        check_environment(&options)?;
        check_gitignore(&project_dir)?;
        check_packages(&project_dir, options.package_install)?;

        let parser = DefaultCliParserFactory.create("dbt-oss", "2.0.11");
        let normal_args = prepare_pass_args(
            &parser,
            &options,
            &project_dir,
            &cache_dir.join(NORMAL_TARGET),
            &cache_dir,
            &EVERY_MODEL,
        )?;
        let full_refresh_args = prepare_pass_args(
            &parser,
            &options,
            &project_dir,
            &cache_dir.join(FULL_REFRESH_TARGET),
            &cache_dir,
            &INCREMENTAL_MODELS,
        )?;
        let tracing = prepare_tracing(&parser, &normal_args, options.messages)?;

        let client = Arc::new(CatalogClient::new());
        let profile = Arc::new(ProfileCapture::default());
        let spans = Arc::new(SpanRecordingFactory::new(client.clone()));
        let feature_stack = prepare_feature_stack(tracing, &client, &profile, &spans);
        let cancellation = CancellationTokenSource::new();
        let driver = Arc::new(Driver {
            feature_stack,
            type_checking: Arc::new(
                DefaultJinjaTypeCheckEventListenerFactory::default(),
            ),
            token: cancellation.token(),
        });
        Ok(EngineProject {
            install_path: find_install_path(&project_dir),
            environment_names: options.environment_names.clone(),
            project_dir,
            profiles_path: options.profiles_dir().join("profiles.yml"),
            profile,
            normal_args: Arc::new(normal_args),
            full_refresh_args: Arc::new(full_refresh_args),
            driver,
            client,
            spans,
            loaded: None,
            stats: EngineStats::default(),
            last_rendered: Vec::new(),
            reported: ReportedProblems::default(),
            _cancellation: cancellation,
        })
    }

    pub fn stats(&self) -> EngineStats {
        EngineStats {
            questions_answered: self.client.questions_answered(),
            statements_received: self.client.statements_received(),
            ..self.stats
        }
    }

    pub fn project_dir(&self) -> &Path {
        &self.project_dir
    }

    /// The project's folders as its `dbt_project.yml` names them, project-relative;
    /// `None` before the first load.
    pub fn gather_project_folders(&self) -> Option<ProjectFolders> {
        let loaded = self.loaded.as_ref()?;
        let config = &loaded
            .compiled
            .project
            .resolved_state()
            .runtime_config
            .inner;
        let paths = |found: &[String]| found.iter().map(PathBuf::from).collect();
        Some(ProjectFolders {
            models: paths(&config.model_paths),
            macros: paths(&config.macro_paths),
            tests: paths(&config.test_paths),
            snapshots: paths(&config.snapshot_paths),
            analyses: paths(&config.analysis_paths),
            packages: PathBuf::from(&config.packages_install_path),
        })
    }

    /// Every macro the project can call, its packages' and dbt's own included, by
    /// name; empty before the first load.
    pub fn gather_macro_names(&self) -> Vec<String> {
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        let macros = &loaded.compiled.project.resolved_state().macros.macros;
        let names: BTreeSet<String> =
            macros.values().map(|found| found.name.clone()).collect();
        names.into_iter().collect()
    }

    /// Every macro the project can call, with the package it comes from and the
    /// parameters as its header writes them; by name, then package; empty before the
    /// first load.
    pub fn gather_macro_facts(&self) -> Vec<MacroFact> {
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        let macros = &loaded.compiled.project.resolved_state().macros.macros;
        let mut facts: Vec<MacroFact> = macros
            .values()
            .map(|found| MacroFact {
                name: found.name.clone(),
                package: found.package_name.clone(),
                kind: read_macro_kind(&found.macro_sql),
                parameters: read_macro_parameters(&found.macro_sql, &found.name)
                    .unwrap_or_else(|| {
                        found.args.iter().map(|arg| arg.name.clone()).collect()
                    }),
            })
            .collect();
        facts.sort_by(|left, right| {
            (&left.name, &left.package).cmp(&(&right.name, &right.package))
        });
        facts
    }

    /// Template files the fork really rendered (not served from its render cache) in
    /// the last load, refresh or introspection re-render, project-relative.
    pub fn last_rendered_files(&self) -> &[(RenderVariant, PathBuf)] {
        &self.last_rendered
    }

    /// Where each enabled model, seed and snapshot lives under the target the project
    /// was opened with: the project resolved, no model rendered.
    pub fn list_relation_names(&mut self) -> Result<RelationNames, EngineError> {
        let compiled = match self.compile(None)? {
            Ok(compiled) => compiled,
            Err(error) => return Err(self.load_error(&error)),
        };
        self.gather_relation_names(&compiled.project)
    }

    /// Where each model lives under the target the project was opened with, and where
    /// live mode would connect there: one resolve answers both, no model rendered.
    pub fn resolve_target(
        &mut self,
    ) -> Result<(RelationNames, ConnectionStatus), EngineError> {
        let compiled = match self.compile(None)? {
            Ok(compiled) => compiled,
            Err(error) => return Err(self.load_error(&error)),
        };
        let names = self.gather_relation_names(&compiled.project)?;
        let connection = self.describe_connection(&compiled.project)?;
        Ok((names, connection))
    }

    fn gather_relation_names(
        &self,
        compiled: &Arc<dyn CompiledProject>,
    ) -> Result<RelationNames, EngineError> {
        let target = compiled.resolved_state().dbt_profile.target.clone();
        let base = prepare_base_snapshot(
            compiled.as_ref(),
            &self.project_dir,
            self.environment_names.as_ref(),
        )?;
        let relations = base
            .enabled_nodes()
            .filter(|node| {
                matches!(
                    node.kind,
                    NodeKind::Model | NodeKind::Seed | NodeKind::Snapshot
                )
            })
            .filter(|node| node.config.materialization != Materialization::Ephemeral)
            .map(|node| (node.id.clone(), node.relation.clone()))
            .collect();
        Ok(RelationNames { target, relations })
    }

    /// Where live mode would connect, from the profile the fork resolved. Resolves the
    /// project first when nothing is loaded yet (no models are rendered for it).
    pub fn connection_details(&self) -> Result<ConnectionStatus, EngineError> {
        let compiled = match &self.loaded {
            Some(loaded) => loaded.compiled.project.clone(),
            None => match self.compile(None)? {
                Ok(compiled) => compiled.project,
                Err(error) => return Err(self.compile_error(&error)),
            },
        };
        self.describe_connection(&compiled)
    }

    fn describe_connection(
        &self,
        compiled: &Arc<dyn CompiledProject>,
    ) -> Result<ConnectionStatus, EngineError> {
        let dbt_profile = &compiled.resolved_state().dbt_profile;
        // Adapters are created when models render; a project only resolved has none
        // yet, so its mapping is made the way the fork makes it for `create_adapter`.
        let (adapter_type, mapping) = match self.profile.last() {
            Some(captured) => captured,
            None => {
                let mapping =
                    dbt_profile
                        .default_db_config()
                        .to_mapping()
                        .map_err(|error| EngineError::Compile {
                            project: self.project_dir.clone(),
                            message: format!(
                                "cannot read the connection profile: {error}"
                            ),
                        })?;
                (dbt_profile.default_adapter, mapping)
            }
        };
        let profiles_yml =
            std::fs::read_to_string(&self.profiles_path).map_err(|error| {
                EngineError::Read {
                    path: self.profiles_path.clone(),
                    reason: error.to_string(),
                }
            })?;
        let resolved = ResolvedProfile {
            profile: &dbt_profile.profile,
            target: &dbt_profile.target,
            adapter_type,
            mapping: &mapping,
            profiles_yml: &profiles_yml,
        };
        Ok(prepare_connection_status(&resolved, &|name| {
            std::env::var(name).ok()
        }))
    }

    fn load_everything(&mut self) -> Result<ProjectSnapshot, EngineError> {
        let started = Instant::now();
        self.set_variant(RenderVariant::Normal);
        let compiled = match self.compile(None)? {
            Ok(compiled) => compiled,
            Err(error) => return Err(self.load_error(&error)),
        };
        let mut base = prepare_base_snapshot(
            compiled.project.as_ref(),
            &self.project_dir,
            self.environment_names.as_ref(),
        )?;
        self.note_ephemerals(&base);
        base.load_problems = self.update_load_problems(None, Reparsed::Everything);
        self.client.update_relations(&base);
        self.client
            .update_catalog(self.prepare_introspection_catalog(&base));
        let compiled = Arc::new(compiled);
        let mut store = RenderStore::default();
        self.spans.set_selection(Selection::Record);
        let normal = self
            .render(RenderVariant::Normal, &compiled, Schedule::Selected, None)
            .map_err(|error| attach_problems(error, &base.load_problems));
        self.spans.set_selection(Selection::KeepRecorded);
        let normal = normal?;
        self.update_store(&mut store, &base, RenderVariant::Normal, &normal);
        let mut full_refresh_cache = None;
        if has_incremental_models(&base) {
            let schedule = schedule_variant(&base, RenderVariant::FullRefresh);
            self.spans.set_selection(Selection::Record);
            let pass = self
                .render(RenderVariant::FullRefresh, &compiled, schedule, None)
                .map_err(|error| attach_problems(error, &base.load_problems));
            self.spans.set_selection(Selection::KeepRecorded);
            let pass = pass?;
            self.update_store(&mut store, &base, RenderVariant::FullRefresh, &pass);
            full_refresh_cache = Some(pass.cache);
        }
        let sources = self.spans.find_sources();
        let snapshot = store.assemble(
            &base,
            &self.project_dir,
            &sources.reaching_macros,
            &sources.target_names,
            self.environment_names.as_ref(),
        );
        self.loaded = Some(Loaded {
            compiled,
            normal_cache: normal.cache,
            full_refresh_cache,
            base,
            store,
            snapshot: snapshot.clone(),
        });
        self.stats.full_loads += 1;
        self.stats.last_compile_time = started.elapsed();
        self.last_rendered = self.spans.take_rendered_files();
        Ok(snapshot)
    }

    /// Where the SQL of the ephemeral models comes from, for the renders that read them.
    fn note_ephemerals(&self, base: &ProjectSnapshot) {
        let ephemerals: BTreeMap<String, PathBuf> = base
            .nodes
            .values()
            .filter(|node| node.is_ephemeral())
            .filter_map(|node| Some((node.id.0.clone(), node.file_path.clone()?)))
            .collect();
        self.spans
            .update_sources(|sources| sources.ephemerals = ephemerals);
    }

    /// YAML-declared sources and seeds, under the warehouse columns the client already
    /// had: those outrank YAML and survive a reload.
    fn prepare_introspection_catalog(&self, base: &ProjectSnapshot) -> Catalog {
        let mut catalog = self.client.gather_warehouse_schemas();
        let declared = gather_declared_schemas(base, SourceColumns::Complete);
        for (key, schema) in declared.relations() {
            catalog.update_or_create_relation(key.clone(), schema.clone());
        }
        catalog
    }

    /// `Ok(None)`: no file changed since the last compile.
    fn recompile(&mut self) -> Result<Option<SnapshotUpdate>, EngineError> {
        let Some(loaded) = self.loaded.as_ref() else {
            return self.reload().map(Some);
        };
        let started = Instant::now();
        self.set_variant(RenderVariant::Normal);
        let previous = loaded.compiled.project.clone();
        let compiled = match self.compile(Some(previous))? {
            Ok(compiled) => compiled,
            Err(error) if is_no_files_changed(&error) => {
                self.last_rendered = self.spans.take_rendered_files();
                return Ok(None);
            }
            Err(error) if is_cache_error(&error) => return self.reload().map(Some),
            Err(error) => {
                let problems =
                    self.update_load_problems(Some(&error), Reparsed::Nothing);
                if problems.is_empty() {
                    return Err(self.compile_error(&error));
                }
                return Ok(Some(self.keep_previous_snapshot(problems)));
            }
        };
        let mut loaded = self.loaded.take().expect("checked above");
        let mut base = prepare_base_snapshot(
            compiled.project.as_ref(),
            &self.project_dir,
            self.environment_names.as_ref(),
        )?;
        self.note_ephemerals(&base);
        base.load_problems = self
            .update_load_problems(None, Reparsed::ChangedFiles { now_loaded: &base });
        self.client.update_relations(&base);
        let changed: BTreeSet<NodeId> = match &compiled.changes {
            Some(changes) => changes
                .changed_nodes()
                .iter()
                .cloned()
                .map(NodeId)
                .collect(),
            None => BTreeSet::new(),
        };
        let compiled = Arc::new(compiled);
        let result = self.render_changes(&mut loaded, &base, &compiled, &changed);
        let previous_snapshot = loaded.snapshot.clone();
        if let Err(error) = result {
            self.loaded = Some(loaded);
            return match attach_problems(error, &base.load_problems) {
                EngineError::Reported { problems, .. } => {
                    Ok(Some(self.keep_previous_snapshot(problems)))
                }
                error => Err(error),
            };
        }
        loaded.store.retain_nodes(&base);
        let sources = self.spans.find_sources();
        loaded.snapshot = loaded.store.assemble(
            &base,
            &self.project_dir,
            &sources.reaching_macros,
            &sources.target_names,
            self.environment_names.as_ref(),
        );
        loaded.base = base;
        loaded.compiled = compiled;
        let update = SnapshotUpdate {
            changed_nodes: gather_changed_nodes(
                Some(&previous_snapshot),
                &loaded.snapshot,
            ),
            snapshot: loaded.snapshot.clone(),
        };
        self.loaded = Some(loaded);
        self.stats.incremental_compiles += 1;
        self.stats.last_compile_time = started.elapsed();
        self.last_rendered = self.spans.take_rendered_files();
        Ok(Some(update))
    }

    /// The previous load stays after a pass that failed on errors the fork reported
    /// against files; its snapshot carries them.
    fn keep_previous_snapshot(&mut self, problems: Vec<LoadProblem>) -> SnapshotUpdate {
        let loaded = self.loaded.as_mut().expect("kept on failure");
        loaded.snapshot.load_problems = problems;
        self.last_rendered = self.spans.take_rendered_files();
        SnapshotUpdate {
            snapshot: loaded.snapshot.clone(),
            changed_nodes: Vec::new(),
        }
    }

    fn render_changes(
        &self,
        loaded: &mut Loaded,
        base: &ProjectSnapshot,
        compiled: &Arc<CompiledPass>,
        changed: &BTreeSet<NodeId>,
    ) -> Result<(), EngineError> {
        let dependents = gather_ephemeral_dependents(base, changed);
        let evicted: Vec<String> = dependents.iter().map(|id| id.0.clone()).collect();
        evict_renders(&loaded.normal_cache, &evicted);
        let schedule = match (dependents.is_empty(), compiled.changes.as_deref()) {
            (true, Some(changes)) => Schedule::Changes(gather_changed_schedule(
                base,
                changes.changed_files().iter().map(|file| file.as_path()),
                changes.impacted_nodes(),
            )),
            (true, None) => Schedule::Selected,
            (false, _) => Schedule::Nodes(gather_schedule(
                base,
                changed.iter().chain(&dependents).cloned(),
            )),
        };
        let cache = Some(loaded.normal_cache.clone());
        let normal = self.render(RenderVariant::Normal, compiled, schedule, cache)?;
        self.update_store(&mut loaded.store, base, RenderVariant::Normal, &normal);
        loaded.normal_cache = normal.cache;
        if !has_incremental_models(base) {
            loaded.full_refresh_cache = None;
            return Ok(());
        }
        if let Some(cache) = &loaded.full_refresh_cache {
            evict_renders(cache, &evicted);
        }
        let cache = loaded.full_refresh_cache.clone();
        let schedule = schedule_variant(base, RenderVariant::FullRefresh);
        let pass =
            self.render(RenderVariant::FullRefresh, compiled, schedule, cache)?;
        self.update_store(&mut loaded.store, base, RenderVariant::FullRefresh, &pass);
        loaded.full_refresh_cache = Some(pass.cache);
        Ok(())
    }

    /// When the fork stops on errors it reported against files, the previous load
    /// stays, with those errors.
    fn reload(&mut self) -> Result<SnapshotUpdate, EngineError> {
        let previous = self.loaded.take();
        let error = match self.load_everything() {
            Ok(snapshot) => {
                let previous = previous.map(|loaded| loaded.snapshot);
                return Ok(SnapshotUpdate {
                    changed_nodes: gather_changed_nodes(previous.as_ref(), &snapshot),
                    snapshot,
                });
            }
            Err(error) => error,
        };
        match (previous, error) {
            (Some(previous), EngineError::Reported { problems, .. }) => {
                self.loaded = Some(previous);
                Ok(self.keep_previous_snapshot(problems))
            }
            (_, error) => Err(error),
        }
    }

    fn rerender_for_introspection(
        &mut self,
        catalog: &Catalog,
    ) -> Result<Option<SnapshotUpdate>, EngineError> {
        let Some(mut loaded) = self.loaded.take() else {
            return Ok(None);
        };
        self.client.update_catalog(catalog.clone());
        let (changed_files, unattributed) = self.client.gather_changed_answers();
        self.stats.unattributed_changed_answers += unattributed;
        if changed_files.is_empty() {
            self.loaded = Some(loaded);
            return Ok(None);
        }
        let result = self.rerender_files(&mut loaded, &changed_files);
        let previous_snapshot = loaded.snapshot.clone();
        if let Err(error) = result {
            self.loaded = Some(loaded);
            return Err(error);
        }
        let sources = self.spans.find_sources();
        loaded.snapshot = loaded.store.assemble(
            &loaded.base,
            &self.project_dir,
            &sources.reaching_macros,
            &sources.target_names,
            self.environment_names.as_ref(),
        );
        let update = SnapshotUpdate {
            changed_nodes: gather_changed_nodes(
                Some(&previous_snapshot),
                &loaded.snapshot,
            ),
            snapshot: loaded.snapshot.clone(),
        };
        self.loaded = Some(loaded);
        self.stats.introspection_renders += 1;
        self.last_rendered = self.spans.take_rendered_files();
        Ok(Some(update))
    }

    fn rerender_files(
        &self,
        loaded: &mut Loaded,
        changed_files: &[(RenderVariant, PathBuf)],
    ) -> Result<(), EngineError> {
        // The project's own changes were rendered already; only evictions matter now.
        let compiled = Arc::new(CompiledPass {
            project: loaded.compiled.project.clone(),
            changes: None,
        });
        for variant in [RenderVariant::Normal, RenderVariant::FullRefresh] {
            let files: Vec<&PathBuf> = changed_files
                .iter()
                .filter(|(changed_variant, _)| *changed_variant == variant)
                .map(|(_, file)| file)
                .collect();
            let nodes: BTreeSet<NodeId> = loaded
                .base
                .enabled_nodes()
                .filter(|node| {
                    node.file_path
                        .as_ref()
                        .is_some_and(|path| files.contains(&path))
                })
                .map(|node| node.id.clone())
                .collect();
            let cache = match variant {
                RenderVariant::Normal => Some(loaded.normal_cache.clone()),
                RenderVariant::FullRefresh => loaded.full_refresh_cache.clone(),
            };
            let Some(cache) = cache.filter(|_| !nodes.is_empty()) else {
                continue;
            };
            let dependents = gather_ephemeral_dependents(&loaded.base, &nodes);
            let evicted: Vec<String> = nodes
                .iter()
                .chain(&dependents)
                .map(|id| id.0.clone())
                .collect();
            evict_renders(&cache, &evicted);
            let scheduled =
                gather_schedule(&loaded.base, nodes.into_iter().chain(dependents));
            let schedule = Schedule::Nodes(scheduled);
            let pass = self.render(variant, &compiled, schedule, Some(cache))?;
            self.update_store(&mut loaded.store, &loaded.base, variant, &pass);
            match variant {
                RenderVariant::Normal => loaded.normal_cache = pass.cache,
                RenderVariant::FullRefresh => {
                    loaded.full_refresh_cache = Some(pass.cache)
                }
            }
        }
        Ok(())
    }

    fn compile(
        &self,
        previous: Option<Arc<dyn dbt_compilation::traits::CompiledProject>>,
    ) -> Result<Result<CompiledPass, Box<FsError>>, EngineError> {
        // Whatever an earlier pass reported and nobody took is out of date now.
        let _ = take_reported_errors(self.normal_args.arg.io.invocation_id.as_u128());
        if let Ok(project_yml) =
            std::fs::read_to_string(self.project_dir.join("dbt_project.yml"))
        {
            let mut variables = gather_environment_variables(&project_yml);
            variables.extend(gather_package_variables(&self.install_path));
            let properties_read =
                read_properties_reading_environment(&self.project_dir, &variables);
            let named = NamedVariables::scan(&self.project_dir);
            self.spans.update_sources(|sources| {
                sources.variables = variables;
                sources.properties_read = properties_read;
                sources.named = named;
            });
        }
        let future = self
            .driver
            .clone()
            .compile(self.normal_args.clone(), previous);
        let compiled = run_on_engine("compiling", future);
        if let Ok(Ok(pass)) = &compiled {
            let macros = gather_macros_reading_environment(pass.project.as_ref());
            let attribute_macros =
                gather_macros_reading_the_node(pass.project.as_ref());
            let variables = self.spans.find_sources().variables.clone();
            let reaching = gather_macros_reaching_environment(
                pass.project.as_ref(),
                &variables,
                &pass.project.root_project().name,
            );
            let target_names = gather_target_names(pass.project.as_ref());
            self.spans.update_sources(|sources| {
                sources.macros = macros;
                sources.attribute_macros = attribute_macros;
                sources.reaching_macros = reaching;
                sources.target_names = target_names;
            });
        }
        compiled
    }

    fn render(
        &self,
        variant: RenderVariant,
        compiled: &Arc<CompiledPass>,
        schedule: Schedule,
        previous_cache: Option<Arc<dyn CompilationCache>>,
    ) -> Result<RenderedPass, EngineError> {
        self.set_variant(variant);
        let args = match variant {
            RenderVariant::Normal => self.normal_args.clone(),
            RenderVariant::FullRefresh => self.full_refresh_args.clone(),
        };
        let future = self.driver.clone().render(
            args,
            compiled.clone(),
            schedule,
            previous_cache,
        );
        let result = run_on_engine("rendering", future);
        self.set_variant(RenderVariant::Normal);
        result?.map_err(|error| self.compile_error(&error))
    }

    fn set_variant(&self, variant: RenderVariant) {
        self.client.set_variant(variant);
        self.spans.set_variant(variant);
    }

    /// Renders from `pass` (the ones it compiled), with source maps; failures for
    /// the nodes it scheduled but could not compile.
    fn update_store(
        &self,
        store: &mut RenderStore,
        base: &ProjectSnapshot,
        variant: RenderVariant,
        pass: &RenderedPass,
    ) {
        let target_dir = match variant {
            RenderVariant::Normal => &self.normal_args.arg.io.out_dir,
            RenderVariant::FullRefresh => &self.full_refresh_args.arg.io.out_dir,
        };
        for (node, variants) in gather_rendered_nodes(base) {
            if !variants.contains(&variant) {
                continue;
            }
            let key = (node.id.clone(), variant);
            if let Some(message) = pass.failures.get(&node.id.0) {
                store.renders.remove(&key);
                store.failures.insert(key, message.clone());
                continue;
            }
            let Some(sql) = pass.compiled_code.get(&node.id.0) else {
                continue;
            };
            let template_path =
                find_template_path(base, node, &self.project_dir, &self.install_path);
            let template =
                template_path.and_then(|path| std::fs::read_to_string(path).ok());
            let spans = node
                .file_path
                .as_ref()
                .and_then(|file| self.spans.find_spans(variant, file));
            let compiled_path = prepare_compiled_path(target_dir, node);
            let render =
                prepare_render(variant, sql, template.as_deref(), spans, compiled_path);
            store.failures.remove(&key);
            store.renders.insert(key, render);
        }
    }

    /// What the fork reported against files in the last compile, plus the files
    /// `returned` names.
    fn update_load_problems(
        &mut self,
        returned: Option<&FsError>,
        reparsed: Reparsed,
    ) -> Vec<LoadProblem> {
        let trace_id = self.normal_args.arg.io.invocation_id.as_u128();
        let mut fresh = take_reported_errors(trace_id);
        fresh.extend(returned.map(gather_located_errors).unwrap_or_default());
        self.reported.update(&self.project_dir, fresh, reparsed)
    }

    /// A full compile that failed: with the errors reported against files, if any.
    fn load_error(&mut self, error: &FsError) -> EngineError {
        let problems = self.update_load_problems(Some(error), Reparsed::Everything);
        attach_problems(self.compile_error(error), &problems)
    }

    fn compile_error(&self, error: &FsError) -> EngineError {
        EngineError::Compile {
            project: self.project_dir.clone(),
            message: error.to_string(),
        }
    }
}

impl EngineProject {
    /// Renders `text` as if it were the saved template of `node`, without saving it:
    /// in the context of the last render pass of `variant`, writing nothing. Call it
    /// from the thread that loads and refreshes the project, never during a pass.
    /// Where `sql` holds the value of a variable the project names.
    fn find_held_values(&self, sql: &str) -> Vec<s2_sourcemap::TextSpan> {
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        let sources = self.spans.find_sources();
        let shown = gather_shown_names(&loaded.snapshot, &sources.target_names);
        NamedValues::from_variables(
            &sources.named,
            &shown,
            self.environment_names.as_ref(),
        )
        .find_in(sql)
    }

    pub fn render_buffer(
        &self,
        node: &NodeId,
        variant: RenderVariant,
        text: &str,
    ) -> Result<BufferRender, CannotRender> {
        let Some(kept) = self.spans.find_context(variant) else {
            return Err(CannotRender::NotInProject);
        };
        let listeners = Arc::new(BufferSpanFactory::new(
            self.client.clone(),
            self.spans.find_sources(),
            self.spans.gather_ephemerals_reading_environment(),
        ));
        let span = dbt_common::tracing::create_root_info_span(
            dbt_common::tracing::invocation::create_invocation_attributes(
                "dbt",
                &self.normal_args.arg,
            ),
        );
        let future = tracing::Instrument::instrument(
            render_buffer_text(
                kept,
                listeners.clone(),
                node.0.clone(),
                text.to_string(),
            ),
            span,
        );
        self.client.set_variant(variant);
        let result = run_on_engine("reading the text on screen", future);
        self.client.set_variant(RenderVariant::Normal);
        match result.map_err(CannotRender::Engine)? {
            Ok(sql) => Ok(BufferRender {
                held: self.find_held_values(&sql),
                sql,
                spans: listeners.take_spans(),
            }),
            Err(BufferFailure::NotAModel) => Err(CannotRender::NotInProject),
            Err(BufferFailure::NoSql) => Err(CannotRender::Jinja {
                message: NO_SQL.to_string(),
                at: None,
            }),
            Err(BufferFailure::Fork(error)) => {
                Err(describe_render_failure(&error, &self.project_dir))
            }
        }
    }
}

impl ProjectSource for EngineProject {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError> {
        Ok(self.load_everything()?)
    }

    /// The fork finds changed files itself, by modification time, so the list is
    /// not needed. Only changed root-project models recompile incrementally; any other
    /// change (macros, YAML, added or deleted files) makes the fork report a cache
    /// error, and the project loads again in full.
    fn refresh_changed_files(
        &mut self,
        changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError> {
        let _ = changed_files;
        match self.recompile()? {
            Some(update) => Ok(update),
            None => {
                let snapshot =
                    self.loaded.as_ref().expect("recompiled").snapshot.clone();
                Ok(SnapshotUpdate {
                    snapshot,
                    changed_nodes: Vec::new(),
                })
            }
        }
    }

    /// Asked by a node when its template's render asked; the full-refresh render
    /// counts too.
    fn gather_introspected_relations(&self) -> Vec<IntrospectedRelation> {
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        let node_of_file = |file: &PathBuf| {
            loaded
                .base
                .enabled_nodes()
                .find(|node| node.file_path.as_ref() == Some(file))
                .map(|node| node.id.clone())
        };
        self.client
            .gather_asked_relations()
            .into_iter()
            .map(|(relation, files)| {
                let mut asked_by: Vec<NodeId> =
                    files.iter().flatten().filter_map(node_of_file).collect();
                asked_by.sort();
                asked_by.dedup();
                IntrospectedRelation { relation, asked_by }
            })
            .collect()
    }

    fn refresh_introspection(
        &mut self,
        catalog: &Catalog,
    ) -> Result<Option<SnapshotUpdate>, ProjectError> {
        Ok(self.rerender_for_introspection(catalog)?)
    }
}

/// A pass that failed after the fork reported errors against files: those are the
/// likely cause.
fn attach_problems(error: EngineError, problems: &[LoadProblem]) -> EngineError {
    match error {
        EngineError::Compile { project, message } if !problems.is_empty() => {
            EngineError::Reported {
                project,
                message,
                problems: problems.to_vec(),
            }
        }
        error => error,
    }
}

/// Every enabled model and snapshot that renders in `variant`.
fn schedule_variant(base: &ProjectSnapshot, variant: RenderVariant) -> Schedule {
    let wanted = gather_rendered_nodes(base)
        .into_iter()
        .filter(|(_, variants)| variants.contains(&variant))
        .map(|(node, _)| node.id.clone());
    Schedule::Nodes(gather_schedule(base, wanted))
}

fn standardize_project_dir(project_dir: &Path) -> Result<PathBuf, EngineError> {
    if !project_dir.join("dbt_project.yml").is_file() {
        return Err(EngineError::NotAProject {
            path: project_dir.to_path_buf(),
        });
    }
    project_dir
        .canonicalize()
        .map_err(|error| EngineError::Read {
            path: project_dir.to_path_buf(),
            reason: error.to_string(),
        })
}

fn prepare_cache_dir(cache_dir: Option<&Path>) -> Result<PathBuf, EngineError> {
    let Some(cache_dir) = cache_dir else {
        return Err(EngineError::CacheDirectory {
            path: PathBuf::new(),
            reason: "none given (EngineOptions::cache_in)".to_string(),
        });
    };
    std::fs::create_dir_all(cache_dir.join(LOG_DIRECTORY))
        .and_then(|()| cache_dir.canonicalize())
        .map_err(|error| EngineError::CacheDirectory {
            path: cache_dir.to_path_buf(),
            reason: error.to_string(),
        })
}

/// The fork is driven as its CLI drives it: a synthetic `dbt compile ...` argv.
fn prepare_pass_args(
    parser: &CliParser,
    options: &EngineOptions,
    project_dir: &Path,
    target_dir: &Path,
    cache_dir: &Path,
    extra: &[&str],
) -> Result<PassArgs, EngineError> {
    let profiles_dir = options.profiles_dir().to_path_buf();
    let log_dir = cache_dir.join(LOG_DIRECTORY);
    let mut argv: Vec<String> = vec![
        "dbt".into(),
        "compile".into(),
        "--project-dir".into(),
        project_dir.display().to_string(),
        "--profiles-dir".into(),
        profiles_dir.display().to_string(),
        "--target-path".into(),
        target_dir.display().to_string(),
        "--log-path".into(),
        log_dir.display().to_string(),
        "--no-send-anonymous-usage-stats".into(),
        "--no-version-check".into(),
        "--quiet".into(),
    ];
    if let Some(target) = &options.target {
        argv.extend(["--target".to_string(), target.clone()]);
    }
    if let Some(vars) = &options.vars {
        argv.extend(["--vars".to_string(), vars.clone()]);
    }
    argv.extend(extra.iter().map(|text| text.to_string()));
    let argument_error = |message: String| EngineError::Compile {
        project: project_dir.to_path_buf(),
        message,
    };
    let cli = parser
        .try_parse_from(&argv)
        .map_err(|error| argument_error(error.to_string()))?;
    let mut arg = cli
        .to_eval_args(from_lib(&cli))
        .map_err(|error| argument_error(error.to_string()))?;
    arg.skip_on_run_start_hooks = true;
    // What skips on-run-end hooks (`dbt-tasks-sa/src/task_runner.rs:115-125`).
    arg.skip_post_hooks = true;
    arg.skip_checkpoints = true;
    arg.io.send_anonymous_usage_stats = false;
    Ok(PassArgs { cli, arg })
}

fn prepare_feature_stack(
    tracing: dbt_features::tracing::TracingFeature,
    client: &Arc<CatalogClient>,
    profile: &Arc<ProfileCapture>,
    spans: &Arc<SpanRecordingFactory>,
) -> Arc<FeatureStack> {
    let mut stack = FeatureStackBuilder::new(tracing).build();
    stack.adapter.adapter_factory =
        Arc::new(CatalogAdapterFactory::new(client.clone(), profile.clone()));
    stack.task_runner.task_runner_ctx_factory = Arc::new(SpanCtxFactory {
        inner: stack.task_runner.task_runner_ctx_factory.clone(),
        listeners: spans.clone(),
    });
    let config = FeatureStackConfig {
        send_anonymous_usage_stats: false,
    };
    stack.configure(&config).into()
}

/// `package.macro` of each macro whose text mentions `env_var`.
fn gather_macros_reading_environment(
    project: &dyn dbt_compilation::traits::CompiledProject,
) -> BTreeSet<String> {
    project
        .resolved_state()
        .macros
        .macros
        .values()
        .filter(|found| mentions_env_var(&found.macro_sql))
        .map(|found| format!("{}.{}", found.package_name, found.name))
        .collect()
}

/// `package.macro` of each macro whose text reads what the node holds.
fn gather_macros_reading_the_node(
    project: &dyn dbt_compilation::traits::CompiledProject,
) -> BTreeSet<String> {
    project
        .resolved_state()
        .macros
        .macros
        .values()
        .filter(|found| mentions_node_attribute(&found.macro_sql))
        .map(|found| format!("{}.{}", found.package_name, found.name))
        .collect()
}

/// The macros that read the environment: a tag of their text can reach it (see
/// `reaches_environment`), directly or through macros that do.
fn gather_macros_reaching_environment(
    project: &dyn dbt_compilation::traits::CompiledProject,
    variables: &BTreeSet<String>,
    root: &str,
) -> ReachingMacros {
    let macros: Vec<(&str, &str, &str)> = project
        .resolved_state()
        .macros
        .macros
        .values()
        .map(|found| {
            (
                found.package_name.as_str(),
                found.name.as_str(),
                found.macro_sql.as_str(),
            )
        })
        .collect();
    let mut defined: BTreeSet<String> = BTreeSet::new();
    for (package, name, _) in &macros {
        defined.insert(format!("{package}.{name}"));
        if let Some((_, base)) = name.split_once("__") {
            defined.insert(format!("{package}.{base}"));
        }
    }
    let mut reaching = ReachingMacros::new(root, defined);
    loop {
        let before = reaching.len();
        let implemented: Vec<String> = reaching
            .ids()
            .filter_map(|id| {
                let (package, name) = id.split_once('.')?;
                let (_, base) = name.split_once("__")?;
                Some(format!("{package}.{base}"))
            })
            .collect();
        implemented.into_iter().for_each(|id| reaching.add(id));
        let callers: Vec<String> = macros
            .iter()
            .filter(|(package, name, text)| {
                !reaching.contains(&format!("{package}.{name}"))
                    && reaches_environment(text, variables, &reaching, package)
            })
            .map(|(package, name, _)| format!("{package}.{name}"))
            .collect();
        callers.into_iter().for_each(|id| reaching.add(id));
        if reaching.len() == before {
            return reaching;
        }
    }
}

/// What a macro file's block defines: a macro, a materialization or a test.
fn read_macro_kind(macro_sql: &str) -> MacroFactKind {
    let word = macro_sql
        .trim_start()
        .strip_prefix("{%")
        .map(|rest| rest.trim_start_matches('-').trim_start())
        .and_then(|rest| rest.split_whitespace().next());
    match word {
        Some("materialization") => MacroFactKind::Materialization,
        Some("test") => MacroFactKind::Test,
        _ => MacroFactKind::Macro,
    }
}

/// The parameters of `{% macro name(a, b=1) %}` as written, each trimmed.
fn read_macro_parameters(macro_sql: &str, name: &str) -> Option<Vec<String>> {
    let header_at = macro_sql.find(name)?;
    let after = &macro_sql[header_at + name.len()..];
    let open = after.find('(')?;
    if !after[..open].trim().is_empty() {
        return None;
    }
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut parameters = Vec::new();
    let mut current = String::new();
    for character in after[open + 1..].chars() {
        match (quote, character) {
            (Some(opened), c) if c == opened => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') if depth == 0 => {
                parameters.push(current);
                return Some(
                    parameters
                        .iter()
                        .map(|parameter| {
                            parameter.split_whitespace().collect::<Vec<_>>().join(" ")
                        })
                        .filter(|parameter| !parameter.is_empty())
                        .collect(),
                );
            }
            (None, ')' | ']' | '}') => depth -= 1,
            (None, ',') if depth == 0 => {
                parameters.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    None
}

#[cfg(test)]
mod macro_tests {
    use super::*;

    #[test]
    fn parameters_are_read_as_written() {
        let sql = "{% macro generate(model_name, key='a,b', limit=none, parts=[1, 2]) -%}\nx\n{%- endmacro %}";
        assert_eq!(
            read_macro_parameters(sql, "generate").unwrap(),
            ["model_name", "key='a,b'", "limit=none", "parts=[1, 2]"]
        );
        let none = "{% macro is_incremental() %}x{% endmacro %}";
        assert_eq!(
            read_macro_parameters(none, "is_incremental").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(read_macro_parameters("select 1", "x"), None);
    }

    #[test]
    fn a_block_is_a_macro_a_materialization_or_a_test() {
        assert_eq!(
            read_macro_kind("{% macro a() %}{% endmacro %}"),
            MacroFactKind::Macro
        );
        assert_eq!(
            read_macro_kind("{%- materialization table, adapter='x' -%}"),
            MacroFactKind::Materialization
        );
        assert_eq!(
            read_macro_kind("{% test unique(model) %}"),
            MacroFactKind::Test
        );
    }
}
