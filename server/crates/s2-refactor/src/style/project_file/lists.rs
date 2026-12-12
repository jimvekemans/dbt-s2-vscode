//! The values that are lists of texts: `remove_comments_starting_with` and
//! `avoid_functions`.

use dbt_yaml::{Mapping, Value};

use super::custom::MOST_ENTRIES;
use super::{AvoidedFunction, Origin, Reader, describe};
use crate::project_rules::ValueName;
use crate::style::messages;

const AVOID_KEYS: [&str; 3] = ["name", "use", "because"];

impl Reader<'_> {
    pub(super) fn read_texts(
        &mut self,
        value: &Value,
        path: &str,
    ) -> Option<Vec<String>> {
        let items = self.list_of(value, path, "a list of texts")?;
        let mut texts = Vec::new();
        for (position, item) in items.iter().enumerate() {
            if position >= MOST_ENTRIES {
                self.problem(
                    item.span(),
                    messages::too_many_entries(path, MOST_ENTRIES),
                );
                break;
            }
            match item {
                Value::String(text, _) if !text.trim().is_empty() => {
                    texts.push(text.clone())
                }
                other => {
                    let at = format!("{path}[{}]", position + 1);
                    let message = messages::wrong_kind(&at, "a text", &describe(other));
                    self.problem(other.span(), message);
                }
            }
        }
        Some(texts)
    }

    pub(super) fn read_avoid_functions(
        &mut self,
        value: &Value,
    ) -> Option<Vec<AvoidedFunction>> {
        let base = self.path_of(ValueName::AvoidFunctions);
        let wanted = "a list of entries, each with a `name`";
        let items = self.list_of(value, &base, wanted)?;
        let mut avoided = Vec::new();
        for (position, item) in items.iter().enumerate() {
            if position >= MOST_ENTRIES {
                self.problem(
                    item.span(),
                    messages::too_many_entries(&base, MOST_ENTRIES),
                );
                break;
            }
            let path = format!("{base}[{}]", position + 1);
            let Value::Mapping(entry, _) = item else {
                let message = messages::wrong_kind(
                    &path,
                    "a mapping with a `name`",
                    &describe(item),
                );
                self.problem(item.span(), message);
                continue;
            };
            if let Some(function) = self.read_avoided(item, entry, &path) {
                avoided.push(function);
            }
        }
        Some(avoided)
    }

    fn read_avoided(
        &mut self,
        item: &Value,
        entry: &Mapping,
        path: &str,
    ) -> Option<AvoidedFunction> {
        let (mut name, mut replacement, mut reason) = (None, None, None);
        for (key, value) in entry {
            let Some(word) = self.key_text(key) else {
                continue;
            };
            let at = format!("{path}.{word}");
            match word.as_str() {
                "name" => name = self.name_of(value, &at),
                "use" => replacement = self.name_of(value, &at),
                "because" => reason = self.text_of(value, &at),
                _ => {
                    let under = self.describe_avoid_entry();
                    self.unknown_key(key, &word, &under, &AVOID_KEYS)
                }
            }
        }
        let Some(name) = name else {
            let names_a_name = entry.iter().any(
                |(key, _)| matches!(key, Value::String(word, _) if word == "name"),
            );
            if !names_a_name {
                let entry = match self.origin {
                    Origin::File { .. } => "An `avoid_functions` entry".to_string(),
                    Origin::Settings { .. } => {
                        format!("An entry of `{}`", ValueName::AvoidFunctions.setting())
                    }
                };
                self.problem(item.span(), messages::avoid_entry_needs_a_name(&entry));
            }
            return None;
        };
        Some(AvoidedFunction {
            name,
            replacement,
            reason,
        })
    }

    /// An entry of the list of functions to avoid, as the problems name it.
    fn describe_avoid_entry(&self) -> String {
        match self.origin {
            Origin::File { .. } => "of an `avoid_functions` entry".to_string(),
            Origin::Settings { .. } => {
                format!("of an entry of `{}`", ValueName::AvoidFunctions.setting())
            }
        }
    }
}
