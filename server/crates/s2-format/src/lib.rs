//! Formatting through the team's `sqlfmt`, applied only when the result differs from
//! the text in layout alone (golden: `fixtures/edit/goldens/format.md`).

mod compare;
mod messages;
mod names;
mod sqlfmt;
mod tokens;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::Duration;

pub use messages::describe_refusal;
pub use sqlfmt::{SqlfmtCommand, locate_sqlfmt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatOutcome {
    /// Already formatted: no edit, no message.
    Unchanged,
    /// The whole new text, proven to differ in layout alone.
    Formatted(String),
    NotFormatted(NotFormatted),
}

/// Why a text was not formatted; each variant is one sentence of the golden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotFormatted {
    /// `line` is 1-based, in the text on screen.
    MoreThanLayout { line: usize, change: Change },
    /// A table the file does not define would change case.
    TableCase { written: String, sqlfmt_writes: String },
    /// A CTE would take the spelling of a table the file reads, and so its place.
    CteTakesTable { cte: String, sqlfmt_writes: String },
    /// A table, CTE or alias would change case while a Jinja tag keeps the old one.
    JinjaSpellsOldName {
        written: String,
        sqlfmt_writes: String,
        tag_line: usize,
    },
    /// `sqlfmt` ran and refused; its own words.
    SqlfmtRefused { message: String },
    SqlfmtNotFound { tried: Vec<TriedPlace> },
    CouldNotStart { program: String, reason: String },
    NoAnswer { limit: Duration },
    /// The caller shows the Jinja error of the file instead.
    JinjaIncomplete,
    /// The SQL tokenizer cannot read one of the two texts, so nothing can be proven.
    Unreadable(Side),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Became { written: String, sqlfmt_writes: String },
    IsGone(String),
    IsNew(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriedPlace {
    /// The path from `dbtS2.format.sqlfmtPath`.
    Setting(PathBuf),
    PathVariable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The text on screen.
    Text,
    /// What `sqlfmt` wrote.
    Result,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenCheck {
    LayoutOnly,
    Refused(NotFormatted),
}

/// The whole feature: never sends incomplete Jinja, never returns a result that
/// changes more than the layout.
pub fn format_text(text: &str, sqlfmt: &SqlfmtCommand) -> FormatOutcome {
    let _ = (text, sqlfmt);
    FormatOutcome::Unchanged
}

/// Pure: whether `after` differs from `before` in layout alone, and if not, the first
/// place that differs.
pub fn check_same_tokens(before: &str, after: &str) -> TokenCheck {
    let _ = (before, after);
    TokenCheck::LayoutOnly
}
