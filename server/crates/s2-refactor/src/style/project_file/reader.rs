//! The reader of one text: where a value stands in it (a line, or a scope of the
//! settings), the problems found on the way, and the keys every kind of text has.

use dbt_yaml::{Mapping, Value};
use s2_sql::{TextSpan, find_nearest};

use super::{MAX_PROBLEMS, ProjectFile, ProjectFileProblem, TOP_KEYS};
use crate::names::is_plain_name;
use crate::project_rules::{
    Place, PlaceRules, PresetName, ProjectFileName, RuleState, RulesProblem, Said,
    ValueName,
};
use crate::style::CustomRuleId;
use crate::style::messages;

/// What a text is: the project file, a file it extends, or a preset.
#[derive(Debug, Clone, Copy)]
pub(super) enum Layer<'a> {
    Project,
    Extended { number: u8, label: &'a str },
    Preset(PresetName),
}

/// Where the values the reader reads come from.
#[derive(Debug, Clone, Copy)]
pub(super) enum Origin<'a> {
    File {
        text: &'a str,
        /// Bytes of byte order mark before the YAML the offsets of a span count from.
        shift: usize,
        file: ProjectFileName,
        layer: Layer<'a>,
    },
    Settings {
        place: Place,
    },
}

/// A problem as the reader finds it: on a span in the file, or on the setting.
pub(super) struct Found {
    pub(super) span: Option<TextSpan>,
    pub(super) message: String,
}

/// A rule named under `rules:` that no rule of dbt S2 has: it may be one the project
/// defines, which is known once the file is read.
pub(super) struct NamedCustom {
    pub(super) id: CustomRuleId,
    /// As written.
    pub(super) name: String,
    pub(super) span: Option<TextSpan>,
    pub(super) said: Said<RuleState>,
}

/// An entry of `extends:`, and its place in the file.
pub(super) struct ExtendsEntry {
    pub(super) entry: String,
    pub(super) span: Option<TextSpan>,
}

pub(super) struct Reader<'a> {
    pub(super) origin: Origin<'a>,
    pub(super) problems: Vec<Found>,
    pub(super) custom_named: Vec<NamedCustom>,
    pub(super) extends: Vec<ExtendsEntry>,
}

impl Reader<'_> {
    // ---- where -------------------------------------------------------------------

    /// What a problem calls the text: `dbt_s2.yml`, the path an extended file was
    /// written as, `a preset`.
    pub(super) fn file_label(&self) -> &str {
        match self.origin {
            Origin::File {
                layer: Layer::Extended { label, .. },
                ..
            } => label,
            Origin::File {
                layer: Layer::Preset(_),
                ..
            } => "a preset",
            Origin::File { file, .. } => file.as_str(),
            Origin::Settings { .. } => "the setting",
        }
    }

    /// The place the span names, cut at the end of its first line.
    pub(super) fn span_of(&self, span: &dbt_yaml::Span) -> Option<TextSpan> {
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

    /// The place of a byte offset of the text.
    pub(super) fn place_at(&self, offset: usize) -> Place {
        match self.origin {
            Origin::File {
                text,
                file,
                layer,
                shift: _,
            } => {
                let line = line_at(text, offset);
                match layer {
                    Layer::Project => Place::ProjectFile { file, line },
                    Layer::Extended { number, .. } => {
                        Place::Extended { file: number, line }
                    }
                    Layer::Preset(preset) => Place::Preset(preset),
                }
            }
            Origin::Settings { place } => place,
        }
    }

    /// Where a key names something: its line in the file, or the scope.
    pub(super) fn place_of(&self, span: &dbt_yaml::Span) -> Place {
        let shift = match self.origin {
            Origin::File { shift, .. } => shift,
            Origin::Settings { .. } => 0,
        };
        self.place_at(span.start.index + shift)
    }

    /// The name a problem gives a value: its path in the file, or the setting.
    pub(super) fn path_of(&self, name: ValueName) -> String {
        match self.origin {
            Origin::File { .. } if name == ValueName::Extends => "extends".to_string(),
            Origin::File { .. } => format!("style.{}", name.id()),
            Origin::Settings { .. } => name.setting().to_string(),
        }
    }

    pub(super) fn rules_path(&self) -> &'static str {
        match self.origin {
            Origin::File { .. } => "rules",
            Origin::Settings { .. } => "dbtS2.rules",
        }
    }

    pub(super) fn problem(&mut self, span: &dbt_yaml::Span, message: String) {
        let span = self.span_of(span);
        self.problems.push(Found { span, message });
    }

    pub(super) fn fail_to_read(&mut self, error: &dbt_yaml::Error) {
        let Origin::File { text, shift, .. } = self.origin else {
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
        let message = messages::not_yaml(self.file_label(), first);
        self.problems.push(Found {
            span: Some(TextSpan::new(line_start, line_end)),
            message,
        });
    }

    /// A key that stands twice in one mapping: the first is read.
    pub(super) fn name_repetition(&mut self, again: &Value, first_at: usize) {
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

    pub(super) fn finish_file(self, mut rules: PlaceRules) -> ProjectFile {
        let Origin::File { text, .. } = self.origin else {
            unreachable!("only a file is finished as a file");
        };
        let label = self.file_label().to_string();
        let is_the_project_file = matches!(
            self.origin,
            Origin::File {
                layer: Layer::Project,
                ..
            }
        );
        let place_of_line = |offset: usize| match self.origin {
            Origin::File {
                file,
                layer: Layer::Project,
                ..
            } => Place::ProjectFile {
                file,
                line: line_at(text, offset),
            },
            Origin::File {
                layer: Layer::Extended { number, .. },
                ..
            } => Place::Extended {
                file: number,
                line: line_at(text, offset),
            },
            Origin::File {
                layer: Layer::Preset(preset),
                ..
            } => Place::Preset(preset),
            Origin::Settings { place } => place,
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
            // What is wrong in another file is said with the name of that file.
            let message = match is_the_project_file {
                true => found.message,
                false => {
                    format!("`{}`: {}", messages::plain_line(&label), found.message)
                }
            };
            rules.problems.push(RulesProblem {
                place: place_of_line(span.start),
                message: message.clone(),
            });
            problems.push(ProjectFileProblem { span, message });
        }
        ProjectFile { rules, problems }
    }

    /// The key as text, or a problem when it is not.
    pub(super) fn key_text(&mut self, key: &Value) -> Option<String> {
        match key {
            Value::String(name, _) => Some(name.clone()),
            other => {
                let message = messages::wrong_kind("a key", "a text", &describe(other));
                self.problem(other.span(), message);
                None
            }
        }
    }

    pub(super) fn unknown_key(
        &mut self,
        key: &Value,
        name: &str,
        under: &str,
        keys: &[&str],
    ) {
        let known: Vec<String> = keys.iter().map(|key| key.to_string()).collect();
        let nearest = find_nearest(name, &known);
        let message = messages::unknown_key(name, under, keys, nearest);
        self.problem(key.span(), message);
    }

    // ---- the file --------------------------------------------------------------

    pub(super) fn read_top(&mut self, top: &Mapping, rules: &mut PlaceRules) {
        let is_the_project_file = matches!(
            self.origin,
            Origin::File {
                layer: Layer::Project,
                ..
            }
        );
        for (key, value) in top {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            match name.as_str() {
                "rules" => rules.states = self.read_rules(value),
                "style" => self.read_style(value, rules),
                // A file that is extended has its own `extends:` read where it is
                // found, and a preset has none.
                "extends" if !is_the_project_file => {}
                "extends" => {
                    self.read_value(ValueName::Extends, key.span(), value, rules)
                }
                _ => {
                    let under = match self.origin {
                        Origin::File { .. } => format!("of {}", self.file_label()),
                        Origin::Settings { .. } => String::new(),
                    };
                    self.unknown_key(key, &name, &under, &TOP_KEYS)
                }
            }
        }
    }

    pub(super) fn read_style(&mut self, value: &Value, rules: &mut PlaceRules) {
        let Some(style) = self.mapping_or_empty(value, "style") else {
            return;
        };
        for (key, value) in style {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            let value_name = ValueName::ALL
                .into_iter()
                .find(|known| known.id() == name && *known != ValueName::Extends);
            match (name.as_str(), value_name) {
                (_, Some(value_name)) => {
                    self.read_value(value_name, key.span(), value, rules)
                }
                ("off", None) => self.say_the_new_form(key, value, RuleState::Off),
                ("decided", None) => self.say_the_new_form(key, value, RuleState::Fix),
                _ => self.unknown_key(
                    key,
                    &name,
                    "under `style`",
                    &ValueName::STYLE_KEYS,
                ),
            }
        }
    }

    /// The mapping a key holds; nothing for `key:` with no value, a problem for
    /// anything else.
    pub(super) fn mapping_or_empty<'v>(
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

    // ---- the values ------------------------------------------------------------

    /// A value of the house style; `key` is where its key stands.
    pub(super) fn read_value(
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
            other => {
                if let Some(value) = self.read_option(other, value) {
                    rules.options.insert(other, Said { value, place });
                }
            }
        }
    }

    pub(super) fn list_of<'v>(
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
    pub(super) fn name_of(&mut self, value: &Value, path: &str) -> Option<String> {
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

    pub(super) fn text_of(&mut self, value: &Value, path: &str) -> Option<String> {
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
pub(super) fn line_at(text: &str, offset: usize) -> u32 {
    let offset = offset.min(text.len());
    let breaks = text.as_bytes()[..offset]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count();
    u32::try_from(breaks + 1).unwrap_or(u32::MAX)
}

pub(super) fn describe(value: &Value) -> String {
    match value {
        Value::Null(..) => "empty",
        Value::Bool(..) => "true or false",
        Value::Number(..) => "a number",
        Value::String(text, _) if text.trim().is_empty() => "a text with nothing in it",
        Value::String(..) => "a text",
        Value::Sequence(..) => "a list",
        Value::Mapping(..) => "a mapping",
        Value::Tagged(..) => "a tagged value",
    }
    .to_string()
}
