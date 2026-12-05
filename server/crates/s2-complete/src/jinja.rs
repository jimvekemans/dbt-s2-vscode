//! Lists for a cursor inside a Jinja tag: what `{{ `, `ref('`, `source('`, `var('` and
//! `config(` can take.

use s2_draft::{TagKind, scan_jinja};
use s2_sql::TextSpan;

use crate::words::{self, BUILTIN_NAMES, CONFIG_KEYS, DBT_BUILTINS};
use crate::world::{DeclaredColumns, FileKind, MacroHome, MacroInfo, MacroKind};
use crate::{
    Candidate, CandidateKind, CompletionList, JinjaCursor, JinjaPlace, NextList,
    Subject, World,
};

/// `None` when `offset` of the template is not inside a tag: then the SQL decides.
pub fn locate_jinja_cursor(template: &str, offset: usize) -> Option<JinjaCursor> {
    let scan = scan_jinja(template);
    let tag = scan.tags.iter().find(|tag| {
        tag.opening().end <= offset && offset <= tag.inner.end.max(tag.opening().end)
    })?;
    if tag.kind == TagKind::Comment || !template.is_char_boundary(offset) {
        return Some(JinjaCursor {
            typed: TextSpan::new(offset, offset),
            place: JinjaPlace::Elsewhere,
        });
    }
    let start = tag.inner.start.max(tag.opening().end);
    Some(read_tag_text(template, start, offset, tag.kind))
}

#[derive(Debug, Default)]
struct OpenCall {
    name: String,
    argument: usize,
    /// The key of the argument being written, after `key=`.
    key: Option<String>,
    keys: Vec<String>,
    /// Quoted arguments by position.
    texts: Vec<Option<String>>,
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '.'
}

/// Reads the tag from `start` to the cursor: open calls, quotes and keys.
fn read_tag_text(
    template: &str,
    start: usize,
    offset: usize,
    kind: TagKind,
) -> JinjaCursor {
    let text = &template[start..offset];
    let mut calls: Vec<OpenCall> = Vec::new();
    let mut quote: Option<(char, usize)> = None;
    let mut last_word = String::new();
    let mut after_space = false;
    for (at, character) in text.char_indices() {
        if let Some((open, opened_at)) = quote {
            if character == open {
                quote = None;
                if let Some(call) = calls.last_mut() {
                    let index = call.argument;
                    if call.texts.len() <= index {
                        call.texts.resize(index + 1, None);
                    }
                    call.texts[index] = Some(text[opened_at..at].to_string());
                }
            }
            continue;
        }
        match character {
            '\'' | '"' => quote = Some((character, at + character.len_utf8())),
            '(' => calls.push(OpenCall {
                name: std::mem::take(&mut last_word),
                ..OpenCall::default()
            }),
            ')' => {
                calls.pop();
            }
            ',' => {
                if let Some(call) = calls.last_mut() {
                    call.argument += 1;
                    call.key = None;
                }
            }
            '=' if !text[at + 1..].starts_with('=') && !last_word.is_empty() => {
                if let Some(call) = calls.last_mut() {
                    call.keys.push(last_word.clone());
                    call.key = Some(std::mem::take(&mut last_word));
                }
            }
            _ => {}
        }
        match is_word_character(character) {
            true => {
                if after_space {
                    last_word.clear();
                }
                last_word.push(character);
            }
            false if character.is_whitespace() => {}
            false => last_word.clear(),
        }
        after_space = character.is_whitespace();
    }
    if let Some((_, opened_at)) = quote {
        let typed = TextSpan::new(start + opened_at, offset);
        let place = match calls.last() {
            Some(call) => match (call.name.as_str(), call.argument, &call.key) {
                ("ref", _, _) => JinjaPlace::RefName,
                ("source", 0, _) => JinjaPlace::SourceName,
                ("source", _, _) => JinjaPlace::SourceTable {
                    source: call.texts.first().cloned().flatten().unwrap_or_default(),
                },
                ("var", 0, _) => JinjaPlace::VariableName,
                ("config", _, Some(key)) => {
                    JinjaPlace::ConfigValue { key: key.clone() }
                }
                _ => JinjaPlace::Elsewhere,
            },
            None => JinjaPlace::Elsewhere,
        };
        return JinjaCursor { typed, place };
    }
    let word_start = text
        .char_indices()
        .rev()
        .take_while(|(_, character)| character.is_alphanumeric() || *character == '_')
        .last()
        .map_or(text.len(), |(at, _)| at);
    let typed = TextSpan::new(start + word_start, offset);
    let place = match calls.last() {
        Some(call) if call.name == "config" && call.key.is_none() => {
            JinjaPlace::ConfigKey {
                written: call.keys.clone(),
            }
        }
        Some(call) => JinjaPlace::Argument {
            name: call.name.clone(),
            argument: call.argument,
        },
        None if kind == TagKind::Expression && text[..word_start].trim().is_empty() => {
            JinjaPlace::ExpressionStart
        }
        None => JinjaPlace::Elsewhere,
    };
    JinjaCursor { typed, place }
}

pub(crate) fn gather_jinja_candidates(
    cursor: &JinjaCursor,
    world: &World,
) -> CompletionList {
    let list = List { cursor, world };
    match &cursor.place {
        JinjaPlace::ExpressionStart => list.gather_expression_starts(),
        JinjaPlace::RefName => list.gather_ref_names(),
        JinjaPlace::SourceName => list.gather_source_names(),
        JinjaPlace::SourceTable { source } => list.gather_source_tables(source),
        JinjaPlace::VariableName => list.gather_variables(),
        JinjaPlace::ConfigKey { written } => list.gather_config_keys(written),
        JinjaPlace::ConfigValue { key } => list.gather_config_values(key),
        JinjaPlace::Argument { .. } => CompletionList::empty(words::JINJA_ARGUMENT),
        JinjaPlace::Elsewhere => CompletionList::empty(words::NOTHING_IN_TAG),
    }
}

struct List<'c, 'w> {
    cursor: &'c JinjaCursor,
    world: &'c World<'w>,
}

/// Macros dbt calls itself are not offered: materializations, tests and the versions
/// of a macro for one adapter.
pub(crate) fn is_offered_macro(info: &MacroInfo) -> bool {
    info.kind == MacroKind::Macro
        && !info.name.contains("__")
        && !BUILTIN_NAMES.contains(&info.name.as_str())
}

pub(crate) fn describe_home(home: &MacroHome) -> &str {
    match home {
        MacroHome::File(path) => path,
        MacroHome::Package(package) => package,
    }
}

pub(crate) fn write_macro_signature(info: &MacroInfo) -> String {
    format!("{}({})", info.name, info.parameters.join(", "))
}

impl List<'_, '_> {
    fn item(
        &self,
        label: impl Into<String>,
        grey: impl Into<String>,
        insert: impl Into<String>,
        kind: CandidateKind,
        subject: Subject,
    ) -> Candidate {
        let label = label.into();
        let insert = insert.into();
        let next = match insert.contains("'$1'") {
            true => NextList::Opens,
            false => NextList::Stays,
        };
        Candidate {
            filter: label.clone(),
            label,
            grey: grey.into(),
            insert,
            replaces: self.cursor.typed,
            rank: 0,
            kind,
            next,
            subject,
        }
    }

    /// `ref` and `source`; the macros the project calls, most called first; what dbt
    /// gives every model; every other macro by name.
    fn gather_expression_starts(&self) -> CompletionList {
        let world = self.world;
        let mut items = vec![
            self.item(
                "ref",
                "model",
                "ref('$1')",
                CandidateKind::Macro,
                Subject::Plain,
            ),
            self.item(
                "source",
                "source table",
                "source('$1', '$2')",
                CandidateKind::Macro,
                Subject::Plain,
            ),
        ];
        if world.file == FileKind::Scratch {
            return CompletionList::of(items, String::new);
        }
        let mut macros: Vec<(usize, &MacroInfo)> = world
            .macros
            .iter()
            .filter(|info| is_offered_macro(info))
            .map(|info| (world.usage.count_macro_calls(&info.name), info))
            .collect();
        macros.sort_by(|(left_calls, left), (right_calls, right)| {
            right_calls
                .cmp(left_calls)
                .then_with(|| left.name.cmp(&right.name))
        });
        let macro_item = |info: &MacroInfo| {
            let insert = match info.parameters.is_empty() {
                true => format!("{}()", info.name),
                false => format!("{}($1)", info.name),
            };
            self.item(
                write_macro_signature(info),
                format!("macro · {}", describe_home(&info.home)),
                insert,
                CandidateKind::Macro,
                Subject::Macro {
                    name: info.name.clone(),
                },
            )
        };
        let (called, others): (Vec<_>, Vec<_>) =
            macros.into_iter().partition(|(calls, _)| *calls > 0);
        items.extend(called.iter().map(|(_, info)| macro_item(info)));
        items.extend(DBT_BUILTINS.iter().map(|builtin| {
            self.item(
                builtin.label,
                builtin.grey,
                builtin.insert,
                CandidateKind::Macro,
                Subject::Plain,
            )
        }));
        items.extend(others.iter().map(|(_, info)| macro_item(info)));
        CompletionList::of(items, String::new)
    }

    /// Models by use, then by name; the grey text is how the model is built.
    fn gather_ref_names(&self) -> CompletionList {
        let world = self.world;
        let mut models: Vec<_> = world
            .models
            .iter()
            .filter(|model| Some(model.name.as_str()) != world.edited_model())
            .map(|model| (world.usage.count_readers(&model.relation), model))
            .collect();
        models.sort_by(|(left_uses, left), (right_uses, right)| {
            right_uses
                .cmp(left_uses)
                .then_with(|| left.name.cmp(&right.name))
        });
        let items = models
            .into_iter()
            .map(|(_, model)| {
                self.item(
                    &model.name,
                    &model.materialized,
                    &model.name,
                    CandidateKind::Model,
                    Subject::Model {
                        name: model.name.clone(),
                    },
                )
            })
            .collect();
        CompletionList::of(items, || words::NO_MODELS.to_string())
    }

    fn gather_source_names(&self) -> CompletionList {
        let mut names: Vec<&str> = Vec::new();
        for source in self.world.sources {
            if !names.contains(&source.source.as_str()) {
                names.push(&source.source);
            }
        }
        names.sort();
        let items = names
            .into_iter()
            .map(|name| {
                let tables = self
                    .world
                    .sources
                    .iter()
                    .filter(|source| source.source == name)
                    .count();
                let mut item = self.item(
                    name,
                    words::count_tables(tables),
                    name,
                    CandidateKind::Source,
                    Subject::SourceName {
                        source: name.to_string(),
                    },
                );
                item.next = NextList::Opens;
                item
            })
            .collect();
        CompletionList::of(items, || words::NO_SOURCES.to_string())
    }

    fn gather_source_tables(&self, source: &str) -> CompletionList {
        let world = self.world;
        let mut tables: Vec<_> = world
            .sources
            .iter()
            .filter(|known| known.source.eq_ignore_ascii_case(source))
            .map(|known| (world.usage.count_readers(&known.relation), known))
            .collect();
        tables.sort_by(|(left_uses, left), (right_uses, right)| {
            right_uses
                .cmp(left_uses)
                .then_with(|| left.table.cmp(&right.table))
        });
        let items = tables
            .into_iter()
            .map(|(_, known)| {
                let grey = match &known.columns {
                    DeclaredColumns::Declared(columns) => {
                        words::count_columns(columns.len())
                    }
                    DeclaredColumns::NotDeclared => "columns not declared".to_string(),
                };
                self.item(
                    &known.table,
                    grey,
                    &known.table,
                    CandidateKind::Source,
                    Subject::Source {
                        source: known.source.clone(),
                        table: known.table.clone(),
                    },
                )
            })
            .collect();
        CompletionList::of(items, || words::describe_no_source(source))
    }

    fn gather_variables(&self) -> CompletionList {
        let mut variables: Vec<_> = self.world.variables.iter().collect();
        variables.sort_by(|left, right| left.name.cmp(&right.name));
        let items = variables
            .into_iter()
            .map(|variable| {
                self.item(
                    &variable.name,
                    &variable.value,
                    &variable.name,
                    CandidateKind::Variable,
                    Subject::Variable {
                        name: variable.name.clone(),
                    },
                )
            })
            .collect();
        CompletionList::of(items, || words::NO_VARIABLES.to_string())
    }

    fn gather_config_keys(&self, written: &[String]) -> CompletionList {
        if !matches!(self.world.file, FileKind::Model { .. }) {
            return CompletionList::empty(words::NOT_IN_A_MODEL);
        }
        let items = CONFIG_KEYS
            .iter()
            .filter(|key| !written.iter().any(|known| known == key.key))
            .map(|key| {
                self.item(
                    key.key,
                    key.grey,
                    key.insert,
                    CandidateKind::Setting,
                    Subject::Setting {
                        key: key.key.to_string(),
                    },
                )
            })
            .collect();
        CompletionList::of(items, || words::EVERY_KEY_WRITTEN.to_string())
    }

    /// The values a key takes; for a key of columns, the model's columns.
    fn gather_config_values(&self, key: &str) -> CompletionList {
        let Some(known) = CONFIG_KEYS.iter().find(|known| known.key == key) else {
            return CompletionList::empty(words::JINJA_ARGUMENT);
        };
        let mut items: Vec<Candidate> = known
            .values
            .iter()
            .map(|value| {
                self.item(*value, "", *value, CandidateKind::Value, Subject::Plain)
            })
            .collect();
        if items.is_empty() && known.insert.contains('[') {
            let model = self
                .world
                .edited_model()
                .and_then(|name| self.world.find_model(name));
            for column in model
                .map(|model| model.columns.as_slice())
                .unwrap_or_default()
            {
                items.push(self.item(
                    &column.name,
                    column.data_type.clone().unwrap_or_default(),
                    &column.name,
                    CandidateKind::Column,
                    Subject::Plain,
                ));
            }
        }
        CompletionList::of(items, || words::JINJA_ARGUMENT.to_string())
    }
}
