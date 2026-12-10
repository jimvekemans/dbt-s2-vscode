//! The report of *Refactor File*: what changed per rule, what was checked, what was
//! left and why, and what is left to decide.

use std::path::Path;

use super::StyleRule;
use super::messages::{
    TYPES_NOT_CHECKED, TYPES_OFFLINE, describe_count as count, same_result,
};
use super::place::Place;

/// Whether dbt S2 can ask SingleStore, as far as the types of the result go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connectivity {
    Offline,
    Live,
}

/// A rule that changed places, and the places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppliedRule {
    pub rule: StyleRule,
    pub places: Vec<Place>,
}

/// A place that was not changed, or a step that was dropped, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftPlace {
    /// `None` for what is left of the whole model.
    pub rule: Option<StyleRule>,
    pub line: u64,
    pub reason: String,
}

/// A place of a rule to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecidePlace {
    pub rule: StyleRule,
    pub line: u64,
    pub what: String,
}

pub(crate) struct ReportOf<'a> {
    pub file: &'a Path,
    pub applied: &'a [AppliedRule],
    /// The columns the model returns; known when something was changed and proven.
    pub columns: Option<usize>,
    pub connectivity: Connectivity,
    pub left: &'a [LeftPlace],
    pub to_decide: &'a [DecidePlace],
}

/// How many places and rules the steps changed.
pub(crate) fn total(applied: &[AppliedRule]) -> (usize, usize) {
    let places = applied.iter().map(|step| step.places.len()).sum();
    (places, applied.len())
}

pub(crate) fn describe_report(report: &ReportOf) -> String {
    let mut sections = vec![format!("Refactor File · {}", report.file.display())];
    sections.extend(describe_changed(report.applied));
    if let (false, Some(columns)) = (report.applied.is_empty(), report.columns) {
        sections.push(describe_checked(columns, report.connectivity));
    }
    sections.extend(describe_left(report.left));
    sections.extend(describe_to_decide(report.to_decide));
    sections.join("\n\n")
}

fn describe_changed(applied: &[AppliedRule]) -> Option<String> {
    if applied.is_empty() {
        return None;
    }
    let (places, rules) = total(applied);
    let width = applied
        .iter()
        .map(|step| step.places.len().to_string().len())
        .max()
        .unwrap_or(1);
    let mut lines = vec![format!(
        "Changed ({}, {})",
        count(places, "place", "places"),
        count(rules, "rule", "rules")
    )];
    for step in applied {
        lines.push(format!(
            "  {:<15}    {:>width$}   {}",
            step.rule.id(),
            step.places.len(),
            describe_change(step)
        ));
    }
    Some(lines.join("\n"))
}

/// What a rule did, in one line.
fn describe_change(step: &AppliedRule) -> String {
    match step.rule {
        StyleRule::NotEqual => "`<>` is now `!=`".to_string(),
        StyleRule::AliasAs => "`as` before an alias".to_string(),
        StyleRule::JoinType => "`join` is now `inner join`".to_string(),
        StyleRule::CastOperator => "`cast(x as t)` is now `x :> t`".to_string(),
        StyleRule::Coalesce => "`nvl` and `ifnull` are now `coalesce`".to_string(),
        StyleRule::FunctionNames | StyleRule::TypeNames => list_renamed(&step.places),
        StyleRule::CommentRemove if step.places.len() == 1 => {
            "a comment that the project asks to remove is gone".to_string()
        }
        StyleRule::CommentRemove => {
            "comments that the project asks to remove are gone".to_string()
        }
        StyleRule::CaseOverIf => "`if()` is now `case`".to_string(),
        StyleRule::CaseOverDecode => "`decode()` is now `case`".to_string(),
        StyleRule::ImportsFirst => {
            "`ref` and `source` are read in imports at the top".to_string()
        }
        StyleRule::SubqueryToCte => describe_new_ctes(&step.places),
        StyleRule::FinalCte => describe_final(&step.places),
        StyleRule::QualifyColumns if step.places.len() == 1 => {
            "a column has its input's name before it".to_string()
        }
        StyleRule::QualifyColumns => {
            "columns have their input's name before them".to_string()
        }
        rule => rule.summary().to_string(),
    }
}

/// `a subquery became the CTE `o``, or the names of several.
fn describe_new_ctes(places: &[Place]) -> String {
    let names: Vec<String> = places
        .iter()
        .filter_map(|place| place.change.as_ref())
        .map(|(_, name)| format!("`{name}`"))
        .collect();
    match names.as_slice() {
        [only] => format!("a subquery became the CTE {only}"),
        many => format!("subqueries became the CTEs {}", many.join(", ")),
    }
}

/// How the model ends now: in `select * from final`, or in the CTE that was renamed.
fn describe_final(places: &[Place]) -> String {
    match places.first().and_then(|place| place.change.as_ref()) {
        Some((old, new)) if !old.is_empty() => {
            format!(
                "the CTE `{old}` is now `{new}`, and the model ends in `select * from {new}`"
            )
        }
        Some((_, new)) => format!("the model ends in `select * from {new}`"),
        None => "the model ends in `select * from final`".to_string(),
    }
}

/// `` `now()` is now `current_timestamp()` ``, for each pair of old and new once.
fn list_renamed(places: &[Place]) -> String {
    let mut pairs: Vec<&(String, String)> = Vec::new();
    for pair in places.iter().filter_map(|place| place.change.as_ref()) {
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    pairs
        .iter()
        .map(|(old, new)| format!("`{old}` is now `{new}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn describe_checked(columns: usize, connectivity: Connectivity) -> String {
    let types = match connectivity {
        Connectivity::Offline => TYPES_OFFLINE,
        Connectivity::Live => TYPES_NOT_CHECKED,
    };
    format!("Checked\n  {}\n  {types}", same_result(columns))
}

fn describe_left(left: &[LeftPlace]) -> Option<String> {
    if left.is_empty() {
        return None;
    }
    let mut lines = vec![format!("Left as it was ({})", left.len())];
    for place in left {
        lines.push(format!(
            "  {:<10}{:<15}   {}",
            format!("line {}", place.line),
            place.rule.map_or("(whole model)", StyleRule::id),
            place.reason
        ));
    }
    Some(lines.join("\n"))
}

fn describe_to_decide(to_decide: &[DecidePlace]) -> Option<String> {
    if to_decide.is_empty() {
        return None;
    }
    let mut lines = vec![format!(
        "For you to decide ({}, also in Problems)",
        to_decide.len()
    )];
    for place in to_decide {
        lines.push(format!(
            "  {:<10}{:<15}   {}",
            format!("line {}", place.line),
            place.rule.id(),
            place.what
        ));
    }
    Some(lines.join("\n"))
}
