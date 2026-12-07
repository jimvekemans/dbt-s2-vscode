//! Plain words for lineage: edge labels, reasons and fixes.

use s2_graph::UntracedReason;
use s2_lineage::{Confidence, InputRole, Transform, UsageRole};
use s2_project::{Materialization, NodeKind};

pub fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    match count {
        1 => one,
        _ => many,
    }
}

pub fn transform_label(transform: Transform) -> &'static str {
    match transform {
        Transform::Constant => "constant",
        Transform::Copied => "copied",
        Transform::Renamed => "renamed",
        Transform::Cast => "cast",
        Transform::Computed => "computed",
        Transform::Aggregated => "aggregated",
        Transform::Windowed => "window",
    }
}

pub fn edge_label(transform: Transform, role: InputRole) -> &'static str {
    match role {
        InputRole::Condition => "condition",
        InputRole::Value => transform_label(transform),
    }
}

pub fn usage_label(role: UsageRole) -> &'static str {
    match role {
        UsageRole::Filter => "filter",
        UsageRole::JoinKey => "join key",
        UsageRole::GroupKey => "group key",
        UsageRole::SortKey => "sort key",
        UsageRole::Having => "having",
    }
}

pub fn confidence_note(confidence: Confidence) -> Option<&'static str> {
    match confidence {
        Confidence::Certain => None,
        Confidence::ThroughUnknownColumns => {
            Some("read from a table whose columns are not all known")
        }
        Confidence::Ambiguous => Some("may come from more than one table"),
    }
}

pub fn materialization_label(materialization: Materialization) -> &'static str {
    match materialization {
        Materialization::Table => "table",
        Materialization::View => "view",
        Materialization::Incremental => "incremental",
        Materialization::Ephemeral => "ephemeral",
        Materialization::Seed => "seed",
        Materialization::Other => "other",
    }
}

pub fn kind_label(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Model => "model",
        NodeKind::Seed => "seed",
        NodeKind::Snapshot => "snapshot",
        NodeKind::Source => "source",
    }
}

/// `(reason, fix)` for a column without lineage.
pub fn explain_untraced(
    reason: UntracedReason,
    detail: Option<&str>,
) -> (String, String) {
    let (reason_text, fix) = match reason {
        UntracedReason::NodeNotCompiled => (
            "the model did not compile",
            "fix the error shown in Problems for this model",
        ),
        UntracedReason::NodeNotParsed => (
            "the compiled SQL could not be read",
            "fix the SQL error shown in Problems for this model",
        ),
        UntracedReason::NoModelQuery => (
            "the model has no select statement",
            "end the model with the query that builds it",
        ),
        UntracedReason::TraceFailed => (
            "tracing this model failed unexpectedly",
            "report it together with the model's compiled SQL",
        ),
        UntracedReason::InputsUnresolved => (
            "none of its inputs could be found",
            "declare the columns of the tables it reads in their YAML, or sync them \
             from the warehouse",
        ),
    };
    let reason_text = detail
        .map(standardize_wording)
        .unwrap_or_else(|| reason_text.to_string());
    (reason_text, fix.to_string())
}

/// Engine and resolver messages in the extension's words: no variant or kind
/// prefixes, no "scope".
pub fn standardize_wording(message: &str) -> String {
    if let Some(missing) = describe_missing_ref(message) {
        return missing;
    }
    let mut text = message.trim();
    for _ in 0..2 {
        let prefix = text
            .split_once(": ")
            .filter(|(head, _)| head.chars().all(|c| c.is_ascii_alphabetic()));
        if let Some((_, rest)) = prefix {
            text = rest;
        }
    }
    text.replace("any relation in scope", "any table this query reads")
        .replace("in scope", "here")
        .replace(
            "open star",
            "select * over a table whose columns are not all known",
        )
}

/// The template engine's words for a `ref` that names no model, in dbt's words for the
/// same fault at load.
fn describe_missing_ref(message: &str) -> Option<String> {
    let rest = message
        .trim()
        .strip_prefix("not a key type: ref not found for package: ")?;
    let (package, rest) = rest.split_once(", model: ")?;
    let (model, version) = rest.rsplit_once(", version: ")?;
    (version.trim() == "None").then(|| {
        format!(
            "Ref '{model}' not found in project. Searched for '{package}.{model}, {model}'"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ref_to_no_model_has_dbts_words_at_load_and_at_render() {
        assert_eq!(
            standardize_wording(
                "not a key type: ref not found for package: lint_vault, model: , version: None"
            ),
            "Ref '' not found in project. Searched for 'lint_vault., '"
        );
        assert_eq!(
            standardize_wording(
                "not a key type: ref not found for package: p, model: m, version: None"
            ),
            "Ref 'm' not found in project. Searched for 'p.m, m'"
        );
        let versioned =
            "not a key type: ref not found for package: p, model: m, version: 2";
        assert_eq!(standardize_wording(versioned), versioned);
    }

    #[test]
    fn wording_loses_kind_prefixes_and_scope() {
        let message = "UnknownColumn: `x` is not a column of any relation in scope";
        assert_eq!(
            standardize_wording(message),
            "`x` is not a column of any table this query reads"
        );
    }
}
