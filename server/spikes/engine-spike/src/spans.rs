//! Source-map capture: a rendering-listener factory that turns literal-text spans back on
//! and keeps every file's spans in memory, plus the ctx-factory decorator needed to install it.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use dbt_common::FsError;
use dbt_common::collections::SccHashMap;
use dbt_common::sources_extractor::SourcesExtractor;
use dbt_dag::schedule::Schedule;
use dbt_jinja_utils::jinja_environment::JinjaEnv;
use dbt_jinja_utils::listener::{
    DefaultRenderingEventListener, DefaultRenderingEventListenerFactory,
    RenderingEventListenerFactory,
};
use dbt_schemas::state::ResolverState;
use dbt_tasks_core::context::ExtendedCtx;
use dbt_tasks_core::context_factory::TaskRunnerCtxFactory;
use dbt_tasks_core::sql_rewriter::SqlRewriter;
use dbt_tasks_core::{PreTaskRunData, RunTasksArgs};
use minijinja::listener::RenderingEventListener;
use minijinja::{MacroSpans, OutputTrackerLocation};

#[derive(Debug, Clone, Default)]
pub struct FileSpans {
    pub macro_spans: MacroSpans,
    pub ref_source_this: Vec<(u32, u32)>,
}

#[derive(Default)]
pub struct SpanRecordingFactory {
    inner: DefaultRenderingEventListenerFactory,
    /// Spans of the last real render per file (cache hits never reach the listeners).
    pub spans: Mutex<HashMap<PathBuf, FileSpans>>,
    /// Renders per file since the last `take_render_counts`.
    renders: Mutex<HashMap<PathBuf, usize>>,
}

impl SpanRecordingFactory {
    pub fn take_render_counts(&self) -> HashMap<PathBuf, usize> {
        std::mem::take(&mut *self.renders.lock().unwrap())
    }

    pub fn spans_for_suffix(&self, suffix: &str) -> Option<(PathBuf, FileSpans)> {
        self.spans
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| p.to_string_lossy().ends_with(suffix))
            .map(|(p, s)| (p.clone(), s.clone()))
    }
}

impl RenderingEventListenerFactory for SpanRecordingFactory {
    fn create_listeners(
        &self,
        filename: &Path,
        _offset: &dbt_frontend_common::error::CodeLocation,
    ) -> Vec<Rc<dyn RenderingEventListener>> {
        *self
            .renders
            .lock()
            .unwrap()
            .entry(filename.to_path_buf())
            .or_default() += 1;
        // Same as the default factory minus `.without_raw_source_spans()` (listener.rs:138).
        vec![Rc::new(DefaultRenderingEventListener::with_tracker(
            self.inner.quiet,
            Rc::new(OutputTrackerLocation::default()),
        ))]
    }

    fn destroy_listener(
        &self,
        filename: &Path,
        listener: Rc<dyn RenderingEventListener>,
    ) {
        if let Some(l) = listener
            .as_any()
            .downcast_ref::<DefaultRenderingEventListener>()
        {
            self.spans.lock().unwrap().insert(
                filename.to_path_buf(),
                FileSpans {
                    macro_spans: l.macro_spans.borrow().clone(),
                    ref_source_this: l.ref_source_this_spans.borrow().clone(),
                },
            );
        }
        // The fork drains spans from the inner factory after rendering.
        self.inner.destroy_listener(filename, listener);
    }

    fn drain_macro_spans(&self, filename: &Path) -> MacroSpans {
        self.inner.drain_macro_spans(filename)
    }

    fn drain_ref_source_this_spans(&self, filename: &Path) -> Vec<(u32, u32)> {
        self.inner.drain_ref_source_this_spans(filename)
    }
}

/// `FeatureStack.task_runner.rendering_listener_factory` is not read by the fork; the
/// task runner gets its factory from `task_runner_ctx_factory`, whose default type is
/// private (dbt-features/src/feature_stack_builder.rs:41). So decorate that instead.
pub struct SpanCtxFactory {
    pub inner: Arc<dyn TaskRunnerCtxFactory>,
    pub listeners: Arc<dyn RenderingEventListenerFactory>,
}

impl TaskRunnerCtxFactory for SpanCtxFactory {
    fn rendering_listener_factory(&self) -> Arc<dyn RenderingEventListenerFactory> {
        Arc::clone(&self.listeners)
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
