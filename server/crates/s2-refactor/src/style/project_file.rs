//! The project file (`dbt_s2.yml`, next to `dbt_project.yml`): the states of the rules
//! under `rules:` and the values of the house style under `style:`. A key it does not
//! know, a rule it does not know or a value of the wrong kind is a problem on its line,
//! and the rest of the file applies. The same checks read a value from VS Code's
//! settings (`read_settings_value`), whose problems name the scope instead of a line.

use std::collections::BTreeMap;

use dbt_yaml::mapping::DuplicateKey;
use dbt_yaml::{Mapping, Value};
use s2_sql::{TextSpan, find_nearest};

use super::import_call::{find_call_tags, read_call};
use super::messages;
use crate::names::is_plain_name;
use crate::project_rules::{
    Place, PlaceKind, PlaceRules, ProjectFileName, ProjectRule, RuleState,
    RulesProblem, Said, ValueName,
};

pub const PROJECT_FILE_NAME: &str = "dbt_s2.yml";

/// A project file is a few dozen lines; a bigger one is not read.
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// How deep lists and mappings may nest in flow style (`[[[…]]]`); the parser's time
/// grows with the square of the depth.
const MAX_FLOW_DEPTH: usize = 64;
/// More problems than this are not listed one by one.
pub(crate) const MAX_PROBLEMS: usize = 100;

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

impl Default for ImportSettings {
    fn default() -> ImportSettings {
        ImportSettings {
            style: ImportStyle::Cte,
            macro_name: None,
            call: None,
            entries: ImportEntries::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvoidedFunction {
    pub name: String,
    pub replacement: Option<String>,
    pub reason: Option<String>,
}

/// The values of the house style in force (`RulesInForce::settings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleSettings {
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
            final_cte: DEFAULT_FINAL_CTE.to_string(),
            imports: ImportSettings::default(),
            remove_comments_starting_with: Vec::new(),
            avoid_functions: Vec::new(),
        }
    }
}

/// A problem on its place in the project file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileProblem {
    pub span: TextSpan,
    pub message: String,
}

/// What the project file names, each on its line, and its problems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    pub rules: PlaceRules,
    pub problems: Vec<ProjectFileProblem>,
}

impl Default for ProjectFile {
    fn default() -> ProjectFile {
        read_project_file("")
    }
}

const TOP_KEYS: [&str; 2] = ["rules", "style"];
const STYLE_KEYS: [&str; 4] = [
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

/// `dbt_s2.yml`'s text, as far as it can be read.
pub fn read_project_file(text: &str) -> ProjectFile {
    read_project_file_named(ProjectFileName::DbtS2Yml, text)
}

/// The text of the project file of this name.
pub fn read_project_file_named(file: ProjectFileName, text: &str) -> ProjectFile {
    let bom = text
        .strip_prefix('\u{feff}')
        .map_or(0, |_| '\u{feff}'.len_utf8());
    let mut reader = Reader {
        origin: Origin::File {
            text,
            shift: bom,
            file,
        },
        problems: Vec::new(),
    };
    let mut rules = PlaceRules::of(PlaceKind::ProjectFile(file));
    if let Some(unreadable) = find_what_is_not_read(file, text) {
        reader.problems.push(unreadable);
        return reader.finish_file(rules);
    }
    let mut repeated = Vec::new();
    let parsed = Value::from_str(&text[bom..], |_, again: &Value, first: &Value| {
        repeated.push((again.clone(), first.span().start.index));
        DuplicateKey::Ignore
    });
    match parsed {
        Err(error) => reader.fail_to_read(&error),
        Ok(Value::Null(..)) => {}
        Ok(Value::Mapping(top, _)) => reader.read_top(&top, &mut rules),
        Ok(other) => {
            let message =
                messages::wrong_kind(file.as_str(), "a mapping", &describe(&other));
            reader.problem(other.span(), message);
        }
    }
    for (again, first_at) in repeated {
        reader.name_repetition(&again, first_at);
    }
    reader.problems.sort_by_key(|problem| problem.span);
    reader.finish_file(rules)
}

/// A reason to read none of the text, on the line it is found on: the file is too big,
/// or nests so deep that reading it would take long.
fn find_what_is_not_read(file: ProjectFileName, text: &str) -> Option<Found> {
    let first_line = TextSpan::new(0, text.find('\n').unwrap_or(text.len()));
    if text.len() > MAX_FILE_BYTES {
        let message = messages::too_big(file.as_str(), text.len(), MAX_FILE_BYTES);
        return Some(Found {
            span: Some(first_line),
            message,
        });
    }
    let mut depth = 0usize;
    let mut line_start = 0;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth = depth.saturating_sub(1),
            b'\n' => line_start = at + 1,
            _ => {}
        }
        if depth > MAX_FLOW_DEPTH {
            let line_end = text[at..].find('\n').map_or(text.len(), |end| at + end);
            return Some(Found {
                span: Some(TextSpan::new(line_start, line_end)),
                message: messages::too_deep(file.as_str(), MAX_FLOW_DEPTH),
            });
        }
    }
    None
}

/// The six settings of `package.json` that name rules and values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingName {
    Rules,
    Value(ValueName),
    /// `dbtS2.lint.disabledRules`, deprecated: each rule in it is off at its scope
    /// unless `dbtS2.rules` of the same scope names it.
    DisabledRules,
}

/// A value of one of the six settings, read with the checks of the same value in the
/// project file; `place` is the scope it came from.
pub(crate) fn read_settings_value(
    name: SettingName,
    value: &Value,
    place: Place,
    rules: &mut PlaceRules,
) {
    let mut reader = Reader {
        origin: Origin::Settings { place },
        problems: Vec::new(),
    };
    match name {
        SettingName::Rules => {
            for (rule, said) in reader.read_rules(value) {
                rules.states.insert(rule, said);
            }
        }
        SettingName::Value(value_name) => {
            reader.read_value(value_name, value.span(), value, rules)
        }
        SettingName::DisabledRules => reader.read_disabled_rules(value, rules),
    }
    let problems = reader.problems.into_iter().map(|found| RulesProblem {
        place,
        message: found.message,
    });
    rules.problems.extend(problems);
}

/// Where the values the reader reads come from.
enum Origin<'a> {
    File {
        text: &'a str,
        /// Bytes of byte order mark before the YAML the offsets of a span count from.
        shift: usize,
        file: ProjectFileName,
    },
    Settings {
        place: Place,
    },
}

/// A problem as the reader finds it: on a span in the file, or on the setting.
struct Found {
    span: Option<TextSpan>,
    message: String,
}

struct Reader<'a> {
    origin: Origin<'a>,
    problems: Vec<Found>,
}

impl Reader<'_> {
    // ---- where -------------------------------------------------------------------

    /// The place the span names, cut at the end of its first line.
    fn span_of(&self, span: &dbt_yaml::Span) -> Option<TextSpan> {
        let Origin::File { text, shift, .. } = self.origin else {
            return None;
        };
        let start = (span.start.index + shift).min(text.len());
        let end = (span.end.index + shift).clamp(start, text.len());
        let line_end = text[start..end].find('\n').map_or(end, |at| start + at);
        // A key's span ends with its colon, a list item's with its comma.
        let kept = text[start..line_end]
            .trim_end()
            .trim_end_matches([':', ','])
            .trim_end();
        let end = start + kept.len();
        Some(TextSpan::new(start, end.max(start)))
    }

    /// Where a key names something: its line in the file, or the scope.
    fn place_of(&self, span: &dbt_yaml::Span) -> Place {
        match self.origin {
            Origin::File { text, shift, file } => Place::ProjectFile {
                file,
                line: line_at(text, span.start.index + shift),
            },
            Origin::Settings { place } => place,
        }
    }

    /// The name a problem gives a value: its path in the file, or the setting.
    fn path_of(&self, name: ValueName) -> String {
        match self.origin {
            Origin::File { .. } => format!("style.{}", name.id()),
            Origin::Settings { .. } => name.setting().to_string(),
        }
    }

    fn rules_path(&self) -> &'static str {
        match self.origin {
            Origin::File { .. } => "rules",
            Origin::Settings { .. } => "dbtS2.rules",
        }
    }

    fn problem(&mut self, span: &dbt_yaml::Span, message: String) {
        let span = self.span_of(span);
        self.problems.push(Found { span, message });
    }

    fn fail_to_read(&mut self, error: &dbt_yaml::Error) {
        let Origin::File { text, shift, file } = self.origin else {
            return;
        };
        let at = error.location().map_or(0, |marker| marker.index + shift);
        let start = at.min(text.len());
        let line_start = text[..start].rfind('\n').map_or(0, |found| found + 1);
        let line_end = text[start..]
            .find('\n')
            .map_or(text.len(), |found| start + found);
        let reason = error.to_string();
        let first = reason.lines().next().unwrap_or_default();
        self.problems.push(Found {
            span: Some(TextSpan::new(line_start, line_end)),
            message: messages::not_yaml(file.as_str(), first),
        });
    }

    /// A key that stands twice in one mapping: the first is read.
    fn name_repetition(&mut self, again: &Value, first_at: usize) {
        let Origin::File { text, shift, .. } = self.origin else {
            return;
        };
        let key = match again {
            Value::String(key, _) => key.clone(),
            other => describe(other),
        };
        let line = line_at(text, first_at + shift);
        let message = messages::named_a_second_time(&key, line);
        self.problem(again.span(), message);
    }

    fn finish_file(self, mut rules: PlaceRules) -> ProjectFile {
        let Origin::File { text, file, .. } = self.origin else {
            unreachable!("only a file is finished as a file");
        };
        let mut problems = Vec::new();
        let hidden = self.problems.len().saturating_sub(MAX_PROBLEMS);
        let mut listed = self.problems;
        let more = listed.split_off(listed.len() - hidden);
        if let Some(last) = more.first().filter(|_| hidden > 0) {
            listed.push(Found {
                span: last.span,
                message: messages::more_problems(hidden),
            });
        }
        for found in listed {
            let span = found.span.unwrap_or_default();
            let line = line_at(text, span.start);
            rules.problems.push(RulesProblem {
                place: Place::ProjectFile { file, line },
                message: found.message.clone(),
            });
            problems.push(ProjectFileProblem {
                span,
                message: found.message,
            });
        }
        ProjectFile { rules, problems }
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

    fn unknown_key(&mut self, key: &Value, name: &str, under: &str, keys: &[&str]) {
        let known: Vec<String> = keys.iter().map(|key| key.to_string()).collect();
        let nearest = find_nearest(name, &known);
        let message = messages::unknown_key(name, under, keys, nearest);
        self.problem(key.span(), message);
    }

    // ---- the file --------------------------------------------------------------

    fn read_top(&mut self, top: &Mapping, rules: &mut PlaceRules) {
        for (key, value) in top {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            match name.as_str() {
                "rules" => rules.states = self.read_rules(value),
                "style" => self.read_style(value, rules),
                _ => {
                    let under = match self.origin {
                        Origin::File { file, .. } => format!("of {}", file.as_str()),
                        Origin::Settings { .. } => String::new(),
                    };
                    self.unknown_key(key, &name, &under, &TOP_KEYS)
                }
            }
        }
    }

    fn read_style(&mut self, value: &Value, rules: &mut PlaceRules) {
        let Some(style) = self.mapping_or_empty(value, "style") else {
            return;
        };
        for (key, value) in style {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            let value_name =
                ValueName::ALL.into_iter().find(|known| known.id() == name);
            match (name.as_str(), value_name) {
                (_, Some(value_name)) => {
                    self.read_value(value_name, key.span(), value, rules)
                }
                ("off", None) => self.say_the_new_form(key, value, RuleState::Off),
                ("decided", None) => self.say_the_new_form(key, value, RuleState::Fix),
                _ => self.unknown_key(key, &name, "under `style`", &STYLE_KEYS),
            }
        }
    }

    /// `style.off` and `style.decided` are not read: the problem says how the first rule
    /// they name is written under `rules:`.
    fn say_the_new_form(&mut self, key: &Value, value: &Value, state: RuleState) {
        let first = match value {
            Value::Sequence(items, _) => items.iter().find_map(|item| match item {
                Value::String(name, _) => ProjectRule::parse(name),
                _ => None,
            }),
            _ => None,
        };
        let (word, example) = match state {
            RuleState::Fix => ("decided", "length-bytes"),
            _ => ("off", "join-type"),
        };
        let example = first.map_or(example, ProjectRule::id);
        let message = messages::written_under_rules(word, example, state.id());
        self.problem(key.span(), message);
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

    // ---- the rules -------------------------------------------------------------

    /// A map from a rule's id to `on`, `off` or `fix` (`true` and `false` are `on` and
    /// `off`).
    fn read_rules(&mut self, value: &Value) -> BTreeMap<ProjectRule, Said<RuleState>> {
        let mut named = BTreeMap::new();
        let Some(mapping) = self.mapping_or_empty(value, self.rules_path()) else {
            return named;
        };
        for (key, state) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            let Some(rule) = self.find_rule(key, &name) else {
                continue;
            };
            let Some(state) = self.read_state(rule, &name, state) else {
                continue;
            };
            let place = self.place_of(key.span());
            named.entry(rule).or_insert(Said {
                value: state,
                place,
            });
        }
        named
    }

    /// The rule a name names, or a problem with the closest name.
    fn find_rule(&mut self, at: &Value, name: &str) -> Option<ProjectRule> {
        let rule = ProjectRule::parse(name);
        if rule.is_none() {
            let known = ProjectRule::ids();
            // No id is longer than this, and a longer name is nobody's near miss.
            let nearest = (name.chars().count() <= 40)
                .then(|| find_nearest(name, &known))
                .flatten();
            let message = messages::no_rule_named(name, nearest);
            self.problem(at.span(), message);
        }
        rule
    }

    fn read_state(
        &mut self,
        rule: ProjectRule,
        name: &str,
        value: &Value,
    ) -> Option<RuleState> {
        let state = match value {
            Value::Bool(true, _) => Some(RuleState::On),
            Value::Bool(false, _) => Some(RuleState::Off),
            Value::String(word, _) => RuleState::parse(word),
            _ => None,
        };
        let Some(state) = state else {
            let found = match value {
                Value::String(word, _) => format!("`{}`", messages::plain_line(word)),
                other => describe(other),
            };
            let path = format!("{}.{}", self.rules_path(), messages::plain_line(name));
            let message = messages::wrong_kind(&path, "`on`, `off` or `fix`", &found);
            self.problem(value.span(), message);
            return None;
        };
        if state == RuleState::Fix && !rule.has_a_fix_to_decide() {
            self.problem(value.span(), messages::no_fix_to_decide(rule));
            return None;
        }
        Some(state)
    }

    /// The deprecated list: off at this scope, unless `dbtS2.rules` names the rule.
    fn read_disabled_rules(&mut self, value: &Value, rules: &mut PlaceRules) {
        let path = "dbtS2.lint.disabledRules";
        let wanted = "a list of rule names";
        let Some(items) = self.list_of(value, path, wanted) else {
            return;
        };
        let place = self.place_of(value.span());
        for item in items {
            let Value::String(name, _) = item else {
                let message = messages::wrong_kind(path, wanted, &describe(item));
                self.problem(item.span(), message);
                continue;
            };
            let Some(rule) = self.find_rule(item, name) else {
                continue;
            };
            rules.states.entry(rule).or_insert(Said {
                value: RuleState::Off,
                place,
            });
        }
    }

    // ---- the values ------------------------------------------------------------

    /// A value of the house style; `key` is where its key stands.
    fn read_value(
        &mut self,
        name: ValueName,
        key: &dbt_yaml::Span,
        value: &Value,
        rules: &mut PlaceRules,
    ) {
        let place = self.place_of(key);
        let path = self.path_of(name);
        match name {
            ValueName::FinalCte => {
                rules.final_cte = self
                    .name_of(value, &path)
                    .map(|value| Said { value, place });
            }
            ValueName::Imports => {
                rules.imports =
                    self.read_imports(value).map(|value| Said { value, place });
            }
            ValueName::RemoveCommentsStartingWith => {
                rules.remove_comments_starting_with = self
                    .read_texts(value, &path)
                    .map(|value| Said { value, place });
            }
            ValueName::AvoidFunctions => {
                rules.avoid_functions = self
                    .read_avoid_functions(value)
                    .map(|value| Said { value, place });
            }
        }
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

    fn read_texts(&mut self, value: &Value, path: &str) -> Option<Vec<String>> {
        let items = self.list_of(value, path, "a list of texts")?;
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
        Some(texts)
    }

    fn read_imports(&mut self, value: &Value) -> Option<ImportSettings> {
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

    fn read_avoid_functions(&mut self, value: &Value) -> Option<Vec<AvoidedFunction>> {
        let base = self.path_of(ValueName::AvoidFunctions);
        let wanted = "a list of entries, each with a `name`";
        let items = self.list_of(value, &base, wanted)?;
        let mut avoided = Vec::new();
        for (position, item) in items.iter().enumerate() {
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

/// The 1-based line of a byte offset.
fn line_at(text: &str, offset: usize) -> u32 {
    let offset = offset.min(text.len());
    let breaks = text.as_bytes()[..offset]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count();
    u32::try_from(breaks + 1).unwrap_or(u32::MAX)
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
