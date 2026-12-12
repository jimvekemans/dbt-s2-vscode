//! The rules of a project: every check and style rule has one state (on, off or fix),
//! and each value of the house style one value, set by the most specific place that
//! names it: built in, the user's settings, the project file, the workspace's settings,
//! a folder's settings, the command line.

mod extends;
mod files;
mod layers;
mod model;
mod place_rules;
mod presets;
mod rules_in_force;
mod settings;
mod settings_json;
mod show;
mod starter;
mod turn_off;
pub(crate) mod values;

#[cfg(test)]
pub(crate) mod tests;

pub use extends::{
    ExtendsError, ExtendsLayer, ExtendsOrigin, ExtendsProblem, LayerSource, MOST_DEPTH,
    MOST_ENTRIES, MOST_FILES, ResolvedExtends, find_repository_boundary,
    resolve_extends,
};
pub use files::{
    NotRead, ProjectFileRead, find_project_files, read_project_file_in,
    read_project_name,
};
pub use layers::ExtendsRoot;
pub(crate) use layers::read_layers;
pub use model::{
    ExtendedBy, InForce, Place, PlaceKind, PlaceRules, ProjectFileName, ProjectRule,
    RuleGroup, RuleState, RulesInForce, RulesProblem, Said, ValueName, ValuePlaces,
};
pub use presets::PresetName;
#[cfg(test)]
pub(crate) use settings::rule_setting_names;
pub use settings::{
    is_rule_setting, read_settings_scope, read_settings_scope_in, select_rule_settings,
};
pub use settings_json::{SettingsFileError, find_settings_json, read_settings_json};
pub use show::{
    describe_custom_rule_in_force, describe_rule_in_force, describe_rules_from,
    describe_rules_plainly, describe_show_rules, describe_what_changes_nothing,
};
pub use starter::write_project_file;
pub use turn_off::{
    ProjectFileTurnOff, TurnOffRefusal, plan_turn_off, plan_turn_off_custom,
};
pub use values::StyleValue;
