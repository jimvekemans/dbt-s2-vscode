//! Changes to a dbt project that are proven before they are offered: rename a column,
//! a CTE, an alias, a model, a macro; expand a `*`; write the table before column
//! names; add columns and entries to YAML (pure, no I/O).
//!
//! A [`World`] holds what the caller has: the traced project, its files, and a
//! renderer ([`RenderModel`]). [`find_thing`] says what is under the cursor,
//! [`plan_rename`] gives the [`ChangeSet`] that renames it or the [`Refusal`],
//! [`verify_change_set`] proves any change set on its own, and
//! [`describe_change_set`] and [`describe_refusal`] write them as text.

mod cascade;
mod changes;
mod column;
mod find;
mod inline;
mod listed;
mod macros;
mod model;
mod names;
mod origin;
mod ports;
mod project_rules;
mod qualify;
mod reach;
mod refusal;
mod report;
mod routines;
mod star;
mod style;
mod syntax;
mod thing;
mod verify;
mod view;
mod yaml;
mod yaml_columns;

#[cfg(test)]
mod tests;

pub use changes::{
    ChangeSet, ColumnHolder, Edit, FileRename, HandPlace, LookPlace, NewFile,
    OtherPlaces, Proof, RenamedColumn, apply_edits,
};
pub use find::find_thing;
pub use ports::{OpenModel, ProjectFiles, RenderFailure, RenderModel, World};
pub use project_rules::{
    InForce, NotRead, Place, PlaceKind, PlaceRules, ProjectFileName, ProjectFileRead,
    ProjectFileTurnOff, ProjectRule, RuleGroup, RuleState, RulesInForce, RulesProblem,
    Said, SettingsFileError, TurnOffRefusal, ValueName, ValuePlaces,
    describe_rule_in_force, describe_rules_from, describe_rules_plainly,
    describe_show_rules, describe_what_changes_nothing, find_project_files,
    find_settings_json, is_rule_setting, plan_turn_off, read_project_file_in,
    read_project_name, read_settings_json, read_settings_scope, select_rule_settings,
    write_project_file,
};
pub use qualify::plan_qualify;
pub use refusal::{FileLine, Refusal, describe_refusal};
pub use report::describe_change_set;
pub use routines::verify_routine_change;
pub use star::{count_star_columns, plan_expand_star};
pub use style::{
    AvoidedFunction, Connectivity, DEFAULT_FINAL_CTE, DecidePlace, FileOutcome,
    FileRefactoring, FixOffer, FixRefusal, FixScope, ImportEntries, ImportSettings,
    ImportStyle, LeftClass, LeftPlace, PROJECT_FILE_NAME, ProjectFile,
    ProjectFileProblem, ResultColumn, ResultTypes, RuleKind, RulePlaces, ShownAs,
    StyleFinding, StyleFindings, StyleFix, StyleOptions, StyleRule, StyleSettings,
    TypesNotChecked, describe_count, describe_style_lens, explain_style_rule,
    find_style_findings, offer_style_fixes, plan_style_fix, read_project_file,
    read_project_file_named, refactor_file, refactor_file_on_warehouse,
};
pub use thing::{
    Found, Thing, find_column, find_named_node, plan_rename, plan_rename_file,
};
pub use verify::{
    Difference, DifferenceKind, RenamedName, Standing, Verdict, verify_change_set,
};
pub use yaml_columns::{find_model_entry_at, plan_yaml_columns};
