//! Logging facade that writes to stderr and an optional JSON-lines file, and never
//! changes control flow.
//!
//! It does not use `tracing`: the dbt engine owns the global `tracing` subscriber.

use std::fmt::Display;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogSettings {
    pub min_level: Level,
    pub json_lines_file: Option<PathBuf>,
}

impl Default for LogSettings {
    fn default() -> Self {
        LogSettings {
            min_level: Level::Info,
            json_lines_file: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("cannot open log file {path}: {source}")]
    OpenFile {
        path: PathBuf,
        source: std::io::Error,
    },
}

pub type Fields<'a> = &'a [(&'a str, &'a dyn Display)];

pub fn init(settings: LogSettings) -> Result<(), LogError> {
    let _ = settings;
    Ok(()) // dummy
}

pub fn debug(message: &str, fields: Fields) {
    log(Level::Debug, message, fields);
}

pub fn info(message: &str, fields: Fields) {
    log(Level::Info, message, fields);
}

pub fn warn(message: &str, fields: Fields) {
    log(Level::Warn, message, fields);
}

pub fn error(message: &str, fields: Fields) {
    log(Level::Error, message, fields);
}

pub fn log(level: Level, message: &str, fields: Fields) {
    let _ = (level, message, fields); // dummy
}
