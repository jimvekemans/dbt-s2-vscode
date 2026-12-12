//! The values that are words: `not_equal`, `alias_as`, `join_type`, `qualify_columns`,
//! `sql_case`, `layout` and the others, spelled as the project file spells them and
//! checked on their lines.

use dbt_yaml::Value;

use super::{Reader, describe};
use crate::project_rules::StyleValue;
use crate::project_rules::ValueName;
use crate::project_rules::values::{
    ALIAS_WORDS, CASE_WORDS, CAST_WORDS, COALESCE_WORDS, COMMA_WORDS, COUNT_WORDS,
    ELSE_NULL_WORDS, FINAL_CTE_WHEN_WORDS, JOIN_WORDS, NOT_EQUAL_WORDS, ORDER_WORDS,
    OUTER_JOIN_WORDS, QUALIFY_ORDER_WORDS, QUALIFY_SCOPE_WORDS, UNION_WORDS,
    describe_words,
};
use crate::style::messages;
use crate::style::options::{
    AliasAsSettings, IndentPreference, LayoutSettings, QualifySettings, SqlCaseSettings,
};

impl Reader<'_> {
    /// A value that is no list of texts and has no field of its own.
    pub(super) fn read_option(
        &mut self,
        name: ValueName,
        value: &Value,
    ) -> Option<StyleValue> {
        let path = self.path_of(name);
        let path = path.as_str();
        match name {
            ValueName::NotEqual => self
                .word(value, path, &NOT_EQUAL_WORDS)
                .map(StyleValue::NotEqual),
            ValueName::AliasAs => self.read_alias_as(value, path),
            ValueName::JoinType => self
                .word(value, path, &JOIN_WORDS)
                .map(StyleValue::JoinType),
            ValueName::OuterJoin => self
                .word(value, path, &OUTER_JOIN_WORDS)
                .map(StyleValue::OuterJoin),
            ValueName::CastStyle => self
                .word(value, path, &CAST_WORDS)
                .map(StyleValue::CastStyle),
            ValueName::Coalesce => self
                .word(value, path, &COALESCE_WORDS)
                .map(StyleValue::Coalesce),
            ValueName::UnionDistinct => self
                .word(value, path, &UNION_WORDS)
                .map(StyleValue::UnionDistinct),
            ValueName::OrderDirection => self
                .word(value, path, &ORDER_WORDS)
                .map(StyleValue::OrderDirection),
            ValueName::CountStar => self
                .word(value, path, &COUNT_WORDS)
                .map(StyleValue::CountStar),
            ValueName::ElseNull => self
                .word(value, path, &ELSE_NULL_WORDS)
                .map(StyleValue::ElseNull),
            ValueName::QualifyColumns => self.read_qualify(value, path),
            ValueName::FinalCteWhen => self
                .word(value, path, &FINAL_CTE_WHEN_WORDS)
                .map(StyleValue::FinalCteWhen),
            ValueName::SqlCase => self.read_sql_case(value, path),
            ValueName::Layout => self.read_layout(value, path),
            ValueName::FunctionRenames => self.read_function_renames(value),
            ValueName::TypeRenames => self.read_type_renames(value),
            ValueName::CustomRules => self.read_custom_rules(value),
            ValueName::Extends => self.read_extends(value),
            ValueName::FinalCte
            | ValueName::Imports
            | ValueName::RemoveCommentsStartingWith
            | ValueName::AvoidFunctions => None,
        }
    }

    /// A word of `table`, or a problem that lists the words.
    pub(super) fn word<T: Copy>(
        &mut self,
        value: &Value,
        path: &str,
        table: &[(&'static str, T)],
    ) -> Option<T> {
        if let Value::String(text, _) = value
            && let Some((_, found)) =
                table.iter().find(|(word, _)| *word == text.trim())
        {
            return Some(*found);
        }
        let found = match value {
            Value::String(text, _) => format!("`{}`", messages::plain_line(text)),
            other => describe(other),
        };
        let message = messages::wrong_kind(path, &describe_words(table), &found);
        self.problem(value.span(), message);
        None
    }

    /// The keys of a mapping that are in `keys`, with their values; a problem for each
    /// other key.
    pub(super) fn read_fields<'v>(
        &mut self,
        value: &'v Value,
        path: &str,
        keys: &[&str],
    ) -> Vec<(String, &'v Value)> {
        let Some(mapping) = self.mapping_or_empty(value, path) else {
            return Vec::new();
        };
        let mut fields = Vec::new();
        for (key, value) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            match keys.contains(&name.as_str()) {
                true => fields.push((name, value)),
                false => {
                    let under = format!("under `{path}`");
                    self.unknown_key(key, &name, &under, keys);
                }
            }
        }
        fields
    }

    /// `alias_as`: one word for columns and tables, or each on its own.
    fn read_alias_as(&mut self, value: &Value, path: &str) -> Option<StyleValue> {
        if let Value::String(..) = value {
            let style = self.word(value, path, &ALIAS_WORDS)?;
            return Some(StyleValue::AliasAs(AliasAsSettings {
                columns: style,
                tables: style,
            }));
        }
        let mut settings = AliasAsSettings::default();
        for (name, value) in self.read_fields(value, path, &["columns", "tables"]) {
            let at = format!("{path}.{name}");
            let Some(style) = self.word(value, &at, &ALIAS_WORDS) else {
                continue;
            };
            match name.as_str() {
                "columns" => settings.columns = style,
                _ => settings.tables = style,
            }
        }
        Some(StyleValue::AliasAs(settings))
    }

    fn read_qualify(&mut self, value: &Value, path: &str) -> Option<StyleValue> {
        let mut settings = QualifySettings::default();
        for (name, value) in self.read_fields(value, path, &["scope", "order_by"]) {
            let at = format!("{path}.{name}");
            match name.as_str() {
                "scope" => {
                    if let Some(scope) = self.word(value, &at, &QUALIFY_SCOPE_WORDS) {
                        settings.scope = scope;
                    }
                }
                _ => {
                    if let Some(order_by) = self.word(value, &at, &QUALIFY_ORDER_WORDS)
                    {
                        settings.order_by = order_by;
                    }
                }
            }
        }
        Some(StyleValue::QualifyColumns(settings))
    }

    fn read_sql_case(&mut self, value: &Value, path: &str) -> Option<StyleValue> {
        let mut settings = SqlCaseSettings::default();
        for (name, value) in
            self.read_fields(value, path, &["keywords", "functions", "types"])
        {
            let at = format!("{path}.{name}");
            let Some(case) = self.word(value, &at, &CASE_WORDS) else {
                continue;
            };
            match name.as_str() {
                "keywords" => settings.keywords = case,
                "functions" => settings.functions = case,
                _ => settings.types = case,
            }
        }
        Some(StyleValue::SqlCase(settings))
    }

    fn read_layout(&mut self, value: &Value, path: &str) -> Option<StyleValue> {
        let mut settings = LayoutSettings::default();
        for (name, value) in self.read_fields(value, path, &["indent", "commas"]) {
            let at = format!("{path}.{name}");
            match name.as_str() {
                "indent" => {
                    if let Some(indent) = self.read_indent(value, &at) {
                        settings.indent = indent;
                    }
                }
                _ => {
                    if let Some(commas) = self.word(value, &at, &COMMA_WORDS) {
                        settings.commas = commas;
                    }
                }
            }
        }
        Some(StyleValue::Layout(settings))
    }

    /// `follow-file`, `tab`, or a number of spaces from 1 to 8 (written as a number or
    /// as a text).
    fn read_indent(&mut self, value: &Value, path: &str) -> Option<IndentPreference> {
        let word = match value {
            Value::String(text, _) => Some(text.trim().to_string()),
            Value::Number(number, _) => {
                number.as_u64().map(|spaces| spaces.to_string())
            }
            _ => None,
        };
        let indent = match word.as_deref() {
            Some("follow-file") => Some(IndentPreference::FollowFile),
            Some("tab") => Some(IndentPreference::Tab),
            Some(spaces) => spaces
                .parse::<u8>()
                .ok()
                .filter(|spaces| (1..=8).contains(spaces))
                .map(IndentPreference::Spaces),
            None => None,
        };
        if indent.is_none() {
            let found = match value {
                Value::String(text, _) => format!("`{}`", messages::plain_line(text)),
                other => describe(other),
            };
            let message = messages::wrong_kind(
                path,
                "`follow-file`, `tab`, or a number of spaces from 1 to 8",
                &found,
            );
            self.problem(value.span(), message);
        }
        indent
    }
}
