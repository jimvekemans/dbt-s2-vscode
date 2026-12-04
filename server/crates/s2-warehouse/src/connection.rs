//! Where to connect, as the resolved dbt profile says, and what to set up on every
//! new session.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use crate::WarehouseError;
use crate::decorators::StatementLog;

/// Keys whose values are never shown.
const SECRET_KEYS: [&str; 3] = ["password", "token", "jwt"];
const DEFAULT_PORT: &str = "3306";

/// A value that never appears in `Debug` or `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: &str) -> Secret {
        Secret(value.to_string())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// One value of the profile mapping, with its YAML kind kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingValue {
    Text(String),
    Number(String),
    Flag(bool),
    Secret(Secret),
}

impl SettingValue {
    /// Shown values only: `None` for a secret.
    pub fn as_text(&self) -> Option<String> {
        match self {
            SettingValue::Text(text) | SettingValue::Number(text) => Some(text.clone()),
            SettingValue::Flag(flag) => Some(flag.to_string()),
            SettingValue::Secret(_) => None,
        }
    }
}

/// The resolved profile mapping of one target. `Debug` hides secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionDetails {
    profile: String,
    target: String,
    settings: BTreeMap<String, SettingValue>,
}

impl ConnectionDetails {
    pub fn for_target(profile: &str, target: &str) -> ConnectionDetails {
        ConnectionDetails {
            profile: profile.to_string(),
            target: target.to_string(),
            settings: BTreeMap::new(),
        }
    }

    /// Text under `password`, `token` or `jwt` is kept as a [`Secret`].
    pub fn with_setting(mut self, key: &str, value: SettingValue) -> Self {
        let value = match value {
            SettingValue::Text(text) if SECRET_KEYS.contains(&key) => {
                SettingValue::Secret(Secret(text))
            }
            other => other,
        };
        self.settings.insert(key.to_string(), value);
        self
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn settings(&self) -> impl Iterator<Item = (&str, &SettingValue)> {
        self.settings
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }

    pub fn key_names(&self) -> Vec<&str> {
        self.settings.keys().map(String::as_str).collect()
    }

    /// A shown value; `None` when absent or secret.
    pub fn text(&self, key: &str) -> Option<String> {
        self.settings.get(key).and_then(SettingValue::as_text)
    }

    pub fn host(&self) -> String {
        self.text("host").unwrap_or_default()
    }

    pub fn port(&self) -> String {
        self.text("port")
            .unwrap_or_else(|| DEFAULT_PORT.to_string())
    }

    /// `host:port`, as messages name the server.
    pub fn address(&self) -> String {
        format!("{}:{}", self.host(), self.port())
    }

    pub fn user(&self) -> String {
        self.text("user").unwrap_or_default()
    }

    pub fn database(&self) -> String {
        self.text("database").unwrap_or_default()
    }

    /// The profile's `ssl_mode` (or `sslmode`), as written.
    pub fn ssl_mode(&self) -> Option<String> {
        self.text("ssl_mode").or_else(|| self.text("sslmode"))
    }

    /// What the profile asks for, as the fork maps it (`dbt-auth/src/singlestore`).
    pub fn encryption(&self) -> Encryption {
        let has_certificates = ["ssl_ca", "sslrootcert", "ssl_cert", "ssl_key"]
            .iter()
            .any(|key| self.settings.contains_key(*key));
        let Some(mode) = self.ssl_mode() else {
            return match has_certificates {
                true => Encryption::OnChecked,
                false => Encryption::Off,
            };
        };
        match mode.trim().to_ascii_lowercase().as_str() {
            "prefer" | "preferred" => Encryption::IfServerOffers,
            "require" | "required" | "true" => Encryption::OnUnchecked,
            "verify_ca" | "verify-ca" | "verifyca" | "verify_full" | "verify-full"
            | "verifyfull" | "verifyidentity" | "verify-identity" => {
                Encryption::OnChecked
            }
            _ => Encryption::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    Off,
    IfServerOffers,
    OnUnchecked,
    OnChecked,
}

impl fmt::Display for Encryption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Encryption::Off => "off",
            Encryption::IfServerOffers => "if the server offers it",
            Encryption::OnUnchecked => "on, certificate not checked",
            Encryption::OnChecked => "on, certificate checked",
        };
        f.write_str(text)
    }
}

/// A resource pool name: a plain identifier, so it can go into `SET` as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePool(String);

impl ResourcePool {
    pub fn new(name: &str) -> Result<ResourcePool, WarehouseError> {
        let mut characters = name.chars();
        let starts_well = characters
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
        let rest_plain =
            characters.all(|other| other.is_ascii_alphanumeric() || other == '_');
        match starts_well && rest_plain && name.len() <= 64 {
            true => Ok(ResourcePool(name.to_string())),
            false => Err(WarehouseError::UnsafeSetting {
                key: "resource pool".to_string(),
                problem: format!("{name:?} is not a plain identifier"),
            }),
        }
    }

    pub fn name(&self) -> &str {
        &self.0
    }
}

/// A statement that sets up a session; only [`SessionSetup`] creates one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionStatement(String);

impl SessionStatement {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What every new session gets after its identity is checked.
#[derive(Debug, Clone, Default)]
pub struct SessionSetup {
    resource_pool: Option<ResourcePool>,
    statement_log: Option<Arc<StatementLog>>,
}

impl SessionSetup {
    pub fn resource_pool(mut self, pool: ResourcePool) -> Self {
        self.resource_pool = Some(pool);
        self
    }

    /// Statements the session sends on its own (identify, setup) go here too.
    pub fn statement_log(mut self, log: Arc<StatementLog>) -> Self {
        self.statement_log = Some(log);
        self
    }

    pub fn log(&self) -> Option<&StatementLog> {
        self.statement_log.as_deref()
    }

    pub fn session_statements(&self) -> Vec<SessionStatement> {
        self.resource_pool
            .iter()
            .map(|pool| {
                SessionStatement(format!("set resource_pool = {}", pool.name()))
            })
            .collect()
    }
}
