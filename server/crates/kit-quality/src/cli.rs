//! The command line, read by hand: four flags do not need a framework.

use std::path::PathBuf;
use std::slice::Iter;

use crate::errors::UsageError;

/// The baseline of a root, when `--baseline` does not say.
pub const DEFAULT_BASELINE_FILE: &str = "quality-baseline.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
}

/// Verify the code against the baseline, or write the baseline from the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Verify,
    UpdateBaseline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub root: PathBuf,
    pub baseline: Option<PathBuf>,
    pub format: OutputFormat,
    pub mode: Mode,
}

impl Options {
    pub fn baseline_path(&self) -> PathBuf {
        self.baseline
            .clone()
            .unwrap_or_else(|| self.root.join(DEFAULT_BASELINE_FILE))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Run(Options),
}

pub fn parse_args(args: &[String]) -> Result<Command, UsageError> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Command::Help);
    }
    let mut options = Options {
        root: PathBuf::from("."),
        baseline: None,
        format: OutputFormat::Text,
        mode: Mode::Verify,
    };
    let mut rest = args.iter();
    while let Some(argument) = rest.next() {
        let (flag, inline) = split_flag(argument);
        match (flag, inline) {
            ("--root", inline) => {
                options.root = PathBuf::from(value_of(flag, inline, &mut rest)?)
            }
            ("--baseline", inline) => {
                options.baseline =
                    Some(PathBuf::from(value_of(flag, inline, &mut rest)?));
            }
            ("--format", inline) => {
                options.format = parse_format(&value_of(flag, inline, &mut rest)?)?
            }
            ("--update-baseline", None) => options.mode = Mode::UpdateBaseline,
            _ => {
                return Err(UsageError::UnknownArgument {
                    argument: argument.clone(),
                });
            }
        }
    }
    Ok(Command::Run(options))
}

/// `--root=x` is `("--root", Some("x"))`.
fn split_flag(argument: &str) -> (&str, Option<String>) {
    match argument.split_once('=') {
        Some((flag, value)) if flag.starts_with("--") => {
            (flag, Some(value.to_string()))
        }
        _ => (argument, None),
    }
}

fn value_of(
    flag: &str,
    inline: Option<String>,
    rest: &mut Iter<String>,
) -> Result<String, UsageError> {
    match (inline, rest.as_slice().first()) {
        (Some(value), _) => Ok(value),
        (None, Some(next)) if !next.starts_with("--") => {
            rest.next();
            Ok(next.clone())
        }
        _ => Err(UsageError::MissingValue {
            flag: flag.to_string(),
        }),
    }
}

fn parse_format(given: &str) -> Result<OutputFormat, UsageError> {
    match given {
        "text" => Ok(OutputFormat::Text),
        "json" => Ok(OutputFormat::Json),
        other => Err(UsageError::UnknownFormat {
            given: other.to_string(),
        }),
    }
}
