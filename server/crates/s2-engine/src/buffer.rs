//! Rendering the text on screen: one model's template, in the task context of the
//! last render pass, the way `renderable/default.rs` renders it, minus every write
//! (compiled-SQL cache, ephemeral files) and minus the shared span records.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use dbt_common::constants::DBT_EPHEMERAL_DIR_NAME;
use dbt_common::{CompiledSpans, FsError, FsResult, MacroSpan};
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
use minijinja::MacroSpans;
use minijinja::listener::RenderingEventListener;

use s2_sourcemap::{RenderSpans, SpanPair, TextSpan};

use crate::client::CatalogClient;
use crate::reads::{EnvironmentSources, find_environment_read, prepare_listeners};
use crate::spans::KeptContext;
use crate::{CannotRender, TemplatePlace};

/// Listeners for one render of the text on screen: spans kept here, questions answered by the
/// client without being recorded.
pub(crate) struct BufferSpanFactory {
    inner: DefaultRenderingEventListenerFactory,
    client: Arc<CatalogClient>,
    sources: Arc<EnvironmentSources>,
    /// The ephemeral models whose saved renders read the environment, or are not known.
    ephemerals_reading: BTreeSet<PathBuf>,
    spans: Mutex<RenderSpans>,
}

impl BufferSpanFactory {
    pub fn new(
        client: Arc<CatalogClient>,
        sources: Arc<EnvironmentSources>,
        ephemerals_reading: BTreeSet<PathBuf>,
    ) -> BufferSpanFactory {
        BufferSpanFactory {
            inner: DefaultRenderingEventListenerFactory::default(),
            client,
            sources,
            ephemerals_reading,
            spans: Mutex::new(RenderSpans::default()),
        }
    }

    pub fn take_spans(&self) -> RenderSpans {
        std::mem::take(&mut *self.spans.lock().unwrap())
    }
}

impl RenderingEventListenerFactory for BufferSpanFactory {
    fn create_listeners(
        &self,
        filename: &Path,
        _offset: &dbt_frontend_common::error::CodeLocation,
    ) -> Vec<Rc<dyn RenderingEventListener>> {
        self.client.begin_render(filename);
        prepare_listeners(self.inner.quiet, self.sources.clone(), "")
    }

    fn create_listener_bundle(
        &self,
        filename: &Path,
        _offset: &dbt_frontend_common::error::CodeLocation,
        source_sql: &str,
    ) -> Vec<Rc<dyn RenderingEventListener>> {
        self.client.begin_render(filename);
        prepare_listeners(self.inner.quiet, self.sources.clone(), source_sql)
    }

    fn destroy_listener(
        &self,
        filename: &Path,
        listener: Rc<dyn RenderingEventListener>,
    ) {
        self.client.end_render(filename);
        if let Some(reads) = find_environment_read(&listener) {
            self.spans.lock().unwrap().environment =
                reads.include_ephemerals(|file| self.ephemerals_reading.contains(file));
        }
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

/// Why a render of the text on screen produced no SQL.
pub(crate) enum BufferFailure {
    NotAModel,
    /// The text is empty or white space only: the fork renders nothing for such a file.
    NoSql,
    Fork(Box<FsError>),
}

impl From<Box<FsError>> for BufferFailure {
    fn from(error: Box<FsError>) -> BufferFailure {
        BufferFailure::Fork(error)
    }
}

/// On the fork's blocking pool, as the task runner renders a node.
pub(crate) async fn render_buffer_text(
    kept: KeptContext,
    listeners: Arc<BufferSpanFactory>,
    unique_id: String,
    text: String,
) -> Result<String, BufferFailure> {
    let render = move || render_text(&kept, &listeners, &unique_id, &text);
    run_blocking_task_operation_with_wait_parents(render, None).await?
}

fn render_text(
    kept: &KeptContext,
    listeners: &Arc<BufferSpanFactory>,
    unique_id: &str,
    text: &str,
) -> Result<String, BufferFailure> {
    let _unrecorded = listeners.client.enter_unrecorded();
    if text.trim().is_empty() {
        return Err(BufferFailure::NoSql);
    }
    let ctx = &kept.ctx;
    let node = ctx
        .nodes()
        .get_node_owned(unique_id)
        .filter(|node| node.resource_type() == NodeType::Model)
        .ok_or(BufferFailure::NotAModel)?;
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
        &kept.limited_env(),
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

/// The engine's message without the boilerplate in front and the place behind it.
pub(crate) fn describe_render_failure(
    error: &FsError,
    project_dir: &Path,
) -> CannotRender {
    let text = error.to_string();
    if text.contains(OUT_OF_FUEL) {
        return CannotRender::TookTooLong;
    }
    let (text, places) = split_places(text.trim());
    let message = text
        .strip_prefix(RENDER_PREFIX)
        .unwrap_or(text)
        .trim()
        .to_string();
    // The first place is the template that was rendered; the others are the macros the
    // error passed through, which stay in the sentence.
    let mut places = places.into_iter();
    let at = match places.next() {
        Some(first) => Some(first),
        None => error.location.as_ref().map(|location| TemplatePlace {
            file: location
                .file
                .strip_prefix(project_dir)
                .unwrap_or(&location.file)
                .to_path_buf(),
            line: location.line,
            column: location.col,
        }),
    };
    let message = places.fold(message, |message, place| {
        format!(
            "{message} (in {}:{}:{})",
            place.file.display(),
            place.line,
            place.column
        )
    });
    CannotRender::Jinja { message, at }
}

/// The text without the `(in file:line:column)` groups it ends with, and those places in
/// the order they stand.
fn split_places(text: &str) -> (&str, Vec<TemplatePlace>) {
    let mut rest = text;
    let mut places = Vec::new();
    while rest.ends_with(')') {
        let Some(start) = rest.rfind("(in ") else {
            break;
        };
        let inside = &rest[start + 4..rest.len() - 1];
        let mut parts = inside.rsplitn(3, ':');
        let (Some(column), Some(line), Some(file)) =
            (parts.next(), parts.next(), parts.next())
        else {
            break;
        };
        let (Ok(column), Ok(line)) = (column.trim().parse(), line.trim().parse())
        else {
            break;
        };
        places.push(TemplatePlace {
            file: PathBuf::from(file.trim()),
            line,
            column,
        });
        rest = rest[..start].trim_end();
    }
    places.reverse();
    (rest, places)
}

/// minijinja's `ErrorKind::OutOfFuel`, as the fork's error shows it.
const OUT_OF_FUEL: &str = "engine ran out of fuel";
const RENDER_PREFIX: &str = "Failed to render SQL";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_at_the_end_of_an_error_come_out_in_order() {
        let (text, places) = split_places(
            "invalid operation: it raised\n(in models/a.sql:1:16)\n(in macros/m.sql:4:19)",
        );
        assert_eq!(text, "invalid operation: it raised");
        let seen: Vec<(String, u32, u32)> = places
            .iter()
            .map(|place| (place.file.display().to_string(), place.line, place.column))
            .collect();
        assert_eq!(
            seen,
            [
                ("models/a.sql".to_string(), 1, 16),
                ("macros/m.sql".to_string(), 4, 19)
            ]
        );
        let (text, places) = split_places("nothing (in the text) to cut");
        assert_eq!((text, places.len()), ("nothing (in the text) to cut", 0));
    }
}
