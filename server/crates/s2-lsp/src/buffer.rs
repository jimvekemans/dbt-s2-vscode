//! The analysis of the text on screen of one model file: rendered by the engine,
//! traced and linted as its saved file is, on the worker that owns the engine.

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lsp_types::{Diagnostic, NumberOrString};
use s2_engine::{CannotRender, EngineProject, TemplatePlace};
use s2_graph::{IndexedProject, NodeLineage, ProjectLineage};
use s2_lint::Rule;
use s2_project::{
    CompiledRender, Materialization, NodeId, NodeKind, ProblemKind, ProjectNode,
    RenderProblem, RenderVariant,
};
use s2_sourcemap::{SourceMap, TextSpan};
use s2_sql::{LineColumn, SqlText, Utf16Position};

use crate::analysis::{Analysis, BufferIndex, range_of};
use crate::diagnostics::{
    describe_jinja_problem, gather_buffer_diagnostics, move_fix_data,
    prepare_jinja_diagnostic, prepare_jinja_problem_diagnostic,
};
use crate::documents::TextChange;
use crate::lint::lint_buffer;
use crate::protocol::{TextPosition, TextRange};
use crate::style::{StyleState, describe_style_findings};
use s2_draft::{JinjaProblem, check_chains, check_jinja, scan_jinja};

/// Time spent per step of one analysis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepTimes {
    pub render: Duration,
    pub trace: Duration,
    pub lint: Duration,
    pub index: Duration,
}

impl StepTimes {
    pub fn total(&self) -> Duration {
        self.render + self.trace + self.lint + self.index
    }
}

pub enum BufferOutcome {
    Analysed {
        buffer: Arc<BufferIndex>,
        /// Every diagnostic of the file, the lint's included.
        diagnostics: Vec<Diagnostic>,
    },
    /// The text could not be analysed; the last analysis of it stays.
    Blocked(Blocked),
    /// No model of the project is defined by this file.
    NotInProject,
    /// The project is being read; the text is read when it is.
    WaitingForProject,
    /// A file that is no model: only its own text is checked.
    TextOnly {
        diagnostics: Vec<Diagnostic>,
        scratch: Scratch,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scratch {
    /// Scratch SQL: every request but code actions answers empty.
    Sql,
    /// A macro file: requests answer as for the saved file.
    MacroFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    Jinja {
        message: String,
        at: Option<TemplatePlace>,
    },
    TookTooLong,
    /// A Jinja problem in dbt S2's words, at its place in the text.
    JinjaText(JinjaProblem),
    /// The analysis stopped on a fault of dbt S2.
    Failed {
        message: String,
    },
}

impl Blocked {
    pub fn message(&self) -> String {
        match self {
            Blocked::Jinja { message, .. } | Blocked::Failed { message } => {
                message.clone()
            }
            Blocked::JinjaText(problem) => problem.message.clone(),
            Blocked::TookTooLong => CannotRender::TookTooLong.to_string(),
        }
    }
}

pub struct BufferAnalysis {
    pub outcome: BufferOutcome,
    pub times: StepTimes,
}

/// What the analysis reads: the served analysis for everything about other files,
/// the worker's own project (borrowed while the lint runs on this model's lineage)
/// and the lint rules turned off.
pub struct BufferContext<'a> {
    pub engine: &'a EngineProject,
    pub project: &'a mut IndexedProject,
    pub served: &'a Analysis,
    pub skipped_rules: &'a BTreeSet<Rule>,
    /// This file's lint diagnostics of the last index run, at the saved text.
    pub served_lint: &'a [Diagnostic],
    pub style: &'a StyleState,
}

pub fn analyse_buffer(
    context: &mut BufferContext,
    path: &Path,
    text: &str,
) -> BufferAnalysis {
    let mut times = StepTimes::default();
    let saved = context
        .served
        .node_of_file(path)
        .and_then(|node| context.served.project_index().find_project_node(node))
        .filter(|node| node.kind == NodeKind::Model)
        .cloned();
    let Some(saved) = saved else {
        return BufferAnalysis {
            outcome: BufferOutcome::NotInProject,
            times,
        };
    };
    let started = Instant::now();
    let macro_names = context.served.project_index().macro_names();
    let scan = scan_jinja(text);
    let found = check_jinja(&scan)
        .into_iter()
        .next()
        .or_else(|| check_chains(text, &scan).into_iter().next());
    if let Some(problem) = found {
        return BufferAnalysis {
            outcome: BufferOutcome::Blocked(Blocked::JinjaText(problem)),
            times,
        };
    }
    let rendered = render_variants(context.engine, &saved, text, &macro_names);
    times.render = started.elapsed();
    let (node, problems) = match rendered {
        Ok(rendered) => rendered,
        Err(outcome) => return BufferAnalysis { outcome, times },
    };

    let started = Instant::now();
    fail_on_request(&node.name);
    let lineage = context.project.trace_buffer(&node, &problems);
    times.trace = started.elapsed();

    let started = Instant::now();
    let saved_text = context
        .served
        .indexed_template(node.file_path.as_deref().unwrap_or(Path::new("")))
        .unwrap_or_default();
    let project_wide = move_diagnostics(context.served_lint, saved_text, text);
    let (lint, chunk_plan) =
        with_node_swapped(context.project, &node, &lineage, |project| {
            lint_buffer(
                context.served.project_index(),
                project,
                &node.id,
                text,
                context.skipped_rules,
                &project_wide,
            )
        });
    times.lint = started.elapsed();

    let started = Instant::now();
    let style = read_style(
        context.style,
        &node,
        &lineage,
        &context.project.catalog,
        &context.project.lineage,
        text,
    );
    let index = context.served.project_index();
    let Some(file) = index.build_file_index(&node, text, Some(&lineage)) else {
        return BufferAnalysis {
            outcome: BufferOutcome::NotInProject,
            times,
        };
    };
    let column_edges = index.project.lineage.gather_column_edges_of(&lineage);
    let buffer = Arc::new(BufferIndex {
        node,
        lineage,
        file,
        column_edges,
        problems,
        chunk_plan,
        style_changes: style.changes,
    });
    let overlaid = context.served.with_buffer(buffer.clone());
    let mut diagnostics =
        gather_buffer_diagnostics(&overlaid, &buffer.file, &buffer.node.id);
    diagnostics.extend(lint);
    diagnostics.extend(describe_style_findings(
        &style.findings,
        &SqlText::new(text),
    ));
    times.index = started.elapsed();
    BufferAnalysis {
        outcome: BufferOutcome::Analysed {
            buffer,
            diagnostics,
        },
        times,
    }
}

/// What the house style says of the text on screen: nothing when it is switched off.
fn read_style(
    state: &StyleState,
    node: &ProjectNode,
    lineage: &NodeLineage,
    catalog: &s2_catalog::Catalog,
    project: &ProjectLineage,
    text: &str,
) -> s2_refactor::StyleFindings {
    if !state.enabled {
        return s2_refactor::StyleFindings::default();
    }
    let options = state.options(s2_refactor::Connectivity::Offline);
    s2_refactor::find_style_findings(&s2_refactor::StyleFindingsRequest {
        node,
        lineage,
        catalog,
        project,
        template: text,
        options,
    })
}

/// The saved node with the renders of `text`, and the failures of the variants that
/// did not render; `Err` when no variant rendered.
fn render_variants(
    engine: &EngineProject,
    saved: &ProjectNode,
    text: &str,
    macro_names: &[String],
) -> Result<(ProjectNode, Vec<RenderProblem>), BufferOutcome> {
    let mut node = saved.clone();
    node.renders.clear();
    let mut problems = Vec::new();
    let mut first_failure = None;
    for variant in gather_variants(saved) {
        let failure = match engine.render_buffer(&saved.id, variant, text) {
            Ok(render) => {
                let mut source_map =
                    SourceMap::from_render_spans(&render.spans, text, &render.sql);
                source_map.hold_values(render.held);
                let compiled_path = saved
                    .find_render(variant)
                    .and_then(|stored| stored.compiled_path.clone());
                node.renders.push(CompiledRender {
                    variant,
                    sql: render.sql,
                    compiled_path,
                    source_map: Some(source_map),
                });
                continue;
            }
            Err(CannotRender::NotInProject) => return Err(BufferOutcome::NotInProject),
            Err(CannotRender::TookTooLong) => {
                return Err(BufferOutcome::Blocked(Blocked::TookTooLong));
            }
            Err(CannotRender::Jinja { message, at }) => Blocked::Jinja { message, at },
            Err(CannotRender::Engine(error)) => Blocked::Jinja {
                message: error.to_string(),
                at: None,
            },
        };
        let message = describe_engine_message(&failure);
        problems.push(RenderProblem {
            node: saved.id.clone(),
            variant,
            kind: ProblemKind::NotCompiled,
            message: message.clone(),
        });
        let failure = match describe_jinja_problem(text, Some(&message), macro_names) {
            Some(problem) => Blocked::JinjaText(problem),
            None => failure,
        };
        first_failure.get_or_insert(failure);
    }
    match (node.renders.is_empty(), first_failure) {
        (true, Some(failure)) => Err(BufferOutcome::Blocked(failure)),
        _ => Ok((node, problems)),
    }
}

/// The variants the engine renders the model in.
pub(crate) fn gather_variants(node: &ProjectNode) -> Vec<RenderVariant> {
    match node.config.materialization {
        Materialization::Incremental => {
            vec![RenderVariant::Normal, RenderVariant::FullRefresh]
        }
        _ => vec![RenderVariant::Normal],
    }
}

/// As the engine words a failed render of a saved file.
fn describe_engine_message(failure: &Blocked) -> String {
    match failure {
        Blocked::Jinja {
            message,
            at: Some(at),
        } => format!(
            "{message}\n(in {}:{}:{})",
            at.file.display(),
            at.line,
            at.column
        ),
        other => other.message(),
    }
}

/// Runs `step` with the node's renders and lineage in the project in place of the
/// saved ones, and puts those back.
fn with_node_swapped<T>(
    project: &mut IndexedProject,
    node: &ProjectNode,
    lineage: &s2_graph::NodeLineage,
    step: impl FnOnce(&IndexedProject) -> T,
) -> T {
    let id: &NodeId = &node.id;
    let saved_node = project.snapshot.nodes.insert(id.clone(), node.clone());
    let saved_lineage = project.lineage.replace_node(lineage.clone());
    let result = catch_unwind(AssertUnwindSafe(|| step(project)));
    match saved_node {
        Some(saved) => project.snapshot.nodes.insert(id.clone(), saved),
        None => project.snapshot.nodes.remove(id),
    };
    if let Some(saved) = saved_lineage {
        project.lineage.replace_node(saved);
    }
    result.unwrap_or_else(|panic| resume_unwind(panic))
}

/// The analysis of one file, where a panic costs that analysis only.
pub fn analyse_buffer_safely(
    context: &mut BufferContext,
    path: &Path,
    text: &str,
) -> BufferAnalysis {
    let outcome =
        catch_unwind(AssertUnwindSafe(|| analyse_buffer(context, path, text)));
    outcome.unwrap_or_else(|panic| BufferAnalysis {
        outcome: BufferOutcome::Blocked(Blocked::Failed {
            message: describe_panic(panic.as_ref()),
        }),
        times: StepTimes::default(),
    })
}

pub fn describe_panic(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap_or_else(|| "no reason given".to_string())
}

static FAILING_MODEL: Mutex<Option<String>> = Mutex::new(None);

/// For tests: the analysis of typed text of this model panics, as a fault would.
#[doc(hidden)]
pub fn fail_analysis_of(model: Option<&str>) {
    *FAILING_MODEL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = model.map(str::to_string);
}

fn fail_on_request(model: &str) {
    let failing = FAILING_MODEL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if failing.as_deref() == Some(model) {
        drop(failing);
        panic!("the analysis of {model} was made to fail");
    }
}

/// The diagnostics shown for text on screen that differs from the last analysed
/// text: those of the last analysis, moved with the text, and the engine's error
/// when the newest text could not be analysed.
pub fn compose_buffer_diagnostics(
    analysed: &str,
    diagnostics: &[Diagnostic],
    blocked: Option<(&str, &Blocked)>,
    on_screen: &str,
    path: &Path,
) -> Vec<Diagnostic> {
    let mut moved = move_diagnostics(diagnostics, analysed, on_screen);
    let Some((blocked_text, reason)) = blocked else {
        return moved;
    };
    if matches!(reason, Blocked::Failed { .. }) {
        return moved;
    }
    if let Blocked::JinjaText(problem) = reason {
        let error =
            prepare_jinja_problem_diagnostic(&SqlText::new(blocked_text), problem);
        let on_screen_error =
            move_diagnostics(std::slice::from_ref(&error), blocked_text, on_screen);
        for error in on_screen_error {
            let known = moved.iter().any(|diagnostic| {
                diagnostic.range == error.range && diagnostic.message == error.message
            });
            if !known {
                moved.push(error);
            }
        }
        return moved;
    }
    let blocked_sql = SqlText::new(blocked_text);
    let changed = TextChange::between(analysed, blocked_text)
        .region()
        .map_or(TextSpan::new(0, 0), |region| region.after);
    let elsewhere = range_of(&blocked_sql, changed);
    let (message, at) = match reason {
        Blocked::Jinja { message, at } => (message.clone(), at.as_ref()),
        Blocked::TookTooLong | Blocked::Failed { .. } | Blocked::JinjaText(_) => {
            (reason.message(), None)
        }
    };
    let place = at.map(|place| {
        let at = LineColumn {
            line: u64::from(place.line),
            column: u64::from(place.column.max(1)),
        };
        (place.file.as_path(), at)
    });
    let error =
        prepare_jinja_diagnostic(&blocked_sql, path, &message, place, elsewhere);
    let on_screen_error =
        move_diagnostics(std::slice::from_ref(&error), blocked_text, on_screen)
            .pop()
            .unwrap_or_else(|| {
                let changed = TextChange::between(blocked_text, on_screen)
                    .region()
                    .map_or(TextSpan::new(0, 0), |region| region.after);
                Diagnostic {
                    range: to_lsp_range(range_of(&SqlText::new(on_screen), changed)),
                    ..error
                }
            });
    // A saved read tells a load problem at a place and drops the render's error there.
    let load = Some(NumberOrString::String("load".to_string()));
    let known = moved.iter().any(|diagnostic| {
        let same = diagnostic.range == on_screen_error.range
            && diagnostic.message == on_screen_error.message;
        let load_there = diagnostic.range.start == on_screen_error.range.start
            && diagnostic.code == load;
        same || load_there
    });
    if !known {
        moved.push(on_screen_error);
    }
    moved
}

/// Diagnostics of `before`, at the same text in `after`; those on changed text are
/// dropped.
pub fn move_diagnostics(
    diagnostics: &[Diagnostic],
    before: &str,
    after: &str,
) -> Vec<Diagnostic> {
    let change = TextChange::between(before, after);
    if change.is_none() {
        return diagnostics.to_vec();
    }
    let before = SqlText::new(before);
    let after = SqlText::new(after);
    diagnostics
        .iter()
        .filter_map(|diagnostic| {
            let range = move_range(&change, &before, &after, diagnostic.range)?;
            let mut moved = Diagnostic {
                range,
                ..diagnostic.clone()
            };
            move_fix_data(&mut moved, &|range: TextRange| {
                let range = lsp_types::Range::new(
                    lsp_types::Position::new(range.start.line, range.start.character),
                    lsp_types::Position::new(range.end.line, range.end.character),
                );
                let moved = move_range(&change, &before, &after, range)?;
                Some(TextRange {
                    start: TextPosition {
                        line: moved.start.line,
                        character: moved.start.character,
                    },
                    end: TextPosition {
                        line: moved.end.line,
                        character: moved.end.character,
                    },
                })
            });
            Some(moved)
        })
        .collect()
}

pub fn move_range(
    change: &TextChange,
    before: &SqlText,
    after: &SqlText,
    range: lsp_types::Range,
) -> Option<lsp_types::Range> {
    let offset = |position: lsp_types::Position| {
        before.byte_offset_of_utf16(Utf16Position {
            line: position.line,
            character: position.character,
        })
    };
    let span = TextSpan::new(offset(range.start)?, offset(range.end)?);
    let moved = change.forward_span(span)?;
    Some(to_lsp_range(range_of(after, moved)))
}

fn to_lsp_range(range: TextRange) -> lsp_types::Range {
    lsp_types::Range::new(
        lsp_types::Position::new(range.start.line, range.start.character),
        lsp_types::Position::new(range.end.line, range.end.character),
    )
}
