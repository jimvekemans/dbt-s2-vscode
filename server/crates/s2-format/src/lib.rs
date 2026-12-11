//! Formatting through the project's `sqlfmt`, applied only when the result differs from
//! the text in layout alone (golden: `fixtures/edit/goldens/format.md`).

mod comments;
mod compare;
mod messages;
mod names;
mod sqlfmt;
mod tokens;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use s2_draft::{Severity, check_jinja, scan_jinja};

use comments::find_comment_change;
use compare::{Units, find_first_change, read_units};
use names::check_name_case;
use sqlfmt::{SqlfmtAnswer, run_sqlfmt};
use tokens::RefusalReason;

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
    MoreThanLayout {
        line: usize,
        change: Change,
    },
    /// A table the file does not define would change case.
    TableCase {
        written: String,
        sqlfmt_writes: String,
    },
    /// A CTE would take the spelling of a table the file reads, and so its place.
    CteTakesTable {
        cte: String,
        sqlfmt_writes: String,
    },
    /// A table, CTE or alias would change case while a Jinja tag keeps the old one.
    JinjaSpellsOldName {
        written: String,
        sqlfmt_writes: String,
        tag_line: usize,
    },
    /// `sqlfmt` ran and refused; its own words.
    SqlfmtRefused {
        message: String,
    },
    SqlfmtNotFound {
        tried: Vec<TriedPlace>,
    },
    CouldNotStart {
        program: String,
        reason: String,
    },
    NoAnswer {
        limit: Duration,
    },
    /// The caller shows the Jinja error of the file instead.
    JinjaIncomplete,
    /// The SQL tokenizer cannot read one of the two texts, so nothing can be proven.
    Unreadable(Side),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Became {
        written: String,
        sqlfmt_writes: String,
    },
    IsGone(String),
    IsNew(String),
    /// Out of its place: past SQL words when it is pinned, past a Jinja tag, or past
    /// another comment.
    Moved {
        moved: String,
        past: String,
    },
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
    let never = AtomicBool::new(false);
    format_text_unless_stopped(text, sqlfmt, &never)
        .expect("a run nobody can stop is never stopped")
}

/// [`format_text`], for a caller that may give up: once `stop` is set, `sqlfmt` is
/// killed and reaped and the answer is `None`.
pub fn format_text_unless_stopped(
    text: &str,
    sqlfmt: &SqlfmtCommand,
    stop: &AtomicBool,
) -> Option<FormatOutcome> {
    let jinja_problems = check_jinja(&scan_jinja(text));
    if jinja_problems
        .iter()
        .any(|problem| problem.severity == Severity::Error)
    {
        return Some(FormatOutcome::NotFormatted(NotFormatted::JinjaIncomplete));
    }
    let before = match read_units(text) {
        Ok(units) => units,
        Err(reason) => {
            let reason = describe_unreadable(reason, Side::Text);
            return Some(FormatOutcome::NotFormatted(reason));
        }
    };
    let written = match run_sqlfmt(text, sqlfmt, stop) {
        SqlfmtAnswer::Wrote(written) => written,
        SqlfmtAnswer::Refused(reason) => {
            return Some(FormatOutcome::NotFormatted(reason));
        }
        SqlfmtAnswer::Stopped => return None,
    };
    if written == text {
        return Some(FormatOutcome::Unchanged);
    }
    Some(match compare_units(text, &before, &written) {
        TokenCheck::LayoutOnly => FormatOutcome::Formatted(written),
        TokenCheck::Refused(reason) => FormatOutcome::NotFormatted(reason),
    })
}

/// Pure: whether `after` differs from `before` in layout alone, and if not, the first
/// place that differs or the name whose case matters.
pub fn check_same_tokens(before: &str, after: &str) -> TokenCheck {
    match read_units(before) {
        Ok(units) => compare_units(before, &units, after),
        Err(reason) => TokenCheck::Refused(describe_unreadable(reason, Side::Text)),
    }
}

/// The SQL in place, then the comments that may move, then the names whose case
/// matters.
fn compare_units(before_text: &str, before: &Units, after_text: &str) -> TokenCheck {
    let after = match read_units(after_text) {
        Ok(units) => units,
        Err(_) => return TokenCheck::Refused(NotFormatted::Unreadable(Side::Result)),
    };
    let change =
        find_first_change(before_text, &before.sql, &after.sql, &after.comments)
            .or_else(|| find_comment_change(before_text, before, &after));
    if let Some((line, change)) = change {
        return TokenCheck::Refused(NotFormatted::MoreThanLayout { line, change });
    }
    match check_name_case(before_text, &before.sql, &after.sql) {
        Some(reason) => TokenCheck::Refused(reason),
        None => TokenCheck::LayoutOnly,
    }
}

fn describe_unreadable(reason: RefusalReason, side: Side) -> NotFormatted {
    match (reason, side) {
        (
            RefusalReason::UnclosedJinjaTag | RefusalReason::UnclosedRawBlock,
            Side::Text,
        ) => NotFormatted::JinjaIncomplete,
        _ => NotFormatted::Unreadable(side),
    }
}
