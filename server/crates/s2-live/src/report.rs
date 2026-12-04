//! The sync report as Markdown, with YAML to copy.

use std::collections::BTreeMap;
use std::fmt::Write;

use chrono::{DateTime, FixedOffset};

use crate::{CertainShare, DriftReport, MissingRelation, UndeclaredColumn};

/// Everything the report says besides the comparison. No clock is read here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportContext {
    pub project: String,
    /// `host:port`.
    pub address: String,
    pub user: String,
    pub target: String,
    /// When the columns were read, in the reader's time zone.
    pub read_at: DateTime<FixedOffset>,
    /// Measured when the project was indexed from YAML, before any warehouse columns.
    pub from_yaml: CertainShare,
    pub with_warehouse: CertainShare,
}

pub fn render_sync_report(report: &DriftReport, context: &ReportContext) -> String {
    let mut text = String::new();
    write_header(&mut text, report, context);
    if !report.not_found.is_empty() {
        write_not_found(&mut text, &report.not_found, &context.user);
    }
    if !report.declared_but_absent.is_empty() {
        let _ = writeln!(text, "\n## Declared in YAML, absent in the warehouse\n");
        write_row(&mut text, &["Source", "Column"]);
        write_separator(&mut text, 2);
        for absent in &report.declared_but_absent {
            write_row(&mut text, &[&absent.source.display(), &absent.column]);
        }
    }
    if !report.undeclared.is_empty() {
        write_undeclared(&mut text, &report.undeclared);
    }
    if !report.not_a_source.is_empty() {
        let _ = writeln!(
            text,
            "\n## Not a source\n\nA macro asked for these tables at compile time. They \
             are not declared in YAML.\n"
        );
        write_row(&mut text, &["Table", "Columns", "Asked for by"]);
        write_separator(&mut text, 3);
        for outside in &report.not_a_source {
            let relation =
                format!("{}.{}", outside.relation.database, outside.relation.table);
            let columns = outside.columns.to_string();
            write_row(
                &mut text,
                &[&relation, &columns, &outside.asked_by.join(", ")],
            );
        }
    }
    if !report.undeclared.is_empty() {
        write_yaml(&mut text, &report.undeclared);
    }
    text
}

fn write_header(text: &mut String, report: &DriftReport, context: &ReportContext) {
    let _ = writeln!(text, "# Warehouse columns for {}\n", context.project);
    let _ = writeln!(
        text,
        "Read from {} as {} (target {}) on {}.\n",
        context.address,
        context.user,
        context.target,
        context.read_at.format("%Y-%m-%d %H:%M")
    );
    write_row(text, &["", ""]);
    write_separator(text, 2);
    let counts = [
        ("Tables asked for", report.asked.to_string()),
        ("Found", report.found.to_string()),
        ("Not found", report.not_found.len().to_string()),
        (
            "Columns traced with certainty, from YAML alone",
            format_share(context.from_yaml),
        ),
        (
            "With the warehouse's columns",
            format_share(context.with_warehouse),
        ),
    ];
    for (label, value) in counts {
        write_row(text, &[label, &value]);
    }
}

fn write_not_found(text: &mut String, missing: &[MissingRelation], user: &str) {
    let _ = writeln!(
        text,
        "\n## Not found\n\nDeclared in YAML or asked for by a macro, but {user} cannot see \
         them in the warehouse: the table does not exist, or the user may not read it.\n"
    );
    write_row(text, &["Table", "In the warehouse", "Asked for by"]);
    write_separator(text, 3);
    for relation in missing {
        let in_warehouse =
            format!("{}.{}", relation.relation.database, relation.relation.table);
        let shown = match &relation.source {
            Some(source) => source.display(),
            None => in_warehouse.clone(),
        };
        let mut asked_by: Vec<String> = relation
            .source
            .as_ref()
            .and_then(|source| source.yaml_path.as_ref())
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .into_iter()
            .collect();
        asked_by.extend(relation.asked_by.iter().cloned());
        write_row(text, &[&shown, &in_warehouse, &asked_by.join(", ")]);
    }
}

fn write_undeclared(text: &mut String, undeclared: &[UndeclaredColumn]) {
    let _ = writeln!(
        text,
        "\n## In the warehouse, missing from YAML\n\nColumns that models read come first.\n"
    );
    write_row(text, &["Table", "Column", "Type", "Read by"]);
    write_separator(text, 4);
    for entry in undeclared {
        write_row(
            text,
            &[
                &entry.source.display(),
                &entry.column.name,
                &entry.column.column_type,
                &entry.read_by.join(", "),
            ],
        );
    }
}

/// Per source and table, the undeclared columns in table order.
fn write_yaml(text: &mut String, undeclared: &[UndeclaredColumn]) {
    let mut by_source: BTreeMap<&str, BTreeMap<&str, Vec<&UndeclaredColumn>>> =
        BTreeMap::new();
    for entry in undeclared {
        by_source
            .entry(&entry.source.source_name)
            .or_default()
            .entry(&entry.source.table_name)
            .or_default()
            .push(entry);
    }
    let _ = writeln!(text, "\n## YAML to copy\n\n```yaml\nsources:");
    for (source, tables) in by_source {
        let _ = writeln!(text, "  - name: {}", quote_yaml(source));
        let _ = writeln!(text, "    tables:");
        for (table, mut columns) in tables {
            columns.sort_by_key(|entry| entry.position);
            let _ = writeln!(text, "      - name: {}", quote_yaml(table));
            let _ = writeln!(text, "        columns:");
            for entry in columns {
                let _ = writeln!(
                    text,
                    "          - name: {}",
                    quote_yaml(&entry.column.name)
                );
                let _ = writeln!(
                    text,
                    "            data_type: {}",
                    quote_yaml(&entry.column.column_type)
                );
            }
        }
    }
    let _ = writeln!(text, "```");
}

fn write_separator(text: &mut String, columns: usize) {
    text.push('|');
    text.push_str(&"---|".repeat(columns));
    text.push('\n');
}

/// A Markdown table row; an empty cell stays one space wide.
fn write_row(text: &mut String, cells: &[&str]) {
    text.push('|');
    for cell in cells {
        match cell.is_empty() {
            true => text.push_str(" |"),
            false => {
                let _ = write!(text, " {} |", escape_cell(cell));
            }
        }
    }
    text.push('\n');
}

fn escape_cell(cell: &str) -> String {
    cell.chars()
        .map(|character| match character {
            '|' => "\\|".to_string(),
            control if control.is_control() => control.escape_default().to_string(),
            other => other.to_string(),
        })
        .collect()
}

/// Plain names stay bare; anything YAML could read differently is quoted.
fn quote_yaml(value: &str) -> String {
    let plain = !value.is_empty()
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || "_(),. ".contains(character)
        })
        && !value.starts_with(' ')
        && !value.ends_with(' ');
    match plain {
        true => value.to_string(),
        false => format!("{value:?}"),
    }
}

/// One decimal; 100.0% only when every column is certain.
fn format_share(share: CertainShare) -> String {
    if share.certain == share.total {
        return "100.0%".to_string();
    }
    let percent = share.certain as f64 * 100.0 / share.total as f64;
    format!("{:.1}%", percent.min(99.9))
}
