//! `dbt_s2.yml`, next to `dbt_project.yml`: the project's own style rules. Read as the
//! engine reads YAML; a key it does not know, a rule it does not know or a value of the
//! wrong kind is a problem on its line, and the rest of the file applies.

use std::collections::BTreeSet;

use dbt_yaml::{Mapping, Value};
use s2_sql::{TextSpan, find_nearest};

use super::StyleRule;
use super::import_call::{find_call_tags, read_call};
use super::messages::{self, Under};
use crate::names::is_plain_name;

pub const PROJECT_FILE_NAME: &str = "dbt_s2.yml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStyle {
    /// One CTE per input, `select * from {{ ref('…') }}`.
    Cte,
    /// One call of the project's macro.
    Macro,
}

/// How one input is written in the list the project's import macro takes; each text has
/// the places `{model}`, `{table}` and `{source}` where its kind has them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportEntries {
    pub reference: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSettings {
    pub style: ImportStyle,
    pub macro_name: Option<String>,
    /// The layout of a call that does not exist yet: a text with one line `{entries}`.
    pub call: Option<String>,
    pub entries: ImportEntries,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvoidedFunction {
    pub name: String,
    pub replacement: Option<String>,
    pub reason: Option<String>,
}

/// What the project says about its style; every part is optional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleSettings {
    pub off: BTreeSet<StyleRule>,
    /// Rules to decide that the project has decided: *Refactor File* makes their fix.
    pub decided: BTreeSet<StyleRule>,
    /// The name of the last CTE.
    pub final_cte: String,
    pub imports: ImportSettings,
    pub remove_comments_starting_with: Vec<String>,
    pub avoid_functions: Vec<AvoidedFunction>,
}

pub const DEFAULT_FINAL_CTE: &str = "final";

impl Default for StyleSettings {
    fn default() -> StyleSettings {
        StyleSettings {
            off: BTreeSet::new(),
            decided: BTreeSet::new(),
            final_cte: DEFAULT_FINAL_CTE.to_string(),
            imports: ImportSettings {
                style: ImportStyle::Cte,
                macro_name: None,
                call: None,
                entries: ImportEntries::default(),
            },
            remove_comments_starting_with: Vec::new(),
            avoid_functions: Vec::new(),
        }
    }
}

/// A problem on its place in `dbt_s2.yml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileProblem {
    pub span: TextSpan,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFile {
    pub settings: StyleSettings,
    pub problems: Vec<ProjectFileProblem>,
}

const STYLE_KEYS: [&str; 6] = [
    "off",
    "decided",
    "final_cte",
    "imports",
    "remove_comments_starting_with",
    "avoid_functions",
];
const IMPORT_KEYS: [&str; 4] = ["style", "macro", "call", "entries"];
const ENTRY_KEYS: [&str; 2] = ["ref", "source"];
const AVOID_KEYS: [&str; 3] = ["name", "use", "because"];

/// The places each entry may have.
fn places_of(entry: &str) -> &'static [&'static str] {
    match entry {
        "ref" => &["model"],
        _ => &["table", "source"],
    }
}

/// The line of a call text that the entries go on.
pub const ENTRIES_PLACE: &str = "{entries}";

/// The file's text, as far as it can be read.
pub fn read_project_file(text: &str) -> ProjectFile {
    let bom = text
        .strip_prefix('\u{feff}')
        .map_or(0, |_| '\u{feff}'.len_utf8());
    let yaml = &text[bom..];
    let mut reader = Reader {
        text,
        shift: bom,
        problems: Vec::new(),
    };
    let mut settings = StyleSettings::default();
    match dbt_yaml::from_str::<Value>(yaml) {
        Err(error) => reader.fail_to_read(&error),
        Ok(Value::Null(..)) => {}
        Ok(Value::Mapping(top, _)) => reader.read_top(&top, &mut settings),
        Ok(other) => {
            let message =
                messages::wrong_kind("dbt_s2.yml", "a mapping", &describe(&other));
            reader.problem(other.span(), message);
        }
    }
    reader.problems.sort_by_key(|problem| problem.span);
    ProjectFile {
        settings,
        problems: reader.problems,
    }
}

struct Reader<'a> {
    text: &'a str,
    /// Bytes of byte order mark before the YAML the offsets of a span count from.
    shift: usize,
    problems: Vec<ProjectFileProblem>,
}

impl Reader<'_> {
    /// The place the span names, cut at the end of its first line.
    fn place(&self, span: &dbt_yaml::Span) -> TextSpan {
        let start = (span.start.index + self.shift).min(self.text.len());
        let end = (span.end.index + self.shift).clamp(start, self.text.len());
        let line_end = self.text[start..end]
            .find('\n')
            .map_or(end, |at| start + at);
        // A key's span ends with its colon, a list item's with its comma.
        let kept = self.text[start..line_end]
            .trim_end()
            .trim_end_matches([':', ','])
            .trim_end();
        let end = start + kept.len();
        TextSpan::new(start, end.max(start))
    }

    fn problem(&mut self, span: &dbt_yaml::Span, message: String) {
        let span = self.place(span);
        self.problems.push(ProjectFileProblem { span, message });
    }

    fn fail_to_read(&mut self, error: &dbt_yaml::Error) {
        let at = error
            .location()
            .map_or(0, |marker| marker.index + self.shift);
        let start = at.min(self.text.len());
        let line_start = self.text[..start].rfind('\n').map_or(0, |found| found + 1);
        let line_end = self.text[start..]
            .find('\n')
            .map_or(self.text.len(), |found| start + found);
        let reason = error.to_string();
        let first = reason.lines().next().unwrap_or_default();
        self.problems.push(ProjectFileProblem {
            span: TextSpan::new(line_start, line_end),
            message: messages::not_yaml(first),
        });
    }

    /// The key as text, or a problem when it is not.
    fn key_text(&mut self, key: &Value) -> Option<String> {
        match key {
            Value::String(name, _) => Some(name.clone()),
            other => {
                let message = messages::wrong_kind("a key", "a text", &describe(other));
                self.problem(other.span(), message);
                None
            }
        }
    }

    fn unknown_key(&mut self, key: &Value, name: &str, under: Under, keys: &[&str]) {
        let known: Vec<String> = keys.iter().map(|key| key.to_string()).collect();
        let nearest = find_nearest(name, &known);
        let message = messages::unknown_key(name, under, keys, nearest);
        self.problem(key.span(), message);
    }

    fn read_top(&mut self, top: &Mapping, settings: &mut StyleSettings) {
        for (key, value) in top {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            match name.as_str() {
                "style" => self.read_style(value, settings),
                _ => self.unknown_key(key, &name, Under::Top, &["style"]),
            }
        }
    }

    fn read_style(&mut self, value: &Value, settings: &mut StyleSettings) {
        let Some(style) = self.mapping_or_empty(value, "style") else {
            return;
        };
        for (key, value) in style {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            match name.as_str() {
                "off" => self.read_off(value, settings),
                "decided" => self.read_decided(value, settings),
                "final_cte" => self.read_final_cte(value, settings),
                "imports" => self.read_imports(value, &mut settings.imports),
                "remove_comments_starting_with" => {
                    let path = "style.remove_comments_starting_with";
                    settings.remove_comments_starting_with =
                        self.read_texts(value, path);
                }
                "avoid_functions" => self.read_avoid_functions(value, settings),
                _ => self.unknown_key(key, &name, Under::Style, &STYLE_KEYS),
            }
        }
    }

    /// The mapping a key holds; nothing for `key:` with no value, a problem for
    /// anything else.
    fn mapping_or_empty<'v>(
        &mut self,
        value: &'v Value,
        path: &str,
    ) -> Option<&'v Mapping> {
        match value {
            Value::Mapping(mapping, _) => Some(mapping),
            Value::Null(..) => None,
            other => {
                let message = messages::wrong_kind(path, "a mapping", &describe(other));
                self.problem(other.span(), message);
                None
            }
        }
    }

    fn read_off(&mut self, value: &Value, settings: &mut StyleSettings) {
        for (rule, _) in self.read_rule_names(value, "style.off") {
            settings.off.insert(rule);
        }
    }

    /// Rules to decide with one fix; any other rule is a problem that says why.
    fn read_decided(&mut self, value: &Value, settings: &mut StyleSettings) {
        for (rule, item) in self.read_rule_names(value, "style.decided") {
            match StyleRule::DECIDABLE.contains(&rule) {
                true => {
                    settings.decided.insert(rule);
                }
                false => self.problem(item.span(), messages::not_decidable(rule)),
            }
        }
    }

    /// The rules a list names, each with its item; a name that is no rule is a problem.
    fn read_rule_names<'v>(
        &mut self,
        value: &'v Value,
        path: &str,
    ) -> Vec<(StyleRule, &'v Value)> {
        let known: Vec<String> =
            StyleRule::ALL.iter().map(|r| r.id().to_string()).collect();
        let Some(items) = self.list_of(value, path, "a list of rule names") else {
            return Vec::new();
        };
        let mut rules = Vec::new();
        for (position, item) in items.iter().enumerate() {
            let Value::String(name, _) = item else {
                let at = format!("{path}[{}]", position + 1);
                let message = messages::wrong_kind(&at, "a rule name", &describe(item));
                self.problem(item.span(), message);
                continue;
            };
            match StyleRule::parse(name) {
                Some(rule) => rules.push((rule, item)),
                None => {
                    let message =
                        messages::unknown_rule(name, find_nearest(name, &known));
                    self.problem(item.span(), message);
                }
            }
        }
        rules
    }

    fn list_of<'v>(
        &mut self,
        value: &'v Value,
        path: &str,
        wanted: &str,
    ) -> Option<&'v Vec<Value>> {
        match value {
            Value::Sequence(items, _) => Some(items),
            Value::Null(..) => None,
            other => {
                let message = messages::wrong_kind(path, wanted, &describe(other));
                self.problem(other.span(), message);
                None
            }
        }
    }

    fn read_final_cte(&mut self, value: &Value, settings: &mut StyleSettings) {
        if let Some(name) = self.name_of(value, "style.final_cte") {
            settings.final_cte = name;
        }
    }

    /// A text of letters, digits and `_`.
    fn name_of(&mut self, value: &Value, path: &str) -> Option<String> {
        match value {
            Value::String(name, _) if is_plain_name(name) => Some(name.clone()),
            other => {
                let wanted = "a name of letters, digits and `_`";
                let message = messages::wrong_kind(path, wanted, &describe(other));
                self.problem(other.span(), message);
                None
            }
        }
    }

    fn read_texts(&mut self, value: &Value, path: &str) -> Vec<String> {
        let Some(items) = self.list_of(value, path, "a list of texts") else {
            return Vec::new();
        };
        let mut texts = Vec::new();
        for (position, item) in items.iter().enumerate() {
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
        texts
    }

    fn read_imports(&mut self, value: &Value, imports: &mut ImportSettings) {
        let Some(mapping) = self.mapping_or_empty(value, "style.imports") else {
            return;
        };
        for (key, value) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            match name.as_str() {
                "style" => self.read_import_style(value, imports),
                "macro" => {
                    imports.macro_name = self.name_of(value, "style.imports.macro");
                }
                "call" => imports.call = self.read_call(value),
                "entries" => self.read_entries(value, &mut imports.entries),
                _ => self.unknown_key(key, &name, Under::Imports, &IMPORT_KEYS),
            }
        }
        self.check_call_is_found_again(mapping, imports);
        if imports.style == ImportStyle::Macro && imports.macro_name.is_none() {
            let at = mapping.iter().find(
                |(key, _)| matches!(key, Value::String(name, _) if name == "style"),
            );
            if let Some((_, style)) = at {
                let message = messages::macro_style_needs_a_macro();
                self.problem(style.span(), message);
            }
        }
    }

    /// The layout of a new call: one line of it is `{entries}`.
    fn read_call(&mut self, value: &Value) -> Option<String> {
        let Value::String(text, _) = value else {
            let path = "style.imports.call";
            let message = messages::wrong_kind(path, "a text", &describe(value));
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
            let message = messages::call_needs_one_entries_line(&found);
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
        let message = messages::call_not_found_again(macro_name);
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
                let message = messages::wrong_kind(
                    "style.imports.style",
                    "`cte` or `macro`",
                    &found,
                );
                self.problem(other.span(), message);
            }
        }
    }

    fn read_entries(&mut self, value: &Value, entries: &mut ImportEntries) {
        let Some(mapping) = self.mapping_or_empty(value, "style.imports.entries")
        else {
            return;
        };
        for (key, value) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            if !ENTRY_KEYS.contains(&name.as_str()) {
                self.unknown_key(key, &name, Under::Entries, &ENTRY_KEYS);
                continue;
            }
            let path = format!("style.imports.entries.{name}");
            let Some(text) = self.entry_text(value, &name, &path) else {
                continue;
            };
            match name.as_str() {
                "ref" => entries.reference = Some(text),
                _ => entries.source = Some(text),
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

    fn read_avoid_functions(&mut self, value: &Value, settings: &mut StyleSettings) {
        let wanted = "a list of entries, each with a `name`";
        let Some(items) = self.list_of(value, "style.avoid_functions", wanted) else {
            return;
        };
        for (position, item) in items.iter().enumerate() {
            let path = format!("style.avoid_functions[{}]", position + 1);
            let Value::Mapping(entry, _) = item else {
                let message = messages::wrong_kind(
                    &path,
                    "a mapping with a `name`",
                    &describe(item),
                );
                self.problem(item.span(), message);
                continue;
            };
            if let Some(avoided) = self.read_avoided(item, entry, &path) {
                settings.avoid_functions.push(avoided);
            }
        }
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
                _ => self.unknown_key(key, &word, Under::AvoidEntry, &AVOID_KEYS),
            }
        }
        let Some(name) = name else {
            if !entry
                .iter()
                .any(|(key, _)| matches!(key, Value::String(word, _) if word == "name"))
            {
                self.problem(item.span(), messages::avoid_entry_needs_a_name());
            }
            return None;
        };
        Some(AvoidedFunction {
            name,
            replacement,
            reason,
        })
    }

    fn text_of(&mut self, value: &Value, path: &str) -> Option<String> {
        match value {
            Value::String(text, _) => Some(text.clone()),
            other => {
                let message = messages::wrong_kind(path, "a text", &describe(other));
                self.problem(other.span(), message);
                None
            }
        }
    }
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

fn describe(value: &Value) -> String {
    match value {
        Value::Null(..) => "empty",
        Value::Bool(..) => "true or false",
        Value::Number(..) => "a number",
        Value::String(..) => "a text",
        Value::Sequence(..) => "a list",
        Value::Mapping(..) => "a mapping",
        Value::Tagged(..) => "a tagged value",
    }
    .to_string()
}
