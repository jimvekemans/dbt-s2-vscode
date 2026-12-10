//! Lints of a dbt project on SingleStore: chunked rebuilds, key settings, shard keys
//! and YAML columns (pure, no I/O).
//!
//! Places are in the compiled SQL of a render or in the model's settings; a
//! [`Locator`] turns them into file positions, reading files through the caller.

mod chunks;
mod columns;
mod explanations;
mod locate;
mod messages;
mod plan;
mod rules;
mod settings;
mod shard;
mod yaml;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use s2_graph::{CoverageReport, NodeLineage, ProjectLineage};
use s2_project::{NodeId, NodeKind, ProjectSnapshot, RenderVariant};
use s2_sql::sqlparser::tokenizer::Span;

pub use locate::{FilePlace, Locator, ReadFile, Written, find_named_argument};
pub use messages::SETTING_ELSEWHERE;
pub use plan::{
    ChunkPlan, ChunkPlanInput, ChunkSetup, FilteredInputs, NotCheckedKind,
    NotCheckedNote, NotChunkedReason, Rebuild, ResultSplit, Swap, describe_chunk_lens,
    describe_chunk_pick, describe_chunk_pick_checked, describe_chunk_plan,
    describe_chunk_plan_text, describe_chunk_read,
};
pub use rules::{Rule, Severity, describe_explain_action, explain_rule};
pub use yaml::{locate_config_call_setting, locate_yaml_column, locate_yaml_setting};

/// Where a finding sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// In the compiled SQL of one render.
    Sql {
        variant: RenderVariant,
        span: Span,
        /// The dbt name of the one table the place is about: a model, a source table,
        /// or the table part of `database.table`.
        relation: Option<String>,
    },
    /// A setting of the model; `item` is one column name in it.
    Setting {
        key: String,
        item: Option<String>,
    },
    /// A column in the model's YAML.
    DeclaredColumn {
        name: String,
    },
    Model,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedPlace {
    pub node: NodeId,
    pub place: Place,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: Rule,
    pub severity: Severity,
    pub node: NodeId,
    pub message: String,
    pub at: Place,
    pub related: Vec<RelatedPlace>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LintOptions {
    pub skipped: BTreeSet<Rule>,
    /// Report and count these models only; `None` for every model.
    pub models: Option<BTreeSet<NodeId>>,
    /// Names of rules that are not lint rules and that `allow` may still name.
    pub other_rule_names: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LintReport {
    pub findings: Vec<Finding>,
    /// Findings a model's `meta.dbt_s2.allow` dropped.
    pub allowed: usize,
    /// Enabled models, ephemeral ones aside.
    pub checked: usize,
    /// Of those, the ones without compiled, parsed and traced SQL.
    pub not_checked: usize,
}

pub fn check_project(
    snapshot: &ProjectSnapshot,
    lineage: &ProjectLineage,
    coverage: &CoverageReport,
    options: &LintOptions,
) -> LintReport {
    let mut report = LintReport::default();
    let mut findings = Vec::new();
    for node in snapshot.enabled_nodes() {
        if node.kind != NodeKind::Model
            || node.is_ephemeral()
            || !is_selected(options, &node.id)
        {
            continue;
        }
        report.checked += 1;
        let node_lineage = lineage.find_node(&node.id);
        if !node_lineage.is_some_and(is_traced) {
            report.not_checked += 1;
        }
        findings.extend(settings::check_table_keys(node));
        let Some(node_lineage) = node_lineage.filter(|found| is_traced(found)) else {
            continue;
        };
        findings.extend(chunks::check_chunks(node, node_lineage, snapshot));
        findings.extend(settings::check_chunk_setup(node, node_lineage));
        findings.extend(settings::check_key_columns(node, node_lineage));
        findings.extend(columns::check_contract(node, node_lineage));
        findings.extend(columns::check_select_stars(
            node,
            node_lineage,
            snapshot,
            lineage,
        ));
    }
    findings.extend(columns::check_yaml_columns(snapshot, coverage, lineage));
    // Project-wide: only worth its time when its findings are wanted.
    if !options.skipped.contains(&Rule::ShardKey) {
        findings.extend(shard::check_shard_keys(snapshot, lineage));
    }
    for finding in findings {
        if options.skipped.contains(&finding.rule)
            || !is_selected(options, &finding.node)
        {
            continue;
        }
        let allowed = snapshot.nodes.get(&finding.node).is_some_and(|node| {
            node.config
                .allowed_rules
                .iter()
                .any(|rule| rule.trim().eq_ignore_ascii_case(finding.rule.id()))
        });
        match allowed {
            true => report.allowed += 1,
            false => report.findings.push(finding),
        }
    }
    report
}

/// A name in a model's `meta.dbt_s2.allow` that is no rule: it allows nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownAllowedRule {
    pub node: NodeId,
    pub name: String,
    /// The name inside the model's `allow` setting, in its YAML or `config()`.
    pub at: Place,
    pub message: String,
}

/// Every name in an `allow` list that is no rule, for the models the options select.
pub fn check_allowed_rule_names(
    snapshot: &ProjectSnapshot,
    options: &LintOptions,
) -> Vec<UnknownAllowedRule> {
    let rule_names: Vec<String> = Rule::ALL
        .iter()
        .map(|rule| rule.id().to_string())
        .chain(options.other_rule_names.iter().cloned())
        .collect();
    let mut unknown = Vec::new();
    for node in snapshot.enabled_nodes() {
        if node.kind != NodeKind::Model || !is_selected(options, &node.id) {
            continue;
        }
        for name in &node.config.allowed_rules {
            let name = name.trim();
            let named_elsewhere = options
                .other_rule_names
                .iter()
                .any(|known| known.eq_ignore_ascii_case(name));
            if Rule::parse(name).is_some() || named_elsewhere {
                continue;
            }
            let nearest = s2_sql::find_nearest(name, &rule_names);
            unknown.push(UnknownAllowedRule {
                node: node.id.clone(),
                name: name.to_string(),
                at: Place::Setting {
                    key: "allow".to_string(),
                    item: Some(name.to_string()),
                },
                message: messages::unknown_allowed_rule(name, nearest),
            });
        }
    }
    unknown
}

fn is_selected(options: &LintOptions, node: &NodeId) -> bool {
    options
        .models
        .as_ref()
        .is_none_or(|models| models.contains(node))
}

pub(crate) fn is_traced(lineage: &NodeLineage) -> bool {
    lineage.status == s2_graph::NodeStatus::Traced && !lineage.variants.is_empty()
}
