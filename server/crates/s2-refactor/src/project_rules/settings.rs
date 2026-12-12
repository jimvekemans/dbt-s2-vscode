//! A scope of VS Code's settings as a place: the settings it holds that name rules and
//! values, read with the checks of the same values in the project file.

use serde_json::{Map, Value as Json};

use super::extends::ExtendsOrigin;
use super::layers::{ExtendsRoot, read_layers};
use super::model::{Place, PlaceKind, PlaceRules, RulesProblem, ValueName};
use crate::style::{
    MAX_PROBLEMS, SettingName, extends_named_by, more_problems, read_settings_value,
};

/// The setting of the rules' states, and the deprecated list that is read after it.
const RULES_SETTING: &str = "dbtS2.rules";
const DISABLED_RULES_SETTING: &str = "dbtS2.lint.disabledRules";

/// The settings that name rules and values, in the order they are read:
/// `dbtS2.rules`, the values (`dbtS2.style.*`, `extends` last), and the deprecated list
/// last, which does not change what the others name.
fn settings() -> impl Iterator<Item = (&'static str, SettingName)> {
    let values = ValueName::ALL
        .into_iter()
        .map(|name| (name.setting(), SettingName::Value(name)));
    std::iter::once((RULES_SETTING, SettingName::Rules))
        .chain(values)
        .chain(std::iter::once((
            DISABLED_RULES_SETTING,
            SettingName::DisabledRules,
        )))
}

/// Whether a setting is one that names rules or values.
pub fn is_rule_setting(name: &str) -> bool {
    settings().any(|(setting, _)| setting == name)
}

/// The names of the settings, for the test that `package.json` and the extension agree
/// with them.
#[cfg(test)]
pub(crate) fn rule_setting_names() -> impl Iterator<Item = &'static str> {
    settings().map(|(setting, _)| setting)
}

/// The settings of a scope that name rules or values, and nothing else of it.
pub fn select_rule_settings(scope: &Map<String, Json>) -> Map<String, Json> {
    scope
        .iter()
        .filter(|(name, _)| is_rule_setting(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// What one scope of the settings names; `kind` is the scope. Its `extends` reads
/// presets only: a file has no folder to be read from.
pub fn read_settings_scope(scope: &Map<String, Json>, kind: PlaceKind) -> PlaceRules {
    read_scope(scope, kind, None)
}

/// What one scope of the settings names, with the files its `extends` names read from
/// `root`; the user's settings may also name an absolute path.
pub fn read_settings_scope_in(
    scope: &Map<String, Json>,
    kind: PlaceKind,
    root: &ExtendsRoot,
) -> PlaceRules {
    read_scope(scope, kind, Some(root))
}

fn read_scope(
    scope: &Map<String, Json>,
    kind: PlaceKind,
    root: Option<&ExtendsRoot>,
) -> PlaceRules {
    let mut rules = PlaceRules::of(kind);
    let Some(place) = Place::of_kind(kind) else {
        return rules;
    };
    for (setting, name) in settings() {
        let Some(json) = scope.get(setting).filter(|json| !json.is_null()) else {
            continue;
        };
        let Ok(value) = dbt_yaml::to_value(json) else {
            rules.problems.push(RulesProblem {
                place,
                message: format!(
                    "`{setting}` could not be read, so it is not applied."
                ),
            });
            continue;
        };
        read_settings_value(name, &value, place, &mut rules);
    }
    let entries = extends_named_by(&rules);
    if !entries.is_empty() {
        let origin = match kind {
            PlaceKind::UserSettings => ExtendsOrigin::UserSettings,
            _ => ExtendsOrigin::ProjectFile,
        };
        let layers = read_layers(&entries, root, origin);
        let found = layers
            .problems
            .into_iter()
            .map(|(_, message)| RulesProblem { place, message });
        rules.problems.extend(found);
        rules = rules.over(layers.rules);
    }
    let hidden = rules.problems.len().saturating_sub(MAX_PROBLEMS);
    if hidden > 0 {
        rules.problems.truncate(MAX_PROBLEMS);
        rules.problems.push(RulesProblem {
            place,
            message: more_problems(hidden),
        });
    }
    rules
}
