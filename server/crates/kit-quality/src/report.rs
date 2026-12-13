//! The report of a run, for a person: grouped by check, worst first.

use crate::baseline::Entry;
use crate::compare::{Finding, Verdict};
use crate::model::{Check, RelPath};
use crate::thresholds::{limit_text, rule_of};

const IMPROVED_HEADING: &str = "Better than the baseline (the gate does not fail on these; --update-baseline keeps the gain):";
const GONE_HEADING: &str = "Gone from the baseline (fixed, renamed, moved or removed):";
const FAILED_HINT: &str = "If the change is meant and reviewed, accept it with --update-baseline and say why in the commit.";

pub fn render_text(verdict: &Verdict) -> String {
    let mut blocks: Vec<String> = Check::ALL
        .into_iter()
        .filter_map(|check| failures_block(verdict, check))
        .collect();
    blocks.extend(notes_block(verdict));
    let mut text = blocks.join("\n");
    if !blocks.is_empty() {
        text.push('\n');
    }
    text.push_str(&summary_line(verdict));
    if !verdict.passed() {
        text.push_str(FAILED_HINT);
        text.push('\n');
    }
    text
}

/// The new and worse findings of one check, worst first, under the limits of the check.
fn failures_block(verdict: &Verdict, check: Check) -> Option<String> {
    let mut found: Vec<&Finding> = verdict
        .new
        .iter()
        .chain(&verdict.worse)
        .filter(|finding| finding.violation.key.check == check)
        .collect();
    found.sort_by_key(|finding| {
        let key = &finding.violation.key;
        (
            std::cmp::Reverse(finding.violation.overshoot()),
            key.file.clone(),
            finding.violation.line,
        )
    });
    let lines: Vec<String> =
        found.iter().map(|finding| failure_line(finding)).collect();
    (!found.is_empty())
        .then(|| format!("{}\n{}\n", heading_of(check), lines.join("\n")))
}

fn heading_of(check: Check) -> String {
    let rule = rule_of(check);
    let (production, test) = (limit_text(rule.production), limit_text(rule.test));
    format!(
        "{check} (limit {production} {}; test code {test})",
        rule.unit
    )
}

fn failure_line(finding: &Finding) -> String {
    let violation = &finding.violation;
    let status = match finding.was {
        Some(was) => format!("worse, the baseline has {was}"),
        None => "new".to_string(),
    };
    let item = item_column(finding);
    format!(
        "  {}:{}  {item}{} > {}  {status}",
        violation.key.file, violation.line, violation.value, violation.limit
    )
}

/// The item and two spaces, or nothing for a finding about a whole file.
fn item_column(finding: &Finding) -> String {
    let item = &finding.violation.key.item;
    if item.is_file() {
        String::new()
    } else {
        format!("{item}  ")
    }
}

fn notes_block(verdict: &Verdict) -> Option<String> {
    let mut lines = Vec::new();
    if !verdict.improved.is_empty() {
        lines.push(IMPROVED_HEADING.to_string());
        lines.extend(verdict.improved.iter().map(improved_line));
    }
    if !verdict.gone.is_empty() {
        lines.push(GONE_HEADING.to_string());
        lines.extend(verdict.gone.iter().map(|entry| gone_line(entry, verdict)));
    }
    (!lines.is_empty()).then(|| lines.join("\n") + "\n")
}

fn gone_line(entry: &Entry, verdict: &Verdict) -> String {
    let key = &entry.key;
    let item = if key.item.is_file() {
        String::new()
    } else {
        format!("{}  ", key.item)
    };
    let moved = match moved_to(entry, verdict) {
        Some(file) => format!("  (the same {} is new in {file}: moved?)", key.check),
        None => String::new(),
    };
    format!(
        "  {}  {}  {item}was {}{moved}",
        key.check, key.file, entry.value
    )
}

/// The file where a finding of the same check and item is new: where a function that left
/// its file may have gone.
fn moved_to<'a>(entry: &Entry, verdict: &'a Verdict) -> Option<&'a RelPath> {
    let same_item = |finding: &&Finding| {
        let key = &finding.violation.key;
        key.check == entry.key.check
            && key.item == entry.key.item
            && !key.item.is_file()
    };
    let found = verdict.new.iter().find(same_item);
    found.map(|finding| &finding.violation.key.file)
}

fn improved_line(finding: &Finding) -> String {
    let violation = &finding.violation;
    let was = finding.was.unwrap_or_default();
    format!(
        "  {}  {}:{}  {}{was} -> {}",
        violation.key.check,
        violation.key.file,
        violation.line,
        item_column(finding),
        violation.value
    )
}

fn summary_line(verdict: &Verdict) -> String {
    let status = if verdict.passed() { "PASSED" } else { "FAILED" };
    format!(
        "quality gate {status}: {} new, {} worse, {} improved, {} gone, {} baselined\n",
        verdict.new.len(),
        verdict.worse.len(),
        verdict.improved.len(),
        verdict.gone.len(),
        verdict.baselined
    )
}
