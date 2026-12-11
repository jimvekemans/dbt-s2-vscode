//! The rules of a project: every check and style rule has one state (on, off or fix),
//! and each value of the house style one value, set by the most specific place that
//! names it: built in, the user's settings, the project file, the workspace's settings,
//! a folder's settings, the command line.

mod files;
mod model;
mod settings;
mod settings_json;
mod show;
mod starter;
mod turn_off;

#[cfg(test)]
pub(crate) mod tests;

pub use files::{
    NotRead, ProjectFileRead, find_project_files, read_project_file_in,
    read_project_name,
};
pub use model::{
    InForce, Place, PlaceKind, PlaceRules, ProjectFileName, ProjectRule, RuleGroup,
    RuleState, RulesInForce, RulesProblem, Said, ValueName, ValuePlaces,
};
#[cfg(test)]
pub(crate) use settings::rule_setting_names;
pub use settings::{is_rule_setting, read_settings_scope, select_rule_settings};
pub use settings_json::{SettingsFileError, find_settings_json, read_settings_json};
pub use show::{
    describe_rule_in_force, describe_rules_from, describe_rules_plainly,
    describe_show_rules, describe_what_changes_nothing,
};
pub use starter::write_project_file;
pub use turn_off::{ProjectFileTurnOff, TurnOffRefusal, plan_turn_off};
