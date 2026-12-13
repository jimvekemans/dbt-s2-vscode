//! The descriptions of a model in its properties file: what the file says of them, and
//! the edit that writes what a person typed, by text splicing so that nothing else in a
//! file moves.

mod plan;
mod read;
mod refusal;

use std::ops::Range;
use std::path::{Path, PathBuf};

use s2_project::{NodeId, ProjectNode};
use s2_sql::TextSpan;

use crate::World;
use crate::splice::FileLines;
use crate::view::{find_package, has_template};

pub use plan::{DescribePlan, plan_describe, plan_descriptions};
pub use read::{find_entry_node_at, read_descriptions};
pub use refusal::DescribeRefusal;

/// The most bytes of one description a save writes.
pub const MOST_DESCRIPTION_BYTES: usize = 8 * 1024;

/// The most columns one save names.
pub const MOST_COLUMNS_PER_SAVE: usize = 2000;

/// What a person typed: the model's description when it changes, and the columns whose
/// description changes. An empty text clears a description.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Descriptions {
    pub model: Option<String>,
    pub columns: Vec<ColumnText>,
}

/// The description of one column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnText {
    pub name: String,
    pub description: String,
}

/// A description as the properties file has it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DescriptionText {
    /// As the file writes it; for one written with Jinja, as dbt renders it when dbt S2
    /// knows that, else as the file writes it.
    pub text: String,
    /// Written with Jinja, or in a form dbt S2 does not rewrite: it is changed in the file.
    pub read_only: bool,
}

impl DescriptionText {
    /// Whether the file says anything of the thing at all.
    pub fn is_empty(&self) -> bool {
        !self.read_only && self.text.trim().is_empty()
    }
}

/// A column the entry lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedColumn {
    pub name: String,
    pub description: DescriptionText,
    /// The names of its tests, as the file writes them.
    pub tests: Vec<String>,
}

/// Where a model's entry stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryPlace {
    /// Project-relative.
    pub file: PathBuf,
    /// The model's name in its `- name:` line.
    pub name: TextSpan,
}

/// What a model's properties file says of its descriptions, as the text on screen has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDescriptions {
    /// `None` when the model has no entry yet.
    pub entry: Option<EntryPlace>,
    /// Where a save writes: the file of the entry, or the one an entry would go to.
    pub writes_to: PathBuf,
    /// A save creates `writes_to`.
    pub creates_file: bool,
    pub description: DescriptionText,
    /// The names of the model's own tests.
    pub tests: Vec<String>,
    pub columns: Vec<ListedColumn>,
    /// Why no description can be saved, when none can.
    pub not_editable: Option<DescribeRefusal>,
}

/// An entry in the file that holds it, as the text on screen has it.
struct EntryInFile<'a> {
    path: &'a Path,
    file: FileLines<'a>,
    /// The lines of the entry.
    lines: Range<usize>,
}

/// A model or snapshot of the project's own package: what a properties file describes.
pub fn is_documentable(world: &World, node: &ProjectNode) -> bool {
    has_template(node) && find_package(world, node).is_none()
}

/// The node to describe, or why there is none.
fn find_documentable<'w>(
    world: &World<'w>,
    model: &NodeId,
) -> Result<&'w ProjectNode, DescribeRefusal> {
    world
        .project
        .snapshot
        .nodes
        .get(model)
        .filter(|node| is_documentable(world, node))
        .ok_or_else(|| DescribeRefusal::NotAModel {
            node: model.0.clone(),
        })
}
