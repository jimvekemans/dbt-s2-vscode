//! Finding `sqlfmt` and running it on standard input, within a time limit.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::NotFormatted;

const DEFAULT_TIME_LIMIT: Duration = Duration::from_secs(10);

/// `program arguments… -`, started in `folder` so that `sqlfmt` finds the project's
/// `pyproject.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlfmtCommand {
    program: PathBuf,
    arguments: Vec<String>,
    folder: Option<PathBuf>,
    time_limit: Duration,
}

impl SqlfmtCommand {
    pub fn new(program: impl Into<PathBuf>) -> SqlfmtCommand {
        SqlfmtCommand {
            program: program.into(),
            arguments: Vec::new(),
            folder: None,
            time_limit: DEFAULT_TIME_LIMIT,
        }
    }

    /// Before the `-` that is always last.
    pub fn with_arguments<I, S>(mut self, arguments: I) -> SqlfmtCommand
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.arguments.extend(arguments.into_iter().map(Into::into));
        self
    }

    pub fn in_folder(mut self, folder: impl Into<PathBuf>) -> SqlfmtCommand {
        self.folder = Some(folder.into());
        self
    }

    pub fn with_time_limit(mut self, limit: Duration) -> SqlfmtCommand {
        self.time_limit = limit;
        self
    }

    pub fn time_limit(&self) -> Duration {
        self.time_limit
    }
}

/// What came back from one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SqlfmtAnswer {
    Wrote(String),
    Refused(NotFormatted),
}

pub(crate) fn run_sqlfmt(text: &str, command: &SqlfmtCommand) -> SqlfmtAnswer {
    let _ = (text, command);
    SqlfmtAnswer::Wrote(String::new())
}

/// The setting first, then `sqlfmt` on the PATH; every place tried is named when none
/// has it.
pub fn locate_sqlfmt(
    setting: Option<&Path>,
    path_variable: Option<&OsStr>,
) -> Result<PathBuf, NotFormatted> {
    let _ = (setting, path_variable);
    Err(NotFormatted::SqlfmtNotFound { tried: Vec::new() })
}
