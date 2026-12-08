//! The reading aids of one file: colours, folds, selection, links, highlights, the
//! count behind a star, the outline of a macro file and the model graph. Each answers
//! for the text on screen: from the text alone, or from the last analysis moved
//! through what changed since.

use std::collections::BTreeSet;
use std::path::Path;

use lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall,
    DocumentHighlight, DocumentHighlightKind, DocumentLink, DocumentSymbol,
    FoldingRange, FoldingRangeKind, InlayHint, InlayHintLabel, InlayHintTooltip,
    Position, Range, SelectionRange, SemanticTokens, SymbolKind,
};
use s2_draft::{BlockRole, TagKind, scan_jinja};
use s2_outline::{
    Colour, FoldKind, LinkTarget, NameRole, OutlineItem, OutlineKind, blank_jinja,
    colour_of_name, describe_link, describe_routine_outline, describe_star,
    encode_colours, gather_call_colours, gather_enclosing_spans,
    gather_enclosing_spans_by_brackets, gather_folds, gather_jinja_colours,
    gather_link_candidates,
};
use s2_project::{NodeId, NodeKind};
use s2_sourcemap::{TemplateLocation, TextSpan};
use s2_sql::{SqlText, Utf16Position};
use serde_json::Value;

use crate::analysis::{Analysis, CompiledHit, FileIndex, RenderIndex};
use crate::documents::TextChange;
use crate::names::{gather_names, place_on_screen};
use crate::paths::uri_from_path;
use crate::stars::gather_known_stars;
use crate::symbols::{display_path, find_source_line, source_name_of};

/// One file as the editor shows it.
pub struct OnScreen<'a> {
    pub text: &'a str,
    /// Set for a model of the project: its last analysis, and how the text it read
    /// became the text on screen.
    pub model: Option<ModelView<'a>>,
    /// Set once the project is read.
    pub project: Option<&'a Analysis>,
    /// Until then: the macros of the project's files, read from the folder.
    pub macros_before_project: Option<&'a BTreeSet<String>>,
}

pub struct ModelView<'a> {
    pub analysis: &'a Analysis,
    /// Its template is the text the analysis read.
    pub file: &'a FileIndex,
    pub change: &'a TextChange,
}

impl ModelView<'_> {
    pub(crate) fn render(&self) -> Option<&RenderIndex> {
        self.file.renders.first()
    }

    /// A template offset of the text on screen in the compiled SQL.
    pub(crate) fn compiled_offset(
        &self,
        render: &RenderIndex,
        offset: usize,
    ) -> Option<usize> {
        let analysed = self.change.back(offset)?;
        render
            .compiled_hits(analysed)
            .into_iter()
            .find_map(|hit| match hit {
                CompiledHit::Exact(compiled) => Some(compiled),
                CompiledHit::MacroOutput(_) => None,
            })
    }
}

impl OnScreen<'_> {
    pub(crate) fn sql_text(&self) -> SqlText {
        SqlText::new(self.text)
    }

    pub(crate) fn offset_of(&self, position: Position) -> Option<usize> {
        self.sql_text().byte_offset_of_utf16(Utf16Position {
            line: position.line,
            character: position.character,
        })
    }

    fn is_project_macro(&self, name: &str) -> bool {
        match (self.project, self.macros_before_project) {
            (Some(project), _) => project.has_macro(name),
            (None, Some(names)) => names.contains(&name.to_lowercase()),
            (None, None) => false,
        }
    }
}

/// Where the text's Jinja tags are: what the analysis found inside one has no place
/// of its own (an argument a macro copied into its SQL).
fn gather_tag_spans(text: &str) -> Vec<TextSpan> {
    scan_jinja(text).tags.iter().map(|tag| tag.span).collect()
}

fn is_inside_tag(tags: &[TextSpan], at: TextSpan) -> bool {
    tags.iter()
        .any(|tag| tag.start < at.end && at.start < tag.end)
}

fn is_builtin(name: &str) -> bool {
    s2_functions::find_function(name).is_some()
}

/// Jinja first, then the names the analysis found, then calls and casts.
pub fn gather_colours(on_screen: &OnScreen) -> SemanticTokens {
    let macros = |name: &str| on_screen.is_project_macro(name);
    let mut colours = gather_jinja_colours(on_screen.text, &macros);
    let analysed = on_screen
        .model
        .as_ref()
        .and_then(|model| Some((model, model.render()?)));
    match analysed {
        Some((model, render)) => {
            let tags = gather_tag_spans(on_screen.text);
            for name in gather_names(model.analysis, render) {
                let Some(at) = place_on_screen(render, model.change, name.at)
                    .filter(|at| !is_inside_tag(&tags, *at))
                else {
                    continue;
                };
                let (kind, marks) = colour_of_name(name.kind, name.role);
                colours.push(Colour { at, kind, marks });
            }
            match model.change.is_none() {
                true => {
                    let calls =
                        gather_call_colours(render.compiled.as_str(), &is_builtin);
                    colours.extend(calls.into_iter().filter_map(|colour| {
                        let at = place_on_screen(render, model.change, colour.at)
                            .filter(|at| !is_inside_tag(&tags, *at))?;
                        Some(Colour { at, ..colour })
                    }));
                }
                false => colours.extend(gather_call_colours(
                    &blank_jinja(on_screen.text),
                    &is_builtin,
                )),
            }
        }
        None => colours.extend(gather_call_colours(
            &blank_jinja(on_screen.text),
            &is_builtin,
        )),
    }
    SemanticTokens {
        result_id: None,
        data: decode_tokens(&encode_colours(&colours, &on_screen.sql_text())),
    }
}

fn decode_tokens(encoded: &[u32]) -> Vec<lsp_types::SemanticToken> {
    encoded
        .chunks(5)
        .map(|token| lsp_types::SemanticToken {
            delta_line: token[0],
            delta_start: token[1],
            length: token[2],
            token_type: token[3],
            token_modifiers_bitset: token[4],
        })
        .collect()
}

pub fn gather_folding_ranges(text: &str) -> Vec<FoldingRange> {
    gather_folds(text)
        .into_iter()
        .map(|fold| FoldingRange {
            start_line: fold.first_line,
            end_line: fold.last_line,
            kind: match fold.kind {
                FoldKind::Comment => Some(FoldingRangeKind::Comment),
                FoldKind::Code => None,
            },
            ..FoldingRange::default()
        })
        .collect()
}

/// For each position, the steps of Expand Selection, innermost first.
pub fn gather_selection_ranges(
    on_screen: &OnScreen,
    positions: &[Position],
) -> Vec<SelectionRange> {
    let text = on_screen.sql_text();
    positions
        .iter()
        .map(|position| {
            let offset = on_screen
                .offset_of(*position)
                .unwrap_or(on_screen.text.len());
            let mut spans = gather_spans_by_meaning(on_screen, offset);
            if spans.is_empty() {
                spans = gather_enclosing_spans_by_brackets(on_screen.text, offset);
            }
            if spans.is_empty() {
                spans.push(TextSpan::new(offset, offset));
            }
            chain_selection(&text, &spans)
        })
        .collect()
}

fn gather_spans_by_meaning(on_screen: &OnScreen, offset: usize) -> Vec<TextSpan> {
    let Some(model) = &on_screen.model else {
        return Vec::new();
    };
    let Some(render) = model.render() else {
        return Vec::new();
    };
    let Some(compiled) = model.compiled_offset(render, offset) else {
        return Vec::new();
    };
    let mut spans: Vec<TextSpan> = Vec::new();
    for span in gather_enclosing_spans(render.compiled.as_str(), compiled) {
        let Some(template) = locate_whole_span(render, span) else {
            continue;
        };
        let Some(moved) = move_enclosing(model.change, template) else {
            continue;
        };
        let grows = spans
            .last()
            .is_none_or(|last| moved.contains(*last) && moved != *last);
        if moved.start <= offset && offset <= moved.end && grows {
            spans.push(moved);
        }
    }
    spans
}

/// A compiled span in the template by its first and last character; an end inside
/// what a macro call wrote stands at that end of the call.
fn locate_whole_span(render: &RenderIndex, span: TextSpan) -> Option<TextSpan> {
    if let TemplateLocation::Exact(at) = render.template_location(span) {
        return Some(at);
    }
    let compiled = render.compiled.as_str();
    let first = compiled.get(span.start..)?.chars().next()?;
    let last = compiled.get(..span.end)?.chars().next_back()?;
    let first = TextSpan::new(span.start, span.start + first.len_utf8());
    let last = TextSpan::new(span.end - last.len_utf8(), span.end);
    let start = match render.template_location(first) {
        TemplateLocation::Exact(at) => at.start,
        TemplateLocation::InsideMacroCall { call } => call.start,
        TemplateLocation::Injected => return None,
    };
    let end = match render.template_location(last) {
        TemplateLocation::Exact(at) => at.end,
        TemplateLocation::InsideMacroCall { call } => call.end,
        TemplateLocation::Injected => return None,
    };
    (start <= end).then(|| TextSpan::new(start, end))
}

/// Through the change: a span before or after it moves, one that holds all of it
/// grows or shrinks with it, one that cuts it is lost.
fn move_enclosing(change: &TextChange, span: TextSpan) -> Option<TextSpan> {
    if let Some(moved) = change.forward_span(span) {
        return Some(moved);
    }
    let region = change.region()?;
    let holds = span.start <= region.before.start && region.before.end <= span.end;
    holds.then(|| {
        TextSpan::new(span.start, span.end - region.before.end + region.after.end)
    })
}

fn chain_selection(text: &SqlText, spans: &[TextSpan]) -> SelectionRange {
    let mut chain: Option<SelectionRange> = None;
    for span in spans.iter().rev() {
        chain = Some(SelectionRange {
            range: range_on(text, *span),
            parent: chain.map(Box::new),
        });
    }
    chain.unwrap_or(SelectionRange {
        range: Range::default(),
        parent: None,
    })
}

pub fn range_on(text: &SqlText, span: TextSpan) -> Range {
    let start = text.utf16_position(span.start);
    let end = text.utf16_position(span.end);
    Range::new(
        Position::new(start.line, start.character),
        Position::new(end.line, end.character),
    )
}

/// Each `ref`, `source` and `doc` name that the project resolves.
pub fn gather_document_links(on_screen: &OnScreen) -> Vec<DocumentLink> {
    let Some(project) = on_screen.project else {
        return Vec::new();
    };
    let text = on_screen.sql_text();
    gather_link_candidates(on_screen.text)
        .into_iter()
        .filter_map(|candidate| {
            let (path, line) = resolve_link(project, &candidate.target)?;
            let mut target = uri_from_path(&project.root.join(&path));
            if let Some(line) = line {
                target.push_str(&format!("#L{line}"));
            }
            Some(DocumentLink {
                range: range_on(&text, candidate.at),
                target: target.parse().ok(),
                tooltip: Some(describe_link(&display_path(&path), line)),
                data: None,
            })
        })
        .collect()
}

/// The project-relative file and 1-based line a link opens.
fn resolve_link(
    project: &Analysis,
    target: &LinkTarget,
) -> Option<(std::path::PathBuf, Option<u32>)> {
    match target {
        LinkTarget::Model { name, .. } => {
            let node = find_model_node(project, name)?;
            let found = project.find_project_node(&node)?;
            Some((found.file_path.clone()?, None))
        }
        LinkTarget::Source { source } => {
            let node = project.project.snapshot.enabled_nodes().find(|node| {
                node.kind == NodeKind::Source
                    && source_name_of(node).eq_ignore_ascii_case(source)
            })?;
            let yaml_path = node.yaml_path.clone()?;
            let yaml = std::fs::read_to_string(project.root.join(&yaml_path)).ok()?;
            let line = find_source_line(&yaml, source, None)?;
            Some((yaml_path, Some(line + 1)))
        }
        LinkTarget::SourceTable { source, table } => {
            let node = project.find_source(source, table)?;
            let found = project.find_project_node(&node)?;
            let yaml_path = found.yaml_path.clone()?;
            let yaml = std::fs::read_to_string(project.root.join(&yaml_path)).ok()?;
            let line = find_source_line(&yaml, source, Some(table))?;
            Some((yaml_path, Some(line + 1)))
        }
        LinkTarget::Doc { name, .. } => {
            let (path, line) = project.project_symbols().docs.get(name)?;
            Some((path.clone(), Some(line + 1)))
        }
    }
}

/// A model, seed or snapshot `ref` can name.
fn find_model_node(project: &Analysis, name: &str) -> Option<NodeId> {
    project
        .project
        .snapshot
        .enabled_nodes()
        .find(|node| {
            node.kind != NodeKind::Source && node.name.eq_ignore_ascii_case(name)
        })
        .map(|node| node.id.clone())
}

/// Every place of the thing under the cursor: from the analysis for names of the
/// SQL, from the text for `ref` names and macro calls.
pub fn gather_highlights(
    on_screen: &OnScreen,
    position: Position,
) -> Vec<DocumentHighlight> {
    let Some(offset) = on_screen.offset_of(position) else {
        return Vec::new();
    };
    let text = on_screen.sql_text();
    let read = |span: TextSpan| DocumentHighlight {
        range: range_on(&text, span),
        kind: Some(DocumentHighlightKind::READ),
    };
    let within = |span: TextSpan| span.start <= offset && offset <= span.end;
    let candidates = gather_link_candidates(on_screen.text);
    let model_name = |target: &LinkTarget| match target {
        LinkTarget::Model { name, .. } => Some(name.to_lowercase()),
        _ => None,
    };
    if let Some(name) = candidates
        .iter()
        .find(|candidate| within(candidate.at))
        .and_then(|candidate| model_name(&candidate.target))
    {
        return candidates
            .iter()
            .filter(|candidate| model_name(&candidate.target).as_ref() == Some(&name))
            .map(|candidate| read(candidate.at))
            .collect();
    }
    let calls: Vec<(String, TextSpan)> = scan_jinja(on_screen.text)
        .tags
        .iter()
        .filter(|tag| tag.kind != TagKind::Comment)
        .flat_map(|tag| &tag.calls)
        .map(|call| (call.name.clone(), call.at))
        .collect();
    if let Some((name, _)) = calls.iter().find(|(_, at)| within(*at)) {
        return calls
            .iter()
            .filter(|(other, _)| other == name)
            .map(|(_, at)| read(*at))
            .collect();
    }
    gather_name_highlights(on_screen, offset)
}

fn gather_name_highlights(
    on_screen: &OnScreen,
    offset: usize,
) -> Vec<DocumentHighlight> {
    let Some(model) = &on_screen.model else {
        return Vec::new();
    };
    let Some(render) = model.render() else {
        return Vec::new();
    };
    let Some(compiled) = model.compiled_offset(render, offset) else {
        return Vec::new();
    };
    let names = gather_names(model.analysis, render);
    let Some(under) = names
        .iter()
        .filter(|name| name.at.start <= compiled && compiled <= name.at.end)
        .min_by_key(|name| name.at.len())
    else {
        return Vec::new();
    };
    let text = on_screen.sql_text();
    let tags = gather_tag_spans(on_screen.text);
    names
        .iter()
        .filter(|name| name.thing == under.thing)
        .filter_map(|name| {
            let at = place_on_screen(render, model.change, name.at)
                .filter(|at| !is_inside_tag(&tags, *at))?;
            Some(DocumentHighlight {
                range: range_on(&text, at),
                kind: Some(match name.role {
                    NameRole::Defined => DocumentHighlightKind::WRITE,
                    NameRole::Used => DocumentHighlightKind::READ,
                }),
            })
        })
        .collect()
}

/// After each star whose columns are known, how many it stands for.
pub fn gather_star_hints(on_screen: &OnScreen, range: Range) -> Vec<InlayHint> {
    let Some(model) = &on_screen.model else {
        return Vec::new();
    };
    let Some(render) = model.render() else {
        return Vec::new();
    };
    let Some(lineage) = model
        .analysis
        .query_lineage(&model.file.node, render.variant)
    else {
        return Vec::new();
    };
    let text = on_screen.sql_text();
    gather_known_stars(model.analysis, lineage, &render.compiled)
        .into_iter()
        .filter_map(|star| {
            let at = place_on_screen(render, model.change, star.at)?;
            let columns: Vec<&str> = star.columns.iter().map(String::as_str).collect();
            let hint = describe_star(&columns)?;
            let end = range_on(&text, at).end;
            let inside = (range.start.line, range.start.character)
                <= (end.line, end.character)
                && (end.line, end.character) <= (range.end.line, range.end.character);
            inside.then(|| InlayHint {
                position: end,
                label: InlayHintLabel::String(hint.label),
                kind: None,
                text_edits: None,
                tooltip: Some(InlayHintTooltip::String(hint.tooltip)),
                padding_left: Some(true),
                padding_right: None,
                data: None,
            })
        })
        .collect()
}

/// The `macro`, `test` and `materialization` blocks of a file.
#[allow(deprecated)]
pub fn gather_macro_symbols(text: &str) -> Vec<DocumentSymbol> {
    let sql = SqlText::new(text);
    let tags = scan_jinja(text).tags;
    let mut symbols = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<(usize, TextSpan, String, String)> = None;
    for tag in &tags {
        match tag.block_role {
            BlockRole::Opens => {
                let word = tag.block_word.clone().unwrap_or_default();
                let defines =
                    ["macro", "test", "materialization"].contains(&word.as_str());
                if depth == 0 && defines {
                    let inner = &text[tag.inner.start..tag.inner.end];
                    let after = inner.trim_start()[word.len()..].trim_start();
                    let name: String = after
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    let name_start = tag.inner.end - after.len();
                    let name_at = TextSpan::new(name_start, name_start + name.len());
                    open = (!name.is_empty())
                        .then(|| (tag.span.start, name_at, name, word.clone()));
                }
                depth += 1;
            }
            BlockRole::Closes => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some((start, name_at, name, word)) = open.take()
                {
                    let whole = TextSpan::new(start, tag.span.end);
                    symbols.push(DocumentSymbol {
                        name,
                        detail: Some(word),
                        kind: SymbolKind::FUNCTION,
                        tags: None,
                        deprecated: None,
                        range: range_on(&sql, whole),
                        selection_range: range_on(&sql, name_at),
                        children: None,
                    });
                }
            }
            BlockRole::None => {}
        }
    }
    symbols
}

/// The procedures and functions of a file with what is in them.
#[allow(deprecated)]
pub fn gather_routine_symbols(text: &str) -> Vec<DocumentSymbol> {
    let sql = SqlText::new(text);
    let blank = blank_jinja(text);
    let file = s2_sql::read_routine_file(&blank);
    let symbols = describe_routine_outline(&blank, &file);
    symbols
        .iter()
        .map(|item| convert_outline_item(&sql, item))
        .collect()
}

#[allow(deprecated)]
fn convert_outline_item(sql: &SqlText, item: &OutlineItem) -> DocumentSymbol {
    DocumentSymbol {
        name: item.name.clone(),
        detail: item.detail.clone(),
        kind: match item.kind {
            OutlineKind::Routine => SymbolKind::FUNCTION,
            OutlineKind::Pipeline => SymbolKind::CLASS,
            OutlineKind::PipelinePart => SymbolKind::FIELD,
            OutlineKind::Parameter | OutlineKind::Variable => SymbolKind::VARIABLE,
            OutlineKind::Structure => SymbolKind::STRUCT,
            OutlineKind::Statement => SymbolKind::EVENT,
        },
        tags: None,
        deprecated: None,
        range: range_on(sql, item.range),
        selection_range: range_on(sql, item.selection),
        children: (!item.children.is_empty()).then(|| {
            item.children
                .iter()
                .map(|child| convert_outline_item(sql, child))
                .collect()
        }),
    }
}

/// The model of a file, or of the `ref` under the cursor.
pub fn prepare_model_item(
    on_screen: &OnScreen,
    path: &Path,
    position: Position,
) -> Option<CallHierarchyItem> {
    let project = on_screen.project?;
    let offset = on_screen.offset_of(position)?;
    let named = gather_link_candidates(on_screen.text)
        .into_iter()
        .find(|candidate| candidate.at.start <= offset && offset <= candidate.at.end)
        .and_then(|candidate| match candidate.target {
            LinkTarget::Model { name, .. } => find_model_node(project, &name),
            _ => None,
        });
    let node = match named {
        Some(node) => node,
        None => project.node_of_file(path)?.clone(),
    };
    describe_node_item(project, &node, None)
}

/// A model by its file, a source by its line in the YAML.
fn describe_node_item(
    project: &Analysis,
    node: &NodeId,
    source_yaml: Option<&str>,
) -> Option<CallHierarchyItem> {
    let found = project.find_project_node(node)?;
    let (path, line) = match found.kind {
        NodeKind::Source => {
            let yaml_path = found.yaml_path.clone()?;
            let yaml = match source_yaml {
                Some(yaml) => yaml.to_string(),
                None => std::fs::read_to_string(project.root.join(&yaml_path)).ok()?,
            };
            let line =
                find_source_line(&yaml, &source_name_of(found), Some(&found.name));
            (yaml_path, line.unwrap_or(0))
        }
        _ => (found.file_path.clone()?, 0),
    };
    let at = Range::new(Position::new(line, 0), Position::new(line, 0));
    Some(CallHierarchyItem {
        name: project.display_node(node),
        kind: match found.kind {
            NodeKind::Source => SymbolKind::STRUCT,
            _ => SymbolKind::CLASS,
        },
        tags: None,
        detail: Some(display_path(&path)),
        uri: uri_from_path(&project.root.join(&path)).parse().ok()?,
        range: at,
        selection_range: at,
        data: Some(Value::String(node.0.clone())),
    })
}

pub fn node_of_item(item: &CallHierarchyItem) -> Option<NodeId> {
    item.data
        .as_ref()
        .and_then(Value::as_str)
        .map(|id| NodeId(id.to_string()))
}

/// The models that read `node`, by name, each with the places of its `ref`.
pub fn gather_readers(
    project: &Analysis,
    node: &NodeId,
) -> Vec<CallHierarchyIncomingCall> {
    let Some(found) = project.find_project_node(node) else {
        return Vec::new();
    };
    let mut readers: Vec<&NodeId> = project.children_of(node).iter().collect();
    readers.sort_by_key(|reader| project.display_node(reader));
    readers.dedup();
    readers
        .into_iter()
        .filter_map(|reader| {
            let file = project.file_index(reader)?;
            let text = file.template.as_str();
            let ranges = find_calls_of(text, found);
            Some(CallHierarchyIncomingCall {
                from: describe_node_item(project, reader, None)?,
                from_ranges: ranges,
            })
        })
        .collect()
}

/// What `node` reads, models and sources, each with the places of the call in
/// `text`, the text on screen of the model's file.
pub fn gather_reads(
    project: &Analysis,
    node: &NodeId,
    text: &str,
) -> Vec<CallHierarchyOutgoingCall> {
    let Some(found) = project.find_project_node(node) else {
        return Vec::new();
    };
    let mut reads: Vec<&NodeId> = found.depends_on.iter().collect();
    reads.sort_by_key(|read| project.display_node(read));
    reads.dedup();
    reads
        .into_iter()
        .filter_map(|read| {
            let target = project.find_project_node(read)?;
            Some(CallHierarchyOutgoingCall {
                to: describe_node_item(project, read, None)?,
                from_ranges: find_calls_of(text, target),
            })
        })
        .collect()
}

/// The names of `ref` or `source` calls in `text` that name `node`.
fn find_calls_of(text: &str, node: &s2_project::ProjectNode) -> Vec<Range> {
    let sql = SqlText::new(text);
    let source = source_name_of(node);
    gather_link_candidates(text)
        .into_iter()
        .filter(|candidate| match (&candidate.target, node.kind) {
            (LinkTarget::Model { name, .. }, kind) if kind != NodeKind::Source => {
                name.eq_ignore_ascii_case(&node.name)
            }
            (
                LinkTarget::SourceTable {
                    source: named,
                    table,
                },
                NodeKind::Source,
            ) => {
                named.eq_ignore_ascii_case(&source)
                    && table.eq_ignore_ascii_case(&node.name)
            }
            _ => false,
        })
        .map(|candidate| range_on(&sql, candidate.at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(kind, marks)` of each piece, in order.
    fn kinds_and_marks(tokens: &SemanticTokens) -> Vec<(&'static str, u32)> {
        tokens
            .data
            .iter()
            .map(|token| {
                (
                    s2_outline::TOKEN_KINDS[token.token_type as usize],
                    token.token_modifiers_bitset,
                )
            })
            .collect()
    }

    #[test]
    fn macros_of_the_project_are_no_library_before_the_project_is_read() {
        let text = "select {{ import_chunked('a', 'b') }}, {{ chunk_where('c') }}\n";
        let names = BTreeSet::from(["import_chunked".to_string()]);
        let on_screen = OnScreen {
            text,
            model: None,
            project: None,
            macros_before_project: Some(&names),
        };
        let found = kinds_and_marks(&gather_colours(&on_screen));
        let library = s2_outline::Marks::DEFAULT_LIBRARY.bits();
        assert_eq!(found, [("macro", 0), ("macro", library)]);
    }
}
