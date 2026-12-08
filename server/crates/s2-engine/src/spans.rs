//! Source-map capture: a rendering-listener factory that turns literal-text spans back
//! on, keeps each file's spans, and tells the client which file is rendering; plus the
//! ctx-factory decorator needed to install it.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use dbt_common::collections::SccHashMap;
use dbt_common::sources_extractor::SourcesExtractor;
use dbt_common::{CompiledSpans, FsError, MacroSpan};
use dbt_dag::schedule::Schedule;
use dbt_jinja_utils::jinja_environment::JinjaEnv;
use dbt_jinja_utils::listener::{
    DefaultRenderingEventListener, DefaultRenderingEventListenerFactory,
    RenderingEventListenerFactory,
};
use dbt_schemas::state::ResolverState;
use dbt_tasks_core::context::{ExtendedCtx, TaskRunnerCtx};
use dbt_tasks_core::context_factory::TaskRunnerCtxFactory;
use dbt_tasks_core::sql_rewriter::SqlRewriter;
use dbt_tasks_core::{PreTaskRunData, RunTasksArgs};
use minijinja::MacroSpans;
use minijinja::listener::RenderingEventListener;

use s2_project::RenderVariant;
use s2_sourcemap::{EnvironmentRead, RenderSpans, SpanPair, TextSpan};

use crate::client::CatalogClient;
use crate::reads::{EnvironmentSources, find_environment_read, prepare_listeners};

type SpanKey = (RenderVariant, PathBuf);

const SELECTED_RESOURCES: &str = "selected_resources";

/// What a pass does with `selected_resources`: a full load sets it, every other
/// pass renders with the one the full load set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selection {
    Record,
    KeepRecorded,
}

/// The task context of a render pass, and a copy of its Jinja environment that
/// stops a render after a fixed amount of work.
#[derive(Clone)]
pub(crate) struct KeptContext {
    pub ctx: TaskRunnerCtx,
    limited_env: Arc<OnceLock<Arc<JinjaEnv>>>,
}

impl KeptContext {
    pub fn limited_env(&self) -> Arc<JinjaEnv> {
        self.limited_env
            .get_or_init(|| {
                let mut env = JinjaEnv::clone(&self.ctx.env);
                env.env.set_fuel(Some(BUFFER_RENDER_FUEL));
                Arc::new(env)
            })
            .clone()
    }
}

/// Jinja instructions a render of the text on screen may execute.
pub(crate) const BUFFER_RENDER_FUEL: u64 = 20_000_000;

pub(crate) struct SpanRecordingFactory {
    inner: DefaultRenderingEventListenerFactory,
    client: Arc<CatalogClient>,
    variant: Mutex<RenderVariant>,
    /// The last real render per variant and file: render-cache hits never reach
    /// the listeners (`renderable/default.rs:60`).
    spans: Mutex<HashMap<SpanKey, RenderSpans>>,
    /// Files rendered since the last `take_rendered_files`.
    rendered: Mutex<Vec<(RenderVariant, PathBuf)>>,
    /// The task context of the last render pass per variant.
    contexts: Mutex<HashMap<RenderVariant, KeptContext>>,
    selection: Mutex<Selection>,
    /// `selected_resources` of the last full load, per variant.
    full_selection: Mutex<HashMap<RenderVariant, BTreeSet<String>>>,
    sources: Mutex<Arc<EnvironmentSources>>,
}

impl SpanRecordingFactory {
    pub fn new(client: Arc<CatalogClient>) -> SpanRecordingFactory {
        SpanRecordingFactory {
            inner: DefaultRenderingEventListenerFactory::default(),
            client,
            variant: Mutex::new(RenderVariant::Normal),
            spans: Mutex::new(HashMap::new()),
            rendered: Mutex::new(Vec::new()),
            contexts: Mutex::new(HashMap::new()),
            selection: Mutex::new(Selection::KeepRecorded),
            full_selection: Mutex::new(HashMap::new()),
            sources: Mutex::new(Arc::default()),
        }
    }

    pub fn update_sources(&self, update: impl FnOnce(&mut EnvironmentSources)) {
        let mut sources = self.sources.lock().unwrap();
        let mut changed = EnvironmentSources {
            variables: sources.variables.clone(),
            macros: sources.macros.clone(),
            reaching_macros: sources.reaching_macros.clone(),
            target_names: sources.target_names.clone(),
            ephemerals: sources.ephemerals.clone(),
            properties_read: sources.properties_read,
            attribute_macros: sources.attribute_macros.clone(),
            named: sources.named.clone(),
        };
        update(&mut changed);
        *sources = Arc::new(changed);
    }

    /// Whether the last render of an ephemeral model read the environment, or is not
    /// known. Ephemeral models render in the normal variant only.
    fn reads_environment(&self, file: &Path) -> bool {
        let key = (RenderVariant::Normal, file.to_path_buf());
        let spans = self.spans.lock().unwrap();
        spans
            .get(&key)
            .is_none_or(|spans| spans.environment != EnvironmentRead::Never)
    }

    /// The files of the ephemeral models whose renders read the environment, or are
    /// not known.
    pub fn gather_ephemerals_reading_environment(&self) -> BTreeSet<PathBuf> {
        let sources = self.find_sources();
        sources
            .ephemerals
            .values()
            .filter(|file| self.reads_environment(file))
            .cloned()
            .collect()
    }

    pub fn find_sources(&self) -> Arc<EnvironmentSources> {
        self.sources.lock().unwrap().clone()
    }

    fn prepare_listeners_of(
        &self,
        filename: &Path,
        source: &str,
    ) -> Vec<Rc<dyn RenderingEventListener>> {
        self.client.begin_render(filename);
        let variant = *self.variant.lock().unwrap();
        let rendered = (variant, filename.to_path_buf());
        self.rendered.lock().unwrap().push(rendered);
        // The default factory minus `.without_raw_source_spans()` (listener.rs:138).
        prepare_listeners(self.inner.quiet, self.find_sources(), source)
    }

    pub fn find_context(&self, variant: RenderVariant) -> Option<KeptContext> {
        self.contexts.lock().unwrap().get(&variant).cloned()
    }

    pub fn set_selection(&self, selection: Selection) {
        *self.selection.lock().unwrap() = selection;
    }

    /// Records the selection of a full load, or puts the recorded one in place of the
    /// pass's own (only the nodes it re-renders).
    fn standardize_selection(&self, variant: RenderVariant, ctx: &mut TaskRunnerCtx) {
        let selected = &ctx.inner.schedule.selected_nodes;
        let mut recorded = self.full_selection.lock().unwrap();
        let full = match *self.selection.lock().unwrap() {
            Selection::Record => {
                recorded.insert(variant, selected.clone());
                return;
            }
            Selection::KeepRecorded => match recorded.get(&variant) {
                Some(full) if full != selected => full.clone(),
                _ => return,
            },
        };
        // Built just now, so nothing else holds it yet.
        let Some(inner) = Arc::get_mut(&mut ctx.inner) else {
            return;
        };
        Arc::make_mut(&mut inner.base_context).insert(
            SELECTED_RESOURCES.to_string(),
            minijinja::Value::from_iter(full),
        );
    }

    pub fn set_variant(&self, variant: RenderVariant) {
        *self.variant.lock().unwrap() = variant;
    }

    pub fn find_spans(
        &self,
        variant: RenderVariant,
        file: &Path,
    ) -> Option<RenderSpans> {
        let key = (variant, file.to_path_buf());
        self.spans.lock().unwrap().get(&key).cloned()
    }

    /// Each file once, in render order.
    pub fn take_rendered_files(&self) -> Vec<(RenderVariant, PathBuf)> {
        let rendered = std::mem::take(&mut *self.rendered.lock().unwrap());
        let mut unique = Vec::with_capacity(rendered.len());
        for file in rendered {
            if !unique.contains(&file) {
                unique.push(file);
            }
        }
        unique
    }

    fn update_spans(&self, file: &Path, update: impl FnOnce(&mut RenderSpans)) {
        let key = (*self.variant.lock().unwrap(), file.to_path_buf());
        update(self.spans.lock().unwrap().entry(key).or_default());
    }
}

fn to_span_pair(
    source: &minijinja::machinery::Span,
    rendered: &minijinja::machinery::Span,
) -> SpanPair {
    SpanPair {
        template: TextSpan::new(
            source.start_offset as usize,
            source.end_offset as usize,
        ),
        rendered: TextSpan::new(
            rendered.start_offset as usize,
            rendered.end_offset as usize,
        ),
    }
}

impl RenderingEventListenerFactory for SpanRecordingFactory {
    fn create_listeners(
        &self,
        filename: &Path,
        _offset: &dbt_frontend_common::error::CodeLocation,
    ) -> Vec<Rc<dyn RenderingEventListener>> {
        self.prepare_listeners_of(filename, "")
    }

    fn create_listener_bundle(
        &self,
        filename: &Path,
        _offset: &dbt_frontend_common::error::CodeLocation,
        source_sql: &str,
    ) -> Vec<Rc<dyn RenderingEventListener>> {
        self.prepare_listeners_of(filename, source_sql)
    }

    fn destroy_listener(
        &self,
        filename: &Path,
        listener: Rc<dyn RenderingEventListener>,
    ) {
        self.client.end_render(filename);
        if let Some(reads) = find_environment_read(&listener) {
            let environment =
                reads.include_ephemerals(|file| self.reads_environment(file));
            self.update_spans(filename, |spans| spans.environment = environment);
        }
        if let Some(default_listener) = listener
            .as_any()
            .downcast_ref::<DefaultRenderingEventListener>()
        {
            let macro_spans: MacroSpans = default_listener.macro_spans.borrow().clone();
            let literal_runs = macro_spans
                .raw_source_spans
                .iter()
                .map(|(source, rendered)| to_span_pair(source, rendered))
                .collect();
            self.update_spans(filename, |spans| spans.literal_runs = literal_runs);
        }
        // The fork drains its spans from the inner factory after rendering.
        self.inner.destroy_listener(filename, listener);
    }

    fn drain_macro_spans(&self, filename: &Path) -> MacroSpans {
        self.inner.drain_macro_spans(filename)
    }

    fn drain_ref_source_this_spans(&self, filename: &Path) -> Vec<(u32, u32)> {
        self.inner.drain_ref_source_this_spans(filename)
    }

    /// Called with the macro spans already moved by SQL rewrites and ephemeral CTE
    /// injection, so these are in compiled-SQL coordinates.
    fn compiled_spans(
        &self,
        macro_spans: Vec<MacroSpan>,
        filename: &Path,
    ) -> Box<dyn CompiledSpans> {
        let macro_calls = macro_spans
            .iter()
            .map(|span| SpanPair {
                template: TextSpan::new(
                    span.macro_span.start.index as usize,
                    span.macro_span.stop.index as usize,
                ),
                rendered: TextSpan::new(
                    span.expanded_span.start.index as usize,
                    span.expanded_span.stop.index as usize,
                ),
            })
            .collect();
        self.update_spans(filename, |spans| spans.macro_calls = macro_calls);
        self.inner.compiled_spans(macro_spans, filename)
    }
}

/// `FeatureStack.task_runner.rendering_listener_factory` is not read by the fork; the
/// task runner gets its factory from `task_runner_ctx_factory`, whose default type is
/// private (`dbt-features/src/feature_stack_builder.rs:41`). So decorate that instead.
pub(crate) struct SpanCtxFactory {
    pub inner: Arc<dyn TaskRunnerCtxFactory>,
    pub listeners: Arc<SpanRecordingFactory>,
}

impl TaskRunnerCtxFactory for SpanCtxFactory {
    /// The inner factory's context with our listeners, kept for unsaved renders.
    fn build(
        self: Arc<Self>,
        run_task_args: Arc<RunTasksArgs>,
        worker_id: String,
        resolver_state: Arc<ResolverState>,
        extended_ctx_factory: Box<
            dyn dbt_tasks_core::context_factory::ExtendedTaskRunnerCtxFactory,
        >,
        generic_test_relationships: dbt_tasks_core::test_aggregation::GenericTestRelationships,
        graph: &petgraph::graph::DiGraph<Arc<dyn dbt_tasks_core::task::Task>, ()>,
        schema_store: Arc<dyn dbt_schema_store::SchemaStoreTrait>,
        data_store: Arc<dyn dbt_schema_store::DataStoreTrait>,
        compiled_sql_cache: Arc<dyn dbt_tasks_core::CompiledSqlCache>,
        base_context: std::collections::BTreeMap<String, minijinja::Value>,
        schedule: Schedule<String>,
        jinja_env: Arc<JinjaEnv>,
        freshness_results: Option<Box<dyn PreTaskRunData>>,
        static_analysis_buckets: Arc<
            dyn dbt_tasks_core::static_analysis_buckets::StaticAnalysisBuckets,
        >,
        adapter: Arc<dbt_adapter::Adapter>,
        adapter_globals: dbt_jinja_utils::phases::NodeAdapterGlobals,
        run_cache_lifecycle: Arc<
            dbt_tasks_core::run_cache_lifecycle::RunCacheLifecycle,
        >,
        shared_event_order: Option<dbt_state::telemetry::SharedEventOrder>,
    ) -> Pin<
        Box<
            dyn Future<
                    Output = Result<
                        dbt_tasks_core::context::TaskRunnerCtx,
                        Box<FsError>,
                    >,
                > + Send,
        >,
    > {
        let built = self.inner.clone().build(
            run_task_args,
            worker_id,
            resolver_state,
            extended_ctx_factory,
            generic_test_relationships,
            graph,
            schema_store,
            data_store,
            compiled_sql_cache,
            base_context,
            schedule,
            jinja_env,
            freshness_results,
            static_analysis_buckets,
            adapter,
            adapter_globals,
            run_cache_lifecycle,
            shared_event_order,
        );
        Box::pin(async move {
            let mut ctx = built.await?;
            ctx.rendering_listener_factory = self.listeners.clone();
            let variant = *self.listeners.variant.lock().unwrap();
            self.listeners.standardize_selection(variant, &mut ctx);
            let kept = KeptContext {
                ctx: ctx.clone(),
                limited_env: Arc::new(OnceLock::new()),
            };
            self.listeners
                .contexts
                .lock()
                .unwrap()
                .insert(variant, kept);
            Ok(ctx)
        })
    }

    fn rendering_listener_factory(&self) -> Arc<dyn RenderingEventListenerFactory> {
        self.listeners.clone()
    }

    fn sources_extractor(&self) -> Arc<dyn SourcesExtractor> {
        self.inner.sources_extractor()
    }

    fn sql_rewriter(&self) -> Arc<dyn SqlRewriter> {
        self.inner.sql_rewriter()
    }

    fn build_node_hashes<'a>(
        &'a self,
        arg: &'a RunTasksArgs,
        schedule: &'a Schedule<String>,
        worker_id: &'a str,
        resolver_state: &'a ResolverState,
        env: &'a Arc<JinjaEnv>,
        freshness_results: Option<&'a dyn PreTaskRunData>,
        extended_ctx: &'a dyn ExtendedCtx,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<SccHashMap<String, String>, Box<FsError>>>
                + Send
                + 'a,
        >,
    > {
        self.inner.build_node_hashes(
            arg,
            schedule,
            worker_id,
            resolver_state,
            env,
            freshness_results,
            extended_ctx,
        )
    }
}
