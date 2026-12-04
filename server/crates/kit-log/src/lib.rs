//! Logging facade that writes to stderr and an optional JSON-lines file, and never
//! changes control flow.
//!
//! It does not use `tracing`: the dbt engine owns the global `tracing` subscriber.

use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }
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

type Sink = Box<dyn Write + Send>;

struct Logger {
    min_level: Level,
    console: Sink,
    json_lines: Option<Sink>,
}

impl Logger {
    /// Write errors are ignored: logging only observes.
    fn write_event(&mut self, level: Level, message: &str, fields: Fields) {
        if level < self.min_level {
            return;
        }
        let console_line = format_console_line(level, message, fields);
        let _ = self.console.write_all(console_line.as_bytes());
        if let Some(json_lines) = self.json_lines.as_mut() {
            let json_line = format_json_line(SystemTime::now(), level, message, fields);
            let _ = json_lines.write_all(json_line.as_bytes());
            let _ = json_lines.flush();
        }
    }
}

static LOGGER: Mutex<Option<Logger>> = Mutex::new(None);

/// Call once in `main`; until then events go to stderr at `Info` and above.
pub fn init(settings: LogSettings) -> Result<(), LogError> {
    let json_lines = match &settings.json_lines_file {
        Some(path) => Some(open_log_file(path)?),
        None => None,
    };
    let logger = Logger {
        min_level: settings.min_level,
        console: Box::new(std::io::stderr()),
        json_lines,
    };
    if let Ok(mut global) = LOGGER.lock() {
        *global = Some(logger);
    }
    Ok(())
}

fn open_log_file(path: &PathBuf) -> Result<Sink, LogError> {
    let file: File = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|source| LogError::OpenFile {
            path: path.clone(),
            source,
        })?;
    Ok(Box::new(file))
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
    // A poisoned lock still holds a usable logger.
    let mut global = LOGGER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let logger = global.get_or_insert_with(|| Logger {
        min_level: LogSettings::default().min_level,
        console: Box::new(std::io::stderr()),
        json_lines: None,
    });
    logger.write_event(level, message, fields);
}

fn format_console_line(level: Level, message: &str, fields: Fields) -> String {
    let mut line = format!("[{}] {message}", level.name());
    for (index, (key, value)) in fields.iter().enumerate() {
        let separator = if index == 0 { "  " } else { " " };
        let value = value.to_string();
        match value.contains(char::is_whitespace) {
            true => line.push_str(&format!("{separator}{key}={value:?}")),
            false => line.push_str(&format!("{separator}{key}={value}")),
        }
    }
    line.push('\n');
    line
}

fn format_json_line(
    timestamp: SystemTime,
    level: Level,
    message: &str,
    fields: Fields,
) -> String {
    let fields: serde_json::Map<String, serde_json::Value> = fields
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string().into()))
        .collect();
    let event = serde_json::json!({
        "timestamp": format_timestamp(timestamp),
        "level": level.name(),
        "message": message,
        "fields": fields,
    });
    format!("{event}\n")
}

/// RFC 3339 in UTC, e.g. `2023-11-14T22:13:20.000Z`.
fn format_timestamp(timestamp: SystemTime) -> String {
    let since_epoch = timestamp
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = since_epoch.as_secs() as i64;
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let second_of_day = seconds.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        second_of_day / 3600,
        second_of_day % 3600 / 60,
        second_of_day % 60,
        since_epoch.subsec_millis()
    )
}

/// Days since 1970-01-01 to (year, month, day); Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    #[derive(Clone, Default)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl SharedBuffer {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    struct FailingWriter;

    impl Write for FailingWriter {
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("disk full"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("disk full"))
        }
    }

    fn unique_temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        std::env::temp_dir().join(format!("kit-log-{name}-{}", nanos.as_nanos()))
    }

    #[test]
    fn console_line_shows_level_message_and_fields() {
        let line = format_console_line(
            Level::Warn,
            "model skipped",
            &[("model", &"dim_customer"), ("statements", &3)],
        );
        assert_eq!(
            line,
            "[warn] model skipped  model=dim_customer statements=3\n"
        );
    }

    #[test]
    fn console_line_quotes_field_values_with_spaces() {
        let line = format_console_line(Level::Info, "parsed", &[("file", &"a b.sql")]);
        assert_eq!(line, "[info] parsed  file=\"a b.sql\"\n");
    }

    #[test]
    fn json_line_has_timestamp_level_message_and_fields() {
        let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let line = format_json_line(at, Level::Error, "parse failed", &[("line", &12)]);
        assert!(line.ends_with('\n'));
        let event: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["timestamp"], "2023-11-14T22:13:20.000Z");
        assert_eq!(event["level"], "error");
        assert_eq!(event["message"], "parse failed");
        assert_eq!(event["fields"]["line"], "12");
    }

    #[test]
    fn json_line_escapes_quotes_and_newlines() {
        let line = format_json_line(
            UNIX_EPOCH,
            Level::Info,
            "say \"hi\"\nnext",
            &[("sql", &"select '\"'")],
        );
        assert_eq!(line.matches('\n').count(), 1);
        let event: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["message"], "say \"hi\"\nnext");
        assert_eq!(event["fields"]["sql"], "select '\"'");
    }

    #[test]
    fn timestamp_is_rfc3339_in_utc_with_milliseconds() {
        let at = UNIX_EPOCH + Duration::from_millis(951_827_696_789);
        assert_eq!(format_timestamp(at), "2000-02-29T12:34:56.789Z");
    }

    #[test]
    fn events_below_the_minimum_level_are_dropped() {
        let console = SharedBuffer::default();
        let json_lines = SharedBuffer::default();
        let mut logger = Logger {
            min_level: Level::Info,
            console: Box::new(console.clone()),
            json_lines: Some(Box::new(json_lines.clone())),
        };
        logger.write_event(Level::Debug, "hidden", &[]);
        logger.write_event(Level::Info, "shown", &[]);
        assert_eq!(console.text(), "[info] shown\n");
        assert_eq!(json_lines.text().lines().count(), 1);
    }

    #[test]
    fn failing_writer_never_panics() {
        let mut logger = Logger {
            min_level: Level::Debug,
            console: Box::new(FailingWriter),
            json_lines: Some(Box::new(FailingWriter)),
        };
        logger.write_event(Level::Error, "still fine", &[("a", &1)]);
    }

    #[test]
    fn init_names_the_log_file_path_it_cannot_open() {
        let path = unique_temp_path("missing-dir").join("run.jsonl");
        let error = init(LogSettings {
            min_level: Level::Info,
            json_lines_file: Some(path.clone()),
        })
        .unwrap_err();
        assert!(error.to_string().contains(&path.display().to_string()));
    }

    #[test]
    fn init_appends_json_lines_to_the_log_file() {
        let path = unique_temp_path("append");
        std::fs::write(&path, "{\"earlier\":true}\n").unwrap();
        init(LogSettings {
            min_level: Level::Info,
            json_lines_file: Some(path.clone()),
        })
        .unwrap();
        info("written to file", &[("n", &1)]);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().nth(1).unwrap().contains("written to file"));
    }
}
