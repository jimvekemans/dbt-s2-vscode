//! The fork's warnings and errors, kept for the caller instead of printed: its own
//! summary names things that mean nothing in this product.

use std::sync::{Mutex, PoisonError};

use dbt_common::tracing::data_provider::DataProvider;
use dbt_common::tracing::fs_error_log::FsErrorLog;
use dbt_common::tracing::layer::TelemetryConsumer;
use dbt_telemetry::LogMessage;
use dbt_tracing::{LogRecordInfo, SeverityNumber};

/// The fork's code for "a relation a macro asked about has no columns"; callers say
/// it in their own words.
pub const COLUMNS_UNKNOWN_CODE: u32 = 1409;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLevel {
    Warning,
    Error,
}

/// One warning or error the fork logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineNote {
    pub level: NoteLevel,
    /// The fork's number, `dbt1409` without the prefix.
    pub code: Option<u32>,
    pub message: String,
}

static NOTES: Mutex<Vec<EngineNote>> = Mutex::new(Vec::new());

/// Every note logged since the last call.
pub fn take_engine_notes() -> Vec<EngineNote> {
    std::mem::take(&mut *NOTES.lock().unwrap_or_else(PoisonError::into_inner))
}

pub(crate) struct EngineNoteCollector;

impl TelemetryConsumer for EngineNoteCollector {
    fn is_span_enabled(&self, _span: &dbt_tracing::SpanStartInfo) -> bool {
        false
    }

    fn is_log_enabled(&self, log_record: &LogRecordInfo) -> bool {
        log_record.severity_number >= SeverityNumber::Warn
    }

    fn on_log_record(&self, log_record: &LogRecordInfo, _: &mut DataProvider<'_>) {
        let level = match log_record.severity_number >= SeverityNumber::Error {
            true => NoteLevel::Error,
            false => NoteLevel::Warning,
        };
        let code = match log_record.attributes.downcast_ref::<LogMessage>() {
            Some(logged) => logged.code,
            None => log_record
                .attributes
                .downcast_ref::<FsErrorLog>()
                .map(|logged| logged.get_fs_error().code as u32),
        };
        let note = EngineNote {
            level,
            code,
            message: log_record.body.trim().to_string(),
        };
        NOTES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(note);
    }
}
