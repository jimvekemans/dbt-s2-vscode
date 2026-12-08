//! A scratch file: SQL that is not a model, where only `{{ ref('x') }}` and
//! `{{ source('a', 'b') }}` stand for something. They become relation names.

use crate::check::{check_jinja, suggest_name};
use crate::scan::scan_jinja;
use crate::{
    CallArgument, CalledName, Closing, JinjaProblem, JinjaTag, Severity, TagKind,
    TextFix, TextSpan,
};

/// Stands in for any other expression tag; a name, so it reads as SQL almost anywhere.
pub const JINJA_PLACEHOLDER: &str = "s2_jinja_value";

const ONLY_REF_AND_SOURCE: &str = "In a scratch file only `ref` and `source` are filled in; this tag is read as a placeholder.";

fn describe_placeholders(more: usize) -> String {
    match more {
        0 => ONLY_REF_AND_SOURCE.to_string(),
        more => format!(
            "In a scratch file only `ref` and `source` are filled in; this tag and {more} more are read as placeholders."
        ),
    }
}

/// Tags that render to nothing in dbt: they stand for nothing here either.
const RENDER_NOTHING: [&str; 2] = ["set", "do"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchModel {
    pub name: String,
    /// As SQL, e.g. `` `analytics`.`hub_customer` ``.
    pub relation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchSource {
    pub source: String,
    pub table: String,
    pub relation: String,
}

/// What `ref` and `source` can name in this project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectNames {
    pub models: Vec<ScratchModel>,
    pub sources: Vec<ScratchSource>,
}

/// What a filled-in `ref` or `source` named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilledCall {
    Ref { model: String },
    Source { source: String, table: String },
}

/// A relation name in the SQL that a `ref` or `source` became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilledName {
    pub sql: TextSpan,
    pub call: FilledCall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlReadiness {
    Ready,
    /// A tag is not closed: the SQL is not checked until it is.
    WaitsForJinja,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    Copied,
    /// From one tag: any position inside stands for the whole tag.
    Produced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Piece {
    sql: TextSpan,
    original: TextSpan,
    kind: PieceKind,
}

/// Positions between the scratch file and the SQL made from it, both ways.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PositionMap {
    pieces: Vec<Piece>,
}

impl PositionMap {
    fn add(&mut self, sql: TextSpan, original: TextSpan, kind: PieceKind) {
        if !(sql.is_empty() && original.is_empty()) {
            self.pieces.push(Piece {
                sql,
                original,
                kind,
            });
        }
    }

    /// Where a span starting at `offset` starts on the other side.
    fn map_start(&self, offset: usize, from: Side, to: Side) -> usize {
        let found = self
            .pieces
            .iter()
            .find(|piece| from(piece).start <= offset && offset < from(piece).end);
        match found {
            Some(piece) if piece.kind == PieceKind::Copied => {
                to(piece).start + (offset - from(piece).start)
            }
            Some(piece) => to(piece).start,
            None => self.pieces.last().map_or(offset, |piece| to(piece).end),
        }
    }

    /// Where a span ending at `offset` ends on the other side.
    fn map_end(&self, offset: usize, from: Side, to: Side) -> usize {
        let found = self
            .pieces
            .iter()
            .find(|piece| from(piece).start < offset && offset <= from(piece).end);
        match found {
            Some(piece) if piece.kind == PieceKind::Copied => {
                to(piece).start + (offset - from(piece).start)
            }
            Some(piece) => to(piece).end,
            None => self.pieces.first().map_or(offset, |piece| to(piece).start),
        }
    }

    fn map_span(&self, span: TextSpan, from: Side, to: Side) -> TextSpan {
        let start = self.map_start(span.start, from, to);
        let end = match span.is_empty() {
            true => start,
            false => self.map_end(span.end, from, to),
        };
        TextSpan::new(start, end.max(start))
    }

    /// A span of the SQL in the scratch file; inside a filled-in name, the whole tag.
    pub fn locate_in_original(&self, sql: TextSpan) -> TextSpan {
        self.map_span(sql, |piece| piece.sql, |piece| piece.original)
    }

    /// A span of the scratch file in the SQL; inside a tag, what the tag became.
    pub fn locate_in_sql(&self, original: TextSpan) -> TextSpan {
        self.map_span(original, |piece| piece.original, |piece| piece.sql)
    }

    /// Spans of the SQL that tags produced.
    pub fn produced_spans(&self) -> Vec<TextSpan> {
        self.pieces
            .iter()
            .filter(|piece| piece.kind == PieceKind::Produced)
            .map(|piece| piece.sql)
            .collect()
    }
}

type Side = fn(&Piece) -> TextSpan;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchText {
    pub sql: String,
    pub map: PositionMap,
    /// Positions in the scratch file.
    pub problems: Vec<JinjaProblem>,
    pub readiness: SqlReadiness,
    /// Spans of the SQL that stand for a tag whose text is not known.
    pub placeholders: Vec<TextSpan>,
    pub filled: Vec<FilledName>,
}

/// `ref` and `source` become the relation names the project gives; comments become
/// spaces; any other tag a placeholder and one hint.
pub fn prepare_scratch_text(text: &str, names: &ProjectNames) -> ScratchText {
    let scan = scan_jinja(text);
    let mut problems = check_jinja(&scan);
    let readiness = match scan.tags.iter().any(|tag| tag.closing == Closing::Unclosed) {
        true => SqlReadiness::WaitsForJinja,
        false => SqlReadiness::Ready,
    };
    let mut sql = String::with_capacity(text.len());
    let mut map = PositionMap::default();
    let mut copied_to = 0;
    let mut placeholders = Vec::new();
    let mut filled = Vec::new();
    let mut placeholder_tags: Vec<TextSpan> = Vec::new();
    for (position, tag) in scan.tags.iter().enumerate() {
        if tag.span.start < copied_to {
            continue;
        }
        let before = TextSpan::new(copied_to, tag.span.start);
        map.add(
            TextSpan::new(sql.len(), sql.len() + before.len()),
            before,
            PieceKind::Copied,
        );
        sql.push_str(&text[before.start..before.end]);
        let whole = find_set_block_end(&scan.tags[position..])
            .map_or(tag.span, |end| TextSpan::new(tag.span.start, end));
        let (produced, problem, call) = match whole == tag.span {
            true => fill_in_tag(text, tag, names),
            false => (
                " ".repeat(text[whole.start..whole.end].chars().count()),
                None,
                None,
            ),
        };
        let sql_span = TextSpan::new(sql.len(), sql.len() + produced.len());
        filled.extend(call.map(|call| FilledName {
            sql: sql_span,
            call,
        }));
        match problem {
            Some(problem) if problem.message == ONLY_REF_AND_SOURCE => {
                placeholders.push(sql_span);
                placeholder_tags.push(problem.at);
            }
            problem => problems.extend(problem),
        }
        sql.push_str(&produced);
        map.add(sql_span, whole, PieceKind::Produced);
        copied_to = whole.end;
    }
    if let Some(first) = placeholder_tags.first() {
        problems.push(JinjaProblem {
            severity: Severity::Hint,
            message: describe_placeholders(placeholder_tags.len() - 1),
            at: *first,
            fix: None,
        });
    }
    let rest = TextSpan::new(copied_to, text.len());
    map.add(
        TextSpan::new(sql.len(), sql.len() + rest.len()),
        rest,
        PieceKind::Copied,
    );
    sql.push_str(&text[rest.start..]);
    problems.sort_by_key(|problem| problem.at.start);
    ScratchText {
        sql,
        map,
        problems,
        readiness,
        placeholders,
        filled,
    }
}

/// The end of a block `{% set x %}…{% endset %}` that `tags` starts with.
fn find_set_block_end(tags: &[JinjaTag]) -> Option<usize> {
    let first = tags.first()?;
    let opens_set = first.block_word.as_deref() == Some("set")
        && first.block_role == crate::BlockRole::Opens;
    if !opens_set {
        return None;
    }
    tags.iter()
        .skip(1)
        .find(|tag| tag.block_word.as_deref() == Some("endset"))
        .map(|tag| tag.span.end)
}

/// The text a tag becomes, what to say about it, and the call it filled in.
type Filled = (String, Option<JinjaProblem>, Option<FilledCall>);

fn fill_in_tag(text: &str, tag: &JinjaTag, names: &ProjectNames) -> Filled {
    let spaces = || " ".repeat(text[tag.span.start..tag.span.end].chars().count());
    if tag.kind == TagKind::Comment || tag.closing == Closing::Unclosed {
        return (spaces(), None, None);
    }
    let hint = JinjaProblem {
        severity: Severity::Hint,
        message: ONLY_REF_AND_SOURCE.to_string(),
        at: tag.span,
        fix: None,
    };
    if tag.kind == TagKind::Statement {
        let renders_nothing = tag
            .block_word
            .as_deref()
            .is_some_and(|word| RENDER_NOTHING.contains(&word));
        return match renders_nothing {
            true => (spaces(), None, None),
            false => (spaces(), Some(hint), None),
        };
    }
    let inner = text[tag.inner.start..tag.inner.end].trim();
    let whole_call =
        |call: &&CalledName| text[call.call.start..call.call.end] == *inner;
    match tag.calls.iter().find(whole_call) {
        Some(call) if call.name == "ref" => fill_in_ref(call, names),
        Some(call) if call.name == "source" => fill_in_source(text, call, names),
        Some(call) if call.name == "config" => (spaces(), None, None),
        _ => (JINJA_PLACEHOLDER.to_string(), Some(hint), None),
    }
}

fn text_arguments(call: &CalledName) -> Vec<(&str, TextSpan)> {
    call.arguments
        .iter()
        .filter_map(|argument| match argument {
            CallArgument::Text { value, at } => Some((value.as_str(), *at)),
            CallArgument::Other { .. } => None,
        })
        .collect()
}

fn fill_in_ref(call: &CalledName, names: &ProjectNames) -> Filled {
    let arguments = text_arguments(call);
    let Some(&(name, at)) = arguments.last() else {
        return (JINJA_PLACEHOLDER.to_string(), None, None);
    };
    let found = names
        .models
        .iter()
        .find(|model| model.name == name)
        .or_else(|| {
            names
                .models
                .iter()
                .find(|model| model.name.eq_ignore_ascii_case(name))
        });
    if let Some(model) = found {
        let call = FilledCall::Ref {
            model: model.name.clone(),
        };
        return (model.relation.clone(), None, Some(call));
    }
    let known: Vec<String> = names
        .models
        .iter()
        .map(|model| model.name.clone())
        .collect();
    let (message, fix) = match suggest_name(name, &known) {
        Some(near) => (
            format!("There is no model `{name}`. Did you mean `{near}`?"),
            Some(TextFix {
                title: format!("Change to `{near}`"),
                replace: at,
                with: near.to_string(),
            }),
        ),
        None => (format!("There is no model `{name}`."), None),
    };
    let problem = JinjaProblem {
        severity: Severity::Error,
        message,
        at,
        fix,
    };
    (name.to_string(), Some(problem), None)
}

fn fill_in_source(text: &str, call: &CalledName, names: &ProjectNames) -> Filled {
    let arguments = text_arguments(call);
    let [(source, source_at), (table, table_at)] = arguments.as_slice() else {
        return (JINJA_PLACEHOLDER.to_string(), None, None);
    };
    let found = names.sources.iter().find(|known| {
        known.source.eq_ignore_ascii_case(source)
            && known.table.eq_ignore_ascii_case(table)
    });
    if let Some(known) = found {
        let call = FilledCall::Source {
            source: known.source.clone(),
            table: known.table.clone(),
        };
        return (known.relation.clone(), None, Some(call));
    }
    let written = format!("{source}.{table}");
    let known: Vec<String> = names
        .sources
        .iter()
        .map(|known| format!("{}.{}", known.source, known.table))
        .collect();
    let source_is_known = names
        .sources
        .iter()
        .any(|known| known.source.eq_ignore_ascii_case(source));
    let at = match source_is_known {
        true => *table_at,
        false => TextSpan::new(source_at.start, table_at.end),
    };
    let (message, fix) = match suggest_name(&written, &known) {
        Some(near) => {
            let near_known =
                &names.sources[known.iter().position(|name| name == near).unwrap_or(0)];
            let between = &text[source_at.end..table_at.start];
            let with = match source_is_known {
                true => near_known.table.clone(),
                false => format!("{}{between}{}", near_known.source, near_known.table),
            };
            (
                format!("There is no source table `{written}`. Did you mean `{near}`?"),
                Some(TextFix {
                    title: format!("Change to `{near}`"),
                    replace: at,
                    with,
                }),
            )
        }
        None => (format!("There is no source table `{written}`."), None),
    };
    let problem = JinjaProblem {
        severity: Severity::Error,
        message,
        at,
        fix,
    };
    (table.to_string(), Some(problem), None)
}
