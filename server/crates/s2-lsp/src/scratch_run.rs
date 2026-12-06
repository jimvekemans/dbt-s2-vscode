//! Running scratch SQL: the statement under the cursor, with `ref` and `source` filled
//! in as the project names them, through the read-only guard.

use s2_draft::{SqlReadiness, TextSpan, prepare_scratch_text};
use s2_sql::{SqlText, split_statements};

use crate::analysis::Analysis;
use crate::scratch::prepare_project_names;

/// One statement of a scratch file, as it would be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchStatement {
    /// With `ref` and `source` filled in.
    pub sql: String,
    /// Where it starts in the file, 0-based.
    pub line: u32,
    /// It holds Jinja other than `ref` and `source`, which a scratch file does not fill in.
    pub has_other_jinja: bool,
}

/// Every statement of the file, in order; none while a Jinja tag is open.
pub fn gather_scratch_statements(
    text: &str,
    served: Option<&Analysis>,
) -> Vec<ScratchStatement> {
    let names = served.map(prepare_project_names).unwrap_or_default();
    let scratch = prepare_scratch_text(text, &names);
    if scratch.readiness != SqlReadiness::Ready {
        return Vec::new();
    }
    let original = SqlText::new(text);
    split_statements(&scratch.sql)
        .into_iter()
        .filter(|statement| !statement.text.trim().is_empty())
        .map(|statement| {
            let start = scratch
                .map
                .locate_in_original(TextSpan::new(
                    statement.span.start,
                    statement.span.start,
                ))
                .start;
            let has_other_jinja = scratch.placeholders.iter().any(|placeholder| {
                placeholder.start < statement.span.end
                    && statement.span.start < placeholder.end
            });
            ScratchStatement {
                sql: statement.text,
                line: original.utf16_position(start).line,
                has_other_jinja,
            }
        })
        .collect()
}

/// The statement on the cursor's line or the last one starting before it.
pub fn find_scratch_statement(
    text: &str,
    line: u32,
    served: Option<&Analysis>,
) -> Option<ScratchStatement> {
    gather_scratch_statements(text, served)
        .into_iter()
        .take_while(|statement| statement.line <= line)
        .last()
}
