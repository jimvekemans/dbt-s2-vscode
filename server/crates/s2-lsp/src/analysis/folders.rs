//! The folders of the project the engine reported: where packages are installed, and the
//! first folder of `macro-paths`.

use std::path::{Path, PathBuf};

use super::ProjectIndex;

impl ProjectIndex {
    /// Where packages are installed, project-relative.
    pub fn packages_folder(&self) -> Option<&Path> {
        self.folders
            .as_ref()
            .map(|folders| folders.packages.as_path())
    }

    /// The first folder of `macro-paths`, project-relative.
    pub fn macro_folder(&self) -> Option<&Path> {
        self.folders
            .as_ref()
            .and_then(|folders| folders.macros.first())
            .map(PathBuf::as_path)
    }
}
