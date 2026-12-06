//! Changes to a dbt project that are proven before they are offered: rename a column,
//! a CTE, an alias, a model, a macro; expand a `*`; write the table before column
//! names; add columns and entries to YAML (pure, no I/O).

mod changes;
mod column;
mod find;
mod inline;
mod macros;
mod model;
mod names;
mod origin;
mod ports;
mod qualify;
mod refusal;
mod report;
mod star;
mod syntax;
mod thing;
mod verify;
mod view;
mod yaml;
mod yaml_columns;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod names_for_tests {
    pub(crate) use crate::names::find_words;
}

#[cfg(test)]
pub(crate) use column::display_node as display_node_for_tests;

pub use changes::{
    ChangeSet, Edit, FileRename, HandPlace, LookPlace, NewFile, OtherPlaces, Proof,
    RenamedColumn, apply_edits,
};
pub use ports::{OpenModel, ProjectFiles, RenderFailure, RenderModel, World};
pub use refusal::{FileLine, Refusal, describe_refusal};
pub use report::describe_change_set;
pub use find::find_thing;
pub use qualify::plan_qualify;
pub use star::{count_star_columns, plan_expand_star};
pub use yaml_columns::plan_yaml_columns;
pub use thing::{Found, Thing, find_column, find_named_node, plan_rename, plan_rename_file};
pub use verify::{
    Difference, DifferenceKind, RenamedName, Verdict, verify_change_set,
};
