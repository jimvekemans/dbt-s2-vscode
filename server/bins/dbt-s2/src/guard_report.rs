//! `dbt-s2 corpus --guard`: every compiled model through live mode's read-only guard.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use s2_project::{NodeKind, ProjectSnapshot, RenderVariant};
use s2_sql::locate_tokens;
use s2_sql::sqlparser::tokenizer::Token;
use s2_warehouse::prepare_read_only_statement;
use serde_json::{Value, json};

pub struct GuardReport {
    pub models: usize,
    pub renders: usize,
    pub passed: usize,
    /// Renders whose `sql_header` statements were set aside before the guard.
    pub with_header_statements: usize,
    pub refused: Vec<Refusal>,
}

pub struct Refusal {
    pub node: String,
    pub variant: RenderVariant,
    pub reason: &'static str,
    pub message: String,
}

/// Every render of every enabled model. As live mode will send it: the model's own
/// statement only, after any header statements.
pub fn check_compiled_models(snapshot: &ProjectSnapshot) -> GuardReport {
    let mut report = GuardReport {
        models: 0,
        renders: 0,
        passed: 0,
        with_header_statements: 0,
        refused: Vec::new(),
    };
    let models = snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Model && !node.renders.is_empty());
    for node in models {
        report.models += 1;
        for render in &node.renders {
            report.renders += 1;
            let (statement, header_statements) =
                split_off_header_statements(&render.sql);
            if header_statements > 0 {
                report.with_header_statements += 1;
            }
            match prepare_read_only_statement(statement) {
                Ok(_) => report.passed += 1,
                Err(refused) => report.refused.push(Refusal {
                    node: node.id.0.clone(),
                    variant: render.variant,
                    reason: refused.reason.code(),
                    message: refused.to_string(),
                }),
            }
        }
    }
    report
}

/// The text after the last `;` that is followed by more than comments, and how many
/// statements came before it.
fn split_off_header_statements(sql: &str) -> (&str, usize) {
    let Some(tokens) = locate_tokens(sql) else {
        return (sql, 0);
    };
    let mut segments: Vec<(usize, bool)> = vec![(0, false)];
    for located in &tokens {
        match &located.token {
            Token::SemiColon => segments.push((located.span.end, false)),
            Token::Whitespace(_) | Token::EOF => {}
            _ => segments.last_mut().expect("one segment at least").1 = true,
        }
    }
    let filled: Vec<usize> = segments
        .iter()
        .filter(|(_, significant)| *significant)
        .map(|(start, _)| *start)
        .collect();
    match filled.split_last() {
        Some((last, earlier)) => (&sql[*last..], earlier.len()),
        None => (sql, 0),
    }
}

pub fn render_guard(report: &GuardReport) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "\nRead-only guard: {} of {} compiled renders pass ({} models; {} with header \
         statements set aside)",
        report.passed, report.renders, report.models, report.with_header_statements
    );
    for (reason, count) in count_reasons(report) {
        let _ = writeln!(text, "   {reason:<24} {count:>7}");
    }
    text
}

pub fn guard_to_json(report: &GuardReport) -> Value {
    let refused: Vec<Value> = report
        .refused
        .iter()
        .map(|refusal| {
            json!({
                "node": refusal.node,
                "variant": match refusal.variant {
                    RenderVariant::Normal => "normal",
                    RenderVariant::FullRefresh => "full_refresh",
                },
                "reason": refusal.reason,
                "message": refusal.message,
            })
        })
        .collect();
    json!({
        "models": report.models,
        "renders": report.renders,
        "passed": report.passed,
        "with_header_statements": report.with_header_statements,
        "refused_by_reason": count_reasons(report),
        "refused": refused,
    })
}

fn count_reasons(report: &GuardReport) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for refusal in &report.refused {
        *counts.entry(refusal.reason).or_insert(0) += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_statements_are_set_aside_before_the_guard() {
        let sql = "set @a = 1;\n-- comment\nset @b = 2;\nselect 1 as x\n";
        let (statement, headers) = split_off_header_statements(sql);
        assert_eq!((statement, headers), ("\nselect 1 as x\n", 2));
        assert!(prepare_read_only_statement(statement).is_ok());
        assert_eq!(
            split_off_header_statements("select 1;\n-- end\n"),
            ("select 1;\n-- end\n", 0)
        );
        assert_eq!(split_off_header_statements("select 1"), ("select 1", 0));
    }
}
