//! Running scratch SQL: the statement under the cursor, with `ref` and `source` filled
//! in as the project names them, through the read-only guard.

use s2_draft::{
    FilledCall, ProjectNames, SqlReadiness, TextSpan, prepare_scratch_text,
};
use s2_sql::{SqlText, Utf16Position, split_statements};

use crate::analysis::Analysis;
use crate::scratch::prepare_project_names;

/// One statement of a scratch file, as it would be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchStatement {
    /// With `ref` and `source` filled in.
    pub sql: String,
    /// Where its first word is in the file.
    pub position: Utf16Position,
    /// Where its last word ends.
    pub end: Utf16Position,
    /// It holds Jinja other than `ref` and `source`, which a scratch file does not fill in.
    pub has_other_jinja: bool,
    /// Each `ref` and `source` filled in: the relation as SQL, and what it names.
    pub filled: Vec<(String, FilledCall)>,
}

/// Why a file has no statement to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoStatement {
    /// Only blanks and comments.
    Empty,
    /// A Jinja tag is not closed: no statement can be told apart yet.
    JinjaOpen,
}

impl NoStatement {
    pub fn describe(self) -> &'static str {
        match self {
            NoStatement::Empty => "There is no SQL statement in this file.",
            NoStatement::JinjaOpen => {
                "Not run: a Jinja tag in this file is not closed. Close it, then run the \
                 statement."
            }
        }
    }
}

/// Every statement of the file, in order; none while a Jinja tag is open.
pub fn gather_scratch_statements(
    text: &str,
    served: Option<&Analysis>,
) -> Vec<ScratchStatement> {
    let names = served.map(prepare_project_names).unwrap_or_default();
    read_scratch_statements(text, &names).unwrap_or_default()
}

/// Every statement of `text`, in order; positions are in `text`.
pub(crate) fn read_scratch_statements(
    text: &str,
    names: &ProjectNames,
) -> Result<Vec<ScratchStatement>, NoStatement> {
    let scratch = prepare_scratch_text(text, names);
    if scratch.readiness != SqlReadiness::Ready {
        return Err(NoStatement::JinjaOpen);
    }
    let original = SqlText::new(text);
    let statements = split_statements(&scratch.sql)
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
            let end = scratch
                .map
                .locate_in_original(TextSpan::new(
                    statement.span.end,
                    statement.span.end,
                ))
                .end;
            let has_other_jinja = scratch.placeholders.iter().any(|placeholder| {
                placeholder.start < statement.span.end
                    && statement.span.start < placeholder.end
            });
            let filled = scratch
                .filled
                .iter()
                .filter(|name| statement.span.contains(name.sql))
                .map(|name| {
                    let relation =
                        scratch.sql[name.sql.start..name.sql.end].to_string();
                    (relation, name.call.clone())
                })
                .collect();
            ScratchStatement {
                sql: statement.text,
                position: original.utf16_position(start),
                end: original.utf16_position(end),
                has_other_jinja,
                filled,
            }
        })
        .collect();
    Ok(statements)
}

/// The statement the cursor is in, from its first word to its `;`; outside any
/// statement, the nearest one above; with none above, the first one below. An error
/// only for a file without any statement.
pub fn find_scratch_statement(
    text: &str,
    at: Utf16Position,
    served: Option<&Analysis>,
) -> Result<ScratchStatement, NoStatement> {
    let names = served.map(prepare_project_names).unwrap_or_default();
    find_named_statement(text, at, &names)
}

/// As `find_scratch_statement`, with `ref` and `source` filled in from `names`: those
/// of another target.
pub fn find_named_statement(
    text: &str,
    at: Utf16Position,
    names: &ProjectNames,
) -> Result<ScratchStatement, NoStatement> {
    let statements = read_scratch_statements(text, names)?;
    let above = statements
        .iter()
        .rposition(|statement| statement.position <= at);
    statements
        .into_iter()
        .nth(above.unwrap_or(0))
        .ok_or(NoStatement::Empty)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_at(text: &str, line: u32, character: u32) -> Option<String> {
        find_scratch_statement(text, Utf16Position { line, character }, None)
            .ok()
            .map(|statement| statement.sql)
    }

    #[test]
    fn the_statement_the_cursor_is_in_runs() {
        let one_line = "select 'A'; select 'B'";
        assert_eq!(run_at(one_line, 0, 3).as_deref(), Some("select 'A'"));
        assert_eq!(run_at(one_line, 0, 10).as_deref(), Some("select 'A'"));
        assert_eq!(run_at(one_line, 0, 11).as_deref(), Some("select 'A'"));
        assert_eq!(run_at(one_line, 0, 14).as_deref(), Some("select 'B'"));
        let text = "-- opening comment\nselect 1;\n\n-- the second\nselect 2;\n\n";
        assert_eq!(
            run_at(text, 0, 5).as_deref(),
            Some("select 1"),
            "none above"
        );
        assert_eq!(
            run_at(text, 2, 0).as_deref(),
            Some("select 1"),
            "blank line"
        );
        assert_eq!(run_at(text, 3, 4).as_deref(), Some("select 1"), "comment");
        assert_eq!(run_at(text, 4, 0).as_deref(), Some("select 2"));
        assert_eq!(
            run_at(text, 6, 0).as_deref(),
            Some("select 2"),
            "below the last"
        );
        assert_eq!(run_at("-- nothing to run\n\n", 1, 0), None);
        let start = Utf16Position {
            line: 0,
            character: 0,
        };
        assert_eq!(
            find_scratch_statement("-- nothing to run\n\n", start, None),
            Err(NoStatement::Empty)
        );
        assert_eq!(
            find_scratch_statement("select 1;\nselect {{ ref('a'\n", start, None),
            Err(NoStatement::JinjaOpen)
        );
    }
}
