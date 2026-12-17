//! Two decorators over the port: the statement log, and `--print-sql`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arrow::datatypes::Schema;
use s2_catalog::ConversionLevel;

use crate::{
    CancelOutcome, Channel, QueryLimits, QueryResult, ReadOnlySql, ResultShape,
    StoppedBy, Warehouse, WarehouseError,
};

/// Plain SQL, a comment header per statement, every statement ending in `;`.
#[derive(Debug)]
pub struct StatementLog {
    path: PathBuf,
    file: Mutex<File>,
}

impl StatementLog {
    /// Appends; creates the file (mode 0600) and its folder when missing.
    pub fn open(path: &Path) -> std::io::Result<StatementLog> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(path)?;
        Ok(StatementLog {
            path: path.to_path_buf(),
            file: Mutex::new(file),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Never fails the statement: a log that cannot be written is skipped.
    pub fn append(&self, channel: Channel, kind: &str, sql: &str) {
        let entry = format!(
            "-- {} · {} · {}\n{};\n\n",
            format_utc(SystemTime::now()),
            channel.name(),
            kind,
            sql.trim_end()
        );
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(entry.as_bytes());
        }
    }
}

/// Appends every statement to the log before it is sent.
pub struct LoggedWarehouse<W> {
    inner: W,
    log: Arc<StatementLog>,
}

impl<W: Warehouse> LoggedWarehouse<W> {
    pub fn new(inner: W, log: Arc<StatementLog>) -> LoggedWarehouse<W> {
        LoggedWarehouse { inner, log }
    }

    pub fn inner(&self) -> &W {
        &self.inner
    }
}

impl<W: Warehouse> Warehouse for LoggedWarehouse<W> {
    fn query(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
        limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError> {
        self.log
            .append(channel, statement.kind().name(), statement.as_str());
        self.inner.query(statement, channel, limits)
    }

    fn describe(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
    ) -> Result<ResultShape, WarehouseError> {
        let kind = format!("{} (columns only)", statement.kind().name());
        self.log.append(channel, &kind, statement.as_str());
        self.inner.describe(statement, channel)
    }

    fn cancel_running(
        &self,
        channel: Channel,
    ) -> Result<CancelOutcome, WarehouseError> {
        self.inner.cancel_running(channel)
    }

    fn close(&self) -> Result<(), WarehouseError> {
        self.inner.close()
    }

    fn close_session(&self, channel: Channel) -> Result<(), WarehouseError> {
        self.inner.close_session(channel)
    }

    fn conversion_level(&self) -> Option<ConversionLevel> {
        self.inner.conversion_level()
    }
}

/// `--print-sql`: writes each statement, ending in `;`, and never connects. Every
/// answer is empty.
pub struct PrintSqlWarehouse<Out> {
    out: Mutex<Out>,
}

impl<Out: Write + Send> PrintSqlWarehouse<Out> {
    pub fn new(out: Out) -> PrintSqlWarehouse<Out> {
        PrintSqlWarehouse {
            out: Mutex::new(out),
        }
    }

    pub fn into_inner(self) -> Out {
        self.out
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn print(&self, statement: &ReadOnlySql) {
        if let Ok(mut out) = self.out.lock() {
            let _ = writeln!(out, "{};", statement.as_str().trim_end());
            let _ = out.flush();
        }
    }
}

impl<Out: Write + Send> Warehouse for PrintSqlWarehouse<Out> {
    fn query(
        &self,
        statement: &ReadOnlySql,
        _channel: Channel,
        _limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError> {
        self.print(statement);
        Ok(QueryResult {
            schema: Arc::new(Schema::empty()),
            batches: Vec::new(),
            rows: 0,
            bytes: 0,
            stopped_by: StoppedBy::EndOfResult,
            elapsed: Duration::ZERO,
        })
    }

    fn describe(
        &self,
        statement: &ReadOnlySql,
        _channel: Channel,
    ) -> Result<ResultShape, WarehouseError> {
        self.print(statement);
        Ok(ResultShape {
            schema: Arc::new(Schema::empty()),
        })
    }

    fn cancel_running(
        &self,
        _channel: Channel,
    ) -> Result<CancelOutcome, WarehouseError> {
        Ok(CancelOutcome::NothingRunning)
    }

    fn close(&self) -> Result<(), WarehouseError> {
        Ok(())
    }

    fn close_session(&self, _channel: Channel) -> Result<(), WarehouseError> {
        Ok(())
    }
}

/// `2026-12-04 10:14:03 UTC`.
fn format_utc(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let in_day = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        in_day / 3600,
        in_day % 3600 / 60,
        in_day % 60
    )
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_in_utc() {
        let time = UNIX_EPOCH + Duration::from_secs(1_796_379_243);
        assert_eq!(format_utc(time), "2026-12-04 10:14:03 UTC");
        assert_eq!(format_utc(UNIX_EPOCH), "1970-01-01 00:00:00 UTC");
    }
}
