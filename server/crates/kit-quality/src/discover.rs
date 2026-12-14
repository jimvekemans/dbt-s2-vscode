//! Finds the Rust sources under a root and says which of them are test code by their path.

use std::fs;
use std::path::{Path, PathBuf};

use crate::errors::GateError;
use crate::model::RelPath;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub rel: RelPath,
    pub absolute: PathBuf,
}

/// Every `.rs` file under `root`, in path order. Skipped: folders that start with a dot,
/// `node_modules`, and the `target` folder of a crate.
pub fn find_rust_files(root: &Path) -> Result<Vec<SourceFile>, GateError> {
    let mut found = Vec::new();
    collect_from(root, root, &mut found)?;
    found.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(found)
}

fn collect_from(
    root: &Path,
    folder: &Path,
    found: &mut Vec<SourceFile>,
) -> Result<(), GateError> {
    let unreadable = |source| GateError::Unreadable {
        path: folder.to_path_buf(),
        source,
    };
    for entry in fs::read_dir(folder).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        let path = entry.path();
        let kind = entry.file_type().map_err(unreadable)?;
        if kind.is_dir() && !is_skipped_folder(&path) {
            collect_from(root, &path, found)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            found.push(SourceFile {
                rel: relative_to(root, &path),
                absolute: path,
            });
        }
    }
    Ok(())
}

fn is_skipped_folder(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let next_to_a_manifest = path
        .parent()
        .is_some_and(|parent| parent.join("Cargo.toml").exists());
    name.starts_with('.')
        || name == "node_modules"
        || (name == "target" && next_to_a_manifest)
}

fn relative_to(root: &Path, path: &Path) -> RelPath {
    let inside = path.strip_prefix(root).unwrap_or(path);
    let parts: Vec<String> = inside
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    RelPath::new(parts.join("/"))
}

/// A file named tests.rs, or one under a folder named tests. Under examples and benches
/// too: code that a person runs and that no package ships has the limits of tests.
pub fn is_test_path(path: &RelPath) -> bool {
    let mut parts = path.as_str().split('/').collect::<Vec<_>>();
    let file = parts.pop().unwrap_or_default();
    file == "tests.rs"
        || parts
            .iter()
            .any(|part| matches!(*part, "tests" | "examples" | "benches"))
}
