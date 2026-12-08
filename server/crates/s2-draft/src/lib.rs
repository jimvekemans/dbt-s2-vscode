//! Jinja read as text: its tags, the ones that are not complete, and scratch SQL with
//! `ref` and `source` filled in (pure, no engine).

mod check;
mod scan;
mod scratch;

#[cfg(test)]
mod tests;

pub use s2_sql::{TextFix, TextSpan};

pub use check::{
    BLOCK_WORDS, check_chains, check_jinja, describe_unknown_macro, suggest_name,
};
pub use scan::scan_jinja;
pub use scratch::{
    FilledCall, FilledName, JINJA_PLACEHOLDER, PositionMap, ProjectNames, ScratchModel,
    ScratchSource, ScratchText, SqlReadiness, prepare_scratch_text,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Hint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKind {
    /// `{{ … }}`
    Expression,
    /// `{% … %}`
    Statement,
    /// `{# … #}`
    Comment,
}

impl TagKind {
    pub fn opening(self) -> &'static str {
        match self {
            TagKind::Expression => "{{",
            TagKind::Statement => "{%",
            TagKind::Comment => "{#",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closing {
    Closed,
    /// The text ends, or another tag opens, before this one closes.
    Unclosed,
}

/// A positional argument of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallArgument {
    /// A quoted string; `at` is inside the quotes.
    Text {
        value: String,
        at: TextSpan,
    },
    Other {
        at: TextSpan,
    },
}

/// `name(…)` inside a tag; a dotted name is one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalledName {
    pub name: String,
    pub at: TextSpan,
    pub arguments: Vec<CallArgument>,
    /// From the name to the closing parenthesis.
    pub call: TextSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JinjaTag {
    pub kind: TagKind,
    /// From the opening to the closing delimiter; to where the scan gave up when
    /// unclosed.
    pub span: TextSpan,
    /// Inside the delimiters and whitespace-control signs.
    pub inner: TextSpan,
    pub closing: Closing,
    /// The first word of a statement tag: `if`, `endif`, `set`, …
    pub block_word: Option<String>,
    pub block_role: BlockRole,
    pub calls: Vec<CalledName>,
}

impl JinjaTag {
    /// The two characters that open the tag.
    pub fn opening(&self) -> TextSpan {
        TextSpan::new(self.span.start, self.span.start + 2)
    }
}

/// What a statement tag does to the blocks around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockRole {
    /// `{% if %}`, `{% for %}`, the block form `{% set x %}`, …
    Opens,
    /// `{% endif %}`, `{% endfor %}`, …
    Closes,
    None,
}

/// Tags in text order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JinjaScan {
    pub tags: Vec<JinjaTag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JinjaProblem {
    pub severity: Severity,
    pub message: String,
    pub at: TextSpan,
    pub fix: Option<TextFix>,
}
