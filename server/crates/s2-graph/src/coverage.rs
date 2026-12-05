//! How much of the project is traced, and why the rest is not.

use std::collections::{BTreeMap, HashSet};

use s2_catalog::Completeness;
use s2_lineage::{Confidence, IssueKind};
use s2_project::{NodeId, NodeKind, ProjectNode, ProjectSnapshot};
use s2_sql::sqlparser::tokenizer::Token;

use crate::{
    ColumnCounts, ColumnCoverage, ColumnId, CoverageReport, DocumentedCheck,
    MissingColumn, MissingReason, NodeCoverage, NodeLineage, NodeStatus,
    ProjectLineage, UntracedColumn,
};

impl ProjectLineage {
    /// Models and snapshots only; sources and seeds are where lineage starts. The
    /// snapshot's compiled SQL tells why a documented column is missing.
    /// The coverage of one model or snapshot, as `summarize_coverage` has it.
    pub fn summarize_node_coverage(
        &self,
        node: &NodeId,
        snapshot: &ProjectSnapshot,
    ) -> Option<NodeCoverage> {
        let lineage = self.find_node(node)?;
        Some(summarize_node(lineage, snapshot.nodes.get(node)))
    }

    pub fn summarize_coverage(&self, snapshot: &ProjectSnapshot) -> CoverageReport {
        let mut report = CoverageReport::default();
        let traced_kinds = [NodeKind::Model, NodeKind::Snapshot];
        for lineage in self
            .nodes()
            .filter(|lineage| traced_kinds.contains(&lineage.summary.kind))
        {
            let node = summarize_node(lineage, snapshot.nodes.get(&lineage.summary.id));
            add_node_to_totals(&mut report, &node);
            report.untraced.extend(gather_untraced(lineage));
            report.nodes.push(node);
        }
        report
    }
}

fn summarize_node(lineage: &NodeLineage, node: Option<&ProjectNode>) -> NodeCoverage {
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
        documented: check_documented(lineage, node),
        issues,
    }
}

fn check_documented(
    lineage: &NodeLineage,
    node: Option<&ProjectNode>,
) -> DocumentedCheck {
    let documented = &lineage.summary.documented_columns;
    if documented.is_empty() {
        return DocumentedCheck::Undocumented;
    }
    if lineage.status != NodeStatus::Traced {
        return DocumentedCheck::NotTraced;
    }
    let missing: Vec<&String> = documented
        .iter()
        .filter(|name| lineage.find_column(name).is_none())
        .collect();
    if missing.is_empty() {
        return DocumentedCheck::AllInferred;
    }
    let named_in_sql = gather_words_in_sql(node);
    let reason_for = |name: &str| match lineage.completeness {
        Completeness::Open => MissingReason::ThroughOpenStar,
        Completeness::Closed if named_in_sql.contains(&name.to_lowercase()) => {
            MissingReason::DroppedBySql
        }
        Completeness::Closed => MissingReason::NotInSql,
    };
    let columns = missing
        .into_iter()
        .map(|name| MissingColumn {
            name: name.clone(),
            reason: reason_for(name),
        })
        .collect();
    DocumentedCheck::Missing(columns)
}

/// Every word of every compiled variant, lowercased; comments do not count.
fn gather_words_in_sql(node: Option<&ProjectNode>) -> HashSet<String> {
    let renders = node.map(|node| node.renders.as_slice()).unwrap_or_default();
    renders
        .iter()
        .filter_map(|render| s2_sql::locate_tokens(&render.sql))
        .flatten()
        .filter_map(|located| match located.token {
            Token::Word(word) => Some(word.value.to_lowercase()),
            _ => None,
        })
        .collect()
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
        DocumentedCheck::Missing(columns) => {
            totals.documented_models += 1;
            totals.documented_missing += 1;
            for column in columns {
                *report
                    .documented_missing_by_reason
                    .entry(column.reason)
                    .or_default() += 1;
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
