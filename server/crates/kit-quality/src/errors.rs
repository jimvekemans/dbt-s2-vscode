//! The ways the gate fails to do its work: a file it cannot read, source it cannot parse,
//! a baseline that is missing or malformed, a command line it does not understand.

use std::path::PathBuf;

use thiserror::Error;

/// Every one of these ends the run with exit code 2: the gate did not get to a verdict.
#[derive(Debug, Error)]
pub enum GateError {
    #[error("cannot read {path}: {source}")]
    Unreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot write {path}: {source}")]
    Unwritable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{file}:{line}:{column}: syn cannot parse this Rust: {message}")]
    Unparsable {
        file: String,
        line: usize,
        column: usize,
        message: String,
    },
    #[error("{path}:{line}: {problem}")]
    BadBaseline {
        path: PathBuf,
        line: usize,
        problem: BaselineProblem,
    },
    #[error("no baseline at {path}: create it with --update-baseline")]
    NoBaseline { path: PathBuf },
    #[error("no Rust files under {root}: --root is the folder that holds crates/")]
    NoRustFiles { root: PathBuf },
    #[error("{0}")]
    Usage(#[from] UsageError),
}

/// A command line that cannot be run. Its message says what to type instead.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum UsageError {
    #[error("unknown argument '{argument}'. Try: quality-gate --help")]
    UnknownArgument { argument: String },
    #[error("{flag} needs a value. Try: quality-gate --help")]
    MissingValue { flag: String },
    #[error("--format is 'text' or 'json', not '{given}'. Try: quality-gate --help")]
    UnknownFormat { given: String },
}

/// What is wrong with one line of a baseline.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum BaselineProblem {
    #[error("expected 4 columns separated by ' | ', found {found}")]
    WrongColumnCount { found: usize },
    #[error("'{given}' is not a check")]
    UnknownCheck { given: String },
    #[error("'{given}' is not a number")]
    NotANumber { given: String },
    #[error("this check, file and item are in the baseline twice")]
    Duplicate,
}
