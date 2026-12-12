//! The rules a project defines: `style.custom_rules`, and the shorthands
//! `style.function_renames` and `style.type_renames`. Each entry is compiled as it is
//! read, so that a pattern that cannot be used is a problem on the line of the key it
//! is wrong in, and the entries that are right still apply.

use dbt_yaml::Value;

use super::{Reader, describe};
use crate::project_rules::StyleValue;
use crate::project_rules::ValueName;
use crate::project_rules::values::{GUARD_WORDS, MODE_WORDS};
use crate::style::CustomRuleId;
use crate::style::custom::CompiledCustomRule;
use crate::style::messages;
use crate::style::options::{
    CaptureGuard, CustomRuleMode, CustomRuleSpec, FunctionRename, PatternSource,
    ReplacementTemplate, TypeRename,
};
use crate::style::pattern::PatternField;

const RULE_KEYS: [&str; 7] = [
    "id", "summary", "match", "replace", "because", "mode", "where",
];
const FUNCTION_RENAME_KEYS: [&str; 5] = ["from", "to", "arity", "because", "mode"];
const TYPE_RENAME_KEYS: [&str; 2] = ["from", "to"];
/// More entries than this are not read: a project does not define more rules than a
/// person can read.
pub(super) const MOST_ENTRIES: usize = 200;

impl Reader<'_> {
    pub(super) fn read_custom_rules(&mut self, value: &Value) -> Option<StyleValue> {
        let base = self.path_of(ValueName::CustomRules);
        let wanted = "a list of rules, each with an `id` and a `match`";
        let items = self.list_of(value, &base, wanted)?;
        let mut rules: Vec<CustomRuleSpec> = Vec::new();
        for (position, item) in items.iter().enumerate() {
            if position >= MOST_ENTRIES {
                let message = messages::too_many_entries(&base, MOST_ENTRIES);
                self.problem(item.span(), message);
                break;
            }
            let path = format!("{base}[{}]", position + 1);
            let Some(spec) = self.read_custom_rule(item, &path) else {
                continue;
            };
            if rules.iter().any(|kept| kept.id == spec.id) {
                let message = messages::rule_defined_twice(&path, spec.id.as_str());
                self.problem(item.span(), message);
                continue;
            }
            rules.push(spec);
        }
        Some(StyleValue::CustomRules(rules))
    }

    fn read_custom_rule(&mut self, item: &Value, path: &str) -> Option<CustomRuleSpec> {
        let Value::Mapping(entry, _) = item else {
            let message = messages::wrong_kind(
                path,
                "a mapping with an `id` and a `match`",
                &describe(item),
            );
            self.problem(item.span(), message);
            return None;
        };
        let mut found = Found::default();
        for (key, value) in entry {
            let Some(word) = self.key_text(key) else {
                continue;
            };
            let at = format!("{path}.{word}");
            match word.as_str() {
                "id" => found.id = Some(value),
                "summary" => found.summary = self.text_of(value, &at),
                "match" => found.pattern = Some(value),
                "replace" => found.replace = Some(value),
                "because" => found.because = self.text_of(value, &at),
                "mode" => {
                    found.mode = self.word(value, &at, &MODE_WORDS).map(|m| (m, value))
                }
                "where" => {
                    found.where_at = Some(value);
                    found.guards = self.read_guards(value, &at);
                }
                _ => {
                    let under = format!(
                        "of a rule of `{}`",
                        self.path_of(ValueName::CustomRules)
                    );
                    self.unknown_key(key, &word, &under, &RULE_KEYS)
                }
            }
        }
        let id = self.read_rule_id(item, found.id, path)?;
        let pattern = self.read_required_text(item, found.pattern, path, "match")?;
        let replacement = match found.replace {
            Some(value) => {
                Some(self.read_required_text(item, Some(value), path, "replace")?)
            }
            None => None,
        };
        let mode = match (found.mode, &replacement) {
            (Some((CustomRuleMode::Fix, value)), None) => {
                let message =
                    messages::fix_needs_a_replacement(&format!("{path}.mode"));
                self.problem(value.span(), message);
                return None;
            }
            (Some((mode, _)), _) => mode,
            (None, Some(_)) => CustomRuleMode::Fix,
            (None, None) => CustomRuleMode::Decide,
        };
        let summary = found
            .summary
            .map(|text| messages::plain_line(&text))
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| format!("a rule of this project: {id}"));
        let spec = CustomRuleSpec {
            id,
            summary,
            pattern: PatternSource::new(&pattern),
            replacement: replacement.as_deref().map(ReplacementTemplate::new),
            because: found.because,
            mode,
            guards: found.guards,
        };
        match CompiledCustomRule::compile(&spec) {
            Ok(_) => Some(spec),
            Err(error) => {
                let (field, span) = match error.field() {
                    Some(PatternField::Match) => ("match", found.pattern),
                    Some(PatternField::Replace) => ("replace", found.replace),
                    Some(PatternField::Where) => ("where", found.where_at),
                    None => ("", None),
                };
                let at = match field.is_empty() {
                    true => path.to_string(),
                    false => format!("{path}.{field}"),
                };
                let span = span.map_or(item.span(), Value::span);
                let message = messages::pattern_problem(&at, &error.to_string());
                self.problem(span, message);
                None
            }
        }
    }

    fn read_rule_id(
        &mut self,
        item: &Value,
        id: Option<&Value>,
        path: &str,
    ) -> Option<CustomRuleId> {
        let Some(id) = id else {
            let message = messages::rule_needs(path, "id");
            self.problem(item.span(), message);
            return None;
        };
        let Value::String(text, _) = id else {
            let message =
                messages::wrong_kind(&format!("{path}.id"), "a text", &describe(id));
            self.problem(id.span(), message);
            return None;
        };
        match CustomRuleId::parse(text) {
            Ok(id) => Some(id),
            Err(error) => {
                let message =
                    messages::id_problem(&format!("{path}.id"), &error.to_string());
                self.problem(id.span(), message);
                None
            }
        }
    }

    /// A key that must be there and must be a text that is not empty.
    fn read_required_text(
        &mut self,
        item: &Value,
        value: Option<&Value>,
        path: &str,
        key: &str,
    ) -> Option<String> {
        let at = format!("{path}.{key}");
        let Some(value) = value else {
            let message = messages::rule_needs(path, key);
            self.problem(item.span(), message);
            return None;
        };
        match value {
            Value::String(text, _) if !text.trim().is_empty() => Some(text.clone()),
            other => {
                let message = messages::wrong_kind(&at, "a text", &describe(other));
                self.problem(other.span(), message);
                None
            }
        }
    }

    /// `where:`: for a variable of the pattern, what it may capture.
    fn read_guards(
        &mut self,
        value: &Value,
        path: &str,
    ) -> Vec<(String, CaptureGuard)> {
        let mut guards = Vec::new();
        let Some(mapping) = self.mapping_or_empty(value, path) else {
            return guards;
        };
        for (key, value) in mapping {
            let Some(variable) = self.key_text(key) else {
                continue;
            };
            let variable = variable.trim_start_matches('$').to_string();
            let at = format!("{path}.{}", messages::plain_line(&variable));
            if let Some(guard) = self.word(value, &at, &GUARD_WORDS) {
                guards.push((variable, guard));
            }
        }
        guards
    }

    pub(super) fn read_function_renames(
        &mut self,
        value: &Value,
    ) -> Option<StyleValue> {
        let base = self.path_of(ValueName::FunctionRenames);
        let items = self.list_of(
            value,
            &base,
            "a list of renames, each with a `from` and a `to`",
        )?;
        let mut renames = Vec::new();
        for (position, item) in items.iter().enumerate() {
            if position >= MOST_ENTRIES {
                let message = messages::too_many_entries(&base, MOST_ENTRIES);
                self.problem(item.span(), message);
                break;
            }
            let path = format!("{base}[{}]", position + 1);
            let fields = self.read_rename_fields(item, &path, &FUNCTION_RENAME_KEYS);
            let Some(fields) = fields else { continue };
            let arity = match fields.get("arity") {
                None => None,
                Some(value) => match self.read_arity(value, &path) {
                    Some(arity) => Some(arity),
                    None => continue,
                },
            };
            let mode = match fields.get("mode") {
                None => CustomRuleMode::Fix,
                Some(value) => {
                    match self.word(value, &format!("{path}.mode"), &MODE_WORDS) {
                        Some(mode) => mode,
                        None => continue,
                    }
                }
            };
            let because = fields
                .get("because")
                .and_then(|value| self.text_of(value, &format!("{path}.because")));
            let rename = FunctionRename {
                from: fields.text("from"),
                to: fields.text("to"),
                arity,
                because,
                mode,
            };
            match CompiledCustomRule::lower_function_rename(&rename) {
                Ok(_) => renames.push(rename),
                Err(error) => {
                    let message = messages::pattern_problem(&path, &error.to_string());
                    self.problem(item.span(), message);
                }
            }
        }
        Some(StyleValue::FunctionRenames(renames))
    }

    pub(super) fn read_type_renames(&mut self, value: &Value) -> Option<StyleValue> {
        let base = self.path_of(ValueName::TypeRenames);
        let items = self.list_of(
            value,
            &base,
            "a list of renames, each with a `from` and a `to`",
        )?;
        let mut renames = Vec::new();
        for (position, item) in items.iter().enumerate() {
            if position >= MOST_ENTRIES {
                let message = messages::too_many_entries(&base, MOST_ENTRIES);
                self.problem(item.span(), message);
                break;
            }
            let path = format!("{base}[{}]", position + 1);
            let Some(fields) = self.read_rename_fields(item, &path, &TYPE_RENAME_KEYS)
            else {
                continue;
            };
            let rename = TypeRename {
                from: fields.text("from"),
                to: fields.text("to"),
            };
            match CompiledCustomRule::lower_type_rename(&rename) {
                Ok(_) => renames.push(rename),
                Err(error) => {
                    let message = messages::pattern_problem(&path, &error.to_string());
                    self.problem(item.span(), message);
                }
            }
        }
        Some(StyleValue::TypeRenames(renames))
    }

    /// The keys of a rename entry; `from` and `to` must be texts that are there.
    fn read_rename_fields<'v>(
        &mut self,
        item: &'v Value,
        path: &str,
        keys: &[&str],
    ) -> Option<Fields<'v>> {
        let Value::Mapping(..) = item else {
            let message = messages::wrong_kind(
                path,
                "a mapping with a `from` and a `to`",
                &describe(item),
            );
            self.problem(item.span(), message);
            return None;
        };
        let read = self.read_fields(item, path, keys);
        let fields = Fields(read);
        for key in ["from", "to"] {
            match fields.get(key) {
                None => {
                    let message = messages::rule_needs(path, key);
                    self.problem(item.span(), message);
                    return None;
                }
                Some(Value::String(text, _)) if !text.trim().is_empty() => {}
                Some(other) => {
                    let message = messages::wrong_kind(
                        &format!("{path}.{key}"),
                        "a text",
                        &describe(other),
                    );
                    self.problem(other.span(), message);
                    return None;
                }
            }
        }
        Some(fields)
    }

    /// How many arguments a call must have: a whole number from 0 to 8.
    fn read_arity(&mut self, value: &Value, path: &str) -> Option<usize> {
        let arity = match value {
            Value::Number(number, _) => number.as_u64().filter(|arity| *arity <= 8),
            _ => None,
        };
        if arity.is_none() {
            let message = messages::wrong_kind(
                &format!("{path}.arity"),
                "a whole number from 0 to 8",
                &describe(value),
            );
            self.problem(value.span(), message);
        }
        arity.and_then(|arity| usize::try_from(arity).ok())
    }
}

/// What a rule's entry names, as the key it was read from.
#[derive(Default)]
struct Found<'v> {
    id: Option<&'v Value>,
    summary: Option<String>,
    pattern: Option<&'v Value>,
    replace: Option<&'v Value>,
    because: Option<String>,
    mode: Option<(CustomRuleMode, &'v Value)>,
    guards: Vec<(String, CaptureGuard)>,
    where_at: Option<&'v Value>,
}

/// The keys of a rename entry with their values.
struct Fields<'v>(Vec<(String, &'v Value)>);

impl<'v> Fields<'v> {
    fn get(&self, key: &str) -> Option<&'v Value> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| *value)
    }

    /// The text of a key that was checked to be there.
    fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::String(text, _)) => text.clone(),
            _ => String::new(),
        }
    }
}
