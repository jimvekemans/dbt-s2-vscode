//! Problems per file: errors the engine reported while loading, engine (Jinja) errors,
//! SQL syntax errors mapped back to the template, and columns that cannot be found.

use std::collections::BTreeMap;
use std::path::Path;

use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range};
use s2_catalog::{Completeness, SchemaLookup};
use s2_lineage::{IssueKind, QueryLineage};
use s2_project::{LoadProblem, NodeId};
use s2_sourcemap::{TemplateLocation, TextSpan};
use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{LineColumn, SqlText, locate_span, parse_statements};

use crate::analysis::{Analysis, FileIndex, RenderIndex, range_of};
use crate::describe::standardize_wording;
use crate::no_lineage::find_no_lineage;
use crate::paths::uri_from_path;
use crate::protocol::{TextPosition, TextRange};

const SOURCE: &str = "dbt S2";

/// By file URI; every model file appears, with an empty list when it has no problem.
pub fn gather_diagnostics(analysis: &Analysis) -> BTreeMap<String, Vec<Diagnostic>> {
    let mut by_file = BTreeMap::new();
    for (path, node) in analysis.model_files() {
        let Some(file) = analysis.file_index(node) else {
            continue;
        };
        let diagnostics = gather_file_diagnostics(analysis, file, path, node);
        by_file.insert(analysis.file_uri(path), diagnostics);
    }
    for path in analysis.orphan_files() {
        let Some(no_lineage) = find_no_lineage(analysis, &analysis.root.join(path))
        else {
            continue;
        };
        let whole_first_line = TextRange {
            start: Default::default(),
            end: crate::protocol::TextPosition {
                line: 1,
                character: 0,
            },
        };
        let diagnostic = prepare_diagnostic(
            whole_first_line,
            DiagnosticSeverity::HINT,
            no_lineage.message,
            "turned-off",
        );
        by_file.insert(analysis.file_uri(path), vec![diagnostic]);
    }
    let load_problems = &analysis.project.snapshot.load_problems;
    for (uri, found) in gather_load_diagnostics(&analysis.root, load_problems) {
        let diagnostics: &mut Vec<Diagnostic> = by_file.entry(uri).or_default();
        // The engine's render error for the same spot only restates the load error.
        diagnostics.retain(|diagnostic| {
            !found
                .iter()
                .any(|load| load.range.start == diagnostic.range.start)
        });
        diagnostics.extend(found);
    }
    by_file
}

/// One model file's problems, the lint's aside: the engine's, SQL syntax errors and
/// columns that cannot be found.
fn gather_file_diagnostics(
    analysis: &Analysis,
    file: &FileIndex,
    path: &Path,
    node: &NodeId,
) -> Vec<Diagnostic> {
    let mut diagnostics = gather_engine_problems(analysis, file, path, node);
    diagnostics.extend(gather_syntax_errors(analysis, file, node));
    diagnostics.extend(gather_column_issues(analysis, file, node));
    let mut seen = Vec::new();
    diagnostics.retain(|diagnostic| {
        let key = (diagnostic.range, diagnostic.message.clone());
        let fresh = !seen.contains(&key);
        seen.push(key);
        fresh
    });
    diagnostics
}

/// As `gather_diagnostics` has them for a saved file, for the file of `analysis`'s
/// text on screen: its own problems, then the errors of the last load in that file.
pub fn gather_buffer_diagnostics(
    analysis: &Analysis,
    file: &FileIndex,
    node: &NodeId,
) -> Vec<Diagnostic> {
    let mut diagnostics = gather_file_diagnostics(analysis, file, &file.path, node);
    let found: Vec<Diagnostic> = analysis
        .project
        .snapshot
        .load_problems
        .iter()
        .filter(|problem| problem.file == file.path)
        .map(|problem| {
            let (message, _) = split_engine_message(&problem.message);
            let range = locate_load_problem(&file.template, problem);
            prepare_diagnostic(range, DiagnosticSeverity::ERROR, message, "load")
        })
        .collect();
    diagnostics.retain(|diagnostic| {
        !found
            .iter()
            .any(|load| load.range.start == diagnostic.range.start)
    });
    diagnostics.extend(found);
    diagnostics
}

/// The `jinja` error for text on screen the engine could not render: at the place
/// it gave in this file, else at `elsewhere`; a place in another file is named.
pub fn prepare_jinja_diagnostic(
    template: &SqlText,
    path: &Path,
    message: &str,
    at: Option<(&Path, LineColumn)>,
    elsewhere: TextRange,
) -> Diagnostic {
    let message = standardize_wording(message);
    let (range, message) = match at {
        Some((file, at)) if file == path => (range_at_word(template, at), message),
        Some((file, at)) => (
            elsewhere,
            format!(
                "{message} (in {}:{}:{})",
                file.display(),
                at.line,
                at.column
            ),
        ),
        None => (elsewhere, message),
    };
    prepare_diagnostic(range, DiagnosticSeverity::ERROR, message, "jinja")
}

/// By file URI: errors the engine reported while loading, where it located them.
pub fn gather_load_diagnostics(
    root: &Path,
    problems: &[LoadProblem],
) -> BTreeMap<String, Vec<Diagnostic>> {
    let mut by_file: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for problem in problems {
        let path = root.join(&problem.file);
        let text = SqlText::new(&std::fs::read_to_string(&path).unwrap_or_default());
        let (message, _) = split_engine_message(&problem.message);
        let range = locate_load_problem(&text, problem);
        let diagnostic =
            prepare_diagnostic(range, DiagnosticSeverity::ERROR, message, "load");
        by_file
            .entry(uri_from_path(&path))
            .or_default()
            .push(diagnostic);
    }
    by_file
}

fn locate_load_problem(text: &SqlText, problem: &LoadProblem) -> TextRange {
    let at = LineColumn {
        line: u64::from(problem.line),
        column: u64::from(problem.column.max(1)),
    };
    if text.byte_offset(at).is_some() {
        return range_at_word(text, at);
    }
    // No position, or one in a macro the error passed through. The engine gives none
    // for a template that ends inside an open block.
    let line = match problem.line == 0 && problem.message.contains("end of input") {
        true => find_last_line(text.as_str()),
        false => 0,
    };
    TextRange {
        start: TextPosition { line, character: 0 },
        end: TextPosition {
            line: line + 1,
            character: 0,
        },
    }
}

/// 0-based: the last line with text on it.
fn find_last_line(text: &str) -> u32 {
    let trimmed = text.trim_end();
    trimmed.matches('\n').count() as u32
}

fn gather_engine_problems(
    analysis: &Analysis,
    file: &FileIndex,
    path: &Path,
    node: &NodeId,
) -> Vec<Diagnostic> {
    analysis
        .render_problems(node)
        .into_iter()
        .map(|problem| {
            let (message, location) = split_engine_message(&problem.message);
            let here = location
                .as_ref()
                .filter(|(found_path, _)| Path::new(found_path) == path);
            let range = match here {
                Some((_, at)) => range_at_word(&file.template, *at),
                None => TextRange::default(),
            };
            let message = match (&location, here) {
                (Some((found_path, at)), None) => {
                    format!("{message} (in {found_path}:{}:{})", at.line, at.column)
                }
                _ => message,
            };
            prepare_diagnostic(range, DiagnosticSeverity::ERROR, message, "jinja")
        })
        .collect()
}

/// The engine's message without its location line and boilerplate prefix, and the
/// location `(in path:line:column)` it names.
pub fn split_engine_message(message: &str) -> (String, Option<(String, LineColumn)>) {
    let location = message.rfind("(in ").and_then(|start| {
        let inside = &message[start + 4..];
        let inside = &inside[..inside.find(')')?];
        let mut parts = inside.rsplitn(3, ':');
        let column = parts.next()?.trim().parse().ok()?;
        let line = parts.next()?.trim().parse().ok()?;
        let path = parts.next()?.trim().to_string();
        Some((start, path, LineColumn { line, column }))
    });
    let text = match &location {
        Some((start, ..)) => &message[..*start],
        None => message,
    };
    let text = text.trim();
    let text = text
        .strip_prefix("Failed to render SQL")
        .unwrap_or(text)
        .trim();
    (
        standardize_wording(text),
        location.map(|(_, path, at)| (path, at)),
    )
}

fn range_at_word(template: &SqlText, at: LineColumn) -> TextRange {
    let Some(start) = template.byte_offset(at) else {
        return TextRange::default();
    };
    let word = template.as_str()[start..]
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(template.as_str().len() - start);
    range_of(template, TextSpan::new(start, start + word.max(1)))
}

fn gather_syntax_errors(
    analysis: &Analysis,
    file: &FileIndex,
    node: &NodeId,
) -> Vec<Diagnostic> {
    let has_problems = analysis
        .find_lineage(node)
        .is_some_and(|lineage| !lineage.problems.is_empty());
    if !has_problems {
        return Vec::new();
    }
    let mut diagnostics = Vec::new();
    for render in &file.renders {
        let parsed = parse_statements(render.compiled.as_str());
        for problem in &parsed.problems {
            let offset = problem.error_offset.unwrap_or(problem.statement_span.start);
            let at =
                TextSpan::new(offset, (offset + 1).min(render.compiled.as_str().len()));
            let message = standardize_syntax_message(&problem.message);
            diagnostics.push(locate_compiled_problem(file, render, at, message));
        }
    }
    diagnostics
}

fn standardize_syntax_message(message: &str) -> String {
    let text = match message.find(" at Line: ") {
        Some(position) => &message[..position],
        None => message,
    };
    let text = text
        .trim_start_matches("sql parser error: ")
        .replace("Expected: ", "expected ");
    format!("SQL syntax error: {text}")
}

/// At the template text, or on the `{{ ... }}` call that produced it.
fn locate_compiled_problem(
    file: &FileIndex,
    render: &RenderIndex,
    at: TextSpan,
    message: String,
) -> Diagnostic {
    match render.template_location(at) {
        TemplateLocation::Exact(span) => prepare_diagnostic(
            range_of(&file.template, span),
            DiagnosticSeverity::ERROR,
            message,
            "sql",
        ),
        TemplateLocation::InsideMacroCall { call } => {
            let call_text = file.template.slice(call);
            let call_text = call_text
                .trim_start_matches("{{")
                .trim_end_matches("}}")
                .trim_matches(['-', ' ']);
            let rendered_from = render
                .compiled_spans(call)
                .first()
                .map_or(at.start, |rendered| rendered.start);
            let before = render.compiled.slice(TextSpan::new(0, rendered_from));
            let hint = describe_misplaced_chunk_macro(call_text, before);
            prepare_diagnostic(
                range_of(&file.template, call),
                DiagnosticSeverity::ERROR,
                format!("{message} (in the SQL that `{call_text}` renders to){hint}"),
                "sql",
            )
        }
        TemplateLocation::Injected => prepare_diagnostic(
            TextRange::default(),
            DiagnosticSeverity::ERROR,
            format!("{message} (in SQL dbt added to this model)"),
            "sql",
        ),
    }
}

const CHUNK_AND_HERE: &str = " This select already has a WHERE: use `chunk_and` here.";
const CHUNK_WHERE_HERE: &str = " This select has no WHERE yet: use `chunk_where` here.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WhereBefore {
    Written,
    Missing,
}

/// Whether the select that `before` ends in already has its WHERE.
fn find_where_before(before: &str) -> WhereBefore {
    let tokens = s2_sql::locate_tokens(before).unwrap_or_default();
    let mut closed = 0usize;
    for located in tokens.iter().rev() {
        match &located.token {
            Token::RParen => closed += 1,
            Token::LParen if closed == 0 => return WhereBefore::Missing,
            Token::LParen => closed -= 1,
            Token::Word(word) if closed == 0 => match word.keyword {
                Keyword::WHERE => return WhereBefore::Written,
                Keyword::SELECT => return WhereBefore::Missing,
                _ => {}
            },
            _ => {}
        }
    }
    WhereBefore::Missing
}

/// The other chunk macro, when a syntax error sits in the SQL of one that stands on
/// the wrong side of its select's WHERE. `before` is the compiled SQL up to the call.
fn describe_misplaced_chunk_macro(call_text: &str, before: &str) -> &'static str {
    let called = |name: &str| {
        call_text
            .strip_prefix(name)
            .is_some_and(|rest| rest.trim_start().starts_with('('))
    };
    match (
        called("chunk_where"),
        called("chunk_and"),
        find_where_before(before),
    ) {
        (true, _, WhereBefore::Written) => CHUNK_AND_HERE,
        (_, true, WhereBefore::Missing) => CHUNK_WHERE_HERE,
        _ => "",
    }
}

fn gather_column_issues(
    analysis: &Analysis,
    file: &FileIndex,
    node: &NodeId,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for render in &file.renders {
        let Some(lineage) = analysis.query_lineage(node, render.variant) else {
            continue;
        };
        let severity = match reads_only_known_relations(analysis, lineage) {
            true => DiagnosticSeverity::WARNING,
            false => DiagnosticSeverity::HINT,
        };
        for issue in &lineage.issues {
            let code = match issue.kind {
                IssueKind::UnknownColumn => "unknown-column",
                IssueKind::AmbiguousColumn => "ambiguous-column",
                _ => continue,
            };
            let Some(at) = locate_span(&render.compiled, issue.at) else {
                continue;
            };
            let message = standardize_wording(&issue.message);
            let mut diagnostic = locate_compiled_problem(file, render, at, message);
            diagnostic.severity = Some(severity);
            diagnostic.code = Some(NumberOrString::String(code.to_string()));
            diagnostics.push(diagnostic);
        }
    }
    diagnostics
}

/// Every relation the query reads has all its columns known.
fn reads_only_known_relations(analysis: &Analysis, lineage: &QueryLineage) -> bool {
    lineage.relations_read.iter().all(|read| {
        analysis
            .project
            .catalog
            .find_relation(&read.relation)
            .is_some_and(|(_, schema)| schema.completeness == Completeness::Closed)
    })
}

fn prepare_diagnostic(
    range: TextRange,
    severity: DiagnosticSeverity,
    message: String,
    code: &str,
) -> Diagnostic {
    Diagnostic {
        range: Range {
            start: Position::new(range.start.line, range.start.character),
            end: Position::new(range.end.line, range.end.character),
        },
        severity: Some(severity),
        code: Some(NumberOrString::String(code.to_string())),
        source: Some(SOURCE.to_string()),
        message,
        ..Diagnostic::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_message_loses_its_location_line_and_prefix() {
        let message = "Failed to render SQL unknown function: Jinja macro or function \
                       `nope` is unknown\n(in models/marts/a.sql:1:27)";
        let (text, location) = split_engine_message(message);
        assert_eq!(
            text,
            "unknown function: Jinja macro or function `nope` is unknown"
        );
        let (path, at) = location.unwrap();
        assert_eq!(path, "models/marts/a.sql");
        assert_eq!((at.line, at.column), (1, 27));
    }

    #[test]
    fn load_problem_without_a_position_at_end_of_input_is_on_the_last_line() {
        let text = SqlText::new("{% if true %}\nselect 1\n\n");
        let problem = LoadProblem {
            file: "models/a.sql".into(),
            line: 0,
            column: 0,
            message: "syntax error: unexpected end of input, expected endif"
                .to_string(),
        };
        let range = locate_load_problem(&text, &problem);
        assert_eq!((range.start.line, range.end.line), (1, 2));
    }

    #[test]
    fn misplaced_chunk_macro_hints_match_the_golden() {
        let golden = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/lint/goldens/messages.md"),
        )
        .unwrap();
        let section = golden
            .split("\n## chunk-macro-misplaced\n")
            .nth(1)
            .and_then(|rest| rest.split("\n## ").next())
            .unwrap();
        let blocks: Vec<&str> = section
            .split("```\n")
            .skip(1)
            .step_by(2)
            .map(|block| block.trim_end_matches('\n'))
            .collect();
        assert_eq!(blocks, [CHUNK_AND_HERE, CHUNK_WHERE_HERE]);
        let after_where = "select a from t where a is not null\n";
        let no_where = "select a from t\n";
        for (call, before, hint) in [
            ("chunk_where('k')", after_where, CHUNK_AND_HERE),
            ("chunk_where('k')", no_where, ""),
            ("chunk_and('k')", no_where, CHUNK_WHERE_HERE),
            ("chunk_and('k')", after_where, ""),
            ("import_chunked('a', 'k')", after_where, ""),
        ] {
            assert_eq!(describe_misplaced_chunk_macro(call, before), hint, "{call}");
        }
    }

    #[test]
    fn a_where_counts_only_in_the_select_the_call_stands_in() {
        for (before, expected) in [
            ("select a from t where a > 1 ", WhereBefore::Written),
            (
                "select a from (select b from u where b > 1) t ",
                WhereBefore::Missing,
            ),
            (
                "select a from t where a in (select b from u ",
                WhereBefore::Missing,
            ),
            (
                "with c as (select a from t where a > 1) select a from c ",
                WhereBefore::Missing,
            ),
            (
                "select a from t where a in (1, 2) and b = 'where' ",
                WhereBefore::Written,
            ),
            ("", WhereBefore::Missing),
        ] {
            assert_eq!(find_where_before(before), expected, "{before}");
        }
    }

    #[test]
    fn syntax_message_loses_the_compiled_position() {
        let message = "Expected: an expression, found: * at Line: 2, Column: 83";
        assert_eq!(
            standardize_syntax_message(message),
            "SQL syntax error: expected an expression, found: *"
        );
    }
}
