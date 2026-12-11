//! The rules of a project: every check and style rule has one state (on, off or fix),
//! and each value of the house style one value, set by the most specific place that
//! names it: built in, the user's settings, the project file, the workspace's settings,
//! a folder's settings, the command line.

mod files;
mod model;
mod settings;
mod settings_json;

#[cfg(test)]
mod tests;

pub use files::{NotRead, ProjectFileRead, find_project_files, read_project_file_in};
pub use settings::{is_rule_setting, read_settings_scope, select_rule_settings};
pub use settings_json::{SettingsFileError, find_settings_json, read_settings_json};
pub use model::{
    InForce, Place, PlaceKind, PlaceRules, ProjectFileName, ProjectRule, RuleGroup,
    RuleState, RulesInForce, RulesProblem, Said, ValueName, ValuePlaces,
};
