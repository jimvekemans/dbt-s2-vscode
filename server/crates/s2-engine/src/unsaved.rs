//! Rendering text that is not saved: one model's template, in the task context of
//! the last render pass, the way `renderable/default.rs` renders it, minus every
//! write (compiled-SQL cache, ephemeral files) and minus the shared span records.

use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use dbt_common::constants::DBT_EPHEMERAL_DIR_NAME;
use dbt_common::{CompiledSpans, ErrorCode, FsResult, MacroSpan, fs_err};
use dbt_jinja_utils::edit_mapping::EditMapping;
use dbt_jinja_utils::listener::{
    DefaultRenderingEventListener, DefaultRenderingEventListenerFactory,
    RenderingEventListenerFactory,
};
use dbt_jinja_utils::phases::compile::DependencyValidationConfig;
use dbt_jinja_utils::utils::{
    inject_and_persist_ephemeral_models_for_adapter, macro_spans_to_macro_span_vec,
    render_sql,
};
use dbt_schemas::schemas::{InternalDbtNodeAttributes, NodePathKind};
use dbt_tasks_core::context::TaskRunnerCtx;
use dbt_tasks_core::task::run_blocking_task_operation_with_wait_parents;
use dbt_telemetry::NodeType;
use minijinja::listener::RenderingEventListener;
use minijinja::{MacroSpans, OutputTrackerLocation};

use s2_sourcemap::{RenderSpans, SpanPair, TextSpan};

use crate::client::CatalogClient;

/// Listeners for one unsaved render: spans kept here, questions answered by the
/// client without being recorded.
pub(crate) struct UnsavedSpanFactory {
    inner: DefaultRenderingEventListenerFactory,
    client: Arc<CatalogClient>,
    spans: Mutex<RenderSpans>,
}

impl UnsavedSpanFactory {
    pub fn new(client: Arc<CatalogClient>) -> UnsavedSpanFactory {
        UnsavedSpanFactory {
            inner: DefaultRenderingEventListenerFactory::default(),
            client,
            spans: Mutex::new(RenderSpans::default()),
        }
    }

    pub fn take_spans(&self) -> RenderSpans {
        std::mem::take(&mut *self.spans.lock().unwrap())
    }
}

impl RenderingEventListenerFactory for UnsavedSpanFactory {
    fn create_listeners(
        &self,
        filename: &Path,
        _offset: &dbt_frontend_common::error::CodeLocation,
    ) -> Vec<Rc<dyn RenderingEventListener>> {
        self.client.begin_render(filename);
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
        self.client.end_render(filename);
        if let Some(default_listener) = listener
            .as_any()
            .downcast_ref::<DefaultRenderingEventListener>()
        {
            let macro_spans: MacroSpans = default_listener.macro_spans.borrow().clone();
            self.spans.lock().unwrap().literal_runs = macro_spans
                .raw_source_spans
                .iter()
                .map(|(source, rendered)| SpanPair {
                    template: TextSpan::new(
                        source.start_offset as usize,
                        source.end_offset as usize,
                    ),
                    rendered: TextSpan::new(
                        rendered.start_offset as usize,
                        rendered.end_offset as usize,
                    ),
                })
                .collect();
        }
        self.inner.destroy_listener(filename, listener);
    }

    fn drain_macro_spans(&self, filename: &Path) -> MacroSpans {
        self.inner.drain_macro_spans(filename)
    }

    fn compiled_spans(
        &self,
        macro_spans: Vec<MacroSpan>,
        filename: &Path,
    ) -> Box<dyn CompiledSpans> {
        self.spans.lock().unwrap().macro_calls = macro_spans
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
        self.inner.compiled_spans(macro_spans, filename)
    }
}

/// On the fork's blocking pool, as the task runner renders a node.
pub(crate) async fn render_unsaved_text(
    ctx: TaskRunnerCtx,
    listeners: Arc<UnsavedSpanFactory>,
    unique_id: String,
    text: String,
) -> FsResult<String> {
    let render = move || render_text(&ctx, &listeners, &unique_id, &text);
    run_blocking_task_operation_with_wait_parents(render, None).await?
}

fn render_text(
    ctx: &TaskRunnerCtx,
    listeners: &Arc<UnsavedSpanFactory>,
    unique_id: &str,
    text: &str,
) -> FsResult<String> {
    let _unrecorded = listeners.client.enter_unrecorded();
    let node = ctx
        .nodes()
        .get_node_owned(unique_id)
        .filter(|node| node.resource_type() == NodeType::Model)
        .ok_or_else(|| {
            fs_err!(ErrorCode::Generic, "not a model of the last render pass")
        })?;
    let base_context = ctx.run_base_context(node.as_ref())?;
    // Unvalidated: a `ref` typed since the last compile is not in `depends_on` yet.
    let (compile_context, _) = ctx.build_compile_node_context(
        node.clone(),
        &base_context,
        DependencyValidationConfig::new_unvalidated(),
    )?;
    let io = &ctx.inner.arg.io;
    let filename = node
        .get_node_path(NodePathKind::Definition, &io.in_dir, &io.out_dir)
        .into_owned();
    let rendered = render_sql(
        text,
        &ctx.env,
        &compile_context,
        listeners.as_ref(),
        &filename,
    )?;
    let mut macro_spans = listeners.drain_macro_spans(&filename);
    let rewritten = rewrite_sql(ctx, &node, rendered, &mut macro_spans)?;
    // Never persisted, even for an ephemeral model: that file feeds the saved renders.
    let sql = inject_and_persist_ephemeral_models_for_adapter(
        rewritten,
        &mut macro_spans,
        &node.base().alias,
        false,
        &io.out_dir.join(DBT_EPHEMERAL_DIR_NAME),
        Some(ctx.adapter_type_for(node.as_ref())),
    )?;
    let _ = listeners
        .compiled_spans(macro_spans_to_macro_span_vec(&macro_spans), &filename);
    Ok(sql)
}

fn rewrite_sql(
    ctx: &TaskRunnerCtx,
    node: &Arc<dyn InternalDbtNodeAttributes>,
    sql: String,
    macro_spans: &mut MacroSpans,
) -> FsResult<String> {
    let edits = ctx
        .inner
        .sql_rewriter
        .rewrite(node.as_ref(), &ctx.inner.arg, &sql)?;
    if edits.is_empty() {
        return Ok(sql);
    }
    let mapping = EditMapping::new(edits);
    let edited = mapping.apply(&sql);
    mapping.remap_macro_spans(macro_spans, &edited);
    Ok(edited)
}
