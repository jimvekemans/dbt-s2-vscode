//! What the crate reads and renders through, all of it handed in by the caller.

use std::path::{Path, PathBuf};

use s2_graph::{IndexedProject, NodeLineage};
use s2_project::{CompiledRender, NodeId, ProjectNode};

/// The reason a template did not render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFailure {
    pub message: String,
}

/// Renders text as the template of a model of the project: in the server the engine
/// answers (`render_buffer`).
pub trait RenderModel {
    /// The renders of `text` as the template of `model`: compiled SQL and source map
    /// per variant.
    fn render_model(
        &self,
        model: &NodeId,
        text: &str,
    ) -> Result<Vec<CompiledRender>, RenderFailure>;
}

/// The files of the project, as the caller has them.
pub trait ProjectFiles {
    /// Project-relative path to text: the text on screen for an open file.
    fn read_file(&self, path: &Path) -> Option<String>;

    /// Every `.sql` and `.yml` file of the project: models, macros, tests, snapshots,
    /// analyses and properties.
    fn list_files(&self) -> Vec<PathBuf>;

    /// Every `.sql` file of the workspace that no folder of the project holds: scripts,
    /// and the files that create procedures, functions and pipelines.
    fn list_script_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Whether anything stands at the path, a file of any kind or a folder.
    fn has_file(&self, path: &Path) -> bool {
        self.read_file(path).is_some()
    }

    /// Whether the file is a link to a file outside the project.
    fn links_outside(&self, _path: &Path) -> bool {
        false
    }

    /// Where packages are installed, project-relative.
    fn package_folder(&self) -> PathBuf {
        PathBuf::from("dbt_packages")
    }

    /// The folders of models, project-relative: where sources are declared.
    fn model_folders(&self) -> Vec<PathBuf> {
        vec![PathBuf::from("models")]
    }
}

/// The model of the file on screen, as the text on screen has it.
#[derive(Clone, Copy)]
pub struct OpenModel<'a> {
    /// With the renders of the text on screen.
    pub node: &'a ProjectNode,
    pub lineage: &'a NodeLineage,
}

/// The project as the caller has it: traced, with its files and its renderer.
#[derive(Clone, Copy)]
pub struct World<'a> {
    pub project: &'a IndexedProject,
    pub files: &'a dyn ProjectFiles,
    pub render: &'a dyn RenderModel,
    /// The model on screen, when a file is open.
    pub open: Option<OpenModel<'a>>,
    /// The files whose text on screen is not what is saved.
    pub unsaved: &'a [PathBuf],
}
