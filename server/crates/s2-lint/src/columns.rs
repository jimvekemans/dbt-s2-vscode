//! Rules on the columns: `yaml-column`, `contract-column`, `select-star`.

use s2_catalog::{Completeness, RelationKey};
use s2_graph::{
    CoverageReport, DocumentedCheck, MissingReason, NodeLineage, NodeStatus,
    ProjectLineage,
};
use s2_lineage::{Block, BlockOutput, InputSource};
use s2_project::{Contract, NodeKind, ProjectNode, ProjectSnapshot, RenderVariant};

use crate::messages;
use crate::{Finding, Place, Rule};

fn finding(node: &ProjectNode, rule: Rule, message: String, at: Place) -> Finding {
    Finding {
        rule,
        severity: rule.severity(),
        node: node.id.clone(),
        message,
        at,
        related: Vec::new(),
    }
}

fn same_relation(left: &RelationKey, right: &RelationKey) -> bool {
    left.database.eq_ignore_ascii_case(&right.database)
        && left.table.eq_ignore_ascii_case(&right.table)
}

/// YAML columns the SQL does not return, by why.
pub(crate) fn check_yaml_columns(
    snapshot: &ProjectSnapshot,
    coverage: &CoverageReport,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for covered in &coverage.nodes {
        let DocumentedCheck::Missing(missing) = &covered.documented else {
            continue;
        };
        let Some(node) = snapshot.nodes.get(&covered.node) else {
            continue;
        };
        if node.kind != NodeKind::Model || !node.config.enabled || node.is_ephemeral() {
            continue;
        }
        let enforced = node.config.contract == Contract::Enforced;
        for column in missing {
            let (rule, message) = match (column.reason, enforced) {
                (MissingReason::ThroughOpenStar, _) => continue,
                (_, true) => (
                    Rule::ContractColumn,
                    messages::contract_column_in_yaml(&node.name, &column.name),
                ),
                (MissingReason::NotInSql, false) => (
                    Rule::YamlColumn,
                    messages::yaml_column_not_in_sql(&node.name, &column.name),
                ),
                (MissingReason::DroppedBySql, false) => (
                    Rule::YamlColumn,
                    messages::yaml_column_dropped(&node.name, &column.name),
                ),
            };
            let at = Place::DeclaredColumn {
                name: column.name.clone(),
            };
            findings.push(finding(node, rule, message, at));
        }
    }
    findings
}

/// Returned columns an enforced contract does not list.
pub(crate) fn check_contract(
    node: &ProjectNode,
    lineage: &NodeLineage,
) -> Vec<Finding> {
    let all_known = lineage.status == NodeStatus::Traced
        && lineage.completeness == Completeness::Closed;
    if node.config.contract != Contract::Enforced || !all_known {
        return Vec::new();
    }
    let traced = lineage
        .variants
        .iter()
        .find(|traced| traced.variant == RenderVariant::Normal)
        .or(lineage.variants.first());
    let Some(traced) = traced else {
        return Vec::new();
    };
    let listed = |name: &str| {
        node.declared_columns
            .iter()
            .any(|declared| declared.name.eq_ignore_ascii_case(name))
    };
    traced
        .lineage
        .outputs
        .iter()
        .filter(|output| !listed(&output.name))
        .map(|output| {
            let at = Place::Sql {
                variant: traced.variant,
                span: output.defined_at,
            };
            let message = messages::contract_column_in_sql(&node.name, &output.name);
            finding(node, Rule::ContractColumn, message, at)
        })
        .collect()
}

/// Stars over a relation outside the project's models whose columns are not known.
pub(crate) fn check_select_stars(
    node: &ProjectNode,
    lineage: &NodeLineage,
    snapshot: &ProjectSnapshot,
    project: &ProjectLineage,
) -> Vec<Finding> {
    let Some(traced) = lineage
        .variants
        .iter()
        .find(|traced| traced.variant == RenderVariant::Normal)
    else {
        return Vec::new();
    };
    let query = &traced.lineage;
    let unknown = |key: &RelationKey| {
        let carried = query
            .schema
            .unknown_columns_from
            .iter()
            .any(|carried| same_relation(carried, key));
        let declared_open = snapshot
            .enabled_nodes()
            .filter(|other| same_relation(&other.relation, key))
            .filter_map(|other| project.find_node(&other.id))
            .any(|other| other.completeness == Completeness::Open);
        carried || declared_open
    };
    let is_model = |key: &RelationKey| {
        snapshot.enabled_nodes().any(|other| {
            matches!(other.kind, NodeKind::Model | NodeKind::Snapshot)
                && same_relation(&other.relation, key)
        })
    };
    let mut findings = Vec::new();
    for block in &query.shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for output in &select.outputs {
            let BlockOutput::Star { input, at } = output else {
                continue;
            };
            let Some(InputSource::Relation(key)) =
                select.inputs.get(*input).map(|found| &found.source)
            else {
                continue;
            };
            if is_model(key) || !unknown(key) {
                continue;
            }
            let relation = format!("{}.{}", key.database, key.table);
            let message = messages::select_star(&relation, &node.name);
            let place = Place::Sql {
                variant: RenderVariant::Normal,
                span: *at,
            };
            findings.push(finding(node, Rule::SelectStar, message, place));
        }
    }
    findings
}
