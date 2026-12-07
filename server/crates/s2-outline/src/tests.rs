use std::path::{Path, PathBuf};

use s2_draft::{CallArgument, scan_jinja};
use s2_sql::LineColumn;

use super::*;

mod colours;
mod folding;
mod links;
mod routines;
mod selection;
mod signs;
mod symbols;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn read_fixture(relative: &str) -> String {
    std::fs::read_to_string(fixtures().join(relative))
        .unwrap_or_else(|error| panic!("{relative}: {error}"))
}

fn customer_orders() -> String {
    read_fixture("lint_vault/models/marts/customer_orders.sql")
}

/// The fenced blocks of one section of `fixtures/edit/goldens/reading.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text = read_fixture("edit/goldens/reading.md");
    let section = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

/// Each line with its runs of spaces made one, for comparing tables.
fn squeeze(block: &str) -> Vec<String> {
    block
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect()
}

/// `34:25-34:42`, 1-based and end exclusive, to a byte span.
fn span_at(text: &str, place: &str) -> TextSpan {
    let text = SqlText::new(text);
    let (start, end) = place.split_once('-').unwrap();
    let offset = |position: &str| {
        let (line, column) = position.split_once(':').unwrap();
        let at = LineColumn {
            line: line.parse().unwrap(),
            column: column.parse().unwrap(),
        };
        text.byte_offset(at)
            .unwrap_or_else(|| panic!("{place} is outside the text"))
    };
    TextSpan::new(offset(start), offset(end))
}

fn place(text: &str, span: TextSpan) -> String {
    let text = SqlText::new(text);
    let start = text.line_column(span.start);
    let end = text.line_column(span.end);
    format!(
        "{}:{}-{}:{}",
        start.line, start.column, end.line, end.column
    )
}

/// The compiled form of a fixture model built by hand: `ref` and `source` become the
/// table name, any other tag disappears.
fn compile_by_hand(template: &str) -> String {
    let mut compiled = String::new();
    let mut at = 0;
    for tag in scan_jinja(template).tags {
        compiled.push_str(&template[at..tag.span.start]);
        let named = tag
            .calls
            .iter()
            .find(|call| call.name == "ref" || call.name == "source")
            .and_then(|call| call.arguments.last());
        if let Some(CallArgument::Text { value, .. }) = named {
            compiled.push_str(value);
        }
        at = tag.span.end;
    }
    compiled.push_str(&template[at..]);
    compiled
}

/// Every `.sql` file under `fixtures/`, with its path relative to it.
fn fixture_sql_files() -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut pending = vec![fixtures()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "sql") {
                let relative = path.strip_prefix(fixtures()).unwrap();
                let text = std::fs::read_to_string(&path).unwrap();
                found.push((relative.display().to_string(), text));
            }
        }
    }
    found.sort();
    found
}
