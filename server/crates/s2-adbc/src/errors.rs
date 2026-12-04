//! The driver's errors, read into the port's.

use adbc_core::error::{Error as AdbcError, Status};

use s2_warehouse::{ConnectionDetails, SettingValue, WarehouseError};

/// The driver's prefixes; what follows is the engine's or the network's message.
const PREFIXES: [&str; 8] = [
    "C Data interface error: ",
    "[singlestore] ",
    "[SingleStore] ",
    "failed to ping database: ",
    "failed to create record reader: ",
    "failed to execute query: ",
    "failed to execute update: ",
    "failed to prepare statement: ",
];

/// Engine codes that mean the connection itself is gone.
const LOST_CODES: [i32; 3] = [2006, 2013, 1927];
const LOST_TEXTS: [&str; 6] = [
    "invalid connection",
    "bad connection",
    "broken pipe",
    "connection reset",
    "unexpected EOF",
    "use of closed network connection",
];

/// What went wrong while a statement ran.
#[derive(Debug)]
pub(crate) enum Failure {
    Adbc(AdbcError),
    /// An error while reading batches: text only.
    Stream(String),
}

impl From<AdbcError> for Failure {
    fn from(error: AdbcError) -> Self {
        Failure::Adbc(error)
    }
}

/// An engine error as `Error NNNN (SSSSS): message` says it, or the driver's fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EngineMessage {
    pub code: i32,
    pub sqlstate: String,
    pub message: String,
}

pub(crate) fn read_engine_message(failure: &Failure) -> EngineMessage {
    let (vendor_code, sqlstate, text) = match failure {
        Failure::Adbc(error) => {
            (error.vendor_code, read_sqlstate(error), &error.message)
        }
        Failure::Stream(text) => (i32::MIN, String::new(), text),
    };
    if let Some(parsed) = parse_error_text(text) {
        return parsed;
    }
    let code = match vendor_code {
        i32::MIN => 0,
        code => code,
    };
    EngineMessage {
        code,
        sqlstate,
        message: strip_prefixes(text).to_string(),
    }
}

/// `… Error 1064 (42000): You have an error …` → code, SQLSTATE, message.
pub(crate) fn parse_error_text(text: &str) -> Option<EngineMessage> {
    let start = text.find("Error ")?;
    let rest = &text[start + "Error ".len()..];
    let (code, rest) = rest.split_once(" (")?;
    let code: i32 = code.parse().ok()?;
    let (sqlstate, message) = rest.split_once("): ")?;
    if sqlstate.len() != 5 || !sqlstate.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(EngineMessage {
        code,
        sqlstate: sqlstate.to_string(),
        message: message.trim_end().to_string(),
    })
}

pub(crate) fn strip_prefixes(text: &str) -> &str {
    let mut rest = text.trim();
    while let Some(prefix) = PREFIXES.iter().find(|prefix| rest.starts_with(*prefix)) {
        rest = &rest[prefix.len()..];
    }
    rest
}

fn read_sqlstate(error: &AdbcError) -> String {
    error
        .sqlstate
        .iter()
        .map(|&c| c as u8)
        .filter(|&b| b != 0)
        .map(char::from)
        .collect()
}

/// A statement's failure: the connection is lost, or the engine refused it.
pub(crate) fn classify_statement_failure(failure: &Failure) -> WarehouseError {
    let engine = read_engine_message(failure);
    let lost_text = LOST_TEXTS.iter().any(|lost| engine.message.contains(lost));
    if LOST_CODES.contains(&engine.code) || (engine.code == 0 && lost_text) {
        return WarehouseError::Lost {
            reason: engine.message,
        };
    }
    WarehouseError::Rejected {
        code: engine.code,
        sqlstate: engine.sqlstate,
        message: engine.message,
    }
}

/// A failure to connect (`.build` pings) or to open a session.
pub(crate) fn classify_connect_failure(
    failure: &Failure,
    details: &ConnectionDetails,
) -> WarehouseError {
    let engine = read_engine_message(failure);
    let unauthenticated = matches!(failure, Failure::Adbc(error) if error.status == Status::Unauthenticated);
    if engine.code == 1045 || unauthenticated {
        return WarehouseError::AccessDenied {
            user: details.user(),
            address: details.address(),
            code: if engine.code == 0 { 1045 } else { engine.code },
        };
    }
    if engine.code != 0 {
        return WarehouseError::Rejected {
            code: engine.code,
            sqlstate: engine.sqlstate,
            message: engine.message,
        };
    }
    let lowered = engine.message.to_lowercase();
    if ["tls", "x509", "certificate", "ssl"]
        .iter()
        .any(|word| lowered.contains(word))
    {
        return WarehouseError::Tls {
            address: details.address(),
            reason: engine.message,
        };
    }
    // `dial tcp 127.0.0.1:3399: connect: connection refused` → `connection refused`.
    let reason = engine
        .message
        .rsplit(": ")
        .next()
        .unwrap_or_default()
        .to_string();
    WarehouseError::Unreachable {
        address: details.address(),
        reason,
    }
}

/// Defence in depth: the password never leaves in a message, raw or encoded.
pub(crate) fn scrub_secrets(
    error: WarehouseError,
    details: &ConnectionDetails,
) -> WarehouseError {
    let secrets: Vec<String> = details
        .settings()
        .filter_map(|(_, value)| match value {
            SettingValue::Secret(secret) if !secret.expose().is_empty() => {
                Some(secret.expose().to_string())
            }
            _ => None,
        })
        .collect();
    let scrub = |text: String| {
        secrets.iter().fold(text, |text, secret| {
            let encoded = percent_encoding::utf8_percent_encode(
                secret,
                percent_encoding::NON_ALPHANUMERIC,
            )
            .to_string();
            text.replace(secret.as_str(), "<hidden>")
                .replace(&encoded, "<hidden>")
        })
    };
    match error {
        WarehouseError::Unreachable { address, reason } => {
            WarehouseError::Unreachable {
                address,
                reason: scrub(reason),
            }
        }
        WarehouseError::Tls { address, reason } => WarehouseError::Tls {
            address,
            reason: scrub(reason),
        },
        WarehouseError::Rejected {
            code,
            sqlstate,
            message,
        } => WarehouseError::Rejected {
            code,
            sqlstate,
            message: scrub(message),
        },
        WarehouseError::Lost { reason } => WarehouseError::Lost {
            reason: scrub(reason),
        },
        WarehouseError::Profile { message } => WarehouseError::Profile {
            message: scrub(message),
        },
        WarehouseError::DriverUnusable { path, reason } => {
            WarehouseError::DriverUnusable {
                path,
                reason: scrub(reason),
            }
        }
        other => other,
    }
}
