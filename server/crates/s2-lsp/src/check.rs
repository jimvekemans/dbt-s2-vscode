//! A check of a saved model on the live worker: SingleStore's result shape without
//! rows, a rejection placed on the template, and lineage's columns compared with the
//! engine's.

use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use lsp_server::RequestId;
use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range};
use s2_catalog::Completeness;
use s2_graph::IndexedProject;
use s2_live::{
    CannotResolve, CheckOutcome, ErrorTarget, ResolvedStatement, StatementRequest,
    StatementScope, UpstreamPolicy, VariantChoice, WarehouseTables,
    check_against_warehouse, find_near_text, locate_warehouse_error, resolve_statement,
};
use s2_project::{CompiledRender, NodeId};
use s2_refactor::ResultColumn;
use s2_sourcemap::TextSpan;
use s2_warehouse::{ConnectionDetails, Warehouse};

use crate::analysis::{
    Analysis, CheckedColumns, FileIndex, RenderIndex, hash_compiled_sql,
};
use crate::cancel_token::CancelToken;
use crate::errors::LiveError;
use crate::preview::{LiveConnection, prepare_upstream};
use crate::protocol::{CheckOutcomeName, CheckParams, CheckResult, ResultColumnType};
use s2_sql::sqlparser::tokenizer::Token;

/// The source of every problem a check publishes.
pub const WAREHOUSE_SOURCE: &str = "dbt S2 (warehouse)";
const REJECTED_CODE: &str = "warehouse-rejected";
const DIFFERS_CODE: &str = "lineage-differs";

pub struct CheckJob {
    pub id: RequestId,
    pub uri: String,
    pub node: NodeId,
    pub params: CheckParams,
    pub analysis: Analysis,
    pub token: Arc<CancelToken>,
    pub full_reads: u64,
}

/// What the main thread publishes and answers.
pub struct CheckDone {
    pub id: RequestId,
    pub uri: String,
    pub node: NodeId,
    pub answer: Result<CheckResult, LiveError>,
    /// On the model's template; `None` when nothing was asked, so the last ones stay.
    pub diagnostics: Option<Vec<Diagnostic>>,
    pub engine: Option<CheckedColumns>,
    /// Of the compiled SQL checked: its problems are shown while it is the model's.
    pub sql_hash: u64,
}

pub fn run_check(
    job: &CheckJob,
    live: &LiveConnection,
    upstream: UpstreamPolicy,
) -> CheckDone {
    let node = job.analysis.find_project_node(&job.node);
    let sql_hash = node.map(hash_compiled_sql).unwrap_or_default();
    let done = |answer, diagnostics, engine| CheckDone {
        id: job.id.clone(),
        uri: job.uri.clone(),
        node: job.node.clone(),
        answer,
        diagnostics,
        engine,
        sql_hash,
    };
    let Some(node) = node else {
        return done(Err(LiveError::NoLongerAModel), None, None);
    };
    let mut result = CheckResult {
        outcome: CheckOutcomeName::Cancelled,
        model: node.name.clone(),
        message: None,
        columns: Vec::new(),
        sql: None,
    };
    if job.token.is_cancelled() {
        return done(Ok(result), None, None);
    }
    let request = StatementRequest {
        project: &job.analysis.project.snapshot,
        model: job.node.clone(),
        variant: VariantChoice::Auto,
        scope: StatementScope::Model,
        session_database: Some(live.details.database()),
        target: live.details.target().to_string(),
        user: live.details.user(),
        upstream,
    };
    let tables = WarehouseTables {
        warehouse: live.warehouse.as_ref(),
    };
    let resolved =
        match resolve_statement(&request, &job.analysis.project.lineage, &tables) {
            Ok(resolved) => resolved,
            Err(_) if job.token.is_cancelled() => return done(Ok(result), None, None),
            Err(CannotResolve::Lookup(error)) => {
                return done(Err(error.into()), None, None);
            }
            Err(refused) => {
                result.outcome = CheckOutcomeName::NotSent;
                result.message = Some(refused.message());
                result.sql = refused.sql().map(str::to_string);
                return done(Ok(result), Some(Vec::new()), None);
            }
        };
    result.sql = Some(resolved.statement.as_str().to_string());
    let traced = gather_traced_columns(&job.analysis, &job.node);
    let outcome = job.token.run_watched(live.warehouse.as_ref(), || {
        check_against_warehouse(live.warehouse.as_ref(), &resolved, &traced)
    });
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(_) if job.token.is_cancelled() => return done(Ok(result), None, None),
        Err(error) => return done(Err(error.into()), None, None),
    };
    result.message = outcome.describe();
    result.columns = outcome
        .columns()
        .iter()
        .map(|column| ResultColumnType {
            name: column.name.clone(),
            type_name: column.engine_type.clone(),
        })
        .collect();
    let upstream = resolved
        .substitutions
        .iter()
        .filter_map(|substitution| match substitution {
            s2_live::Substitution::OnTheFly { model, .. } => {
                let node = job.analysis.find_project_node(model)?;
                Some((model.clone(), hash_compiled_sql(node)))
            }
            s2_live::Substitution::SharedBuild { .. } => None,
        })
        .collect();
    let engine = (!result.columns.is_empty()).then(|| CheckedColumns {
        connection: describe_checked_connection(&live.details),
        upstream,
        sql_hash,
        columns: result
            .columns
            .iter()
            .map(|column| (column.name.clone(), column.type_name.clone()))
            .collect(),
    });
    let file = job.analysis.file_index(&job.node);
    let diagnostics = match (&outcome, file) {
        (CheckOutcome::Clean { .. }, _) | (_, None) => Vec::new(),
        (CheckOutcome::Differs { difference, .. }, Some(file)) => {
            vec![prepare_diagnostic(
                first_line(file),
                DiagnosticSeverity::WARNING,
                DIFFERS_CODE,
                difference.describe(),
            )]
        }
        (CheckOutcome::Rejected { code, message }, Some(file)) => {
            let (range, upstream) =
                locate_rejection(&job.analysis, file, &resolved, *code, message);
            if let Some(model) = upstream {
                result.message = result
                    .message
                    .map(|described| describe_upstream_problem(&described, &model));
            }
            vec![prepare_diagnostic(
                range,
                DiagnosticSeverity::ERROR,
                REJECTED_CODE,
                result.message.clone().unwrap_or_default(),
            )]
        }
    };
    result.outcome = match outcome {
        CheckOutcome::Clean { .. } => CheckOutcomeName::Clean,
        CheckOutcome::Differs { .. } => CheckOutcomeName::Differs,
        CheckOutcome::Rejected { .. } => CheckOutcomeName::Rejected,
    };
    done(Ok(result), Some(diagnostics), engine)
}

/// How long *Refactor File* waits for SingleStore's types before it goes on without them.
const TYPE_CHECK_LIMIT: Duration = Duration::from_secs(10);

/// The names and types of the columns of `model` rendered as `renders`, asked as a check
/// asks them (the guarded SELECT of the compiled model, its inputs that are not built read
/// on the fly), within ten seconds; or why not, in words for the report.
pub(crate) fn ask_result_types(
    indexed: &IndexedProject,
    warehouse: &dyn Warehouse,
    details: &ConnectionDetails,
    model: &NodeId,
    renders: &[CompiledRender],
) -> Result<Vec<ResultColumn>, String> {
    let mut project = indexed.snapshot.clone();
    let node = project
        .nodes
        .get_mut(model)
        .ok_or_else(|| "the model is no longer in the project".to_string())?;
    node.renders = renders.to_vec();
    let request = StatementRequest {
        project: &project,
        model: model.clone(),
        variant: VariantChoice::Auto,
        scope: StatementScope::Model,
        session_database: Some(details.database()),
        target: details.target().to_string(),
        user: details.user(),
        upstream: prepare_upstream(None, None),
    };
    let tables = WarehouseTables { warehouse };
    let resolved = resolve_statement(&request, &indexed.lineage, &tables)
        .map_err(|refused| describe_unresolved(&refused))?;
    let token = CancelToken::default();
    let outcome = run_within(TYPE_CHECK_LIMIT, &token, || {
        token.run_watched(warehouse, || {
            check_against_warehouse(warehouse, &resolved, &[])
        })
    });
    match outcome {
        Ok(CheckOutcome::Clean { columns } | CheckOutcome::Differs { columns, .. }) => {
            Ok(columns
                .into_iter()
                .map(|column| ResultColumn {
                    name: column.name,
                    type_name: column.engine_type,
                })
                .collect())
        }
        Ok(CheckOutcome::Rejected { code, .. }) => {
            Err(format!("SingleStore refused the model (error {code})"))
        }
        Err(_) if token.is_cancelled() => {
            Err("SingleStore did not answer in 10 s".to_string())
        }
        Err(_) => Err("SingleStore answered with an error".to_string()),
    }
}

/// Why a statement was not sent, without the warehouse's own words (they can name a
/// host).
fn describe_unresolved(refused: &CannotResolve) -> String {
    match refused {
        CannotResolve::TableMissing(_) => "an input is not built on this target",
        CannotResolve::Lookup(_) => "the tables the model reads could not be looked up",
        CannotResolve::NotReadOnly { .. } => {
            "the compiled model is not a statement dbt S2 sends"
        }
        CannotResolve::UnknownModel { .. }
        | CannotResolve::NotCompiled { .. }
        | CannotResolve::NoSuchCte { .. }
        | CannotResolve::NoAnchor { .. } => "the compiled model could not be read",
    }
    .to_string()
}

/// `work`, cancelled through `token` when it runs longer than `limit`.
fn run_within<T>(limit: Duration, token: &CancelToken, work: impl FnOnce() -> T) -> T {
    let (done, waited) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            if let Err(RecvTimeoutError::Timeout) = waited.recv_timeout(limit) {
                token.cancel();
            }
        });
        let outcome = work();
        drop(done);
        outcome
    })
}

/// What engine types are tied to besides the SQL: they go when it changes.
pub(crate) fn describe_checked_connection(
    details: &s2_warehouse::ConnectionDetails,
) -> String {
    format!(
        "{} {} {} {}",
        details.target(),
        details.address(),
        details.user(),
        details.database()
    )
}

/// Lineage's output columns, when it knows all of them.
pub(crate) fn gather_traced_columns(analysis: &Analysis, node: &NodeId) -> Vec<String> {
    let Some(lineage) = analysis.find_lineage(node) else {
        return Vec::new();
    };
    if lineage.completeness != Completeness::Closed {
        return Vec::new();
    }
    lineage
        .columns
        .iter()
        .map(|column| column.name.clone())
        .collect()
}

/// 1054 on the column it names, 1146 on the `ref` or `source` that wrote the table,
/// 1064 on the template line of the text after `near`; else the model's first line.
/// A name only an upstream model computed on the fly holds stands on the `ref` it is
/// read through, with that model's name.
pub(crate) fn locate_rejection(
    analysis: &Analysis,
    file: &FileIndex,
    resolved: &ResolvedStatement,
    code: i32,
    message: &str,
) -> (Range, Option<String>) {
    let (located, upstream) = match locate_warehouse_error(code, message) {
        ErrorTarget::Name { qualifier, name } => {
            let place = |sql_name: &str, qualifier: Option<&str>| {
                let render = find_checked_render(file, resolved)?;
                let span =
                    find_reference(render.compiled.as_str(), qualifier, sql_name)?;
                to_range(analysis.location_in_file(file, render, span)?)
            };
            let own = find_checked_render(file, resolved)
                .map(|render| render.compiled.as_str())
                .unwrap_or_default();
            let spellings = match qualifier.as_deref() {
                Some(qualifier) => vec![Some(qualifier), None],
                None => vec![None],
            };
            spellings
                .into_iter()
                .find_map(|qualifier| {
                    if find_reference(own, qualifier, &name).is_some() {
                        return Some((place(&name, qualifier), None));
                    }
                    let (through, holder) =
                        find_upstream_holding(resolved, own, qualifier, &name)?;
                    let holder = analysis
                        .find_project_node(holder)
                        .map(|node| node.name.clone());
                    Some((place(&through.table, None), holder))
                })
                .unwrap_or((None, None))
        }
        ErrorTarget::Near { text, line } => {
            (locate_near(analysis, file, resolved, &text, line), None)
        }
        ErrorTarget::Model => (None, None),
    };
    (located.unwrap_or_else(|| first_line(file)), upstream)
}

pub(crate) fn describe_upstream_problem(described: &str, model: &str) -> String {
    format!(
        "{described}. It is in {model}, which dbt S2 computed on the fly because it is \
         not built."
    )
}

/// The model computed on the fly whose SQL holds the reference, and the table the
/// checked model reads it through.
fn find_upstream_holding<'a>(
    resolved: &'a ResolvedStatement,
    own: &str,
    qualifier: Option<&str>,
    name: &str,
) -> Option<(&'a s2_catalog::RelationKey, &'a NodeId)> {
    let computed: Vec<(&s2_catalog::RelationKey, &NodeId, &str)> = resolved
        .substitutions
        .iter()
        .filter_map(|substitution| match substitution {
            s2_live::Substitution::OnTheFly {
                model, read, sql, ..
            } => Some((read, model, sql.as_str())),
            s2_live::Substitution::SharedBuild { .. } => None,
        })
        .collect();
    let (_, holder, _) = computed
        .iter()
        .find(|(_, _, sql)| find_reference(sql, qualifier, name).is_some())?;
    let reads = |sql: &str, read: &s2_catalog::RelationKey| {
        find_reference(sql, None, &read.table).is_some()
    };
    let reaches = |start: usize| {
        let mut seen = vec![start];
        let mut at = 0;
        while let Some(&index) = seen.get(at) {
            if computed[index].1 == *holder {
                return true;
            }
            for (next, (read, _, _)) in computed.iter().enumerate() {
                if !seen.contains(&next) && reads(computed[index].2, read) {
                    seen.push(next);
                }
            }
            at += 1;
        }
        false
    };
    let through = (0..computed.len())
        .filter(|index| reads(own, computed[*index].0))
        .find(|index| reaches(*index))?;
    Some((computed[through].0, holder))
}

fn find_checked_render<'a>(
    file: &'a FileIndex,
    resolved: &ResolvedStatement,
) -> Option<&'a RenderIndex> {
    file.renders
        .iter()
        .find(|render| render.variant == resolved.variant)
        .or_else(|| file.renders.first())
}

/// The first `qualifier.name` in the SQL, or without a qualifier its first `name`; the
/// span covers both parts.
fn find_reference(sql: &str, qualifier: Option<&str>, name: &str) -> Option<TextSpan> {
    let tokens = s2_sql::locate_tokens(sql)?;
    let words: Vec<&s2_sql::LocatedToken> = tokens
        .iter()
        .filter(|located| !matches!(located.token, Token::Whitespace(_)))
        .collect();
    let is_word = |located: &s2_sql::LocatedToken, text: &str| matches!(&located.token, Token::Word(word) if word.value.eq_ignore_ascii_case(text));
    let Some(qualifier) = qualifier else {
        return words
            .iter()
            .find(|located| is_word(located, name))
            .map(|located| located.span);
    };
    words.windows(3).find_map(|three| {
        let [first, dot, last] = three else {
            return None;
        };
        (is_word(first, qualifier)
            && matches!(dot.token, Token::Period)
            && is_word(last, name))
        .then(|| TextSpan::new(first.span.start, last.span.end))
    })
}

fn to_range(location: crate::protocol::FileLocation) -> Option<Range> {
    let point =
        |at: &crate::protocol::TextPosition| Position::new(at.line, at.character);
    Some(Range::new(
        point(&location.range.start),
        point(&location.range.end),
    ))
}

fn locate_near(
    analysis: &Analysis,
    file: &FileIndex,
    resolved: &ResolvedStatement,
    text: &str,
    line: Option<usize>,
) -> Option<Range> {
    let render = file
        .renders
        .iter()
        .find(|render| render.variant == resolved.variant)
        .or_else(|| file.renders.first())?;
    let compiled = render.compiled.as_str();
    let statement_start = compiled.find(resolved.statement.as_str()).unwrap_or(0);
    let found = find_near_text(compiled, statement_start, text, line)?;
    let word_end = compiled[found.clone()]
        .find(char::is_whitespace)
        .map_or(found.end, |at| found.start + at);
    let location = analysis.location_in_file(
        file,
        render,
        TextSpan::new(found.start, word_end),
    )?;
    let point =
        |at: &crate::protocol::TextPosition| Position::new(at.line, at.character);
    Some(Range::new(
        point(&location.range.start),
        point(&location.range.end),
    ))
}

pub(crate) fn first_line(file: &FileIndex) -> Range {
    let text = file.template.as_str();
    let line = text.lines().next().unwrap_or_default();
    let end = line.encode_utf16().count() as u32;
    Range::new(Position::new(0, 0), Position::new(0, end))
}

fn prepare_diagnostic(
    range: Range,
    severity: DiagnosticSeverity,
    code: &str,
    message: String,
) -> Diagnostic {
    Diagnostic {
        range,
        severity: Some(severity),
        code: Some(NumberOrString::String(code.to_string())),
        source: Some(WAREHOUSE_SOURCE.to_string()),
        message,
        ..Diagnostic::default()
    }
}
