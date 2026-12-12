//! Where a candidate stands in the template: the file's own text, a Jinja block, the
//! SQL of a macro call, or nowhere. Only the file's own text outside a block is
//! changed; the rest is left, with the reason.

use s2_draft::{BlockRole, TagKind, scan_jinja};
use s2_project::CompiledRender;
use s2_sourcemap::{SourceMap, TemplateLocation};
use s2_sql::{SqlText, TextSpan};

use super::candidates::{Candidate, Rewrite};
use super::messages::plain_line;
use super::undo::Introduced;
use super::{RuleKind, StyleRuleRef};

/// Why a place, or one of its edits, is not changed in this file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PlaceError {
    #[error(
        "`{word}` is inside a Jinja block (`{{% {block} … %}}`), which can render another text"
    )]
    InsideBlock { word: String, block: String },
    #[error("`{word}` is written by the macro call `{call}`, not in this file")]
    ByMacro { word: String, call: String },
    #[error("`{word}` is not written in this file: dbt puts it there")]
    NotWritten { word: String },
}

/// A fix, in the template's own text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlacedFix {
    pub title: String,
    pub edits: Vec<Rewrite>,
    /// What a structure rule writes that the query did not have, for the tree proof.
    pub introduced: Vec<Introduced>,
}

/// Whether the editor shows a finding at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finding {
    Hint,
    /// The rule does not apply here; the report says why.
    NoHint,
}

/// A place of a rule in the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub finding: Finding,
    pub rule: StyleRuleRef,
    /// What the finding sits on; `None` when the file does not write it.
    pub shown_at: Option<TextSpan>,
    /// 1-based, in the template; the macro call's line for what a macro writes.
    pub line: u64,
    pub what: String,
    pub fixes: Vec<PlacedFix>,
    /// Why no fix can be made in this file.
    pub blocked: Option<String>,
    pub change: Option<(String, String)>,
    /// Why only SingleStore can prove that the type of the result stays.
    pub needs_engine: Option<String>,
}

impl Place {
    /// Changed by *Refactor File*: it has a fix, and nothing in the way.
    pub fn is_rewritten(&self) -> bool {
        self.blocked.is_none() && !self.fixes.is_empty()
    }
}

/// A block of Jinja: its body, and the word that opened it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JinjaBlock {
    pub body: TextSpan,
    /// From the opening tag to the end of the closing one.
    pub whole: TextSpan,
    pub word: String,
}

pub(crate) fn find_jinja_blocks(template: &str) -> Vec<JinjaBlock> {
    let mut open: Vec<(String, usize, usize)> = Vec::new();
    let mut blocks = Vec::new();
    for tag in scan_jinja(template).tags {
        if tag.kind != TagKind::Statement {
            continue;
        }
        let word = tag.block_word.clone().unwrap_or_default();
        match tag.block_role {
            BlockRole::Opens => open.push((word, tag.span.start, tag.span.end)),
            BlockRole::Closes => {
                if let Some((word, opened, start)) = open.pop() {
                    let body = TextSpan::new(start, tag.span.start.max(start));
                    let whole = TextSpan::new(opened, tag.span.end);
                    blocks.push(JinjaBlock { body, whole, word });
                }
            }
            BlockRole::None => {}
        }
    }
    blocks
}

/// What a render and the template say about where its compiled text came from.
pub(crate) struct Placement<'a> {
    pub template: &'a str,
    pub render: &'a CompiledRender,
    pub blocks: &'a [JinjaBlock],
}

pub(crate) enum Mapped {
    Written(TextSpan),
    ByMacro(TextSpan),
    Nowhere,
}

impl Placement<'_> {
    pub(crate) fn map(&self, span: TextSpan) -> Mapped {
        let Some(map) = &self.render.source_map else {
            return Mapped::Nowhere;
        };
        match locate(map, span) {
            TemplateLocation::Exact(found) => Mapped::Written(found),
            TemplateLocation::InsideMacroCall { call } => Mapped::ByMacro(call),
            TemplateLocation::Injected => Mapped::Nowhere,
        }
    }

    pub(crate) fn find_block(&self, span: TextSpan) -> Option<&JinjaBlock> {
        self.blocks
            .iter()
            .filter(|block| block.body.contains(span))
            .min_by_key(|block| block.body.len())
    }

    pub(crate) fn line_of(&self, offset: usize) -> u64 {
        SqlText::new(self.template).line_column(offset).line
    }

    /// The candidate where the file writes it, or with the reason it is not changed.
    pub fn place(&self, candidate: &Candidate, compiled: &str) -> Place {
        let word = shown_word(compiled, candidate.shown_at);
        let shown = self.map(candidate.shown_at);
        // A rule to decide shows why it has no fix; the others show nothing there.
        let finding = match (&candidate.refused, candidate.rule.kind()) {
            (Some(_), RuleKind::Decide) | (None, _) => Finding::Hint,
            (Some(_), _) => Finding::NoHint,
        };
        let (shown_at, line, mut blocked) = match &shown {
            Mapped::Written(at) => {
                let blocked = self
                    .find_block(*at)
                    .map(|block| in_a_block(&word, block).to_string());
                (Some(*at), self.line_of(at.start), blocked)
            }
            Mapped::ByMacro(call) => {
                let reason = by_a_macro(&word, self.template, *call);
                (None, self.line_of(call.start), Some(reason.to_string()))
            }
            Mapped::Nowhere => (None, 1, Some(not_written(&word).to_string())),
        };
        let mut fixes = Vec::new();
        for fix in &candidate.fixes {
            match self.place_edits(&fix.edits, &word) {
                Ok(edits) => fixes.push(PlacedFix {
                    title: fix.title.clone(),
                    edits,
                    introduced: Vec::new(),
                }),
                Err(reason) => {
                    fixes.push(PlacedFix {
                        title: fix.title.clone(),
                        edits: Vec::new(),
                        introduced: Vec::new(),
                    });
                    blocked = blocked.or(Some(reason.to_string()));
                }
            }
        }
        if let Some(reason) = &candidate.refused {
            blocked = Some(reason.clone());
        }
        Place {
            finding,
            rule: candidate.rule.clone(),
            shown_at,
            line,
            what: candidate.what.clone(),
            fixes,
            blocked,
            change: candidate.change.clone(),
            needs_engine: candidate.needs_engine.clone(),
        }
    }

    fn place_edits(
        &self,
        edits: &[Rewrite],
        word: &str,
    ) -> Result<Vec<Rewrite>, PlaceError> {
        let mut placed = Vec::new();
        for edit in edits {
            let at = match self.map(edit.span) {
                Mapped::Written(at) => at,
                Mapped::ByMacro(call) => {
                    return Err(by_a_macro(word, self.template, call));
                }
                Mapped::Nowhere => return Err(not_written(word)),
            };
            if let Some(block) = self.find_block(at) {
                return Err(in_a_block(word, block));
            }
            placed.push(Rewrite::replace(at, edit.text.clone()));
        }
        Ok(placed)
    }
}

/// An insertion at the end of a literal run belongs to the character before it.
fn locate(map: &SourceMap, span: TextSpan) -> TemplateLocation {
    let found = map.locate_in_template(span);
    if span.is_empty() && span.start > 0 && !matches!(found, TemplateLocation::Exact(_))
    {
        let before = TextSpan::new(span.start - 1, span.start);
        if let TemplateLocation::Exact(at) = map.locate_in_template(before) {
            return TemplateLocation::Exact(TextSpan::new(at.end, at.end));
        }
    }
    found
}

/// The text the finding sits on, short enough for a sentence.
fn shown_word(compiled: &str, at: TextSpan) -> String {
    let text = compiled.get(at.start..at.end).unwrap_or_default();
    let word = plain_line(text);
    match word.chars().count() > 30 {
        true => format!("{}…", word.chars().take(30).collect::<String>()),
        false => word,
    }
}

/// What a reason says when the place is inside a block, written by a macro, or not
/// written in the file; `LeftPlace::class` reads them back.
pub(super) const INSIDE_A_BLOCK: &str = "is inside a Jinja block";
pub(super) const WRITTEN_BY_A_MACRO: &str = "is written by the macro call";
pub(super) const PUT_THERE_BY_DBT: &str = "dbt puts it there";

pub(crate) fn in_a_block(word: &str, block: &JinjaBlock) -> PlaceError {
    PlaceError::InsideBlock {
        word: word.to_string(),
        block: plain_line(&block.word),
    }
}

pub(crate) fn by_a_macro(word: &str, template: &str, call: TextSpan) -> PlaceError {
    let written = template.get(call.start..call.end).unwrap_or_default();
    let shown = plain_line(written);
    let shown = match shown.chars().count() > 50 {
        true => format!("{}…", shown.chars().take(50).collect::<String>()),
        false => shown,
    };
    PlaceError::ByMacro {
        word: word.to_string(),
        call: shown,
    }
}

fn not_written(word: &str) -> PlaceError {
    PlaceError::NotWritten {
        word: word.to_string(),
    }
}
