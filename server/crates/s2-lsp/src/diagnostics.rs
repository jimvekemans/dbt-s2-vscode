//! Problems per file: errors the engine reported while loading, engine (Jinja) errors,
//! SQL syntax errors mapped back to the template, and columns that cannot be found.

use std::collections::BTreeMap;
use std::path::Path;

use lsp_types::{
    Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location,
    NumberOrString, Position, Range,
};
use s2_diagnose::{
    Problem, Severity, TextKind, World, gather_forms_written_by_jinja, gather_problems,
};
use s2_draft::{JinjaProblem, check_jinja, describe_unknown_macro, scan_jinja};
use s2_project::{LoadProblem, NodeId};
use s2_sourcemap::{TemplateLocation, TextSpan};
use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{
    LineColumn, SqlText, describe_unclosed_parenthesis, parse_statements_tolerantly,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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
        let diagnostic = prepare_turned_off_diagnostic(no_lineage.message);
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
    diagnostics.extend(gather_sql_problems(analysis, file, node));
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

/// The hint on a model that is turned off, over its first line.
pub fn prepare_turned_off_diagnostic(message: String) -> Diagnostic {
    let whole_first_line = TextRange {
        start: Default::default(),
        end: TextPosition {
            line: 1,
            character: 0,
        },
    };
    prepare_diagnostic(
        whole_first_line,
        DiagnosticSeverity::HINT,
        message,
        "turned-off",
    )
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
            let names = analysis.macro_names();
            let own = describe_jinja_problem(
                file.template.as_str(),
                Some(&problem.message),
                &names,
            );
            if let Some(own) = own {
                return prepare_jinja_problem_diagnostic(&file.template, &own);
            }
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

/// A Jinja problem of a template in dbt S2's words when it has them: the first tag
/// that is not complete, else a call of a macro that does not exist.
pub fn describe_jinja_problem(
    template: &str,
    engine_message: Option<&str>,
    macro_names: &[String],
) -> Option<JinjaProblem> {
    let scan = scan_jinja(template);
    if let Some(first) = check_jinja(&scan).into_iter().next() {
        return Some(first);
    }
    let name = find_unknown_macro(engine_message?)?;
    let call = scan
        .tags
        .iter()
        .flat_map(|tag| &tag.calls)
        .find(|call| call.name == name)?;
    Some(describe_unknown_macro(call, macro_names))
}

/// `nope` of the engine's "Jinja macro or function `nope` is unknown".
fn find_unknown_macro(message: &str) -> Option<&str> {
    let rest = message.split_once("macro or function `")?.1;
    let (name, rest) = rest.split_once('`')?;
    rest.trim_start().starts_with("is unknown").then_some(name)
}

pub fn prepare_jinja_problem_diagnostic(
    template: &SqlText,
    problem: &JinjaProblem,
) -> Diagnostic {
    let severity = match problem.severity {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Hint => DiagnosticSeverity::HINT,
    };
    let range = range_of(template, problem.at);
    let mut diagnostic =
        prepare_diagnostic(range, severity, problem.message.clone(), "jinja");
    let fixes: Vec<FixData> = problem
        .fix
        .iter()
        .map(|fix| FixData {
            title: fix.title.clone(),
            range: range_of(template, fix.replace),
            new_text: fix.with.clone(),
        })
        .collect();
    diagnostic.data = prepare_fix_data(&fixes);
    diagnostic
}

/// The engine's message without its location line and boilerplate prefix, and the
/// first location `(in path:line:column)` it names: the template that was rendered.
/// Places further in, the macros the error passed through, stay in the text.
pub fn split_engine_message(message: &str) -> (String, Option<(String, LineColumn)>) {
    let mut rest = message.trim_end();
    let mut places = Vec::new();
    while rest.ends_with(')') {
        let Some(start) = rest.rfind("(in ") else {
            break;
        };
        let inside = &rest[start + 4..rest.len() - 1];
        let mut parts = inside.rsplitn(3, ':');
        let (Some(column), Some(line), Some(path)) =
            (parts.next(), parts.next(), parts.next())
        else {
            break;
        };
        let (Ok(column), Ok(line)) = (column.trim().parse(), line.trim().parse())
        else {
            break;
        };
        places.push((path.trim().to_string(), LineColumn { line, column }));
        rest = rest[..start].trim_end();
    }
    places.reverse();
    let text = rest.trim();
    let text = text
        .strip_prefix("Failed to render SQL")
        .unwrap_or(text)
        .trim();
    let mut places = places.into_iter();
    let first = places.next();
    let text = places.fold(text.to_string(), |text, (path, at)| {
        format!("{text} (in {path}:{}:{})", at.line, at.column)
    });
    (standardize_wording(&text), first)
}

fn range_at_word(template: &SqlText, at: LineColumn) -> TextRange {
    let Some(start) = template.byte_offset(at) else {
        return TextRange::default();
    };
    let rest = &template.as_str()[start..];
    let word = match rest.find(|c: char| !(c.is_alphanumeric() || c == '_')) {
        Some(0) => rest.chars().next().map_or(1, char::len_utf8),
        Some(length) => length,
        None => rest.len(),
    };
    range_of(template, TextSpan::new(start, start + word.max(1)))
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

/// The SQL problems of every render, found in the compiled SQL and shown in the
/// template: at the text the person wrote, else on the Jinja call that wrote it.
fn gather_sql_problems(
    analysis: &Analysis,
    file: &FileIndex,
    node: &NodeId,
) -> Vec<Diagnostic> {
    let Some(project_node) = analysis.find_project_node(node) else {
        return Vec::new();
    };
    let mut diagnostics = Vec::new();
    for render in &file.renders {
        let statements = parse_statements_tolerantly(render.compiled.as_str());
        let produced = render.produced_spans();
        let world = World {
            schemas: &analysis.project.catalog,
            default_database: analysis.project.snapshot.default_database.clone(),
            kind: TextKind::Model {
                relation: project_node.relation.clone(),
            },
            models: analysis.known_models(),
            sources: analysis.known_sources(),
            produced_by_jinja: &produced,
        };
        let hidden = render.gather_hidden(&file.template);
        let mut problems = gather_problems(&render.compiled, &statements, &world);
        problems.extend(gather_forms_written_by_jinja(
            &statements,
            &render.compiled,
            &world,
        ));
        for problem in problems {
            diagnostics.push(locate_problem(analysis, file, render, &hidden, problem));
        }
    }
    diagnostics
}

/// A problem of the compiled SQL in the template; its fixes only where the text they
/// replace is the person's own.
fn locate_problem(
    analysis: &Analysis,
    file: &FileIndex,
    render: &RenderIndex,
    hidden: &[(TextSpan, String)],
    problem: Problem,
) -> Diagnostic {
    let mut told = Vec::new();
    let mut hide = |text: &str, near: TextSpan| {
        hide_quoted_words(text, near, render.compiled.as_str(), hidden, &mut told)
    };
    let exact = |at: TextSpan| match render.template_location(at) {
        TemplateLocation::Exact(span) => Some(span),
        _ => None,
    };
    let message = restate_unclosed_parenthesis(&problem, file, &exact);
    let message = hide(&message, problem.at);
    let related_messages: Vec<String> = problem
        .related
        .iter()
        .map(|related| hide(&related.message, related.at))
        .collect();
    let fix_titles: Vec<String> = problem
        .fixes
        .iter()
        .map(|fix| hide(&fix.title, fix.replace))
        .collect();
    let told = told;
    let mut diagnostic = match render.template_location(problem.at) {
        TemplateLocation::Exact(span) => prepare_problem_diagnostic(
            range_of(&file.template, span),
            &problem,
            message,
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
                .map_or(problem.at.start, |rendered| rendered.start);
            let before = render.compiled.slice(TextSpan::new(0, rendered_from));
            let hint = describe_misplaced_chunk_macro(call_text, before);
            let message = match told.iter().any(|written| written == call_text) {
                true => format!("{message}{hint}"),
                false => {
                    format!(
                        "{message} (in the SQL that `{call_text}` renders to){hint}"
                    )
                }
            };
            let mut diagnostic = prepare_problem_diagnostic(
                range_of(&file.template, call),
                &problem,
                message,
            );
            diagnostic.data = None;
            return diagnostic;
        }
        TemplateLocation::Injected => {
            let message = format!("{message} (in SQL dbt added to this model)");
            let mut diagnostic =
                prepare_problem_diagnostic(TextRange::default(), &problem, message);
            diagnostic.data = None;
            return diagnostic;
        }
    };
    let uri = analysis.file_uri(&file.path);
    let related: Vec<DiagnosticRelatedInformation> = problem
        .related
        .iter()
        .zip(related_messages)
        .filter_map(|(related, message)| {
            let span = exact(related.at)?;
            Some(DiagnosticRelatedInformation {
                location: Location {
                    uri: uri.parse().ok()?,
                    range: to_lsp_range(range_of(&file.template, span)),
                },
                message,
            })
        })
        .collect();
    diagnostic.related_information = (!related.is_empty()).then_some(related);
    let fixes: Vec<FixData> = problem
        .fixes
        .iter()
        .zip(fix_titles)
        .filter_map(|(fix, title)| {
            Some(FixData {
                title,
                range: range_of(&file.template, exact(fix.replace)?),
                new_text: fix.with.clone(),
            })
        })
        .collect();
    diagnostic.data = prepare_fix_data(&fixes);
    diagnostic
}

/// `text` with each word of the compiled SQL that it quotes in backticks and that Jinja
/// wrote from the environment (`hidden`: where, and the tags that wrote it) said as the
/// value that those tags render to. The word is the one in the compiled SQL nearest to
/// `near`; `told` gets the tags named.
fn hide_quoted_words(
    text: &str,
    near: TextSpan,
    compiled: &str,
    hidden: &[(TextSpan, String)],
    told: &mut Vec<String>,
) -> String {
    if hidden.is_empty() {
        return text.to_string();
    }
    let distance = |span: TextSpan| {
        near.start
            .saturating_sub(span.end)
            .max(span.start.saturating_sub(near.end))
    };
    let mut shown = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        let Some(length) = rest[open + 1..].find('`') else {
            break;
        };
        let word = &rest[open + 1..open + 1 + length];
        let found = compiled
            .match_indices(word)
            .filter(|_| !word.is_empty())
            .map(|(at, found)| TextSpan::new(at, at + found.len()))
            .filter(|span| is_whole_word(compiled, *span))
            .min_by_key(|span| distance(*span))
            .and_then(|span| {
                hidden
                    .iter()
                    .find(|(place, _)| place.start < span.end && span.start < place.end)
            });
        shown.push_str(&rest[..open]);
        match found {
            Some((_, written)) => {
                let written = name_the_tag(written);
                let start = shown.is_empty();
                let value = format!("the value that `{written}` renders to");
                shown.push_str(&match start {
                    true => capitalize(&value),
                    false => value,
                });
                told.push(written);
            }
            None => shown.push_str(&rest[open..open + length + 2]),
        }
        rest = &rest[open + length + 2..];
    }
    shown.push_str(rest);
    shown
}

/// Whether `span` of `text` is not a part of a longer word: `like` is no part of `ilike`.
fn is_whole_word(text: &str, span: TextSpan) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let word = &text[span.start..span.end];
    let joined_before = word.starts_with(is_word)
        && text[..span.start].chars().next_back().is_some_and(is_word);
    let joined_after =
        word.ends_with(is_word) && text[span.end..].chars().next().is_some_and(is_word);
    !(joined_before || joined_after)
}

/// What a tag of the template says, without its braces; `…` when it is not known or more
/// than one wrote the text.
fn name_the_tag(written: &str) -> String {
    let single = written.matches("{{").count() == 1;
    let call = written
        .trim_start_matches("{{")
        .trim_end_matches("}}")
        .trim_matches(['-', ' ']);
    match single && !call.is_empty() {
        true => call.to_string(),
        false => "…".to_string(),
    }
}

fn capitalize(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// A problem found in the text itself, at its place there, with its fixes.
pub fn prepare_text_diagnostic(
    template: &SqlText,
    uri: &str,
    problem: &Problem,
) -> Diagnostic {
    let mut diagnostic = prepare_problem_diagnostic(
        range_of(template, problem.at),
        problem,
        problem.message.clone(),
    );
    let related: Vec<DiagnosticRelatedInformation> = problem
        .related
        .iter()
        .filter_map(|related| {
            Some(DiagnosticRelatedInformation {
                location: Location {
                    uri: uri.parse().ok()?,
                    range: to_lsp_range(range_of(template, related.at)),
                },
                message: related.message.clone(),
            })
        })
        .collect();
    diagnostic.related_information = (!related.is_empty()).then_some(related);
    let fixes: Vec<FixData> = problem
        .fixes
        .iter()
        .map(|fix| FixData {
            title: fix.title.clone(),
            range: range_of(template, fix.replace),
            new_text: fix.with.clone(),
        })
        .collect();
    diagnostic.data = prepare_fix_data(&fixes);
    diagnostic
}

/// The line inside the message is the template's, not the compiled SQL's.
fn restate_unclosed_parenthesis(
    problem: &Problem,
    file: &FileIndex,
    exact: &dyn Fn(TextSpan) -> Option<TextSpan>,
) -> String {
    let message = &problem.message;
    let unclosed =
        message.starts_with("Expected `)` ") && message.ends_with("is not closed.");
    let opening = problem
        .related
        .first()
        .and_then(|related| exact(related.at));
    let (true, Some(opening)) = (unclosed, opening) else {
        return message.clone();
    };
    let line = file.template.line_column(opening.start).line;
    let stop = message
        .strip_prefix("Expected `)` before `")
        .and_then(|rest| rest.split_once('`'))
        .map(|(word, _)| word);
    describe_unclosed_parenthesis(stop, line)
}

fn prepare_problem_diagnostic(
    range: TextRange,
    problem: &Problem,
    message: String,
) -> Diagnostic {
    let severity = match problem.severity {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Hint => DiagnosticSeverity::HINT,
    };
    prepare_diagnostic(range, severity, message, problem.code.id())
}

/// A fix offered for a diagnostic, kept in its `data`: an edit of the template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixData {
    pub title: String,
    pub range: TextRange,
    pub new_text: String,
}

fn prepare_fix_data(fixes: &[FixData]) -> Option<Value> {
    (!fixes.is_empty()).then(|| json!({ "fixes": fixes }))
}

pub fn read_fix_data(diagnostic: &Diagnostic) -> Vec<FixData> {
    diagnostic
        .data
        .as_ref()
        .and_then(|data| serde_json::from_value(data["fixes"].clone()).ok())
        .unwrap_or_default()
}

/// The diagnostic with its fixes kept, moved by `move_range`; those that cannot be
/// moved are left out.
pub fn move_fix_data(
    diagnostic: &mut Diagnostic,
    move_range: &dyn Fn(TextRange) -> Option<TextRange>,
) {
    let fixes: Vec<FixData> = read_fix_data(diagnostic)
        .into_iter()
        .filter_map(|fix| {
            Some(FixData {
                range: move_range(fix.range)?,
                ..fix
            })
        })
        .collect();
    if diagnostic.data.is_some() {
        diagnostic.data = prepare_fix_data(&fixes);
    }
}

fn to_lsp_range(range: TextRange) -> Range {
    Range {
        start: Position::new(range.start.line, range.start.character),
        end: Position::new(range.end.line, range.end.character),
    }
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
    fn a_problem_on_a_character_that_is_no_word_covers_the_whole_character() {
        for (character, units) in [("€", 1), ("😀", 2), ("(", 1)] {
            let template = SqlText::new(&format!("select {character}x from t"));
            let range = range_at_word(&template, LineColumn { line: 1, column: 8 });
            assert_eq!(
                (range.start.character, range.end.character),
                (7, 7 + units),
                "{character}"
            );
        }
        let word = SqlText::new("select café_1 from t");
        let range = range_at_word(&word, LineColumn { line: 1, column: 8 });
        assert_eq!((range.start.character, range.end.character), (7, 13));
    }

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
    fn engine_message_names_the_template_and_keeps_the_macros_it_passed_through() {
        let message = "Failed to render SQL invalid operation: it raised\n\
                       (in models/bk/a.sql:1:16)\n(in macros/raises.sql:4:19)";
        let (text, location) = split_engine_message(message);
        assert_eq!(
            text,
            "invalid operation: it raised (in macros/raises.sql:4:19)"
        );
        let (path, at) = location.unwrap();
        assert_eq!(path, "models/bk/a.sql");
        assert_eq!((at.line, at.column), (1, 16));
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
}
