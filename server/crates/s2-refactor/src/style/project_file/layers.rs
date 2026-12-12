//! `extends:`: the entries a file lists, and what they bring in.

use dbt_yaml::Value;

use super::{ExtendsEntry, Layer, Origin, Reader, describe};
use crate::project_rules::{
    ExtendsOrigin, ExtendsRoot, PlaceRules, Said, StyleValue, ValueName, read_layers,
};
use crate::style::messages;

/// How many entries one `extends:` may list.
const MOST_ENTRIES: usize = crate::project_rules::MOST_ENTRIES;

impl Reader<'_> {
    /// `extends:`: a list of preset names and paths, or one of them.
    pub(super) fn read_extends(&mut self, value: &Value) -> Option<StyleValue> {
        let path = self.path_of(ValueName::Extends);
        let items: Vec<&Value> = match value {
            Value::Sequence(items, _) => items.iter().collect(),
            Value::Null(..) => return None,
            single @ Value::String(..) => vec![single],
            other => {
                let message = messages::extends_wants_texts(&path, &describe(other));
                self.problem(other.span(), message);
                return None;
            }
        };
        let mut entries = Vec::new();
        for (position, item) in items.iter().enumerate() {
            if position >= MOST_ENTRIES {
                let message = messages::extends_too_long(&path, MOST_ENTRIES);
                self.problem(item.span(), message);
                break;
            }
            let Value::String(entry, _) = item else {
                let message = messages::extends_wants_texts(&path, &describe(item));
                self.problem(item.span(), message);
                continue;
            };
            let span = self.span_of(item.span());
            self.extends.push(ExtendsEntry {
                entry: entry.clone(),
                span,
            });
            entries.push(entry.clone());
        }
        Some(StyleValue::Extends(entries))
    }

    /// Once the file is read: what its `extends:` brings in lies under what the file
    /// names, and the rules the file names that it did not define itself are looked
    /// for in what it brought in.
    pub(super) fn add_layers_and_settle(
        &mut self,
        mut rules: PlaceRules,
        root: Option<&ExtendsRoot>,
    ) -> PlaceRules {
        let is_the_project_file = matches!(
            self.origin,
            Origin::File {
                layer: Layer::Project,
                ..
            }
        );
        if !is_the_project_file {
            self.keep_custom_states(&mut rules);
            return rules;
        }
        let entries: Vec<String> = self
            .extends
            .iter()
            .map(|extended| extended.entry.clone())
            .collect();
        if !entries.is_empty() {
            let layers = read_layers(&entries, root, ExtendsOrigin::ProjectFile);
            for (at, message) in layers.problems {
                let span = self.extends.get(at).and_then(|extended| extended.span);
                self.problems.push(super::Found { span, message });
            }
            rules = rules.over(layers.rules);
        }
        self.settle_custom_states(&mut rules);
        rules
    }
}

/// The entries of `extends:` that a scope of settings names, as it wrote them.
pub(crate) fn extends_named_by(rules: &PlaceRules) -> Vec<String> {
    match rules.options.get(&ValueName::Extends) {
        Some(Said {
            value: StyleValue::Extends(entries),
            ..
        }) => entries.clone(),
        _ => Vec::new(),
    }
}
