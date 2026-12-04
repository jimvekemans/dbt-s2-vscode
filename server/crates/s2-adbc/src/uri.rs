//! Connection details → the connection string, exactly as dbt builds it, checked
//! on both sides.

use dbt_adbc::Backend;
use dbt_adbc::database::Builder;
use dbt_auth::{AdapterConfig, AuthError, auth_for_backend};
use dbt_yaml::{Mapping, Value};

use s2_warehouse::{ConnectionDetails, SettingValue, WarehouseError};

/// What the fork may put in the query string. Anything else the driver would pass
/// on as a session setting (`multiStatements`, `sql_mode`, …).
const ALLOWED_PARAMETERS: [&str; 6] = [
    "tls",
    "ssl_ca",
    "ssl_cert",
    "ssl_key",
    "allowCleartextPasswords",
    "timeout",
];

/// Values the fork writes into the connection string without encoding them.
const UNENCODED_VALUES: [&str; 6] = [
    "ssl_ca",
    "sslrootcert",
    "ssl_cert",
    "ssl_key",
    "connect_timeout",
    "timeout",
];

/// The checked connection string, and how it may be shown.
pub struct ConnectionPlan {
    pub(crate) builder: Builder,
    /// Without user and password: `mysql://host:port/database?tls=…`.
    pub shown_uri: String,
    /// The `tls=` value the profile's `ssl_mode` turned into.
    pub tls: Option<String>,
}

pub fn prepare_connection(
    details: &ConnectionDetails,
) -> Result<ConnectionPlan, WarehouseError> {
    check_unencoded_values(details)?;
    let config = AdapterConfig::new(prepare_mapping(details));
    let builder = auth_for_backend(Backend::SingleStore)
        .configure(&config)
        .map_err(|error| WarehouseError::Profile {
            message: describe_auth_error(&error),
        })?;
    let uri = builder.uri.clone().ok_or_else(|| WarehouseError::Profile {
        message: "dbt built no connection string".to_string(),
    })?;
    check_uri(&uri, details)?;
    let tls = uri
        .query_pairs()
        .find(|(key, _)| key == "tls")
        .map(|(_, value)| value.to_string());
    let query = uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let shown_uri = format!(
        "mysql://{}:{}{}{query}",
        uri.host_str().unwrap_or_default(),
        uri.port().map(|port| port.to_string()).unwrap_or_default(),
        uri.path()
    );
    Ok(ConnectionPlan {
        builder,
        shown_uri,
        tls,
    })
}

fn check_unencoded_values(details: &ConnectionDetails) -> Result<(), WarehouseError> {
    let unsafe_setting = |key: &str, problem: &str| WarehouseError::UnsafeSetting {
        key: key.to_string(),
        problem: problem.to_string(),
    };
    if !is_plain_host(&details.host()) {
        return Err(unsafe_setting(
            "host",
            "is not a plain host name or address",
        ));
    }
    let port = details.port();
    let port_is_number = !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
        && port
            .parse::<u32>()
            .is_ok_and(|number| (1..=65_535).contains(&number));
    if !port_is_number {
        return Err(unsafe_setting("port", "is not a port number"));
    }
    for key in UNENCODED_VALUES {
        let Some(value) = details.text(key) else {
            continue;
        };
        let unsafe_character = value.chars().any(|c| {
            matches!(c, '&' | ';' | '?' | '#' | '%')
                || c.is_whitespace()
                || c.is_control()
        });
        if unsafe_character {
            return Err(unsafe_setting(
                key,
                "contains &, ;, ?, #, %, a space or a control character",
            ));
        }
    }
    Ok(())
}

/// A host name, an IPv4 address or a bracketed IPv6 address.
fn is_plain_host(host: &str) -> bool {
    if let Some(inner) = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    }
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Parses what the fork built again: same host, only known parameters.
pub(crate) fn check_uri(
    uri: &url::Url,
    details: &ConnectionDetails,
) -> Result<(), WarehouseError> {
    let refused = |problem: String| WarehouseError::UnsafeSetting {
        key: "connection string".to_string(),
        problem,
    };
    if uri.scheme() != "mysql" || uri.fragment().is_some() {
        return Err(refused("is not a plain mysql:// address".to_string()));
    }
    let host = uri.host_str().unwrap_or_default();
    if !host.eq_ignore_ascii_case(&details.host()) {
        return Err(refused(format!(
            "names host {host:?}, not the profile's host"
        )));
    }
    for (key, _) in uri.query_pairs() {
        if !ALLOWED_PARAMETERS.contains(&key.as_ref()) {
            return Err(refused(format!("would carry the parameter {key:?}")));
        }
    }
    Ok(())
}

/// The profile mapping again, with the YAML kinds it had.
fn prepare_mapping(details: &ConnectionDetails) -> Mapping {
    let mut mapping = Mapping::new();
    for (key, value) in details.settings() {
        let value = match value {
            SettingValue::Text(text) => Value::from(text.as_str()),
            SettingValue::Secret(secret) => Value::from(secret.expose()),
            SettingValue::Flag(flag) => Value::from(*flag),
            SettingValue::Number(number) => read_number(number),
        };
        mapping.insert(Value::from(key), value);
    }
    mapping
}

fn read_number(number: &str) -> Value {
    if let Ok(whole) = number.parse::<i64>() {
        return Value::from(whole);
    }
    match number.parse::<f64>() {
        Ok(fraction) => Value::from(fraction),
        Err(_) => Value::from(number),
    }
}

/// The fork's own texts for configuration errors; others by kind only, since their
/// details could echo profile values.
fn describe_auth_error(error: &AuthError) -> String {
    match error {
        AuthError::Config(message) => message.clone(),
        AuthError::YAML(error) => error.to_string(),
        other => other.msg().to_string(),
    }
}
