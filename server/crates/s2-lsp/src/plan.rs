//! Explain and profile on the live worker: the statement a preview would send, its
//! plan as a tree of steps with flags and links, or what each step did.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lsp_server::RequestId;
use s2_catalog::RelationKey;
use s2_live::{
    CannotResolve, HeaderFacts, PlanFailure, PreviewEnd, ReadPlan, SavedState,
    StatementRequest, UpstreamPolicy, VariantChoice, WarehouseTables,
    describe_rejection, explain_select, profile_select, render_profile_prompt,
    render_result_header, resolve_statement,
};
use s2_project::NodeId;
use s2_queryplan::{PlanFlag, PlanNode, ScannedTable, describe_flag};
use s2_warehouse::{
    ConnectionDetails, ReadOnlySql, WarehouseError, prepare_read_only_statement,
};

use crate::analysis::Analysis;
use crate::cancel_token::CancelToken;
use crate::check::describe_checked_connection;
use crate::errors::LiveError;
use crate::preview::{LiveConnection, prepare_scope};
use crate::protocol::{
    FileLocation, PlanField, PlanFlagName, PlanKind, PlanOutcome, PlanParams,
    PlanResult, PlanStep, PlanTable, PreviewProblem,
};
use crate::scratch_run::ScratchStatement;

pub struct PlanJob {
    pub id: RequestId,
    pub kind: PlanKind,
    pub params: PlanParams,
    pub analysis: Analysis,
    pub of: PlanOf,
    pub token: Arc<CancelToken>,
    pub full_reads: u64,
}

/// What is planned: a model, or a statement of a scratch file.
pub enum PlanOf {
    Model {
        node: NodeId,
        template: String,
    },
    Scratch {
        name: String,
        statement: ScratchStatement,
    },
}

pub fn run_plan(
    job: &PlanJob,
    live: &LiveConnection,
    upstream: UpstreamPolicy,
) -> Result<PlanResult, LiveError> {
    if job.token.is_cancelled() {
        return Ok(prepare_cancelled_plan(job, live.details.target()));
    }
    match &job.of {
        PlanOf::Model { node, template } => {
            run_model_plan(job, node, template, live, upstream)
        }
        PlanOf::Scratch { name, statement } => {
            run_scratch_plan(job, name, statement, live)
        }
    }
}

/// The answer to a plan cancelled or replaced before anything was sent.
pub fn prepare_cancelled_plan(job: &PlanJob, target: &str) -> PlanResult {
    let (model, shown) = match &job.of {
        PlanOf::Model { node, .. } => {
            let name = job
                .analysis
                .find_project_node(node)
                .map(|node| node.name.clone())
                .unwrap_or_default();
            (name.clone(), name)
        }
        PlanOf::Scratch { name, statement } => (
            name.clone(),
            format!("{name} · line {}", statement.position.line + 1),
        ),
    };
    let facts = HeaderFacts {
        model: shown,
        cte: None,
        target: target.to_string(),
        variant: None,
        substitutions: None,
        saved: saved_state(job),
    };
    PlanResult {
        kind: job.kind,
        outcome: PlanOutcome::Cancelled,
        header: render_result_header(
            &facts,
            &PreviewEnd::Cancelled {
                after: Duration::ZERO,
            },
        ),
        model,
        cte: None,
        steps: Vec::new(),
        raw: None,
        profile_prompt: None,
        problem: None,
        sql: None,
        statement_token: None,
    }
}

fn run_scratch_plan(
    job: &PlanJob,
    name: &str,
    statement: &ScratchStatement,
    live: &LiveConnection,
) -> Result<PlanResult, LiveError> {
    let facts = HeaderFacts {
        model: format!("{name} · line {}", statement.position.line + 1),
        cte: None,
        target: live.details.target().to_string(),
        variant: None,
        substitutions: None,
        saved: saved_state(job),
    };
    let mut result = PlanResult {
        kind: job.kind,
        outcome: PlanOutcome::NotSent,
        header: render_result_header(&facts, &PreviewEnd::NotSent),
        model: name.to_string(),
        cte: None,
        steps: Vec::new(),
        raw: None,
        profile_prompt: None,
        problem: None,
        sql: Some(statement.sql.clone()),
        statement_token: None,
    };
    let select = match prepare_read_only_statement(&statement.sql) {
        Ok(select) if !statement.has_other_jinja => select,
        Ok(_) => {
            result.problem = Some(problem(
                "Not sent: a scratch file fills in only ref() and source(); this statement \
                 holds other Jinja."
                    .to_string(),
            ));
            return Ok(result);
        }
        Err(refusal) => {
            result.problem = Some(problem(format!("Not sent: {refusal}")));
            return Ok(result);
        }
    };
    let prompt_name = facts.model.clone();
    let changed = "the statement".to_string();
    send_plan(job, &select, facts, (&prompt_name, &changed), live, result)
}

fn run_model_plan(
    job: &PlanJob,
    node: &NodeId,
    template: &str,
    live: &LiveConnection,
    upstream: UpstreamPolicy,
) -> Result<PlanResult, LiveError> {
    let project_node = job
        .analysis
        .find_project_node(node)
        .ok_or(LiveError::NotAModel)?;
    let mut result = PlanResult {
        kind: job.kind,
        outcome: PlanOutcome::Cancelled,
        header: String::new(),
        model: project_node.name.clone(),
        cte: None,
        steps: Vec::new(),
        raw: None,
        profile_prompt: None,
        problem: None,
        sql: None,
        statement_token: None,
    };
    let mut facts = HeaderFacts {
        model: project_node.name.clone(),
        cte: None,
        target: live.details.target().to_string(),
        variant: None,
        substitutions: None,
        saved: saved_state(job),
    };
    let request = StatementRequest {
        project: &job.analysis.project.snapshot,
        model: node.clone(),
        variant: VariantChoice::Auto,
        scope: prepare_scope(&job.params.scope, template),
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
            Err(_) if job.token.is_cancelled() => {
                result.header = render_result_header(
                    &facts,
                    &PreviewEnd::Cancelled {
                        after: Duration::ZERO,
                    },
                );
                return Ok(result);
            }
            Err(CannotResolve::Lookup(error)) => return Err(error.into()),
            Err(refused) => {
                result.outcome = PlanOutcome::NotSent;
                result.header = render_result_header(&facts, &PreviewEnd::NotSent);
                result.sql = refused.sql().map(str::to_string);
                result.problem = Some(PreviewProblem {
                    message: refused.message(),
                    code: None,
                    command: refused.command().map(str::to_string),
                });
                return Ok(result);
            }
        };
    if job.token.is_cancelled() {
        return Ok(prepare_cancelled_plan(job, live.details.target()));
    }
    result.cte = resolved.cte.clone();
    facts.cte = resolved.cte.clone();
    facts.variant = resolved.describe_variant().map(str::to_string);
    facts.substitutions = resolved.describe_substitutions();
    let prompt_name = resolved.cte.clone().unwrap_or(project_node.name.clone());
    let changed = project_node.name.clone();
    send_plan(
        job,
        &resolved.statement,
        facts,
        (&prompt_name, &changed),
        live,
        result,
    )
}

/// Explains or profiles the statement, watched for a cancel, and fills in the result.
fn send_plan(
    job: &PlanJob,
    select: &ReadOnlySql,
    facts: HeaderFacts,
    (prompt_name, changed_name): (&str, &str),
    live: &LiveConnection,
    mut result: PlanResult,
) -> Result<PlanResult, LiveError> {
    result.sql = Some(select.as_str().to_string());
    let token = hash_statement(select, &live.details);
    if job.kind == PlanKind::Profile && job.params.explained.as_deref() != Some(&token)
    {
        result.outcome = PlanOutcome::NotSent;
        result.header = render_result_header(&facts, &PreviewEnd::NotSent);
        result.problem = Some(problem(format!(
            "Not run: {changed_name}, what it reads or the connection changed since it \
             was explained. Explain it again, then profile it."
        )));
        return Ok(result);
    }
    result.statement_token = Some(token);
    let timeout =
        Duration::from_secs(u64::from(job.params.timeout_seconds.clamp(1, 600)));
    let started = Instant::now();
    let read = job
        .token
        .run_watched(live.warehouse.as_ref(), || match job.kind {
            PlanKind::Explain => {
                explain_select(live.warehouse.as_ref(), select, timeout)
            }
            PlanKind::Profile => {
                profile_select(live.warehouse.as_ref(), select, timeout)
            }
        });
    let read = match read {
        Ok(read) => read,
        Err(failure) => {
            fail(&mut result, &facts, failure, job, started.elapsed(), live);
            return Ok(result);
        }
    };
    result.outcome = PlanOutcome::Plan;
    result.header = describe_plan_header(&facts, job.kind, &read);
    let locate = |scan: &ScannedTable| {
        let database = scan.database.as_deref()?;
        let node = find_node_of_relation(
            &job.analysis,
            &RelationKey::new(database, &scan.table),
        )?;
        job.analysis.node_location(&node)
    };
    result.steps = read
        .tree
        .roots
        .iter()
        .map(|root| convert_step(root, &locate))
        .collect();
    if job.kind == PlanKind::Explain {
        result.profile_prompt = Some(render_profile_prompt(
            prompt_name,
            &read.tree,
            timeout.as_secs(),
        ));
    }
    result.raw = Some(read.json);
    Ok(result)
}

/// What a profile request carries back from its explain: the statement and the
/// connection it was explained on.
fn hash_statement(select: &ReadOnlySql, details: &ConnectionDetails) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    describe_checked_connection(details).hash(&mut hasher);
    select.as_str().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// `customer_orders · default · plan · 0.1 s`, `… · profile, 7 rows · 1.2 s`.
fn describe_plan_header(
    facts: &HeaderFacts,
    kind: PlanKind,
    read: &ReadPlan,
) -> String {
    let mut segments: Vec<String> = Vec::new();
    segments.extend(facts.cte.clone());
    segments.push(facts.model.clone());
    segments.push(facts.target.clone());
    segments.extend(facts.variant.clone());
    segments.push(match (kind, read.rows) {
        (PlanKind::Profile, Some(rows)) => {
            format!("profile, {}", s2_live::describe_rows(rows))
        }
        (PlanKind::Profile, None) => "profile".to_string(),
        (PlanKind::Explain, _) => "plan".to_string(),
    });
    segments.push(s2_warehouse::describe_duration(read.elapsed));
    segments.extend(facts.substitutions.clone());
    if facts.saved == SavedState::UnsavedChanges {
        segments.push("last saved version".to_string());
    }
    segments.join(" · ")
}

/// A model is planned from its saved file; a scratch statement from the text on screen.
fn saved_state(job: &PlanJob) -> SavedState {
    match (&job.of, job.params.unsaved) {
        (PlanOf::Model { .. }, true) => SavedState::UnsavedChanges,
        _ => SavedState::Saved,
    }
}

fn fail(
    result: &mut PlanResult,
    facts: &HeaderFacts,
    failure: PlanFailure,
    job: &PlanJob,
    after: Duration,
    live: &LiveConnection,
) {
    let error = match failure {
        PlanFailure::Unreadable(reason) => {
            result.outcome = PlanOutcome::Rejected;
            result.header =
                render_result_header(facts, &PreviewEnd::Rejected { after });
            result.problem = Some(problem(format!(
                "SingleStore's plan could not be read: {reason}."
            )));
            return;
        }
        PlanFailure::Warehouse(error) => error,
    };
    let timeout_seconds = u64::from(job.params.timeout_seconds.clamp(1, 600));
    let end = match job.token.is_cancelled() {
        true => PreviewEnd::Cancelled { after },
        false => PreviewEnd::of_error(&error, after, timeout_seconds),
    };
    result.header = render_result_header(facts, &end);
    (result.outcome, result.problem) = match (end, &error) {
        (PreviewEnd::Cancelled { .. }, _) => (PlanOutcome::Cancelled, None),
        (PreviewEnd::TimeLimit { timeout_seconds }, _) => (
            PlanOutcome::TimedOut,
            Some(problem(format!(
                "Stopped after {timeout_seconds} s, the time limit in \
                 dbtS2.live.timeoutSeconds. The statement was cancelled on the server."
            ))),
        ),
        (_, WarehouseError::Rejected { code, message, .. }) => (
            PlanOutcome::Rejected,
            Some(PreviewProblem {
                message: describe_rejection(*code, message),
                code: u32::try_from(*code).ok(),
                command: None,
            }),
        ),
        _ => (
            PlanOutcome::ConnectionLost,
            Some(problem(format!(
                "The connection to {} was lost while the statement ran.",
                live.details.address()
            ))),
        ),
    };
}

fn problem(message: String) -> PreviewProblem {
    PreviewProblem {
        message,
        code: None,
        command: None,
    }
}

fn convert_step(
    node: &PlanNode,
    locate: &dyn Fn(&ScannedTable) -> Option<FileLocation>,
) -> PlanStep {
    PlanStep {
        operator: node.operator.clone(),
        detail: node.detail.clone(),
        estimated_rows: node.estimated_rows,
        actual_rows: node.actual_rows,
        actual_millis: node.actual_millis,
        flag: node.flag.map(|flag| match flag {
            PlanFlag::Repartition => PlanFlagName::Repartition,
            PlanFlag::Broadcast => PlanFlagName::Broadcast,
        }),
        finding: node.flag.map(|flag| describe_flag(node, flag)),
        location: node.scan.as_ref().and_then(locate),
        table: node.scan.as_ref().map(|scan| PlanTable {
            database: scan.database.clone(),
            table: scan.table.clone(),
            alias: scan.alias.clone(),
            estimated_rows: scan.estimated_table_rows,
        }),
        estimated_cost: node.estimated_cost,
        network_bytes: node.network_bytes,
        fields: node
            .fields
            .iter()
            .map(|field| PlanField {
                name: field.name.clone(),
                value: field.value.clone(),
            })
            .collect(),
        children: node
            .children
            .iter()
            .map(|child| convert_step(child, locate))
            .collect(),
    }
}

/// The model, seed, snapshot or source whose table this is, compared without case.
fn find_node_of_relation(
    analysis: &Analysis,
    relation: &RelationKey,
) -> Option<NodeId> {
    let same = |key: &RelationKey| {
        key.database.eq_ignore_ascii_case(&relation.database)
            && key.table.eq_ignore_ascii_case(&relation.table)
    };
    analysis
        .project
        .snapshot
        .enabled_nodes()
        .find(|node| same(&node.relation))
        .map(|node| node.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use s2_queryplan::{read_explain_json, read_profile_json};

    fn fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/live")
            .join(name);
        std::fs::read_to_string(path).unwrap()
    }

    fn find_step<'a>(step: &'a PlanStep, operator: &str) -> Option<&'a PlanStep> {
        (step.operator == operator).then_some(step).or_else(|| {
            step.children
                .iter()
                .find_map(|child| find_step(child, operator))
        })
    }

    fn no_file(_: &ScannedTable) -> Option<FileLocation> {
        None
    }

    #[test]
    fn a_step_carries_what_a_card_shows() {
        let tree = read_profile_json(&fixture("profile_repartition.json")).unwrap();
        let root = convert_step(&tree.roots[0], &no_file);
        let broadcast = find_step(&root, "Broadcast").unwrap();
        assert_eq!(broadcast.network_bytes, Some(999_745));
        assert_eq!(
            broadcast
                .fields
                .iter()
                .find(|field| field.name == "distribution"),
            Some(&PlanField {
                name: "distribution".to_string(),
                value: "tree".to_string(),
            })
        );
        let customers = &broadcast.children[0];
        assert_eq!(
            customers.table,
            Some(PlanTable {
                database: Some("dbt_s2_fixture".to_string()),
                table: "customers".to_string(),
                alias: Some("c".to_string()),
                estimated_rows: Some(50_000),
            })
        );
        assert_eq!(find_step(&root, "Project").unwrap().table, None);
        let explained =
            read_explain_json(&fixture("explain_repartition.json")).unwrap();
        let root = convert_step(&explained.roots[0], &no_file);
        assert_eq!(
            find_step(&root, "Repartition").unwrap().estimated_cost,
            Some(846_429)
        );
        assert_eq!(find_step(&root, "Gather").unwrap().estimated_cost, None);
    }

    fn gather_located_scans(step: &PlanStep, found: &mut Vec<(String, String)>) {
        if let (Some(at), Some(table)) = (&step.location, &step.table) {
            found.push((table.table.clone(), at.uri.clone()));
        }
        for child in &step.children {
            gather_located_scans(child, found);
        }
    }

    #[test]
    fn a_scan_is_located_by_the_caller() {
        let tree = read_explain_json(&fixture("explain_repartition.json")).unwrap();
        let locate = |scan: &ScannedTable| {
            (scan.table == "orders").then(|| FileLocation {
                uri: "file:///shop/models/orders.sql".to_string(),
                range: Default::default(),
            })
        };
        let root = convert_step(&tree.roots[0], &locate);
        let mut found = Vec::new();
        gather_located_scans(&root, &mut found);
        assert_eq!(
            found,
            [(
                "orders".to_string(),
                "file:///shop/models/orders.sql".to_string()
            )]
        );
    }

    fn read_golden_steps(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/live/goldens")
            .join(name);
        std::fs::read_to_string(path).unwrap()
    }

    /// The extension's tests and its dev page draw these.
    #[test]
    fn the_recorded_plans_are_sent_as_the_golden_steps() {
        let recorded = [
            ("explain_repartition.json", "plan_steps_explain.json"),
            ("profile_repartition.json", "plan_steps_profile.json"),
        ];
        for (plan, golden) in recorded {
            let json = fixture(plan);
            let tree = match plan.starts_with("profile") {
                true => read_profile_json(&json),
                false => read_explain_json(&json),
            }
            .unwrap();
            let sent: Vec<PlanStep> = tree
                .roots
                .iter()
                .map(|root| convert_step(root, &no_file))
                .collect();
            let expected = read_golden_steps(golden);
            assert_eq!(
                format!("{}\n", serde_json::to_string_pretty(&sent).unwrap()),
                expected,
                "{golden}"
            );
            let read_back: Vec<PlanStep> = serde_json::from_str(&expected).unwrap();
            assert_eq!(read_back, sent);
        }
    }
}
