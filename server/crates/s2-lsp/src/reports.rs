//! Answers to the custom requests: trace levels, graph neighbourhoods, the impact
//! report, coverage, compiled SQL and position mapping.

use std::collections::BTreeSet;
use std::fmt::Write;

use s2_graph::{
    ColumnCoverage, ColumnEdge, ColumnId, Depth, NeighbourNode, NodeColumn, NodeStatus,
    Reach, RowEdge,
};
use s2_lineage::UsageRole;
use s2_project::{NodeId, NodeKind, ProjectNode, RenderVariant};
use s2_sourcemap::{TemplateLocation, TextSpan};
use s2_sql::Utf16Position;

use crate::analysis::{Analysis, range_of};
use crate::describe::{
    confidence_note, edge_label, explain_untraced, kind_label, materialization_label,
    plural, usage_label,
};
use crate::navigate::find_row_use_in;
use crate::protocol::{
    CompiledSql, CoverageSummary, FileLocation, GapItem, GraphColumn, GraphEdge,
    GraphEdgeKind, GraphEndpoint, GraphNode, GraphPayload, ImpactReport, MapDirection,
    MappedRanges, PartialSourceItem, RenderVariantName, TextRange, TraceDirection,
    TraceItem, TraceLevel,
};
use crate::shown_sql::ShownSql;

const MAX_GAPS: usize = 500;

pub fn prepare_trace_level(
    analysis: &Analysis,
    column: &ColumnId,
    direction: TraceDirection,
) -> TraceLevel {
    let lineage = &analysis.project.lineage;
    let mut items: Vec<TraceItem> = Vec::new();
    let edges = match direction {
        TraceDirection::Upstream => analysis.upstream_edges(column),
        TraceDirection::Downstream => lineage.downstream_edges(column),
    };
    for edge in edges {
        let next = match direction {
            TraceDirection::Upstream => &edge.from,
            TraceDirection::Downstream => &edge.to,
        };
        let how = edge_label(edge.transform, edge.role).to_string();
        let duplicate = items.iter().any(|item| {
            item.node == next.node.0
                && item.column.as_deref() == Some(next.column.as_str())
                && item.how == how
        });
        if duplicate {
            continue;
        }
        items.push(TraceItem {
            node: next.node.0.clone(),
            model: analysis.display_node(&next.node),
            column: Some(next.column.clone()),
            layer: find_layer(analysis, &next.node),
            how,
            note: describe_edge_note(analysis, edge),
            location: analysis.column_location(next),
            expandable: has_next_level(analysis, next, direction),
        });
    }
    if direction == TraceDirection::Downstream {
        for row_use in lineage.row_uses_of(column) {
            items.push(TraceItem {
                node: row_use.node.0.clone(),
                model: analysis.display_node(&row_use.node),
                column: None,
                layer: find_layer(analysis, &row_use.node),
                how: usage_label(row_use.role).to_string(),
                note: confidence_note(row_use.confidence).map(str::to_string),
                location: find_row_use_in(
                    analysis,
                    &row_use.node,
                    column,
                    row_use.role,
                ),
                expandable: false,
            });
        }
    }
    let gap = match direction {
        TraceDirection::Upstream if items.is_empty() => describe_gap(analysis, column),
        _ => None,
    };
    TraceLevel {
        column: analysis.column_ref(column),
        direction,
        items,
        gap,
        stale: analysis.is_stale(),
    }
}

fn find_layer(analysis: &Analysis, node: &NodeId) -> Option<String> {
    let lineage = analysis.find_lineage(node)?;
    Some(lineage.summary.relation.database.clone())
}

fn has_next_level(
    analysis: &Analysis,
    column: &ColumnId,
    direction: TraceDirection,
) -> bool {
    let lineage = &analysis.project.lineage;
    match direction {
        TraceDirection::Upstream => !analysis.upstream_edges(column).is_empty(),
        TraceDirection::Downstream => {
            !lineage.downstream_edges(column).is_empty()
                || !lineage.row_uses_of(column).is_empty()
        }
    }
}

fn describe_edge_note(analysis: &Analysis, edge: &ColumnEdge) -> Option<String> {
    let mut notes: Vec<String> = confidence_note(edge.confidence)
        .map(str::to_string)
        .into_iter()
        .collect();
    let variants_traced = analysis
        .find_lineage(&edge.to.node)
        .map_or(1, |node| node.variants.len());
    if variants_traced > 1 && edge.variants.len() == 1 {
        notes.push(match edge.variants[0] {
            RenderVariant::Normal => "only on a normal run".to_string(),
            RenderVariant::FullRefresh => "only on a full refresh".to_string(),
        });
    }
    if edge.from.node == edge.to.node {
        notes.push("reads the model's own table".to_string());
    }
    (!notes.is_empty()).then(|| notes.join("; "))
}

/// Why a column has no upstream, with the fix; `None` for a declared column.
fn describe_gap(analysis: &Analysis, column: &ColumnId) -> Option<String> {
    let node = analysis.find_lineage(&column.node)?;
    let found = node.find_column(&column.column)?;
    match found.coverage {
        ColumnCoverage::Untraced(reason) => {
            let (reason, fix) = explain_untraced(reason, found.detail.as_deref());
            Some(format!("Not traced: {reason}. To fix: {fix}."))
        }
        ColumnCoverage::Traced(_) => {
            Some("A constant: it reads no column.".to_string())
        }
        ColumnCoverage::Declared => None,
    }
}

pub fn prepare_neighbourhood(
    analysis: &Analysis,
    centre: &NodeId,
    column: Option<&str>,
    reach: Reach,
) -> GraphPayload {
    let lineage = &analysis.project.lineage;
    let neighbourhood = lineage.select_neighbourhood(centre, reach);
    let in_graph: BTreeSet<&NodeId> = neighbourhood
        .nodes
        .iter()
        .map(|node| &node.summary.id)
        .collect();
    let column_edges: Vec<&ColumnEdge> = match column {
        Some(column) => {
            let start = ColumnId::new(centre, column);
            let upstream = lineage.trace_upstream(&start, reach.upstream);
            let downstream = lineage.trace_downstream(&start, reach.downstream);
            let on_path: Vec<&ColumnEdge> = upstream
                .steps
                .iter()
                .chain(&downstream.steps)
                .map(|step| &step.edge)
                .collect();
            neighbourhood
                .column_edges
                .iter()
                .filter(|edge| on_path.contains(edge))
                .collect()
        }
        None => neighbourhood
            .column_edges
            .iter()
            .filter(|edge| edge.from.node == *centre || edge.to.node == *centre)
            .collect(),
    };
    let mut involved: BTreeSet<ColumnId> = column_edges
        .iter()
        .flat_map(|edge| [edge.from.clone(), edge.to.clone()])
        .collect();
    if let Some(column) = column {
        involved.insert(ColumnId::new(centre, column));
    }
    let row_edges: Vec<_> = neighbourhood
        .row_edges
        .iter()
        .filter(|edge| {
            in_graph.contains(&edge.node) && in_graph.contains(&edge.column.node)
        })
        .filter(|edge| match column {
            Some(_) => involved.contains(&edge.column),
            None => edge.node == *centre || edge.column.node == *centre,
        })
        .collect();
    involved.extend(row_edges.iter().map(|edge| edge.column.clone()));

    let mut edges = prepare_graph_edges(
        analysis,
        &neighbourhood.node_edges,
        &column_edges,
        &row_edges,
    );
    let mut seen = BTreeSet::new();
    edges.retain(|edge| seen.insert(format!("{edge:?}")));

    let nodes = neighbourhood
        .nodes
        .iter()
        .map(|node| {
            let show_all = column.is_none() && node.summary.id == *centre;
            prepare_graph_node(analysis, node, &involved, show_all)
        })
        .collect();
    GraphPayload {
        centre: centre.0.clone(),
        column: column.map(str::to_lowercase),
        nodes,
        edges,
        stale: analysis.is_stale(),
    }
}

/// The edges of the graph: between models, between columns, and from a column to the
/// rows of a node, each with the place its label's transformation is written.
fn prepare_graph_edges(
    analysis: &Analysis,
    node_edges: &[(NodeId, NodeId)],
    column_edges: &[&ColumnEdge],
    row_edges: &[&RowEdge],
) -> Vec<GraphEdge> {
    let mut edges: Vec<GraphEdge> = node_edges
        .iter()
        .map(|(from, to)| GraphEdge {
            kind: GraphEdgeKind::Model,
            from: endpoint(from, None),
            to: endpoint(to, None),
            label: String::new(),
            at: None,
        })
        .collect();
    edges.extend(column_edges.iter().map(|edge| GraphEdge {
        kind: GraphEdgeKind::Column,
        from: endpoint(&edge.from.node, Some(&edge.from.column)),
        to: endpoint(&edge.to.node, Some(&edge.to.column)),
        label: edge_label(edge.transform, edge.role).to_string(),
        at: analysis.column_location(&edge.to),
    }));
    edges.extend(row_edges.iter().map(|edge| GraphEdge {
        kind: GraphEdgeKind::Rows,
        from: endpoint(&edge.column.node, Some(&edge.column.column)),
        to: endpoint(&edge.node, None),
        label: usage_label(edge.role).to_string(),
        at: find_row_use_in(analysis, &edge.node, &edge.column, edge.role),
    }));
    edges
}

fn endpoint(node: &NodeId, column: Option<&str>) -> GraphEndpoint {
    GraphEndpoint {
        node: node.0.clone(),
        column: column.map(str::to_string),
    }
}

fn prepare_graph_node(
    analysis: &Analysis,
    node: &NeighbourNode,
    involved: &BTreeSet<ColumnId>,
    show_all: bool,
) -> GraphNode {
    let summary = &node.summary;
    let found = analysis.find_project_node(&summary.id);
    let primary_key = found.map(gather_primary_key).unwrap_or_default();
    let columns = node
        .columns
        .iter()
        .filter(|column| {
            show_all || involved.contains(&ColumnId::new(&summary.id, &column.name))
        })
        .map(|column| prepare_graph_column(column, &primary_key))
        .collect();
    let file = found.and_then(|found| match found.kind {
        NodeKind::Source => found.yaml_path.clone(),
        _ => found.file_path.clone(),
    });
    GraphNode {
        id: summary.id.0.clone(),
        display: analysis.display_node(&summary.id),
        kind: kind_label(summary.kind).to_string(),
        layer: summary.relation.database.clone(),
        color: summary.node_color.clone(),
        materialization: materialization_label(summary.materialization).to_string(),
        distance: node.distance,
        uri: file.map(|path| analysis.file_uri(&path)),
        columns,
        problem: describe_status(node.status),
    }
}

/// The columns of the node's `primary_key` setting, unquoted and lowercased.
fn gather_primary_key(found: &ProjectNode) -> BTreeSet<String> {
    found
        .config
        .primary_key
        .iter()
        .map(|column| column.trim().trim_matches(['`', '"']).to_lowercase())
        .collect()
}

fn prepare_graph_column(
    column: &NodeColumn,
    primary_key: &BTreeSet<String>,
) -> GraphColumn {
    let (coverage, note) = match column.coverage {
        ColumnCoverage::Declared => ("declared", None),
        ColumnCoverage::Traced(confidence) => match confidence_note(confidence) {
            None => ("traced", None),
            Some(note) => ("uncertain", Some(format!("Partly {note}."))),
        },
        ColumnCoverage::Untraced(reason) => {
            let (reason, fix) = explain_untraced(reason, column.detail.as_deref());
            ("untraced", Some(format!("{reason}. To fix: {fix}.")))
        }
    };
    GraphColumn {
        name: column.name.clone(),
        data_type: column.data_type.clone(),
        coverage: coverage.to_string(),
        note,
        primary_key: primary_key.contains(&column.name.to_lowercase()),
    }
}

pub fn describe_status(status: NodeStatus) -> Option<String> {
    let text = match status {
        NodeStatus::Declared | NodeStatus::Traced => return None,
        NodeStatus::NotCompiled => "did not compile",
        NodeStatus::ParseFailed => "its compiled SQL could not be read",
        NodeStatus::NoModelQuery => "has no select statement",
        NodeStatus::TraceFailed => "tracing it failed unexpectedly",
    };
    Some(text.to_string())
}

pub fn prepare_impact_report(analysis: &Analysis, column: &ColumnId) -> ImpactReport {
    let lineage = &analysis.project.lineage;
    let impact = lineage.gather_impact(std::slice::from_ref(column));
    let changed: BTreeSet<&ColumnId> = std::iter::once(column).collect();
    let mut value_rows = String::new();
    let mut row_rows = String::new();
    let mut layer_rows = String::new();
    let mut all_models = BTreeSet::new();
    let mut all_row_models = BTreeSet::new();
    let mut value_count = 0;
    let mut reached: BTreeSet<&ColumnId> = changed.clone();
    for layer in &impact.layers {
        reached.extend(layer.value_flow.iter().map(|item| &item.column));
    }
    for layer in &impact.layers {
        let mut items: Vec<_> = layer.value_flow.iter().collect();
        items.sort_by_key(|item| (item.hop, analysis.display_column(&item.column)));
        for item in &items {
            let how = lineage
                .upstream_edges(&item.column)
                .into_iter()
                .find(|edge| reached.contains(&edge.from))
                .map_or("computed", |edge| edge_label(edge.transform, edge.role));
            let location = analysis.output_location(&item.column);
            let _ = writeln!(
                value_rows,
                "| {} | {} | {how} | {} | {} |",
                layer.database,
                analysis.display_column(&item.column),
                item.hop,
                link_location(analysis, location.as_ref()),
            );
        }
        let mut row_uses: Vec<_> = layer.row_uses.iter().collect();
        row_uses.sort_by_key(|item| (analysis.display_node(&item.node), item.role));
        for row_use in &row_uses {
            let location =
                find_row_use_in(analysis, &row_use.node, &row_use.column, row_use.role);
            let _ = writeln!(
                row_rows,
                "| {} | {} | {} | {} | {} |",
                layer.database,
                analysis.display_node(&row_use.node),
                analysis.display_column(&row_use.column),
                describe_row_use(row_use.role),
                link_location(analysis, location.as_ref()),
            );
        }
        let models: BTreeSet<&NodeId> =
            items.iter().map(|item| &item.column.node).collect();
        let row_models: BTreeSet<&NodeId> =
            row_uses.iter().map(|item| &item.node).collect();
        let _ = writeln!(
            layer_rows,
            "| {} | {} | {} | {} |",
            layer.database,
            items.len(),
            models.len(),
            row_models.len()
        );
        value_count += items.len();
        all_models.extend(models);
        all_row_models.extend(row_models);
    }
    let markdown = render_impact_markdown(
        &analysis.display_column(column),
        ImpactCounts {
            layers: impact.layers.len(),
            columns: value_count,
            models: all_models.len(),
            row_models: all_row_models.len(),
        },
        [layer_rows, value_rows, row_rows],
    );
    ImpactReport {
        markdown,
        value_flow_columns: value_count as u32,
        value_flow_models: all_models.len() as u32,
        row_use_models: all_row_models.len() as u32,
        stale: analysis.is_stale(),
    }
}

struct ImpactCounts {
    layers: usize,
    columns: usize,
    models: usize,
    row_models: usize,
}

fn render_impact_markdown(
    changed: &str,
    counts: ImpactCounts,
    [layer_rows, value_rows, row_rows]: [String; 3],
) -> String {
    let mut text = format!("### Impact of changing `{changed}`\n\n");
    let _ = writeln!(text, "{}\n", describe_impact(&counts));
    if counts.layers > 1 {
        text.push_str(
            "| Layer | Columns taking its value | Models with those columns \
             | Models filtering or joining on it |\n",
        );
        text.push_str("|---|---:|---:|---:|\n");
        text.push_str(&layer_rows);
        text.push('\n');
    }
    if !value_rows.is_empty() {
        text.push_str("#### Columns that take their value from it\n\n");
        text.push_str("| Layer | Column | How | Steps away | Where |\n");
        text.push_str("|---|---|---|---:|---|\n");
        text.push_str(&value_rows);
        text.push('\n');
    }
    if !row_rows.is_empty() {
        text.push_str("#### Models that filter or join on it\n\n");
        text.push_str("| Layer | Model | Column used | Used for | Where |\n");
        text.push_str("|---|---|---|---|---|\n");
        text.push_str(&row_rows);
        text.push('\n');
    }
    text.truncate(text.trim_end().len());
    text.push('\n');
    text
}

fn describe_impact(counts: &ImpactCounts) -> String {
    let values = format!(
        "**{} {} in {} {}** {} from it",
        counts.columns,
        plural(counts.columns, "column", "columns"),
        counts.models,
        plural(counts.models, "model", "models"),
        plural(counts.columns, "takes its value", "take their value"),
    );
    let rows = format!(
        "**{} {}** {} on it",
        counts.row_models,
        plural(counts.row_models, "model", "models"),
        plural(counts.row_models, "filters or joins", "filter or join"),
    );
    match (counts.columns, counts.row_models) {
        (0, 0) => "Nothing downstream reads it.".to_string(),
        (0, _) => format!("No column takes its value from it, but {rows}."),
        (_, 0) => format!("{values}. No model filters or joins on it."),
        _ => format!("{values}, and {rows}."),
    }
}

/// How a model uses a column for its rows, as a table cell.
fn describe_row_use(role: UsageRole) -> &'static str {
    match role {
        UsageRole::Filter => "filtering",
        UsageRole::JoinKey => "joining",
        UsageRole::GroupKey => "grouping",
        UsageRole::SortKey => "sorting",
        UsageRole::Having => "filtering groups",
    }
}

/// `[models/x.sql:12](models/x.sql#L12)`, project-relative so it reads in a merge
/// request.
fn link_location(analysis: &Analysis, location: Option<&FileLocation>) -> String {
    let Some(location) = location else {
        return "-".to_string();
    };
    let path = crate::paths::path_from_uri(&location.uri)
        .and_then(|path| analysis.relative_path(&path))
        .map_or(location.uri.clone(), |path| path.display().to_string());
    let line = location.range.start.line + 1;
    format!("[{path}:{line}]({path}#L{line})")
}

pub fn prepare_coverage(analysis: &Analysis) -> CoverageSummary {
    let report = analysis.project.summarize_coverage();
    let totals = &report.totals;
    let columns = totals.columns.total();
    let untraced_columns = totals.columns.untraced;
    let untraced = report
        .untraced
        .iter()
        .take(MAX_GAPS)
        .map(|item| {
            let (reason, fix) = explain_untraced(item.reason, item.detail.as_deref());
            GapItem {
                node: item.column.node.0.clone(),
                display: analysis.display_node(&item.column.node),
                column: Some(item.column.column.clone()),
                reason,
                fix,
                location: analysis.column_location(&item.column),
            }
        })
        .collect();
    let models_not_compiled = report
        .nodes
        .iter()
        .filter_map(|node| {
            let reason = describe_status(node.status)?;
            Some(GapItem {
                node: node.node.0.clone(),
                display: analysis.display_node(&node.node),
                column: None,
                reason,
                fix: "fix the error shown in Problems for this model".to_string(),
                location: analysis.node_location(&node.node),
            })
        })
        .collect();
    let partial_sources = report
        .partial_sources
        .iter()
        .map(|source| PartialSourceItem {
            source: analysis.display_node(&source.node),
            missing_columns: source.missing_columns.clone(),
            read_by: source
                .read_by
                .iter()
                .map(|node| analysis.display_node(node))
                .collect(),
            location: analysis.node_location(&source.node),
        })
        .collect();
    CoverageSummary {
        models: totals.models as u32,
        compiled: totals.compiled as u32,
        traced: totals.traced as u32,
        columns: columns as u32,
        certain_columns: totals.columns.certain as u32,
        uncertain_columns: (totals.columns.through_unknown_columns
            + totals.columns.ambiguous) as u32,
        untraced_columns: untraced_columns as u32,
        traced_share: share(columns - untraced_columns, columns),
        untraced,
        models_not_compiled,
        partial_sources,
        stale: analysis.is_stale(),
    }
}

pub fn share(part: usize, whole: usize) -> f64 {
    match whole {
        0 => 1.0,
        _ => part as f64 / whole as f64,
    }
}

pub fn variant_of(name: Option<RenderVariantName>) -> RenderVariant {
    match name {
        Some(RenderVariantName::FullRefresh) => RenderVariant::FullRefresh,
        _ => RenderVariant::Normal,
    }
}

pub fn name_of_variant(variant: RenderVariant) -> RenderVariantName {
    match variant {
        RenderVariant::Normal => RenderVariantName::Normal,
        RenderVariant::FullRefresh => RenderVariantName::FullRefresh,
    }
}

pub fn prepare_compiled_sql(
    analysis: &Analysis,
    node: &NodeId,
    variant: RenderVariant,
) -> Option<CompiledSql> {
    let found = analysis.find_project_node(node)?;
    let render = found.find_render(variant)?;
    Some(CompiledSql {
        sql: ShownSql::of(&render.sql).text.as_str().to_string(),
        variant: name_of_variant(variant),
        variants: found
            .renders
            .iter()
            .map(|render| name_of_variant(render.variant))
            .collect(),
        stale: analysis.is_stale(),
    })
}

pub fn map_range(
    analysis: &Analysis,
    node: &NodeId,
    variant: RenderVariant,
    direction: MapDirection,
    range: TextRange,
) -> MappedRanges {
    let nothing = MappedRanges {
        ranges: Vec::new(),
        exact: false,
    };
    let Some(file) = analysis.file_index(node) else {
        return nothing;
    };
    let Some(render) = file.render(variant) else {
        return nothing;
    };
    let shown = ShownSql::of(render.compiled.as_str());
    let from = match direction {
        MapDirection::TemplateToCompiled => &file.template,
        MapDirection::CompiledToTemplate => &shown.text,
    };
    let offset = |position: crate::protocol::TextPosition| {
        from.byte_offset_of_utf16(Utf16Position {
            line: position.line,
            character: position.character,
        })
    };
    let (Some(start), Some(end)) = (offset(range.start), offset(range.end)) else {
        return nothing;
    };
    let span = TextSpan::new(start, end.max(start));
    match direction {
        MapDirection::TemplateToCompiled => {
            let spans = render.compiled_spans(span);
            let exact = spans.iter().all(|found| found.len() == span.len());
            MappedRanges {
                exact: exact && !spans.is_empty(),
                ranges: spans
                    .iter()
                    .map(|found| range_of(&shown.text, shown.span_to_shown(*found)))
                    .collect(),
            }
        }
        MapDirection::CompiledToTemplate => {
            let compiled = shown.span_to_compiled(span);
            match render.template_location(compiled) {
                TemplateLocation::Exact(found) => MappedRanges {
                    ranges: vec![range_of(&file.template, found)],
                    exact: true,
                },
                TemplateLocation::InsideMacroCall { call } => MappedRanges {
                    ranges: vec![range_of(&file.template, call)],
                    exact: false,
                },
                TemplateLocation::Injected => nothing,
            }
        }
    }
}

/// Nodes by status, for the status line.
pub fn count_columns(analysis: &Analysis) -> (usize, usize, usize) {
    let mut models = 0;
    let mut columns = 0;
    let mut untraced = 0;
    for node in analysis.project.lineage.nodes() {
        if !matches!(node.summary.kind, NodeKind::Model | NodeKind::Snapshot) {
            continue;
        }
        models += 1;
        columns += node.columns.len();
        untraced += node
            .columns
            .iter()
            .filter(|column| matches!(column.coverage, ColumnCoverage::Untraced(_)))
            .count();
    }
    (models, columns, untraced)
}

pub fn describe_counts(models: usize, columns: usize) -> String {
    format!(
        "{models} {}, {columns} {}",
        plural(models, "model", "models"),
        plural(columns, "column", "columns")
    )
}

/// For `Depth` parameters that the protocol sends as hop counts.
pub fn reach_of(upstream: Option<u32>, downstream: Option<u32>) -> Reach {
    Reach {
        upstream: Depth::Hops(upstream.unwrap_or(1)),
        downstream: Depth::Hops(downstream.unwrap_or(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(columns: usize, models: usize, row_models: usize) -> ImpactCounts {
        ImpactCounts {
            layers: 1,
            columns,
            models,
            row_models,
        }
    }

    #[test]
    fn impact_sentence_agrees_with_its_counts() {
        assert_eq!(
            describe_impact(&counts(1, 1, 1)),
            "**1 column in 1 model** takes its value from it, and **1 model** \
             filters or joins on it."
        );
        assert_eq!(
            describe_impact(&counts(2, 1, 0)),
            "**2 columns in 1 model** take their value from it. No model filters or \
             joins on it."
        );
        assert_eq!(
            describe_impact(&counts(0, 0, 3)),
            "No column takes its value from it, but **3 models** filter or join on it."
        );
        assert_eq!(
            describe_impact(&counts(0, 0, 0)),
            "Nothing downstream reads it."
        );
    }
}
