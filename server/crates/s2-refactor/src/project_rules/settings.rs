//! A scope of VS Code's settings as a place: the six settings it holds, read with the
//! checks of the same values in the project file.

use serde_json::{Map, Value as Json};

use super::model::{Place, PlaceKind, PlaceRules, RulesProblem, ValueName};
use crate::style::{MAX_PROBLEMS, SettingName, more_problems, read_settings_value};

/// The six settings that name rules and values, in the order they are read:
/// `dbtS2.rules` before the deprecated list, which does not change what it names.
const SETTINGS: [(&str, SettingName); 6] = [
    ("dbtS2.rules", SettingName::Rules),
    (
        "dbtS2.style.finalCte",
        SettingName::Value(ValueName::FinalCte),
    ),
    (
        "dbtS2.style.imports",
        SettingName::Value(ValueName::Imports),
    ),
    (
        "dbtS2.style.removeCommentsStartingWith",
        SettingName::Value(ValueName::RemoveCommentsStartingWith),
    ),
    (
        "dbtS2.style.avoidFunctions",
        SettingName::Value(ValueName::AvoidFunctions),
    ),
    ("dbtS2.lint.disabledRules", SettingName::DisabledRules),
];

/// Whether a setting is one of the six.
pub fn is_rule_setting(name: &str) -> bool {
    SETTINGS.iter().any(|(setting, _)| *setting == name)
}

/// The six names, for the test that `package.json` and the extension agree with them.
#[cfg(test)]
pub(crate) fn rule_setting_names() -> impl Iterator<Item = &'static str> {
    SETTINGS.iter().map(|(setting, _)| *setting)
}

/// The six settings of a scope, and nothing else of it.
pub fn select_rule_settings(scope: &Map<String, Json>) -> Map<String, Json> {
    scope
        .iter()
        .filter(|(name, _)| is_rule_setting(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// What one scope of the settings names; `kind` is the scope.
pub fn read_settings_scope(scope: &Map<String, Json>, kind: PlaceKind) -> PlaceRules {
    let mut rules = PlaceRules::of(kind);
    let Some(place) = Place::of_kind(kind) else {
        return rules;
    };
    for (setting, name) in SETTINGS {
        let Some(json) = scope.get(setting).filter(|json| !json.is_null()) else {
            continue;
        };
        let Ok(value) = dbt_yaml::to_value(json) else {
            continue;
        };
        read_settings_value(name, &value, place, &mut rules);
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
