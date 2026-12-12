//! The report of *Refactor File*: what changed per rule, what was checked, what was
//! left and why, and what is left to decide.

use std::path::Path;

use super::messages::{
    TYPES_NOT_CHECKED, TYPES_OFFLINE, TYPES_SAME, describe_count as count, same_result,
};
use super::place::{INSIDE_A_BLOCK, PUT_THERE_BY_DBT, Place, WRITTEN_BY_A_MACRO};
use super::warehouse_types::TypesChecked;
use super::{StyleRule, StyleRuleRef};

/// Whether dbt S2 can ask SingleStore, as far as the types of the result go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connectivity {
    Offline,
    Live,
}

/// A rule that changed places, and the places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppliedRule {
    pub rule: StyleRuleRef,
    pub places: Vec<Place>,
}

/// How a dropped step starts its reason, for one place and for several.
pub(super) const STEP_NOT_CHANGED: &str = "this place was not changed";
pub(super) const STEPS_NOT_CHANGED: &str = "places of this rule were not changed";
/// What the reason says of a CTE that the import macro writes and that is no import.
pub(super) const READ_THROUGH_NOT_PROVEN: &str =
    "so reading through it is not proven the same";
/// How the reason of a model with nothing proven starts.
pub(super) const NOTHING_CHANGED: &str = "nothing was changed";

/// How many places a rule changed in a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulePlaces {
    pub rule: StyleRuleRef,
    pub places: usize,
}

/// A place that was not changed, or a step that was dropped, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftPlace {
    /// `None` for what is left of the whole model.
    pub rule: Option<StyleRuleRef>,
    pub line: u64,
    pub reason: String,
}

/// What kind of reason keeps a place as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeftClass {
    JinjaBlock,
    MacroCall,
    NotInFile,
    ProofFailed,
    RuleRefuses,
}

impl LeftClass {
    pub const ALL: [LeftClass; 5] = [
        LeftClass::JinjaBlock,
        LeftClass::MacroCall,
        LeftClass::NotInFile,
        LeftClass::ProofFailed,
        LeftClass::RuleRefuses,
    ];

    pub fn id(self) -> &'static str {
        match self {
            LeftClass::JinjaBlock => "jinja_block",
            LeftClass::MacroCall => "macro_call",
            LeftClass::NotInFile => "not_in_file",
            LeftClass::ProofFailed => "proof_failed",
            LeftClass::RuleRefuses => "rule_refuses",
        }
    }

    /// As the totals of the terminal command say it.
    pub fn describe(self) -> &'static str {
        match self {
            LeftClass::JinjaBlock => "inside a Jinja block",
            LeftClass::MacroCall => "written by a macro",
            LeftClass::NotInFile => "not written in the file",
            LeftClass::ProofFailed => "a step that did not prove",
            LeftClass::RuleRefuses => "the rule does not apply there",
        }
    }
}

impl LeftPlace {
    /// What kind of reason keeps the place as it was.
    pub fn class(&self) -> LeftClass {
        let reason = self.reason.as_str();
        match () {
            () if reason.contains(INSIDE_A_BLOCK) => LeftClass::JinjaBlock,
            () if reason.contains(WRITTEN_BY_A_MACRO) => LeftClass::MacroCall,
            () if reason.contains(PUT_THERE_BY_DBT) => LeftClass::NotInFile,
            () if reason.starts_with(STEP_NOT_CHANGED)
                || reason.contains(STEPS_NOT_CHANGED)
                || reason.contains(READ_THROUGH_NOT_PROVEN)
                || reason.starts_with(NOTHING_CHANGED) =>
            {
                LeftClass::ProofFailed
            }
            () => LeftClass::RuleRefuses,
        }
    }
}

/// A place of a rule to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecidePlace {
    pub rule: StyleRuleRef,
    pub line: u64,
    pub what: String,
}

pub(crate) struct ReportOf<'a> {
    pub file: &'a Path,
    pub applied: &'a [AppliedRule],
    /// The columns the model returns; known when something was changed and proven.
    pub columns: Option<usize>,
    pub types: &'a TypesChecked,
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
    let (built_in, defined): (Vec<AppliedRule>, Vec<AppliedRule>) = report
        .applied
        .iter()
        .cloned()
        .partition(|step| step.rule.built_in().is_some());
    let (decided, worded): (Vec<AppliedRule>, Vec<AppliedRule>) = built_in
        .into_iter()
        .partition(|step| step.rule.kind() == super::RuleKind::Decide);
    sections.extend(describe_changed(&worded));
    sections.extend(describe_decided(&decided));
    sections.extend(describe_defined(&defined));
    if let (false, Some(columns)) = (report.applied.is_empty(), report.columns) {
        sections.push(describe_checked(columns, report.types));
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
    let heading = format!(
        "Changed ({}, {})",
        count(places, "place", "places"),
        count(rules, "rule", "rules")
    );
    Some(describe_steps(heading, applied, describe_change))
}

/// The fixes of the rules the project has decided, apart: they change what the model
/// returns in the cases each names.
fn describe_decided(applied: &[AppliedRule]) -> Option<String> {
    if applied.is_empty() {
        return None;
    }
    let heading =
        "By the project's decision (these change what the model returns in the \
                   cases named)"
            .to_string();
    Some(describe_steps(heading, applied, describe_decided_case))
}

/// What the project's own rules changed, apart from the built-in rules.
fn describe_defined(applied: &[AppliedRule]) -> Option<String> {
    if applied.is_empty() {
        return None;
    }
    let (places, rules) = total(applied);
    let heading = format!(
        "By project-defined rules ({}, {})",
        count(places, "place", "places"),
        count(rules, "rule", "rules")
    );
    Some(describe_steps(heading, applied, describe_defined_change))
}

/// The first few rewrites of a project's own rule, old to new.
fn describe_defined_change(step: &AppliedRule) -> String {
    const MOST_SHOWN: usize = 3;
    let mut pairs: Vec<&(String, String)> = Vec::new();
    for pair in step.places.iter().filter_map(|place| place.change.as_ref()) {
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    let shown = pairs
        .iter()
        .take(MOST_SHOWN)
        .map(|(old, new)| format!("`{old}` is now `{new}`"))
        .collect::<Vec<_>>()
        .join(", ");
    match pairs.len().checked_sub(MOST_SHOWN) {
        Some(more) if more > 0 => format!("{shown}, and {more} more"),
        _ => shown,
    }
}

/// The width of a column of rule ids: the usual 15, or the longest id when that is more,
/// so that what follows an id stays in its column.
fn id_column<'a>(ids: impl Iterator<Item = &'a str>) -> usize {
    const USUAL: usize = 15;
    ids.map(|id| id.chars().count()).fold(USUAL, usize::max)
}

fn describe_steps(
    heading: String,
    applied: &[AppliedRule],
    describe: fn(&AppliedRule) -> String,
) -> String {
    let width = applied
        .iter()
        .map(|step| step.places.len().to_string().len())
        .max()
        .unwrap_or(1);
    let id_width = id_column(applied.iter().map(|step| step.rule.id()));
    let mut lines = vec![heading];
    for step in applied {
        lines.push(format!(
            "  {:<id_width$}    {:>width$}   {}",
            step.rule.id(),
            step.places.len(),
            describe(step)
        ));
    }
    lines.join("\n")
}

/// The case a decided fix changes; for the casts, each kind of cast once.
fn describe_decided_case(step: &AppliedRule) -> String {
    let Some(rule) = step.rule.built_in() else {
        return String::new();
    };
    match rule {
        StyleRule::CastFunction => {
            let mut cases: Vec<&str> = Vec::new();
            for case in step.places.iter().filter_map(|place| place.change.as_ref()) {
                if !cases.contains(&case.1.as_str()) {
                    cases.push(&case.1);
                }
            }
            cases.join("; ")
        }
        StyleRule::UnionDistinct => match step.places.iter().any(|place| {
            place
                .fixes
                .first()
                .is_some_and(|fix| fix.title.starts_with("union all"))
        }) {
            true => "`union all` keeps the duplicate rows that `union` removed",
            false => "the same rows: `union distinct` is what `union` does",
        }
        .to_string(),
        rule => rule.describe_decided_case().to_string(),
    }
}

/// Whether some place of the step has a `what` that holds the text.
fn says(step: &AppliedRule, text: &str) -> bool {
    step.places.iter().any(|place| place.what.contains(text))
}

/// The last name between backticks of the first place's `what`.
fn find_new_spelling(step: &AppliedRule) -> Option<String> {
    let what = step.places.first()?.what.as_str();
    let inner = what.strip_suffix('`')?;
    Some(inner[inner.rfind('`')? + 1..].to_string())
}

/// What a rule did, in one line.
fn describe_change(step: &AppliedRule) -> String {
    let Some(rule) = step.rule.built_in() else {
        return describe_defined_change(step);
    };
    match rule {
        StyleRule::NotEqual if says(step, "`!=` is written") => {
            "`!=` is now `<>`".to_string()
        }
        StyleRule::NotEqual => "`<>` is now `!=`".to_string(),
        StyleRule::AliasAs if says(step, "without `as`") && says(step, "with `as`") => {
            "`as` before an alias is written or left out as the project spells it"
                .to_string()
        }
        StyleRule::AliasAs if says(step, "without `as`") => {
            "`as` before an alias is gone".to_string()
        }
        StyleRule::AliasAs => "`as` before an alias".to_string(),
        StyleRule::JoinType if says(step, "`inner join` is written") => {
            "`inner join` is now `join`".to_string()
        }
        StyleRule::JoinType => "`join` is now `inner join`".to_string(),
        StyleRule::CastOperator
            if says(step, ":>") && says(step, "is written `cast(") =>
        {
            "`x :> t` is now `cast(x as t)`".to_string()
        }
        StyleRule::CastOperator => "`cast(x as t)` is now `x :> t`".to_string(),
        StyleRule::Coalesce => match find_new_spelling(step).as_deref() {
            Some("coalesce") | None => {
                "`nvl` and `ifnull` are now `coalesce`".to_string()
            }
            Some(other) => format!("the null default is now `{other}`"),
        },
        StyleRule::OuterJoin if says(step, "outer join` is written") => {
            "`outer` is gone from the outer joins".to_string()
        }
        StyleRule::OuterJoin => "`outer` is written in the outer joins".to_string(),
        StyleRule::RedundantElseNull if says(step, "is left out") => {
            "`else null` is gone".to_string()
        }
        StyleRule::RedundantElseNull => "`else null` is written".to_string(),
        StyleRule::OrderDirection if says(step, "is left out") => {
            "`asc` is gone".to_string()
        }
        StyleRule::OrderDirection => "`asc` is written".to_string(),
        StyleRule::CountStar if says(step, "`count(1)` is written") => {
            "`count(1)` is now `count(*)`".to_string()
        }
        StyleRule::CountStar => "`count(*)` is now `count(1)`".to_string(),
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

fn describe_checked(columns: usize, types: &TypesChecked) -> String {
    let types = match types {
        TypesChecked::Offline => TYPES_OFFLINE.to_string(),
        TypesChecked::Same => TYPES_SAME.to_string(),
        TypesChecked::NotChecked(why) if why.is_empty() => {
            TYPES_NOT_CHECKED.to_string()
        }
        TypesChecked::NotChecked(why) => format!("Types were not checked: {why}."),
    };
    format!("Checked\n  {}\n  {types}", same_result(columns))
}

/// The rule a place was left for, or the whole model.
fn left_id(place: &LeftPlace) -> &str {
    place
        .rule
        .as_ref()
        .map_or("(whole model)", StyleRuleRef::id)
}

fn describe_left(left: &[LeftPlace]) -> Option<String> {
    if left.is_empty() {
        return None;
    }
    let id_width = id_column(left.iter().map(left_id));
    let mut lines = vec![format!("Left as it was ({})", left.len())];
    for place in left {
        lines.push(format!(
            "  {:<10}{:<id_width$}   {}",
            format!("line {}", place.line),
            left_id(place),
            place.reason
        ));
    }
    Some(lines.join("\n"))
}

fn describe_to_decide(to_decide: &[DecidePlace]) -> Option<String> {
    if to_decide.is_empty() {
        return None;
    }
    let id_width = id_column(to_decide.iter().map(|place| place.rule.id()));
    let mut lines = vec![format!(
        "For you to decide ({}, also in Problems)",
        to_decide.len()
    )];
    for place in to_decide {
        lines.push(format!(
            "  {:<10}{:<id_width$}   {}",
            format!("line {}", place.line),
            place.rule.id(),
            place.what
        ));
    }
    Some(lines.join("\n"))
}
