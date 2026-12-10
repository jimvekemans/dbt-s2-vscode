//! The one-line header above a result: what ran and how it ended.

use std::time::Duration;

use s2_warehouse::{QueryResult, StoppedBy, WarehouseError, describe_duration};

/// What ran: the segments before the outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderFacts {
    pub model: String,
    pub cte: Option<String>,
    pub target: String,
    /// `incremental run` or `full refresh`; incremental models only.
    pub variant: Option<String>,
    /// `2 tables from the shared build (run), 1 computed on the fly`.
    pub substitutions: Option<String>,
    pub saved: SavedState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedState {
    Saved,
    /// The editor holds changes that are not saved: the saved file ran.
    UnsavedChanges,
}

/// How a preview ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewEnd {
    Rows {
        shown: usize,
        more: MoreRows,
        elapsed: Duration,
    },
    SizeLimit {
        shown: usize,
        max_bytes: usize,
        elapsed: Duration,
    },
    Cancelled {
        after: Duration,
    },
    TimeLimit {
        timeout_seconds: u64,
    },
    Rejected {
        after: Duration,
    },
    NotSent,
    /// The run it belongs to stopped before it.
    NotRun,
    ConnectionLost {
        after: Duration,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreRows {
    No,
    Exist,
}

impl PreviewEnd {
    /// `max_rows` were asked for; the statement fetched one more when more exist.
    pub fn of_rows(
        result: &QueryResult,
        max_rows: usize,
        max_bytes: usize,
    ) -> PreviewEnd {
        let shown = result.rows.min(max_rows);
        match result.stopped_by {
            StoppedBy::ByteCap => PreviewEnd::SizeLimit {
                shown,
                max_bytes,
                elapsed: result.elapsed,
            },
            StoppedBy::RowCap => PreviewEnd::Rows {
                shown,
                more: MoreRows::Exist,
                elapsed: result.elapsed,
            },
            StoppedBy::EndOfResult => PreviewEnd::Rows {
                shown,
                more: match result.rows > max_rows {
                    true => MoreRows::Exist,
                    false => MoreRows::No,
                },
                elapsed: result.elapsed,
            },
        }
    }

    pub fn of_error(
        error: &WarehouseError,
        after: Duration,
        timeout_seconds: u64,
    ) -> PreviewEnd {
        match error {
            WarehouseError::Cancelled => PreviewEnd::Cancelled { after },
            WarehouseError::TimedOut { .. } => {
                PreviewEnd::TimeLimit { timeout_seconds }
            }
            WarehouseError::Rejected { .. } => PreviewEnd::Rejected { after },
            _ => PreviewEnd::ConnectionLost { after },
        }
    }
}

/// Segments joined by ` · `: scope, model, target, variant, outcome, substitutions,
/// saved state.
pub fn render_result_header(facts: &HeaderFacts, end: &PreviewEnd) -> String {
    let mut segments: Vec<String> = Vec::new();
    if let Some(cte) = &facts.cte {
        segments.push(cte.clone());
    }
    segments.push(facts.model.clone());
    segments.push(facts.target.clone());
    if let Some(variant) = &facts.variant {
        segments.push(variant.clone());
    }
    match end {
        PreviewEnd::Rows {
            shown,
            more,
            elapsed,
        } => {
            let rows = describe_rows(*shown);
            segments.push(match more {
                MoreRows::Exist => format!("{rows}, more exist"),
                MoreRows::No => rows,
            });
            segments.push(describe_duration(*elapsed));
        }
        PreviewEnd::SizeLimit {
            shown,
            max_bytes,
            elapsed,
        } => {
            segments.push(format!(
                "{}, stopped at {}",
                describe_rows(*shown),
                describe_size(*max_bytes)
            ));
            segments.push(describe_duration(*elapsed));
        }
        PreviewEnd::Cancelled { after } => {
            segments.push(format!("cancelled after {}", describe_duration(*after)))
        }
        PreviewEnd::TimeLimit { timeout_seconds } => {
            segments.push(format!("stopped after {timeout_seconds} s (time limit)"))
        }
        PreviewEnd::Rejected { after } => {
            segments.push(format!("failed after {}", describe_duration(*after)))
        }
        PreviewEnd::NotSent => segments.push("not sent".to_string()),
        PreviewEnd::NotRun => segments.push("not run".to_string()),
        PreviewEnd::ConnectionLost { after } => segments.push(format!(
            "connection lost after {}",
            describe_duration(*after)
        )),
    }
    if let Some(substitutions) = &facts.substitutions
        && !matches!(end, PreviewEnd::NotSent | PreviewEnd::NotRun)
    {
        segments.push(substitutions.clone());
    }
    if facts.saved == SavedState::UnsavedChanges {
        segments.push("last saved version".to_string());
    }
    segments.join(" · ")
}

/// `1 row`, `1,204 rows`.
pub fn describe_rows(rows: usize) -> String {
    match rows {
        1 => "1 row".to_string(),
        _ => format!("{} rows", group_thousands(rows)),
    }
}

/// `16 MB` for 16 MiB.
pub fn describe_size(bytes: usize) -> String {
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    match megabytes.fract() == 0.0 {
        true => format!("{} MB", megabytes as u64),
        false => format!("{megabytes:.1} MB"),
    }
}

pub fn group_thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// How the driver ends the statement it wraps to ask for columns only; the engine's
/// `near` text can hold it.
pub(crate) const DRIVER_WRAPPER_END: &str = ") AS subquery LIMIT 0";

/// The engine's message as a diagnostic shows it: `… (SingleStore 1054)`, without
/// the MySQL manual's boilerplate and the statement's own line number.
pub fn describe_rejection(code: i32, message: &str) -> String {
    const MANUAL: &str = "check the manual that corresponds to your MySQL server \
                          version for the right syntax to use near ";
    let text = match message.find(MANUAL) {
        Some(at) => {
            let near = &message[at + MANUAL.len()..];
            let near = match near.rfind(" at line ") {
                Some(line) => &near[..line],
                None => near,
            };
            let near = match near.strip_suffix(&format!("{DRIVER_WRAPPER_END}'")) {
                Some(inside) => format!("{inside}'"),
                None => near.to_string(),
            };
            format!("Syntax error near {near}")
        }
        None => message.trim().to_string(),
    };
    format!("{text} (SingleStore {code})")
}
