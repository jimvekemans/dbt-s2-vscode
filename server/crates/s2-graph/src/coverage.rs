//! How much of the project is traced, and why the rest is not.

use std::collections::BTreeMap;

use s2_catalog::Completeness;
use s2_lineage::{Confidence, IssueKind};
use s2_project::NodeKind;

use crate::{
    ColumnCounts, ColumnCoverage, ColumnId, CoverageReport, DocumentedCheck,
    NodeCoverage, NodeLineage, NodeStatus, ProjectLineage, UntracedColumn,
};

impl ProjectLineage {
    /// Models and snapshots only; sources and seeds are where lineage starts.
    pub fn summarize_coverage(&self) -> CoverageReport {
        let mut report = CoverageReport::default();
        let traced_kinds = [NodeKind::Model, NodeKind::Snapshot];
        for lineage in self
            .nodes()
            .filter(|lineage| traced_kinds.contains(&lineage.summary.kind))
        {
            let node = summarize_node(lineage);
            add_node_to_totals(&mut report, &node);
            report.untraced.extend(gather_untraced(lineage));
            report.nodes.push(node);
        }
        report
    }
}

fn summarize_node(lineage: &NodeLineage) -> NodeCoverage {
    let mut columns = ColumnCounts::default();
    for column in &lineage.columns {
        match column.coverage {
            ColumnCoverage::Traced(Confidence::Certain) => columns.certain += 1,
            ColumnCoverage::Traced(Confidence::ThroughUnknownColumns) => {
                columns.through_unknown_columns += 1
            }
            ColumnCoverage::Traced(Confidence::Ambiguous) => columns.ambiguous += 1,
            ColumnCoverage::Untraced(_) => columns.untraced += 1,
            ColumnCoverage::Declared => {}
        }
    }
    let mut issues: BTreeMap<IssueKind, usize> = BTreeMap::new();
    for variant in &lineage.variants {
        for issue in &variant.lineage.issues {
            *issues.entry(issue.kind).or_default() += 1;
        }
    }
    NodeCoverage {
        node: lineage.summary.id.clone(),
        status: lineage.status,
        columns,
        documented: check_documented(lineage),
        issues,
    }
}

fn check_documented(lineage: &NodeLineage) -> DocumentedCheck {
    let documented = &lineage.summary.documented_columns;
    if documented.is_empty() {
        return DocumentedCheck::Undocumented;
    }
    if lineage.status != NodeStatus::Traced {
        return DocumentedCheck::NotTraced;
    }
    let missing: Vec<String> = documented
        .iter()
        .filter(|name| lineage.find_column(name).is_none())
        .cloned()
        .collect();
    match missing.is_empty() {
        true => DocumentedCheck::AllInferred,
        false => DocumentedCheck::Missing {
            columns: missing,
            schema_open: lineage.completeness == Completeness::Open,
        },
    }
}

fn add_node_to_totals(report: &mut CoverageReport, node: &NodeCoverage) {
    let totals = &mut report.totals;
    totals.models += 1;
    if node.status != NodeStatus::NotCompiled {
        totals.compiled += 1;
    }
    if matches!(
        node.status,
        NodeStatus::Traced | NodeStatus::NoModelQuery | NodeStatus::TraceFailed
    ) {
        totals.parsed += 1;
    }
    if node.status == NodeStatus::Traced {
        totals.traced += 1;
    }
    totals.columns.certain += node.columns.certain;
    totals.columns.through_unknown_columns += node.columns.through_unknown_columns;
    totals.columns.ambiguous += node.columns.ambiguous;
    totals.columns.untraced += node.columns.untraced;
    match &node.documented {
        DocumentedCheck::Undocumented => {}
        DocumentedCheck::NotTraced => totals.documented_models += 1,
        DocumentedCheck::AllInferred => {
            totals.documented_models += 1;
            totals.documented_all_inferred += 1;
        }
        DocumentedCheck::Missing { schema_open, .. } => {
            totals.documented_models += 1;
            totals.documented_missing += 1;
            if *schema_open {
                totals.documented_missing_with_open_schema += 1;
            }
        }
    }
    *report.node_statuses.entry(node.status).or_default() += 1;
    for (kind, count) in &node.issues {
        *report.lineage_issues.entry(*kind).or_default() += count;
    }
}

fn gather_untraced(lineage: &NodeLineage) -> Vec<UntracedColumn> {
    lineage
        .columns
        .iter()
        .filter_map(|column| match column.coverage {
            ColumnCoverage::Untraced(reason) => Some(UntracedColumn {
                column: ColumnId::new(&lineage.summary.id, &column.name),
                reason,
                detail: column.detail.clone(),
            }),
            _ => None,
        })
        .collect()
}
