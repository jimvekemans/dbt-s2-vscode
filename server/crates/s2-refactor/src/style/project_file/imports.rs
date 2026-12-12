//! `style.imports`: how *Refactor File* writes the inputs of a model at the top.

use dbt_yaml::{Mapping, Value};

use super::{
    ENTRIES_PLACE, ImportEntries, ImportSettings, ImportStyle, Reader, describe,
};
use crate::project_rules::ValueName;
use crate::project_rules::values::IMPORT_ORDER_WORDS;
use crate::style::import_call::{find_call_tags, read_call};
use crate::style::messages;
use crate::style::options::ImportCteNames;

const IMPORT_KEYS: [&str; 7] = [
    "style",
    "macro",
    "call",
    "entries",
    "order",
    "cte_names",
    "materialize_off",
];
const ENTRY_KEYS: [&str; 2] = ["ref", "source"];

/// The places each entry may have.
fn places_of(entry: &str) -> &'static [&'static str] {
    match entry {
        "ref" => &["model"],
        _ => &["table", "source"],
    }
}

impl Reader<'_> {
    pub(super) fn read_imports(&mut self, value: &Value) -> Option<ImportSettings> {
        let path = self.path_of(ValueName::Imports);
        let mapping = self.mapping_or_empty(value, &path)?;
        let mut imports = ImportSettings::default();
        for (key, value) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            match name.as_str() {
                "style" => self.read_import_style(value, &mut imports),
                "macro" => {
                    imports.macro_name = self.name_of(value, &format!("{path}.macro"));
                }
                "call" => imports.call = self.read_call(value),
                "entries" => self.read_entries(value, &mut imports.entries),
                "order" => {
                    let at = format!("{path}.order");
                    if let Some(order) = self.word(value, &at, &IMPORT_ORDER_WORDS) {
                        imports.order = order;
                    }
                }
                "cte_names" => self.read_cte_names(value, &mut imports.cte_names),
                "materialize_off" => self.read_materialize(value, &mut imports),
                _ => {
                    let under = format!("under `{path}`");
                    self.unknown_key(key, &name, &under, &IMPORT_KEYS)
                }
            }
        }
        self.check_call_is_found_again(mapping, &mut imports);
        if imports.style == ImportStyle::Macro && imports.macro_name.is_none() {
            let at = mapping.iter().find(
                |(key, _)| matches!(key, Value::String(name, _) if name == "style"),
            );
            if let Some((_, style)) = at {
                let message = messages::macro_style_needs_a_macro(&path);
                self.problem(style.span(), message);
            }
        }
        Some(imports)
    }

    /// The layout of a new call: one line of it is `{entries}`.
    fn read_call(&mut self, value: &Value) -> Option<String> {
        let path = format!("{}.call", self.path_of(ValueName::Imports));
        let Value::String(text, _) = value else {
            let message = messages::wrong_kind(&path, "a text", &describe(value));
            self.problem(value.span(), message);
            return None;
        };
        let lines = text
            .lines()
            .filter(|line| line.trim() == ENTRIES_PLACE)
            .count();
        if lines != 1 {
            let found = match lines {
                0 => "none".to_string(),
                many => many.to_string(),
            };
            let message = messages::call_needs_one_entries_line(&path, &found);
            self.problem(value.span(), message);
            return None;
        }
        Some(text.clone())
    }

    /// The call, written with one entry, must be a call that the next refactor reads
    /// again and adds to; one that is not is not used.
    fn check_call_is_found_again(
        &mut self,
        mapping: &Mapping,
        imports: &mut ImportSettings,
    ) {
        let (Some(call), Some(macro_name)) = (&imports.call, &imports.macro_name)
        else {
            return;
        };
        let written = call.replace(ENTRIES_PLACE, "\"a\",");
        let found_again = match find_call_tags(&written, macro_name).as_slice() {
            [tag] => read_call(&written, *tag, macro_name).is_ok(),
            _ => false,
        };
        if found_again {
            return;
        }
        let path = format!("{}.call", self.path_of(ValueName::Imports));
        let message = messages::call_not_found_again(&path, macro_name);
        imports.call = None;
        let at = mapping
            .iter()
            .find(|(key, _)| matches!(key, Value::String(name, _) if name == "call"));
        if let Some((_, value)) = at {
            self.problem(value.span(), message);
        }
    }

    fn read_import_style(&mut self, value: &Value, imports: &mut ImportSettings) {
        match value {
            Value::String(text, _) if text == "cte" => imports.style = ImportStyle::Cte,
            Value::String(text, _) if text == "macro" => {
                imports.style = ImportStyle::Macro
            }
            other => {
                let found = match other {
                    Value::String(text, _) => {
                        format!("`{}`", messages::plain_line(text))
                    }
                    other => describe(other),
                };
                let path = format!("{}.style", self.path_of(ValueName::Imports));
                let message = messages::wrong_kind(&path, "`cte` or `macro`", &found);
                self.problem(other.span(), message);
            }
        }
    }

    fn read_entries(&mut self, value: &Value, entries: &mut ImportEntries) {
        let base = format!("{}.entries", self.path_of(ValueName::Imports));
        let Some(mapping) = self.mapping_or_empty(value, &base) else {
            return;
        };
        for (key, value) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            if !ENTRY_KEYS.contains(&name.as_str()) {
                let under = format!("under `{base}`");
                self.unknown_key(key, &name, &under, &ENTRY_KEYS);
                continue;
            }
            let path = format!("{base}.{name}");
            let Some(text) = self.entry_text(value, &name, &path) else {
                continue;
            };
            match name.as_str() {
                "ref" => entries.reference = Some(text),
                _ => entries.source = Some(text),
            }
        }
    }

    /// `cte_names`: the names of the CTEs of a model's inputs.
    fn read_cte_names(&mut self, value: &Value, names: &mut ImportCteNames) {
        let base = format!("{}.cte_names", self.path_of(ValueName::Imports));
        let Some(mapping) = self.mapping_or_empty(value, &base) else {
            return;
        };
        for (key, value) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            if !ENTRY_KEYS.contains(&name.as_str()) {
                let under = format!("under `{base}`");
                self.unknown_key(key, &name, &under, &ENTRY_KEYS);
                continue;
            }
            let path = format!("{base}.{name}");
            let Some(text) = self.entry_text(value, &name, &path) else {
                continue;
            };
            if !is_a_cte_name(&text) {
                let message = messages::cte_name_is_no_name(&path);
                self.problem(value.span(), message);
                continue;
            }
            match name.as_str() {
                "ref" => names.reference = text,
                _ => names.source = text,
            }
        }
    }

    fn read_materialize(&mut self, value: &Value, imports: &mut ImportSettings) {
        use crate::style::options::MaterializeHint;
        match value {
            Value::Bool(off, _) => {
                imports.materialize = match off {
                    true => MaterializeHint::Off,
                    false => MaterializeHint::Plain,
                }
            }
            other => {
                let path =
                    format!("{}.materialize_off", self.path_of(ValueName::Imports));
                let message =
                    messages::wrong_kind(&path, "`true` or `false`", &describe(other));
                self.problem(other.span(), message);
            }
        }
    }

    /// An entry's text, with a problem for each place it names that its kind has not.
    fn entry_text(&mut self, value: &Value, entry: &str, path: &str) -> Option<String> {
        let Value::String(text, _) = value else {
            let message = messages::wrong_kind(path, "a text", &describe(value));
            self.problem(value.span(), message);
            return None;
        };
        let allowed = places_of(entry);
        for place in find_places(text) {
            if !allowed.contains(&place.as_str()) {
                let message = messages::unknown_place(&place, path, allowed);
                self.problem(value.span(), message);
            }
        }
        Some(text.clone())
    }
}

/// A name of a CTE with its places: letters, digits, `_`, and `{place}`.
fn is_a_cte_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 120
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '{' | '}'))
}

/// The names written between braces as a place: `{model}`, not `{"input": …}`.
fn find_places(text: &str) -> Vec<String> {
    let mut places = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let name_length = after
            .chars()
            .take_while(|character| character.is_ascii_lowercase() || *character == '_')
            .count();
        if name_length > 0 && after[name_length..].starts_with('}') {
            places.push(after[..name_length].to_string());
        }
        rest = &rest[open + 1..];
    }
    places
}
