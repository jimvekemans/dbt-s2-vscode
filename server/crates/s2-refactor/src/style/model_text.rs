//! A model as the structure rules read it: the template, and for each render the tokens,
//! the shape of the query and the tree, with every place of the compiled SQL mapped to
//! the template when the file itself writes it.

use std::collections::BTreeSet;

use s2_draft::{TagKind, scan_jinja};
use s2_project::CompiledRender;
use s2_sql::{SqlText, TextSpan};

use super::candidates::Chain;
use super::file_style::{CommaPosition, FileStyle};
use super::messages::plain_line;
use super::outline::Outline;
use super::place::{JinjaBlock, Mapped, Placement, find_jinja_blocks};
use super::project_file::StyleSettings;
use super::shift::{find_indent, find_lines_inside_quotes};
use super::sql::{At, Compiled};
use super::tree::Tree;

/// What dbt writes around the select of a model that reads an ephemeral model.
const EPHEMERAL_WRAPPER: &str = "EPHEMERAL-SELECT-WRAPPER-START";

/// One render of the model, read.
pub(crate) struct RenderRead<'a> {
    pub render: &'a CompiledRender,
    pub compiled: Compiled,
    pub outline: Outline,
    pub tree: Tree,
}

/// Where a place of the compiled SQL is in the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Spot {
    /// Written by the file itself, outside any Jinja block.
    Written(TextSpan),
    /// Written by this `{{ … }}`.
    Macro(TextSpan),
    /// Inside a Jinja block: where the file writes it, the whole block, the word that
    /// opened it.
    Block {
        at: TextSpan,
        whole: TextSpan,
        word: String,
    },
    /// Written by dbt.
    Nowhere,
}

pub(crate) struct Model<'a> {
    pub template: &'a str,
    pub blocks: Vec<JinjaBlock>,
    /// The `{{ }}` and `{% %}` tags of the template.
    pub tags: Vec<TextSpan>,
    pub reads: Vec<RenderRead<'a>>,
    pub settings: &'a StyleSettings,
    pub file: FileStyle,
    /// The lines that start inside a quoted text of the template.
    pub quoted: BTreeSet<usize>,
    /// Some render has dbt's own text in it: an ephemeral model's CTE, or the wrapper.
    pub holds_dbt_text: bool,
}

impl<'a> Model<'a> {
    /// `None` when a render does not tokenize, does not parse, or has no query that
    /// the rules can read.
    pub fn read(
        template: &'a str,
        renders: &'a [CompiledRender],
        settings: &'a StyleSettings,
    ) -> Option<Model<'a>> {
        let mut reads = Vec::new();
        for render in renders {
            let compiled = Compiled::read(&render.sql)?;
            let outline = Outline::read(&compiled)?;
            let tree = Tree::read(&compiled.parsed);
            reads.push(RenderRead {
                render,
                compiled,
                outline,
                tree,
            });
        }
        if reads.is_empty() {
            return None;
        }
        let mut model = Model {
            template,
            blocks: find_jinja_blocks(template),
            tags: scan_jinja(template)
                .tags
                .iter()
                .filter(|tag| tag.kind != TagKind::Comment)
                .map(|tag| tag.span)
                .collect(),
            reads,
            settings,
            file: FileStyle::resolve(template, settings),
            quoted: find_lines_inside_quotes(template),
            holds_dbt_text: false,
        };
        model.holds_dbt_text = model.reads.iter().any(|read| {
            read.render.sql.contains(EPHEMERAL_WRAPPER)
                || read.outline.ctes.iter().any(|cte| {
                    let span = read.compiled.sql.span(cte.name);
                    matches!(model.map(read, span), Mapped::Nowhere)
                })
        });
        Some(model)
    }

    fn map(&self, read: &RenderRead, span: TextSpan) -> Mapped {
        let placement = Placement {
            template: self.template,
            render: read.render,
            blocks: &self.blocks,
        };
        placement.map(span)
    }

    /// Where the compiled text at `span` of the render is in the template.
    pub fn locate(&self, read: &RenderRead, span: TextSpan) -> Spot {
        match self.map(read, span) {
            // A name that a tag writes can equal a text in the tag's arguments.
            Mapped::Written(at) => {
                match self.tags.iter().find(|tag| tag.contains(at)) {
                    Some(tag) => Spot::Macro(*tag),
                    None => match self.find_block(at) {
                        Some(block) => Spot::Block {
                            at,
                            whole: block.whole,
                            word: block.word.clone(),
                        },
                        None => Spot::Written(at),
                    },
                }
            }
            Mapped::ByMacro(call) => Spot::Macro(call),
            Mapped::Nowhere => Spot::Nowhere,
        }
    }

    /// Where the compiled token `at` is.
    pub fn locate_token(&self, read: &RenderRead, at: At) -> Spot {
        self.locate(read, read.compiled.sql.span(at))
    }

    /// The narrowest Jinja block whose body holds the span.
    pub fn find_block(&self, span: TextSpan) -> Option<&JinjaBlock> {
        self.blocks
            .iter()
            .filter(|block| block.body.contains(span))
            .min_by_key(|block| block.body.len())
    }

    /// The Jinja block that is exactly the span.
    pub fn find_block_whole(&self, span: TextSpan) -> Option<&JinjaBlock> {
        self.blocks.iter().find(|block| block.whole == span)
    }

    /// Whether a Jinja block starts or ends inside `span` without the other end.
    pub fn cuts_a_block(&self, span: TextSpan) -> bool {
        self.blocks.iter().any(|block| {
            let overlaps = block.whole.start < span.end && span.start < block.whole.end;
            overlaps && !span.contains(block.whole) && !block.body.contains(span)
        })
    }

    pub fn line_of(&self, offset: usize) -> u64 {
        SqlText::new(self.template).line_column(offset).line
    }

    pub fn text(&self, span: TextSpan) -> &str {
        self.template.get(span.start..span.end).unwrap_or_default()
    }

    /// The white space of the line the offset is on.
    pub fn indent_at(&self, offset: usize) -> String {
        find_indent(self.template, offset).to_string()
    }

    pub fn word(&self, words: &str) -> String {
        self.file.words.write(words)
    }

    /// The text between two CTEs, as the file writes its commas: after the one before,
    /// or before the one after.
    pub fn separator(&self, indent: &str) -> String {
        match self.file.comma {
            CommaPosition::Trailing => format!(",\n\n{indent}"),
            CommaPosition::Leading => format!("\n\n{indent}, "),
        }
    }

    /// How CTEs are written into the place `slot` names, many at once or alone.
    pub fn chain_of(&self, slot: &Slot, order: usize) -> Chain {
        let sep = self.separator(&slot.indent);
        match slot.kind {
            SlotKind::After => Chain {
                order,
                head: sep.clone(),
                between: sep,
                tail: String::new(),
            },
            SlotKind::Before => Chain {
                order,
                head: String::new(),
                between: sep.clone(),
                tail: sep,
            },
            SlotKind::Alone => Chain {
                order,
                head: format!("{} ", self.word("with")),
                between: sep,
                tail: format!("\n\n{}", slot.indent),
            },
        }
    }

    /// The text of a CTE that reads `body`: `name as (` … `)`.
    pub fn describe_cte(&self, name: &str, body: &str, indent: &str) -> String {
        format!(
            "{name} {} (\n{body}\n{indent})",
            self.word("as"),
            name = name,
            body = body,
            indent = indent
        )
    }

    /// The call as a sentence names it: one line, not longer than 50 characters.
    pub fn show_call(&self, call: TextSpan) -> String {
        let shown = plain_line(self.text(call));
        match shown.chars().count() > 50 {
            true => format!("{}…", shown.chars().take(50).collect::<String>()),
            false => shown,
        }
    }

    /// Why `what` (a noun phrase) is not changed when it stands at `spot`; nothing
    /// when the file writes it itself.
    pub fn why_not_written(&self, spot: &Spot, what: &str) -> Option<String> {
        match spot {
            Spot::Written(_) => None,
            Spot::Macro(call) => Some(format!(
                "{what} is written by the macro call `{}`, not in this file",
                self.show_call(*call)
            )),
            Spot::Block { word, .. } => Some(format!(
                "{what} is inside a Jinja block (`{{% {} … %}}`), which can render another text",
                plain_line(word)
            )),
            Spot::Nowhere => Some(format!(
                "{what} is not written in this file: dbt puts it there"
            )),
        }
    }

    /// The offset in the template a spot starts at, when it has one.
    pub fn offset_of(&self, spot: &Spot) -> Option<usize> {
        match spot {
            Spot::Written(at) => Some(at.start),
            Spot::Macro(call) => Some(call.start),
            Spot::Block { at, .. } => Some(at.start),
            Spot::Nowhere => None,
        }
    }

    /// Why the model is not read: dbt puts text of its own in it.
    pub fn describe_dbt_text(&self) -> &'static str {
        "this model reads an ephemeral model, and dbt puts that model's SQL into this \
         one: dbt S2 does not change the structure of such a model"
    }
}

/// Where a CTE can be written into the model's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Slot {
    pub at: usize,
    pub kind: SlotKind,
    /// The indent of the CTEs.
    pub indent: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotKind {
    /// Right after the `)` of a CTE: `, name as (…)` goes there.
    After,
    /// Right before the name of the first CTE: `name as (…),` goes there.
    Before,
    /// Before a query that has no `with`: `with name as (…)` goes there.
    Alone,
}
