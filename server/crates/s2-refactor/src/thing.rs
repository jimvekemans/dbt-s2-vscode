//! What a rename is about.

use std::path::PathBuf;

use s2_catalog::SchemaLookup;
use s2_graph::ColumnId;
use s2_project::{NodeId, NodeKind, ProjectNode};
use s2_sql::TextSpan;

use crate::World;
use crate::changes::{ChangeSet, ColumnHolder, Edit, HandPlace, RenamedColumn};
use crate::column::{display_node, plan_column_rename, plan_file_column_rename};
use crate::inline::plan_name_rename;
use crate::model::{plan_macro_rename, plan_model_rename};
use crate::refusal::Refusal;
use crate::routines::{plan_declared_rename, plan_routine_rename};
use crate::syntax::DefinitionKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Thing {
    /// A CTE of one file, by the place of its name where it is defined.
    Cte {
        file: PathBuf,
        name: String,
        defined: TextSpan,
    },
    /// A table alias of one select, by the place of its name where it is defined.
    Alias {
        file: PathBuf,
        name: String,
        defined: TextSpan,
    },
    /// A column of a CTE or a subquery of one file, by the place of the name that an
    /// item gives it, or of the `*` that passes it on.
    FileColumn {
        file: PathBuf,
        name: String,
        defined: TextSpan,
    },
    /// A column of a model or a source of the project.
    Column(ColumnId),
    Model(NodeId),
    Macro(String),
    /// A parameter, a variable or the variable of a loop of a routine, by the place of
    /// its name where it is declared.
    Declared {
        file: PathBuf,
        name: String,
        defined: TextSpan,
    },
    /// A procedure or function that a file of the workspace creates, by its name.
    Routine(String),
}

/// What is under the cursor: the thing, and where its name stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub thing: Thing,
    pub name: String,
    pub file: PathBuf,
    pub at: TextSpan,
}

/// The node a name stands for in `dbt-s2 rename <node>.<column>`: a model by its name,
/// a source as `source.table`.
pub fn find_named_node<'w>(world: &World<'w>, name: &str) -> Option<&'w ProjectNode> {
    let nodes = world.project.snapshot.enabled_nodes();
    let mut found: Vec<&ProjectNode> = nodes
        .filter(|node| node.name == name || display_node(node) == name)
        .collect();
    found.sort_by_key(|node| node.kind != NodeKind::Model);
    found.first().copied()
}

/// The column `column` of the model or source `node`: where the new name begins.
pub fn find_column(world: &World, node: &str, column: &str) -> Result<Thing, Refusal> {
    let found = find_named_node(world, node).ok_or(Refusal::NoName)?;
    let column = ColumnId::new(&found.id, column);
    let schema = world.project.catalog.find_relation(&found.relation);
    if schema.is_none_or(|(_, schema)| schema.find_column(&column.column).is_none()) {
        return Err(Refusal::NoName);
    }
    match found.kind {
        NodeKind::Seed => Err(refuse_seed(world, &column)),
        _ => Ok(Thing::Column(column)),
    }
}

pub(crate) fn refuse_seed(world: &World, column: &ColumnId) -> Refusal {
    let node = world.project.snapshot.nodes.get(&column.node);
    Refusal::Seed {
        seed: node.map(|node| node.name.clone()).unwrap_or_default(),
        column: column.column.clone(),
        file: node
            .and_then(|node| node.file_path.clone())
            .unwrap_or_default(),
    }
}

/// The change that renames `thing` to `new`, proven, or why it cannot be.
pub fn plan_rename(
    world: &World,
    thing: &Thing,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let saved = World {
        open: None,
        ..*world
    };
    let planned = match thing {
        Thing::Column(column) => {
            refuse_unsaved(world, plan_column_rename(&saved, column, new)?)
        }
        Thing::Cte {
            file,
            name,
            defined,
        } => plan_name_rename(world, file, DefinitionKind::Cte, name, *defined, new),
        Thing::Alias {
            file,
            name,
            defined,
        } => plan_name_rename(
            world,
            file,
            DefinitionKind::TableAlias,
            name,
            *defined,
            new,
        ),
        Thing::FileColumn {
            file,
            name,
            defined,
        } => plan_query_column_rename(world, file, name, *defined, new),
        Thing::Model(model) => {
            refuse_unsaved(world, plan_model_rename(&saved, model, new, None)?)
        }
        Thing::Macro(name) => {
            refuse_unsaved(world, plan_macro_rename(&saved, name, new)?)
        }
        Thing::Declared {
            file,
            name,
            defined,
        } => plan_declared_rename(world, file, name, *defined, new),
        Thing::Routine(name) => plan_routine_rename(world, name, new),
    };
    planned.map(|changes| hand_over_linked_files(world, changes))
}

/// A column of a CTE or a subquery: planned on the text on screen, and again on the saved
/// project when the new name leaves the file, in a column that something else reads.
fn plan_query_column_rename(
    world: &World,
    file: &std::path::Path,
    name: &str,
    defined: TextSpan,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let on_screen = World {
        unsaved: &[],
        ..*world
    };
    let planned = plan_file_column_rename(&on_screen, file, name, defined, new)?;
    if !leaves_the_file(world, &planned, file) {
        return Ok(planned);
    }
    let saved = World {
        open: None,
        ..*world
    };
    refuse_unsaved(
        world,
        plan_file_column_rename(&saved, file, name, defined, new)?,
    )
}

/// Whether the change writes in another file, or renames a column that another model
/// reads.
fn leaves_the_file(world: &World, changes: &ChangeSet, file: &std::path::Path) -> bool {
    let reads = |renamed: &RenamedColumn| {
        renamed.holder == ColumnHolder::Relation
            && !world
                .project
                .lineage
                .children_of(&renamed.column.node)
                .is_empty()
    };
    changes.edits.iter().any(|edit| edit.file != file)
        || changes.renamed_columns.iter().any(reads)
}

/// A file that links to a file outside the project is not written through: its edits
/// are left to change by hand.
fn hand_over_linked_files(world: &World, mut changes: ChangeSet) -> ChangeSet {
    let (linked, kept): (Vec<Edit>, Vec<Edit>) = changes
        .edits
        .into_iter()
        .partition(|edit| world.files.links_outside(&edit.file));
    changes.edits = kept;
    for edit in linked {
        changes.by_hand.push(HandPlace {
            reason: format!(
                "{} is a link to a file outside the project, and a rename does not write \
                 there: change {} to {} here.",
                edit.file.display(),
                edit.old,
                edit.text
            ),
            file: edit.file,
            span: edit.span,
            at: edit.at,
        });
    }
    changes
        .by_hand
        .sort_by_key(|place| (place.file.clone(), place.span.start));
    changes
}

/// A change that leaves the file reads the saved project: the files it changes must
/// be saved.
fn refuse_unsaved(world: &World, changes: ChangeSet) -> Result<ChangeSet, Refusal> {
    let unsaved = changes
        .edits
        .iter()
        .map(|edit| &edit.file)
        .chain(changes.renamed_files.iter().map(|rename| &rename.from))
        .find(|file| world.unsaved.contains(file));
    match unsaved {
        Some(file) => Err(Refusal::Unsaved { file: file.clone() }),
        None => Ok(changes),
    }
}

/// The change that renames the file of a model: the model gets the name of the file.
pub fn plan_rename_file(
    world: &World,
    from: &std::path::Path,
    to: &std::path::Path,
) -> Result<ChangeSet, Refusal> {
    let saved = World {
        open: None,
        ..*world
    };
    let node = saved.find_node_of_file(from).ok_or(Refusal::NoName)?;
    let new = to
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .ok_or(Refusal::NoName)?;
    refuse_unsaved(world, plan_model_rename(&saved, &node.id, &new, Some(to))?)
        .map(|changes| hand_over_linked_files(world, changes))
}
