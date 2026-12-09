//! The resolved profile the fork hands to the adapter factory, kept for live mode.

use std::collections::BTreeSet;
use std::sync::Mutex;

use dbt_adapter::AdapterType;
use dbt_yaml::{Mapping, Value};
use s2_warehouse::{ConnectionDetails, SettingValue};

use crate::environment::{PLACEHOLDER_VALUE, gather_env_vars_in_profile};

/// What `create_adapter` received last.
#[derive(Debug, Default)]
pub(crate) struct ProfileCapture {
    last: Mutex<Option<(AdapterType, Mapping)>>,
}

impl ProfileCapture {
    pub fn remember(&self, adapter_type: AdapterType, mapping: &Mapping) {
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *last = Some((adapter_type, mapping.clone()));
    }

    pub fn last(&self) -> Option<(AdapterType, Mapping)> {
        self.last
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Whether live mode can connect with the resolved profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Ready(ConnectionDetails),
    /// Variables the profile needs that only got an offline placeholder.
    NeedsVariables(Vec<String>),
    NotSingleStore {
        profile: String,
        target: String,
        adapter_type: String,
    },
}

impl ConnectionStatus {
    /// As `describe_refusal`, naming the files the command line reads.
    pub fn describe_refusal_on_the_command_line(&self) -> Option<String> {
        let refusal = self.describe_refusal()?;
        Some(refusal.replace(EDITOR_READS, COMMAND_LINE_READS))
    }

    /// Why live mode cannot start, in the words the user reads; `None` when ready.
    pub fn describe_refusal(&self) -> Option<String> {
        let reason = self.describe_refusal_reason()?;
        Some(format!("Cannot go live: {reason}"))
    }

    /// The refusal without its opening, for a sentence of its own to open with.
    pub fn describe_refusal_reason(&self) -> Option<String> {
        match self {
            ConnectionStatus::Ready(_) => None,
            ConnectionStatus::NeedsVariables(names) => {
                let verb = match names.len() {
                    1 => "is",
                    _ => "are",
                };
                Some(format!(
                    "the dbt profile needs {}, which {verb} not set. {EDITOR_READS}",
                    join_names(names)
                ))
            }
            ConnectionStatus::NotSingleStore {
                profile,
                target,
                adapter_type,
            } => Some(format!(
                "target {target} of profile {profile} is of type {adapter_type}. dbt S2 \
                 connects to SingleStore only."
            )),
        }
    }
}

const EDITOR_READS: &str = "dbt S2 reads variables from your shell, .env, \
                            .devcontainer/.env and the file in dbtS2.envFile.";
const COMMAND_LINE_READS: &str = "dbt-s2 reads variables from your shell, then .env \
                                  and .devcontainer/.env in the current folder and in \
                                  the project folder, then the file in --env-file.";

/// `A`, `A and B`, `A, B and C`.
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub(crate) struct ResolvedProfile<'a> {
    pub profile: &'a str,
    pub target: &'a str,
    pub adapter_type: AdapterType,
    pub mapping: &'a Mapping,
    /// The text of profiles.yml, to name the variables behind placeholders.
    pub profiles_yml: &'a str,
}

pub(crate) fn prepare_connection_status(
    resolved: &ResolvedProfile,
    current_value: &dyn Fn(&str) -> Option<String>,
) -> ConnectionStatus {
    if resolved.adapter_type != AdapterType::SingleStore {
        return ConnectionStatus::NotSingleStore {
            profile: resolved.profile.to_string(),
            target: resolved.target.to_string(),
            adapter_type: resolved.adapter_type.to_string(),
        };
    }
    let uses_placeholder = resolved
        .mapping
        .values()
        .filter_map(Value::as_str)
        .any(|value| value.contains(PLACEHOLDER_VALUE));
    if uses_placeholder {
        let mut names: Vec<String> =
            gather_env_vars_in_profile(resolved.profiles_yml, Some(resolved.profile))
                .into_iter()
                .filter(|name| {
                    current_value(name).as_deref() == Some(PLACEHOLDER_VALUE)
                })
                .collect();
        if names.is_empty() {
            names = gather_placeholder_keys(resolved.mapping);
        }
        return ConnectionStatus::NeedsVariables(names);
    }
    ConnectionStatus::Ready(prepare_connection_details(resolved))
}

/// The profile keys themselves, when the variables cannot be named.
fn gather_placeholder_keys(mapping: &Mapping) -> Vec<String> {
    mapping
        .iter()
        .filter(|(_, value)| {
            value
                .as_str()
                .is_some_and(|text| text.contains(PLACEHOLDER_VALUE))
        })
        .filter_map(|(key, _)| key.as_str().map(str::to_string))
        .collect()
}

/// What `target.*` shows, which dbt S2 shows too.
pub(crate) fn gather_target_names(
    project: &dyn dbt_compilation::traits::CompiledProject,
) -> BTreeSet<String> {
    let dbt_profile = &project.resolved_state().dbt_profile;
    let mapping = dbt_profile
        .default_db_config()
        .to_mapping()
        .unwrap_or_default();
    gather_target_settings(&ResolvedProfile {
        profile: &dbt_profile.profile,
        target: &dbt_profile.target,
        adapter_type: dbt_profile.default_adapter,
        mapping: &mapping,
        profiles_yml: "",
    })
}

/// The names of the profile and the target, and the text and numbers of the target's
/// settings, but not those of a key that may hold a secret.
fn gather_target_settings(resolved: &ResolvedProfile) -> BTreeSet<String> {
    prepare_connection_details(resolved)
        .settings()
        .filter(|(key, _)| !may_hold_secret(key))
        .filter_map(|(_, value)| match value {
            SettingValue::Text(text) | SettingValue::Number(text) => Some(text.clone()),
            SettingValue::Flag(_) | SettingValue::Secret(_) => None,
        })
        .chain([resolved.profile.to_string(), resolved.target.to_string()])
        .collect()
}

fn may_hold_secret(key: &str) -> bool {
    let key = key.to_lowercase();
    [
        "pass",
        "token",
        "jwt",
        "secret",
        "key",
        "cert",
        "credential",
    ]
    .iter()
    .any(|hint| key.contains(hint))
}

fn prepare_connection_details(resolved: &ResolvedProfile) -> ConnectionDetails {
    let mut details = ConnectionDetails::for_target(resolved.profile, resolved.target);
    for (key, value) in resolved.mapping.iter() {
        let (Some(key), Some(value)) = (key.as_str(), read_setting(value)) else {
            continue;
        };
        details = details.with_setting(key, value);
    }
    details
}

/// Scalars only; nested values never reach the connection string.
fn read_setting(value: &Value) -> Option<SettingValue> {
    if let Some(text) = value.as_str() {
        return Some(SettingValue::Text(text.to_string()));
    }
    if let Some(flag) = value.as_bool() {
        return Some(SettingValue::Flag(flag));
    }
    if let Some(whole) = value.as_i64() {
        return Some(SettingValue::Number(whole.to_string()));
    }
    if let Some(whole) = value.as_u64() {
        return Some(SettingValue::Number(whole.to_string()));
    }
    value
        .as_f64()
        .map(|fraction| SettingValue::Number(fraction.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILES: &str = r#"live_shop:
  target: default
  outputs:
    default:
      type: singlestore
      host: "{{ env_var('SINGLESTORE_HOST') }}"
      port: "{{ env_var('SINGLESTORE_PORT', '3306') | as_number }}"
      user: "{{ env_var('SINGLESTORE_USER') }}"
      password: "{{ env_var('SINGLESTORE_PASS') }}"
"#;

    fn mapping(pairs: &[(&str, Value)]) -> Mapping {
        pairs
            .iter()
            .map(|(key, value)| (Value::from(*key), value.clone()))
            .collect()
    }

    fn resolved<'a>(
        adapter_type: AdapterType,
        mapping: &'a Mapping,
    ) -> ResolvedProfile<'a> {
        ResolvedProfile {
            profile: "live_shop",
            target: "default",
            adapter_type,
            mapping,
            profiles_yml: PROFILES,
        }
    }

    fn golden(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/live/goldens/messages.md");
        let text = std::fs::read_to_string(path).unwrap();
        let section = text.split(&format!("## {name}\n")).nth(1).unwrap();
        section
            .split("```\n")
            .nth(1)
            .unwrap()
            .trim_end()
            .to_string()
    }

    #[test]
    fn placeholder_values_are_named_by_their_variables() {
        let with_placeholders = mapping(&[
            ("host", Value::from(PLACEHOLDER_VALUE)),
            ("user", Value::from("dbt_s2_dev")),
            ("password", Value::from(PLACEHOLDER_VALUE)),
            ("port", Value::from(3306)),
        ]);
        let current = |name: &str| match name {
            "SINGLESTORE_HOST" | "SINGLESTORE_PASS" => {
                Some(PLACEHOLDER_VALUE.to_string())
            }
            _ => Some("set".to_string()),
        };
        let status = prepare_connection_status(
            &resolved(AdapterType::SingleStore, &with_placeholders),
            &current,
        );
        assert_eq!(
            status,
            ConnectionStatus::NeedsVariables(vec![
                "SINGLESTORE_HOST".to_string(),
                "SINGLESTORE_PASS".to_string()
            ])
        );
        assert_eq!(
            status.describe_refusal().unwrap(),
            golden("missing-variables")
        );
        let one =
            ConnectionStatus::NeedsVariables(vec!["SINGLESTORE_PASS".to_string()]);
        assert_eq!(one.describe_refusal().unwrap(), golden("missing-variable"));
        assert_eq!(
            status.describe_refusal_on_the_command_line().unwrap(),
            golden("missing-variables-cli")
        );
        assert_eq!(
            one.describe_refusal_on_the_command_line().unwrap(),
            golden("missing-variable-cli")
        );
    }

    #[test]
    fn a_refusal_is_its_reason_behind_the_words_cannot_go_live() {
        let ready = ConnectionStatus::Ready(ConnectionDetails::for_target("shop", "a"));
        assert_eq!(ready.describe_refusal_reason(), None);
        let refused = [
            ConnectionStatus::NeedsVariables(vec!["A".to_string(), "B".to_string()]),
            ConnectionStatus::NotSingleStore {
                profile: "shop".to_string(),
                target: "a".to_string(),
                adapter_type: "postgres".to_string(),
            },
        ];
        for status in refused {
            let reason = status.describe_refusal_reason().unwrap();
            assert!(!reason.starts_with("Cannot"), "{reason}");
            assert_eq!(
                status.describe_refusal().unwrap(),
                format!("Cannot go live: {reason}")
            );
        }
    }

    #[test]
    fn another_adapter_type_is_not_singlestore() {
        let status = prepare_connection_status(
            &resolved(AdapterType::Postgres, &Mapping::new()),
            &|_| None,
        );
        assert_eq!(
            status.describe_refusal().unwrap(),
            golden("not-singlestore")
        );
    }

    #[test]
    fn target_shows_its_names_and_settings_but_nothing_that_may_be_a_secret() {
        let resolved_mapping = mapping(&[
            ("host", Value::from("127.0.0.1")),
            ("port", Value::from(3306)),
            ("user", Value::from("dbt_s2_dev")),
            ("password", Value::from("pw")),
            ("private_key", Value::from("pk")),
            ("api_Token", Value::from("tk")),
            ("allow_cleartext_plugin", Value::from(true)),
        ]);
        let shown: Vec<String> = gather_target_settings(&resolved(
            AdapterType::SingleStore,
            &resolved_mapping,
        ))
        .into_iter()
        .collect();
        assert_eq!(
            shown,
            ["127.0.0.1", "3306", "dbt_s2_dev", "default", "live_shop"]
        );
    }

    #[test]
    fn scalars_keep_their_kind_and_the_password_is_a_secret() {
        let resolved_mapping = mapping(&[
            ("host", Value::from("127.0.0.1")),
            ("port", Value::from(3306)),
            ("password", Value::from("pw")),
            ("allow_cleartext_plugin", Value::from(true)),
        ]);
        let ConnectionStatus::Ready(details) = prepare_connection_status(
            &resolved(AdapterType::SingleStore, &resolved_mapping),
            &|_| None,
        ) else {
            panic!("ready");
        };
        let settings: Vec<(&str, SettingValue)> = details
            .settings()
            .map(|(key, value)| (key, value.clone()))
            .collect();
        assert_eq!(
            settings,
            [
                ("allow_cleartext_plugin", SettingValue::Flag(true)),
                ("host", SettingValue::Text("127.0.0.1".to_string())),
                (
                    "password",
                    SettingValue::Secret(s2_warehouse::Secret::new("pw"))
                ),
                ("port", SettingValue::Number("3306".to_string())),
            ]
        );
    }
}
