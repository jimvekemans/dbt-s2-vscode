//! One compile or render pass through the fork, wired as its own CLI wires it
//! (`dbt-sa-cli/src/main.rs`, `dbt-main/src/dbt_lib.rs`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use dbt_clap_core::Cli;
use dbt_common::cancellation::CancellationToken;
use dbt_common::io_args::EvalArgs;
use dbt_common::node_selector::IndirectSelection;
use dbt_common::tracing::create_root_info_span;
use dbt_common::tracing::invocation::create_invocation_attributes;
use dbt_common::{ErrorCode, FsError, FsResult};
use dbt_compilation::schedule::{
    DbtCustomScheduleDescription, DbtScheduleDescription, IncrementalChanges,
};
use dbt_compilation::traits::{
    CompilationCache, CompilationDriver as _, CompiledProject, TaskExecutionDriver as _,
};
use dbt_features::feature_stack::FeatureStack;
use dbt_jinja_utils::jinja_environment::JinjaEnv;
use dbt_jinja_utils::listener::JinjaTypeCheckingEventListenerFactory;
use dbt_main::compilation::{DbtProjectCompilation, DbtProjectCompilationCacheState};
use dbt_main::{DbtCompilationDriver, DbtTaskExecutionDriver};
use tracing::Instrument as _;

/// Parsed `dbt compile ...` arguments for one pass.
pub(crate) struct PassArgs {
    pub cli: Box<Cli>,
    pub arg: EvalArgs,
}

/// Which nodes a render pass schedules.
pub(crate) enum Schedule {
    /// What the compile's `--select` picked. Fast: scheduling an explicit list of
    /// unique ids grows with the square of its length in the fork.
    Selected,
    /// These unique ids only; the render cache serves the ones not evicted.
    Nodes(Vec<String>),
    /// What changed since the previous compile, plus what it needs: these unique ids
    /// with everything up- and downstream of them.
    Changes(Vec<String>),
}

pub(crate) struct CompiledPass {
    pub project: Arc<dyn CompiledProject>,
    pub changes: Option<Arc<IncrementalChanges>>,
}

pub(crate) struct RenderedPass {
    /// By unique id; includes injected ephemeral CTEs.
    pub compiled_code: HashMap<String, Arc<str>>,
    /// By unique id: why a scheduled node produced no SQL.
    pub failures: HashMap<String, String>,
    pub cache: Arc<dyn CompilationCache>,
}

pub(crate) struct Driver {
    pub feature_stack: Arc<FeatureStack>,
    pub type_checking: Arc<dyn JinjaTypeCheckingEventListenerFactory>,
    pub token: CancellationToken,
}

impl Driver {
    /// Load, parse and resolve; `NoFilesChanged` and `CacheError` come back as errors
    /// when `previous` is given.
    pub async fn compile(
        self: Arc<Self>,
        args: Arc<PassArgs>,
        previous: Option<Arc<dyn CompiledProject>>,
    ) -> FsResult<CompiledPass> {
        let span =
            create_root_info_span(create_invocation_attributes("dbt", &args.arg));
        async move {
            let (project, _jinja_env, changes) =
                DbtCompilationDriver::new(self.feature_stack.clone())
                    .compile(
                        &args.arg,
                        &args.cli,
                        self.type_checking.clone(),
                        previous,
                        &self.token,
                    )
                    .await?;
            Ok(CompiledPass {
                project,
                changes: changes.map(Arc::new),
            })
        }
        .instrument(span)
        .await
    }

    pub async fn render(
        self: Arc<Self>,
        args: Arc<PassArgs>,
        compiled: Arc<CompiledPass>,
        schedule: Schedule,
        previous_cache: Option<Arc<dyn CompilationCache>>,
    ) -> FsResult<RenderedPass> {
        let span =
            create_root_info_span(create_invocation_attributes("dbt", &args.arg));
        async move {
            let jinja_env: JinjaEnv = compiled
                .project
                .create_jinja_env(&args.arg, self.token.clone())?;
            let concrete = compiled
                .project
                .as_any()
                .downcast_ref::<DbtProjectCompilation>()
                .ok_or_else(|| {
                    dbt_common::fs_err!(
                        ErrorCode::Generic,
                        "the compiled project is not the fork's DbtProjectCompilation"
                    )
                })?;
            let changes = compiled.changes.as_deref();
            let custom = match schedule {
                Schedule::Nodes(unique_ids) => Some(DbtCustomScheduleDescription {
                    unique_ids,
                    include_parents: false,
                    include_children: false,
                    indirect_selection: IndirectSelection::Empty,
                }),
                Schedule::Changes(unique_ids) => Some(DbtCustomScheduleDescription {
                    unique_ids,
                    include_parents: true,
                    include_children: true,
                    indirect_selection: IndirectSelection::Eager,
                }),
                Schedule::Selected => None,
            };
            let description = match &custom {
                Some(custom) => DbtScheduleDescription::Custom(custom),
                None => DbtScheduleDescription::Default,
            };
            let schedule = concrete
                .create_schedule(
                    &args.cli,
                    &args.arg,
                    description,
                    HashSet::new(),
                    &self.token,
                )
                .await?;
            let (_, results, cache) =
                DbtTaskExecutionDriver::new(self.feature_stack.clone())
                    .run_tasks(
                        compiled.project.as_ref(),
                        &args.arg,
                        &args.cli,
                        SystemTime::now(),
                        jinja_env,
                        &schedule,
                        changes,
                        previous_cache,
                        self.type_checking.clone(),
                        self.feature_stack.task_runner.hooks_factory.as_ref(),
                        &self.token,
                    )
                    .await?;
            let failures = results
                .stats
                .run
                .stats
                .iter()
                .filter(|stat| {
                    !results
                        .stats
                        .run
                        .compiled_code
                        .contains_key(&stat.unique_id)
                })
                .map(|stat| {
                    let message = stat
                        .message
                        .clone()
                        .unwrap_or_else(|| stat.status_string().to_string());
                    (stat.unique_id.clone(), message)
                })
                .collect();
            Ok(RenderedPass {
                compiled_code: results.stats.run.compiled_code,
                failures,
                cache,
            })
        }
        .instrument(span)
        .await
    }
}

/// The fork serves unchanged nodes from its render cache; these must render again.
pub(crate) fn evict_renders(cache: &Arc<dyn CompilationCache>, unique_ids: &[String]) {
    let Ok(state) = cache
        .clone()
        .into_any_arc()
        .downcast::<DbtProjectCompilationCacheState>()
    else {
        return;
    };
    let compiled_sql_cache = state.compiled_sql_cache();
    for unique_id in unique_ids {
        compiled_sql_cache.clear(unique_id);
    }
}

pub(crate) fn is_no_files_changed(error: &FsError) -> bool {
    error.code == ErrorCode::NoFilesChanged
}

pub(crate) fn is_cache_error(error: &FsError) -> bool {
    error.code == ErrorCode::CacheError
}
