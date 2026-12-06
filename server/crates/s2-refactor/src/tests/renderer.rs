//! A renderer for the Jinja of `rename_vault`: `ref`, `source`, `this`,
//! `{% if is_incremental() %}`, comments, `chunk_where`, `chunk_and`,
//! `import_chunked` and `without_ghost_customer`, with the white-space control the
//! files use. It records spans the way the engine does: one pair per top-level
//! `{{ ... }}` or `{% if %}` block, and a literal run per line of template text.
//!
//! Where it does not write what the engine writes: it knows no other Jinja (a `for`,
//! a `set`, a variable, a filter is a render failure), it takes the macros of
//! `rename_vault` as code and not from their files, and `is_incremental()` is the
//! only condition.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use s2_project::{CompiledRender, NodeId, RenderVariant};
use s2_sourcemap::{RenderSpans, SourceMap, SpanPair, TextSpan};

use crate::{RenderFailure, RenderModel};

/// What a render of a model depends on besides its text.
#[derive(Debug, Clone)]
pub(crate) struct ModelFacts {
    pub name: String,
    pub chunks: Option<u32>,
    pub incremental: bool,
}

pub(crate) struct VaultRenderer {
    pub models: BTreeMap<NodeId, ModelFacts>,
    pub sources: BTreeMap<(String, String), String>,
    pub model_database: String,
    /// How many renders were asked for.
    pub renders: Cell<usize>,
    /// What the last renders read: models by name, sources as `(source, table)`.
    pub reads: RefCell<BTreeSet<Read>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Read {
    Model(String),
    Source(String, String),
}

impl RenderModel for VaultRenderer {
    fn render_model(
        &self,
        model: &NodeId,
        text: &str,
    ) -> Result<Vec<CompiledRender>, RenderFailure> {
        self.renders.set(self.renders.get() + 1);
        let facts = self.models.get(model).ok_or_else(|| RenderFailure {
            message: format!("no model {}", model.0),
        })?;
        let variants: &[(RenderVariant, bool)] = match facts.incremental {
            true => &[(RenderVariant::Normal, true), (RenderVariant::FullRefresh, false)],
            false => &[(RenderVariant::Normal, false)],
        };
        let mut renders = Vec::new();
        for (variant, incremental) in variants {
            let (compiled, spans) = self.render_text(facts, text, *incremental)?;
            let source_map = SourceMap::from_render_spans(&spans, text, &compiled);
            renders.push(CompiledRender {
                variant: *variant,
                sql: compiled,
                compiled_path: None,
                source_map: Some(source_map),
            });
        }
        Ok(renders)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Expression,
    Statement,
    Comment,
}

#[derive(Debug, Clone)]
struct Tag {
    kind: TagKind,
    span: TextSpan,
    inner: TextSpan,
    trim_before: bool,
    trim_after: bool,
}

#[derive(Debug, Clone)]
enum Piece {
    Text(TextSpan),
    Tag(Tag),
}

#[derive(Default)]
struct Output {
    text: String,
    calls: Vec<SpanPair>,
    runs: Vec<SpanPair>,
}

fn fail<T>(message: impl Into<String>) -> Result<T, RenderFailure> {
    Err(RenderFailure {
        message: message.into(),
    })
}

impl VaultRenderer {
    /// The compiled SQL of one variant and the spans recorded for it.
    pub fn render_text(
        &self,
        facts: &ModelFacts,
        template: &str,
        incremental: bool,
    ) -> Result<(String, RenderSpans), RenderFailure> {
        let body = template.strip_suffix('\n').unwrap_or(template);
        let pieces = split_pieces(body)?;
        let mut out = Output::default();
        self.render_pieces(facts, body, &pieces, incremental, &mut out, true)?;
        if !out.text.ends_with('\n') {
            out.text.push('\n');
        }
        let spans = RenderSpans {
            macro_calls: out.calls,
            literal_runs: out.runs,
        };
        Ok((out.text, spans))
    }

    fn render_pieces(
        &self,
        facts: &ModelFacts,
        template: &str,
        pieces: &[Piece],
        incremental: bool,
        out: &mut Output,
        top: bool,
    ) -> Result<(), RenderFailure> {
        let mut index = 0;
        while index < pieces.len() {
            match &pieces[index] {
                Piece::Text(span) => {
                    let text = &template[span.start..span.end];
                    let mut line_start = span.start;
                    for line in text.split_inclusive('\n') {
                        let start = out.text.len();
                        out.text.push_str(line);
                        out.runs.push(SpanPair {
                            template: TextSpan::new(line_start, line_start + line.len()),
                            rendered: TextSpan::new(start, out.text.len()),
                        });
                        line_start += line.len();
                    }
                    index += 1;
                }
                Piece::Tag(tag) if tag.kind == TagKind::Comment => index += 1,
                Piece::Tag(tag) if tag.kind == TagKind::Expression => {
                    let written = &template[tag.inner.start..tag.inner.end];
                    let start = out.text.len();
                    let value = self.evaluate(facts, written.trim())?;
                    out.text.push_str(&value);
                    if top {
                        out.calls.push(SpanPair {
                            template: tag.span,
                            rendered: TextSpan::new(start, out.text.len()),
                        });
                    }
                    index += 1;
                }
                Piece::Tag(tag) => {
                    let statement = template[tag.inner.start..tag.inner.end].trim();
                    let Some(condition) = statement.strip_prefix("if ") else {
                        return fail(format!("the renderer has no {statement}"));
                    };
                    let end = find_endif(template, pieces, index)?;
                    let Piece::Tag(closing) = &pieces[end] else {
                        return fail("endif is a tag");
                    };
                    let start = out.text.len();
                    if self.evaluate_condition(condition.trim(), incremental)? {
                        let body = &pieces[index + 1..end];
                        self.render_pieces(facts, template, body, incremental, out, false)?;
                    }
                    if top {
                        out.calls.push(SpanPair {
                            template: TextSpan::new(tag.span.start, closing.span.end),
                            rendered: TextSpan::new(start, out.text.len()),
                        });
                    }
                    index = end + 1;
                }
            }
        }
        Ok(())
    }

    fn evaluate_condition(
        &self,
        condition: &str,
        incremental: bool,
    ) -> Result<bool, RenderFailure> {
        match condition {
            "is_incremental()" => Ok(incremental),
            other => fail(format!("the renderer has no condition {other}")),
        }
    }

    fn evaluate(&self, facts: &ModelFacts, expression: &str) -> Result<String, RenderFailure> {
        if expression == "this" {
            return Ok(self.quote_relation(&self.model_database, &facts.name));
        }
        let Some((name, rest)) = expression.split_once('(') else {
            return fail(format!("the renderer has no {expression}"));
        };
        let Some(arguments) = rest.strip_suffix(')') else {
            return fail(format!("{expression} is not a call"));
        };
        let mut values = Vec::new();
        for argument in arguments.split(',').map(str::trim).filter(|a| !a.is_empty()) {
            values.push(unquote(argument)?);
        }
        match (name.trim(), values.as_slice()) {
            ("ref", [model]) => self.reference(model),
            ("source", [source, table]) => self.read_source(source, table),
            ("chunk_where", [key]) => Ok(chunk_filter(facts, "where", key)),
            ("chunk_and", [key]) => Ok(chunk_filter(facts, "and", key)),
            ("without_ghost_customer", []) => {
                Ok("where hub_customer_hkey <> '00000000000000000000000000000000'".into())
            }
            ("import_chunked", [model, key]) => Ok(format!(
                "{model} as (\n    select * from {}\n    {}\n)",
                self.reference(model)?,
                chunk_filter(facts, "where", key)
            )),
            (other, _) => fail(format!("the renderer has no macro {other}")),
        }
    }

    fn reference(&self, model: &str) -> Result<String, RenderFailure> {
        let known = self.models.values().any(|facts| facts.name == model);
        if !known {
            return fail(format!("Model '{model}' was not found"));
        }
        self.reads.borrow_mut().insert(Read::Model(model.to_string()));
        Ok(self.quote_relation(&self.model_database, model))
    }

    fn read_source(&self, source: &str, table: &str) -> Result<String, RenderFailure> {
        let key = (source.to_string(), table.to_string());
        let Some(database) = self.sources.get(&key) else {
            return fail(format!("Source '{source}.{table}' was not found"));
        };
        self.reads
            .borrow_mut()
            .insert(Read::Source(source.to_string(), table.to_string()));
        Ok(self.quote_relation(database, table))
    }

    fn quote_relation(&self, database: &str, table: &str) -> String {
        format!("`{database}`.`{table}`")
    }
}

fn unquote(argument: &str) -> Result<String, RenderFailure> {
    for quote in ['\'', '"'] {
        if let Some(inner) = argument
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return Ok(inner.to_string());
        }
    }
    fail(format!("the renderer has no variable {argument}"))
}

/// What `get_chunk_filter` writes; nothing in a model without `chunks`.
fn chunk_filter(facts: &ModelFacts, word: &str, key: &str) -> String {
    match facts.chunks {
        Some(chunks) => format!(
            "{word} ({key} is null or crc32({key}) % {chunks} = 0) /* dbt_chunk: {key} */"
        ),
        None => String::new(),
    }
}

fn find_endif(
    template: &str,
    pieces: &[Piece],
    opening: usize,
) -> Result<usize, RenderFailure> {
    let mut depth = 0;
    for (index, piece) in pieces.iter().enumerate().skip(opening) {
        let Piece::Tag(tag) = piece else { continue };
        if tag.kind != TagKind::Statement {
            continue;
        }
        let word = template[tag.inner.start..tag.inner.end].trim();
        if word.starts_with("if ") {
            depth += 1;
        } else if word == "endif" {
            depth -= 1;
            if depth == 0 {
                return Ok(index);
            }
        }
    }
    fail("an if is never closed")
}

/// Text and tags in order, with the white space the `-` signs take away already off.
fn split_pieces(body: &str) -> Result<Vec<Piece>, RenderFailure> {
    let bytes = body.as_bytes();
    let mut pieces = Vec::new();
    let mut at = 0;
    let mut text_start = 0;
    while at + 1 < bytes.len() {
        let (kind, closer) = match (bytes[at], bytes[at + 1]) {
            (b'{', b'{') => (TagKind::Expression, "}}"),
            (b'{', b'%') => (TagKind::Statement, "%}"),
            (b'{', b'#') => (TagKind::Comment, "#}"),
            _ => {
                at += 1;
                continue;
            }
        };
        let Some(found) = find_close(body, at + 2, closer) else {
            return fail("a tag is never closed");
        };
        let trim_before = bytes.get(at + 2) == Some(&b'-');
        let trim_after = found > at + 2 && bytes[found - 1] == b'-';
        let inner = TextSpan::new(
            at + 2 + usize::from(trim_before),
            found - usize::from(trim_after),
        );
        if at > text_start {
            pieces.push(Piece::Text(TextSpan::new(text_start, at)));
        }
        pieces.push(Piece::Tag(Tag {
            kind,
            span: TextSpan::new(at, found + 2),
            inner,
            trim_before,
            trim_after,
        }));
        at = found + 2;
        text_start = at;
    }
    if text_start < body.len() {
        pieces.push(Piece::Text(TextSpan::new(text_start, body.len())));
    }
    trim_texts(body, &mut pieces);
    Ok(pieces)
}

fn find_close(body: &str, from: usize, closer: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (offset, character) in body[from..].char_indices() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if character == '\'' || character == '"' => quote = Some(character),
            None if body[from + offset..].starts_with(closer) => return Some(from + offset),
            None => {}
        }
    }
    None
}

fn trim_texts(body: &str, pieces: &mut [Piece]) {
    for index in 0..pieces.len() {
        let Piece::Tag(tag) = pieces[index].clone() else {
            continue;
        };
        if tag.trim_before && index > 0 {
            if let Piece::Text(span) = &mut pieces[index - 1] {
                let kept = body[span.start..span.end].trim_end().len();
                span.end = span.start + kept;
            }
        }
        if tag.trim_after && index + 1 < pieces.len() {
            if let Piece::Text(span) = &mut pieces[index + 1] {
                let text = &body[span.start..span.end];
                span.start += text.len() - text.trim_start().len();
            }
        }
    }
}
