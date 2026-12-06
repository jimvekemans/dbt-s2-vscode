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
mod refusal;
mod report;
mod syntax;
mod thing;
mod verify;
mod view;
mod yaml;

#[cfg(test)]
mod tests;

pub use changes::{
    ChangeSet, Edit, FileRename, HandPlace, LookPlace, NewFile, OtherPlaces, Proof,
    RenamedColumn, apply_edits,
};
pub use ports::{OpenModel, ProjectFiles, RenderFailure, RenderModel, World};
pub use refusal::{FileLine, Refusal, describe_refusal};
pub use report::describe_change_set;
pub use find::find_thing;
pub use thing::{Found, Thing, find_column, find_named_node, plan_rename};
pub use verify::{
    Difference, DifferenceKind, RenamedName, Verdict, verify_change_set,
};
