//! Format Document through the project's `sqlfmt`: the command the options describe and
//! the verdict on one text, for the editor's request and for `dbt-s2 format` alike.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use s2_format::{
    FormatOutcome, NotFormatted, SqlfmtCommand, format_text_unless_stopped,
    locate_sqlfmt,
};
use s2_sql::SqlText;

use crate::protocol::{
    FormatDocumentResult, FormatOptions, TextEditView, TextPosition, TextRange,
};

/// Format Document asked for by hand gets this long.
pub const BY_HAND_LIMIT: Duration = Duration::from_secs(10);
/// Format on save gets this long; after it the save goes through unformatted.
pub const ON_SAVE_LIMIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occasion {
    ByHand,
    OnSave,
}

/// `sqlfmt` from the setting or the PATH, with the setting's arguments, started in
/// `folder` so that it reads the project's `pyproject.toml`.
pub fn prepare_sqlfmt_command(
    options: &FormatOptions,
    folder: &Path,
    occasion: Occasion,
) -> Result<SqlfmtCommand, NotFormatted> {
    let setting = Some(Path::new(&options.sqlfmt_path))
        .filter(|path| !path.as_os_str().is_empty());
    let path_variable = std::env::var_os("PATH");
    let program = locate_sqlfmt(setting, path_variable.as_deref())?;
    let limit = match (occasion, options.time_limits_ms) {
        (Occasion::ByHand, Some(limits)) => Duration::from_millis(limits.by_hand),
        (Occasion::OnSave, Some(limits)) => Duration::from_millis(limits.on_save),
        (Occasion::ByHand, None) => BY_HAND_LIMIT,
        (Occasion::OnSave, None) => ON_SAVE_LIMIT,
    };
    Ok(SqlfmtCommand::new(program)
        .with_arguments(options.sqlfmt_args.iter().cloned())
        .in_folder(folder)
        .with_time_limit(limit))
}

/// The verdict on the text of the file at `path`: a file that is not SQL is left as
/// it is. `None` once `stop` is set.
pub fn format_file_text(
    path: &Path,
    text: &str,
    command: &Result<SqlfmtCommand, NotFormatted>,
    stop: &AtomicBool,
) -> Option<FormatOutcome> {
    if !is_sql_file(path) {
        return Some(FormatOutcome::Unchanged);
    }
    match command {
        Ok(command) => format_text_unless_stopped(text, command, stop),
        Err(reason) => Some(FormatOutcome::NotFormatted(reason.clone())),
    }
}

pub fn is_sql_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "sql")
}

/// One edit that replaces the whole of `text`.
pub fn prepare_format_result(
    text: &str,
    outcome: FormatOutcome,
) -> FormatDocumentResult {
    match outcome {
        FormatOutcome::Unchanged => FormatDocumentResult::Unchanged,
        FormatOutcome::Formatted(written) => FormatDocumentResult::Formatted {
            edits: vec![TextEditView {
                range: whole_range(text),
                new_text: written,
            }],
        },
        FormatOutcome::NotFormatted(reason) => FormatDocumentResult::NotFormatted {
            message: s2_format::describe_refusal(&reason),
        },
    }
}

fn whole_range(text: &str) -> TextRange {
    let end = SqlText::new(text).utf16_position(text.len());
    TextRange {
        start: TextPosition::default(),
        end: TextPosition {
            line: end.line,
            character: end.character,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::FormatTimeLimits;

    fn options_with(program: &Path) -> FormatOptions {
        FormatOptions {
            sqlfmt_path: program.display().to_string(),
            ..FormatOptions::default()
        }
    }

    #[test]
    fn by_hand_gets_ten_seconds_and_on_save_three() {
        let options = options_with(Path::new("/bin/sh"));
        let folder = Path::new("/");
        let by_hand = prepare_sqlfmt_command(&options, folder, Occasion::ByHand);
        let on_save = prepare_sqlfmt_command(&options, folder, Occasion::OnSave);
        assert_eq!(by_hand.unwrap().time_limit(), Duration::from_secs(10));
        assert_eq!(on_save.unwrap().time_limit(), Duration::from_secs(3));
        let shortened = FormatOptions {
            time_limits_ms: Some(FormatTimeLimits {
                by_hand: 500,
                on_save: 100,
            }),
            ..options
        };
        let on_save = prepare_sqlfmt_command(&shortened, folder, Occasion::OnSave);
        assert_eq!(on_save.unwrap().time_limit(), Duration::from_millis(100));
    }

    #[test]
    fn a_file_that_is_not_sql_is_unchanged() {
        let never = AtomicBool::new(false);
        let missing = Err(NotFormatted::SqlfmtNotFound { tried: Vec::new() });
        let outcome =
            format_file_text(Path::new("models/x.yml"), "a:  b\n", &missing, &never);
        assert_eq!(outcome, Some(FormatOutcome::Unchanged));
    }

    #[test]
    fn the_edit_replaces_the_whole_text() {
        let text = "select 1\nfrom t";
        let result =
            prepare_format_result(text, FormatOutcome::Formatted("x".to_string()));
        let FormatDocumentResult::Formatted { edits } = result else {
            panic!("{result:?}");
        };
        assert_eq!(
            edits[0].range.end,
            TextPosition {
                line: 1,
                character: 6
            }
        );
    }
}
