//! The report of a run, for tools: one JSON object, written by hand (it is flat).

use crate::baseline::Entry;
use crate::compare::{Finding, Verdict};

pub fn render_json(verdict: &Verdict) -> String {
    let status = if verdict.passed() { "passed" } else { "failed" };
    let findings: Vec<String> = verdict
        .new
        .iter()
        .map(|finding| finding_json(finding, "new"))
        .chain(
            verdict
                .worse
                .iter()
                .map(|finding| finding_json(finding, "worse")),
        )
        .collect();
    let improved: Vec<String> = verdict
        .improved
        .iter()
        .map(|finding| finding_json(finding, "improved"))
        .collect();
    let gone: Vec<String> = verdict.gone.iter().map(gone_json).collect();
    format!(
        "{{\"status\":\"{status}\",\"summary\":{},\"findings\":[{}],\"improved\":[{}],\"gone\":[{}]}}\n",
        summary_json(verdict),
        findings.join(","),
        improved.join(","),
        gone.join(",")
    )
}

fn summary_json(verdict: &Verdict) -> String {
    format!(
        "{{\"new\":{},\"worse\":{},\"improved\":{},\"gone\":{},\"baselined\":{}}}",
        verdict.new.len(),
        verdict.worse.len(),
        verdict.improved.len(),
        verdict.gone.len(),
        verdict.baselined
    )
}

fn finding_json(finding: &Finding, status: &str) -> String {
    let violation = &finding.violation;
    let was = finding
        .was
        .map_or("null".to_string(), |was| was.to_string());
    format!(
        "{{\"status\":\"{status}\",\"check\":\"{}\",\"file\":{},\"line\":{},\"item\":{},\"value\":{},\"limit\":{},\"scope\":\"{}\",\"was\":{was}}}",
        violation.key.check,
        quoted(violation.key.file.as_str()),
        violation.line,
        item_json(&violation.key.item),
        violation.value,
        violation.limit,
        violation.scope.name(),
    )
}

fn gone_json(entry: &Entry) -> String {
    format!(
        "{{\"check\":\"{}\",\"file\":{},\"item\":{},\"was\":{}}}",
        entry.key.check,
        quoted(entry.key.file.as_str()),
        item_json(&entry.key.item),
        entry.value
    )
}

fn item_json(item: &crate::model::ItemPath) -> String {
    if item.is_file() {
        "null".to_string()
    } else {
        quoted(item.as_str())
    }
}

fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            control if control < ' ' => {
                out.push_str(&format!("\\u{:04x}", control as u32))
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}
