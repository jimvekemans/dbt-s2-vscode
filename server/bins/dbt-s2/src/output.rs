//! What the commands print: readable text, or JSON for `--format json` and reports.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::Path;

use serde_json::{Value, json};

use s2_graph::{
    ColumnCounts, ColumnCoverage, ColumnEdge, ColumnId, ColumnTrace, CoverageReport,
    DocumentedCheck, ImpactReport, IndexedProject, MissingReason, NodeStatus,
    PartialSource, ProjectLineage, TraceStep, UntracedReason,
};
use s2_lineage::{Confidence, InputRole, UsageRole};
use s2_project::{NodeId, NodeKind, ProjectSnapshot, RenderVariant};

use crate::cli::Direction;
use crate::source::LoadedProject;

/// Models by name; sources, seeds and outside relations as `database.table`.
fn display_node(lineage: &ProjectLineage, node: &NodeId) -> String {
    match lineage.find_node(node) {
        Some(found)
            if matches!(found.summary.kind, NodeKind::Model | NodeKind::Snapshot) =>
        {
            found.summary.name.clone()
        }
        Some(found) => {
            let relation = &found.summary.relation;
            format!("{}.{}", relation.database, relation.table)
        }
        None => node
            .0
            .strip_prefix("relation.")
            .unwrap_or(&node.0)
            .to_string(),
    }
}

fn display_column(lineage: &ProjectLineage, column: &ColumnId) -> String {
    format!("{}.{}", display_node(lineage, &column.node), column.column)
}

/// `copied`, plus the role, confidence and variant when they are not the usual.
fn describe_edge(lineage: &ProjectLineage, edge: &ColumnEdge) -> String {
    let mut notes = vec![format!("{:?}", edge.transform).to_lowercase()];
    if edge.role == InputRole::Condition {
        notes.push("condition".to_string());
    }
    match edge.confidence {
        Confidence::Certain => {}
        Confidence::ThroughUnknownColumns => {
            notes.push("through unknown columns".into())
        }
        Confidence::Ambiguous => notes.push("ambiguous".to_string()),
    }
    let variants_traced = lineage
        .find_node(&edge.to.node)
        .map_or(1, |node| node.variants.len());
    if variants_traced > 1 && edge.variants.len() == 1 {
        notes.push(format!("{} only", render_variant(edge.variants[0])));
    }
    if edge.from.node == edge.to.node {
        notes.push("reads its own relation".to_string());
    }
    notes.join(", ")
}

fn render_usage(role: UsageRole) -> &'static str {
    match role {
        UsageRole::Filter => "filter",
        UsageRole::JoinKey => "join key",
        UsageRole::GroupKey => "group key",
        UsageRole::SortKey => "sort key",
        UsageRole::Having => "having",
    }
}

fn render_variant(variant: RenderVariant) -> &'static str {
    match variant {
        RenderVariant::Normal => "normal run",
        RenderVariant::FullRefresh => "full refresh",
    }
}

/// A tree from the start column; a column reached twice is listed, not expanded.
pub fn render_trace(
    lineage: &ProjectLineage,
    trace: &ColumnTrace,
    direction: Direction,
) -> String {
    let upstream = direction == Direction::Upstream;
    let mut children: HashMap<&ColumnId, Vec<&TraceStep>> = HashMap::new();
    for step in &trace.steps {
        let parent = match upstream {
            true => &step.edge.to,
            false => &step.edge.from,
        };
        children.entry(parent).or_default().push(step);
    }
    let mut text = format!("{}\n", display_column(lineage, &trace.start));
    let mut expanded = vec![&trace.start];
    let mut pending: Vec<(&TraceStep, usize)> = children
        .get(&trace.start)
        .map(|steps| steps.iter().rev().map(|step| (*step, 1)).collect())
        .unwrap_or_default();
    while let Some((step, level)) = pending.pop() {
        let reached = match upstream {
            true => &step.edge.from,
            false => &step.edge.to,
        };
        let arrow = if upstream { "<-" } else { "->" };
        let indent = "   ".repeat(level);
        let name = display_column(lineage, reached);
        let notes = describe_edge(lineage, &step.edge);
        let _ = writeln!(text, "{indent}{arrow} {name}  ({notes})");
        if expanded.contains(&reached) {
            continue;
        }
        expanded.push(reached);
        if let Some(steps) = children.get(reached) {
            pending.extend(steps.iter().rev().map(|step| (*step, level + 1)));
        }
    }
    if trace.steps.is_empty() {
        text.push_str("   (no lineage edges)\n");
    }
    if trace.truncated {
        text.push_str("   ... more beyond --depth\n");
    }
    text
}

pub fn trace_to_json(trace: &ColumnTrace) -> Value {
    let steps: Vec<Value> = trace
        .steps
        .iter()
        .map(|step| {
            let mut edge = edge_to_json(&step.edge);
            edge["hop"] = json!(step.hop);
            edge
        })
        .collect();
    json!({
        "start": column_to_json(&trace.start),
        "steps": steps,
        "truncated": trace.truncated,
    })
}

fn column_to_json(column: &ColumnId) -> Value {
    json!({ "node": column.node.0, "column": column.column })
}

fn edge_to_json(edge: &ColumnEdge) -> Value {
    let variants: Vec<&str> =
        edge.variants.iter().map(|v| render_variant(*v)).collect();
    json!({
        "from": column_to_json(&edge.from),
        "to": column_to_json(&edge.to),
        "role": format!("{:?}", edge.role),
        "transform": format!("{:?}", edge.transform),
        "confidence": format!("{:?}", edge.confidence),
        "variants": variants,
    })
}

pub fn render_impact(lineage: &ProjectLineage, impact: &ImpactReport) -> String {
    let changed: Vec<String> = impact
        .changed
        .iter()
        .map(|column| display_column(lineage, column))
        .collect();
    let mut text = format!("Impact of changing {}\n", changed.join(", "));
    if impact.layers.is_empty() {
        text.push_str("   nothing downstream\n");
    }
    for layer in &impact.layers {
        let _ = writeln!(
            text,
            "\n{}: {} columns take values from it, {} row uses",
            layer.database,
            layer.value_flow.len(),
            layer.row_uses.len()
        );
        for impacted in &layer.value_flow {
            let name = display_column(lineage, &impacted.column);
            let _ = writeln!(text, "   value  {name}  (hop {})", impacted.hop);
        }
        for row_use in &layer.row_uses {
            let node = display_node(lineage, &row_use.node);
            let column = display_column(lineage, &row_use.column);
            let role = render_usage(row_use.role);
            let _ = writeln!(text, "   rows   {node}  ({role} on {column})");
        }
    }
    text
}

pub fn impact_to_json(impact: &ImpactReport) -> Value {
    let layers: Vec<Value> = impact
        .layers
        .iter()
        .map(|layer| {
            let value_flow: Vec<Value> = layer
                .value_flow
                .iter()
                .map(|impacted| {
                    let mut column = column_to_json(&impacted.column);
                    column["hop"] = json!(impacted.hop);
                    column
                })
                .collect();
            let row_uses: Vec<Value> = layer
                .row_uses
                .iter()
                .map(|row_use| {
                    json!({
                        "column": column_to_json(&row_use.column),
                        "node": row_use.node.0,
                        "role": format!("{:?}", row_use.role),
                    })
                })
                .collect();
            json!({
                "database": layer.database,
                "value_flow": value_flow,
                "row_uses": row_uses,
            })
        })
        .collect();
    let changed: Vec<Value> = impact.changed.iter().map(column_to_json).collect();
    json!({ "changed": changed, "layers": layers })
}

pub struct CorpusSummary<'a> {
    pub project: &'a LoadedProject,
    pub coverage: &'a CoverageReport,
}

impl CorpusSummary<'_> {
    fn snapshot(&self) -> &ProjectSnapshot {
        &self.project.indexed.snapshot
    }

    fn lineage(&self) -> &ProjectLineage {
        &self.project.indexed.lineage
    }
}

fn share(part: usize, whole: usize) -> String {
    match whole {
        0 => "-".to_string(),
        _ => format!("{:.1}%", 100.0 * part as f64 / whole as f64),
    }
}

pub fn render_corpus(summary: &CorpusSummary, report_path: Option<&Path>) -> String {
    let totals = &summary.coverage.totals;
    let columns = &totals.columns;
    let all = columns.total();
    let mut text = String::new();
    let _ = writeln!(
        text,
        "Project {}: {} models, {} compiled, {} parsed, {} traced",
        summary.snapshot().project_name,
        totals.models,
        totals.compiled,
        totals.parsed,
        totals.traced
    );
    let project = summary.project;
    let source_label = match project.engine {
        Some(_) => "compiling",
        None => "reading artifacts",
    };
    let _ = writeln!(
        text,
        "Time: {:.2?} {source_label}, {:.2?} tracing",
        project.source_time, project.trace_time
    );
    if let Some(engine) = &project.engine {
        let introspection = &project.indexed.introspection;
        let _ = writeln!(
            text,
            "Engine: {} introspection questions answered; {} re-render passes \
             ({} nodes, {:?}); {} statements not executed",
            engine.questions_answered,
            introspection.passes,
            introspection.re_rendered.len(),
            introspection.settled,
            engine.statements_received
        );
    }
    let _ = writeln!(text, "\nOutput columns: {all}");
    for (label, count) in [
        ("certain", columns.certain),
        ("through unknown columns", columns.through_unknown_columns),
        ("ambiguous", columns.ambiguous),
        ("untraced", columns.untraced),
    ] {
        let _ = writeln!(text, "   {label:<24} {count:>7}  {:>6}", share(count, all));
    }
    let mut not_traced = summary.coverage.node_statuses.clone();
    not_traced.remove(&NodeStatus::Traced);
    render_counts(&mut text, "Models not traced", &not_traced);
    let untraced_models = summary
        .coverage
        .nodes
        .iter()
        .filter(|node| node.status != NodeStatus::Traced)
        .map(|node| {
            let problem = summary
                .lineage()
                .find_node(&node.node)
                .and_then(|found| found.problems.first().cloned())
                .unwrap_or_else(|| format!("{:?}", node.status));
            format!("{}: {}", node.node.0, first_line(&problem))
        });
    render_examples(&mut text, untraced_models);
    render_counts(
        &mut text,
        "Lineage issues",
        &summary.coverage.lineage_issues,
    );
    let issues = gather_issues(summary.lineage()).into_iter().map(|issue| {
        format!(
            "{} line {}: {}",
            issue["node"].as_str().unwrap_or_default(),
            issue["line"],
            first_line(issue["message"].as_str().unwrap_or_default())
        )
    });
    render_examples(&mut text, issues);
    let open_relations = gather_open_relations(summary.lineage());
    let edges: usize = open_relations.values().sum();
    let _ = writeln!(
        text,
        "\nEdges through unknown columns: {edges}, from {} relations (see the report)",
        open_relations.len()
    );
    render_partial_sources(&mut text, &summary.coverage.partial_sources);
    let reasons = gather_untraced_reasons(summary.coverage);
    render_counts(&mut text, "Untraced columns by reason", &reasons);
    let checked = totals.documented_all_inferred + totals.documented_missing;
    let _ = writeln!(
        text,
        "\nDocumented columns inferred: {} of {} models ({})",
        totals.documented_all_inferred,
        checked,
        share(totals.documented_all_inferred, checked),
    );
    render_documented_misses(&mut text, &summary.coverage.documented_missing_by_reason);
    if let Some(path) = report_path {
        let _ = writeln!(text, "Report: {}", path.display());
    }
    text
}

fn render_documented_misses(
    text: &mut String,
    by_reason: &BTreeMap<MissingReason, usize>,
) {
    let count = |reason| by_reason.get(&reason).copied().unwrap_or_default();
    let not_in_sql = count(MissingReason::NotInSql);
    let dropped = count(MissingReason::DroppedBySql);
    let open_star = count(MissingReason::ThroughOpenStar);
    let _ = writeln!(
        text,
        "   documented columns not inferred: {}",
        not_in_sql + dropped + open_star
    );
    for (label, count) in [
        ("never named in the SQL (stale YAML)", not_in_sql),
        ("named, but not in the result (stale YAML)", dropped),
        ("maybe through a star over an open relation", open_star),
    ] {
        let _ = writeln!(text, "      {label:<44} {count:>5}");
    }
}

fn render_partial_sources(text: &mut String, partial_sources: &[PartialSource]) {
    let missing: usize = partial_sources
        .iter()
        .map(|partial| partial.missing_columns.len())
        .sum();
    let _ = writeln!(
        text,
        "\nSources whose YAML misses columns that models read: {}, {missing} columns",
        partial_sources.len()
    );
    for partial in partial_sources {
        let _ = writeln!(
            text,
            "   {}: {}",
            partial.node.0,
            partial.missing_columns.join(", ")
        );
    }
}

/// The first few, so a count names what it counts.
const EXAMPLES: usize = 5;

fn render_examples(text: &mut String, lines: impl Iterator<Item = String>) {
    let lines: Vec<String> = lines.collect();
    for line in lines.iter().take(EXAMPLES) {
        let _ = writeln!(text, "      {line}");
    }
    if lines.len() > EXAMPLES {
        let _ = writeln!(
            text,
            "      and {} more (see --report)",
            lines.len() - EXAMPLES
        );
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

fn render_counts<K: std::fmt::Debug>(
    text: &mut String,
    title: &str,
    counts: &BTreeMap<K, usize>,
) {
    let mut rows: Vec<(String, usize)> = counts
        .iter()
        .map(|(kind, count)| (format!("{kind:?}"), *count))
        .collect();
    rows.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    let _ = writeln!(text, "\n{title}:");
    if rows.is_empty() {
        text.push_str("   none\n");
    }
    for (kind, count) in rows {
        let _ = writeln!(text, "   {kind:<24} {count:>7}");
    }
}

fn gather_untraced_reasons(
    coverage: &CoverageReport,
) -> BTreeMap<UntracedReason, usize> {
    let mut reasons = BTreeMap::new();
    for column in &coverage.untraced {
        *reasons.entry(column.reason).or_default() += 1;
    }
    reasons
}

fn counts_to_json(counts: &ColumnCounts) -> Value {
    json!({
        "certain": counts.certain,
        "through_unknown_columns": counts.through_unknown_columns,
        "ambiguous": counts.ambiguous,
        "untraced": counts.untraced,
        "total": counts.total(),
    })
}

fn map_to_json<K: std::fmt::Debug>(counts: &BTreeMap<K, usize>) -> Value {
    let entries: serde_json::Map<String, Value> = counts
        .iter()
        .map(|(kind, count)| (format!("{kind:?}"), json!(count)))
        .collect();
    Value::Object(entries)
}

pub fn corpus_totals_to_json(summary: &CorpusSummary) -> Value {
    let coverage = summary.coverage;
    let totals = &coverage.totals;
    let checked = totals.documented_all_inferred + totals.documented_missing;
    let project = summary.project;
    let engine = project.engine.as_ref().map(|engine| {
        let introspection = &project.indexed.introspection;
        json!({
            "questions_answered": engine.questions_answered,
            "statements_received": engine.statements_received,
            "unattributed_changed_answers": engine.unattributed_changed_answers,
            "full_loads": engine.full_loads,
            "fixpoint_passes": introspection.passes,
            "re_rendered": introspection.re_rendered.len(),
            "settled": format!("{:?}", introspection.settled),
        })
    });
    json!({
        "project": summary.snapshot().project_name,
        "nodes": summary.snapshot().nodes.len(),
        "models": totals.models,
        "compiled": totals.compiled,
        "parsed": totals.parsed,
        "traced": totals.traced,
        "columns": counts_to_json(&totals.columns),
        "node_statuses": map_to_json(&coverage.node_statuses),
        "lineage_issues": map_to_json(&coverage.lineage_issues),
        "untraced_by_reason": map_to_json(&gather_untraced_reasons(coverage)),
        "partial_sources": {
            "sources": coverage.partial_sources.len(),
            "missing_columns": coverage
                .partial_sources
                .iter()
                .map(|partial| partial.missing_columns.len())
                .sum::<usize>(),
        },
        "documented": {
            "models": totals.documented_models,
            "all_inferred": totals.documented_all_inferred,
            "missing": totals.documented_missing,
            "missing_columns_by_reason": map_to_json(&coverage.documented_missing_by_reason),
            "match_rate": match checked {
                0 => Value::Null,
                _ => json!(totals.documented_all_inferred as f64 / checked as f64),
            },
        },
        "problems": map_to_json(&gather_problem_kinds(summary.snapshot())),
        "source_ms": project.source_time.as_millis() as u64,
        "trace_ms": project.trace_time.as_millis() as u64,
        "engine": engine,
    })
}

/// Totals, then every node, untraced column and lineage issue.
pub fn corpus_to_json(summary: &CorpusSummary) -> Value {
    let nodes: Vec<Value> = summary
        .coverage
        .nodes
        .iter()
        .map(|node| {
            let lineage = summary.lineage().find_node(&node.node);
            let problems = lineage
                .map(|found| found.problems.clone())
                .unwrap_or_default();
            json!({
                "id": node.node.0,
                "status": format!("{:?}", node.status),
                "columns": counts_to_json(&node.columns),
                "documented": documented_to_json(&node.documented),
                "issues": map_to_json(&node.issues),
                "problems": problems,
            })
        })
        .collect();
    let untraced: Vec<Value> = summary
        .coverage
        .untraced
        .iter()
        .map(|column| {
            json!({
                "node": column.column.node.0,
                "column": column.column.column,
                "reason": format!("{:?}", column.reason),
                "detail": column.detail,
            })
        })
        .collect();
    json!({
        "totals": corpus_totals_to_json(summary),
        "open_relations": gather_open_relations(summary.lineage()),
        "nodes": nodes,
        "untraced": untraced,
        "issues": gather_issues(summary.lineage()),
        "partial_sources": partial_sources_to_json(&summary.coverage.partial_sources),
    })
}

fn partial_sources_to_json(partial_sources: &[PartialSource]) -> Value {
    let sources: Vec<Value> = partial_sources
        .iter()
        .map(|partial| {
            let read_by: Vec<&str> =
                partial.read_by.iter().map(|id| id.0.as_str()).collect();
            json!({
                "node": partial.node.0,
                "missing_columns": partial.missing_columns,
                "read_by": read_by,
            })
        })
        .collect();
    Value::Array(sources)
}

/// Upstream nodes that edges pass through with unknown columns, by edge count.
fn gather_open_relations(lineage: &ProjectLineage) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for edge in lineage.column_edges() {
        if edge.confidence == Confidence::ThroughUnknownColumns {
            *counts.entry(edge.from.node.0.clone()).or_default() += 1;
        }
    }
    counts
}

fn documented_to_json(check: &DocumentedCheck) -> Value {
    match check {
        DocumentedCheck::Undocumented => json!("undocumented"),
        DocumentedCheck::NotTraced => json!("not traced"),
        DocumentedCheck::AllInferred => json!("all inferred"),
        DocumentedCheck::Missing(columns) => {
            let missing: Vec<Value> = columns
                .iter()
                .map(|column| {
                    json!({
                        "column": column.name,
                        "reason": format!("{:?}", column.reason),
                    })
                })
                .collect();
            json!({ "missing": missing })
        }
    }
}

fn gather_issues(lineage: &ProjectLineage) -> Vec<Value> {
    let mut issues = Vec::new();
    for node in lineage.nodes() {
        for variant in &node.variants {
            for issue in &variant.lineage.issues {
                issues.push(json!({
                    "node": node.summary.id.0,
                    "variant": render_variant(variant.variant),
                    "kind": format!("{:?}", issue.kind),
                    "message": issue.message,
                    "line": issue.at.start.line,
                    "column": issue.at.start.column,
                }));
            }
        }
    }
    issues
}

/// Render problems by their first words: the fork's messages vary only in names.
fn gather_problem_kinds(snapshot: &ProjectSnapshot) -> BTreeMap<String, usize> {
    let mut kinds = BTreeMap::new();
    for problem in &snapshot.problems {
        let first_line = problem.message.lines().next().unwrap_or_default();
        let kind: String = first_line
            .split_whitespace()
            .take(6)
            .collect::<Vec<_>>()
            .join(" ");
        *kinds.entry(kind).or_default() += 1;
    }
    kinds
}

/// The whole project's lineage, for the graph panel and other tools.
pub fn lineage_to_json(indexed: &IndexedProject) -> Value {
    let lineage = &indexed.lineage;
    let nodes: Vec<Value> = lineage
        .nodes()
        .map(|node| {
            let summary = &node.summary;
            let snapshot_node = indexed.snapshot.nodes.get(&summary.id);
            let columns: Vec<Value> = node
                .columns
                .iter()
                .map(|column| {
                    let (coverage, confidence, reason) = match column.coverage {
                        ColumnCoverage::Declared => ("declared", None, None),
                        ColumnCoverage::Traced(confidence) => {
                            ("traced", Some(format!("{confidence:?}")), None)
                        }
                        ColumnCoverage::Untraced(reason) => {
                            ("untraced", None, Some(format!("{reason:?}")))
                        }
                    };
                    let documented = summary
                        .documented_columns
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&column.name));
                    json!({
                        "name": column.name,
                        "data_type": column.data_type,
                        "coverage": coverage,
                        "confidence": confidence,
                        "untraced_reason": reason,
                        "detail": column.detail,
                        "documented": documented,
                    })
                })
                .collect();
            let depends_on: Vec<&str> =
                summary.depends_on.iter().map(|id| id.0.as_str()).collect();
            json!({
                "id": summary.id.0,
                "name": summary.name,
                "kind": format!("{:?}", summary.kind),
                "layer": summary.relation.database,
                "relation": format!("{}.{}", summary.relation.database, summary.relation.table),
                "colour": summary.node_color,
                "materialization": format!("{:?}", summary.materialization),
                "tags": summary.tags,
                "file": snapshot_node.and_then(|found| found.file_path.as_ref()).map(|path| path.display().to_string()),
                "status": format!("{:?}", node.status),
                "problems": node.problems,
                "depends_on": depends_on,
                "columns": columns,
            })
        })
        .collect();
    let column_edges: Vec<Value> =
        lineage.column_edges().iter().map(edge_to_json).collect();
    let row_dependencies: Vec<Value> = lineage
        .row_edges()
        .iter()
        .map(|edge| {
            let variants: Vec<&str> = edge
                .variants
                .iter()
                .map(|variant| render_variant(*variant))
                .collect();
            json!({
                "column": column_to_json(&edge.column),
                "node": edge.node.0,
                "role": format!("{:?}", edge.role),
                "confidence": format!("{:?}", edge.confidence),
                "variants": variants,
            })
        })
        .collect();
    json!({
        "format": "dbt-s2 lineage",
        "version": 1,
        "project": indexed.snapshot.project_name,
        "nodes": nodes,
        "column_edges": column_edges,
        "row_dependencies": row_dependencies,
    })
}
