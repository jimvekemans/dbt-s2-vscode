//! Marks the files that are test code: by path, and by the `#[cfg(test)] mod x;` that
//! declares them, down through the modules they declare in turn.

use std::collections::HashSet;

use crate::discover::is_test_path;
use crate::facts::AnalyzedFile;
use crate::model::{RelPath, Scope};

pub fn mark_test_files(files: &mut [AnalyzedFile]) {
    let mut test: HashSet<RelPath> = files
        .iter()
        .filter(|file| is_test_path(&file.path))
        .map(|file| file.path.clone())
        .collect();
    loop {
        let known = test.len();
        test.extend(declared_test_files(files, &test));
        if test.len() == known {
            break;
        }
    }
    for file in files.iter_mut().filter(|file| test.contains(&file.path)) {
        file.scope = Scope::Test;
    }
}

/// The files that a test file declares, or that any file declares under `#[cfg(test)]`.
fn declared_test_files(
    files: &[AnalyzedFile],
    test: &HashSet<RelPath>,
) -> Vec<RelPath> {
    let known: HashSet<&RelPath> = files.iter().map(|file| &file.path).collect();
    let mut declared = Vec::new();
    for file in files {
        let all_test = test.contains(&file.path);
        let modules = file.facts.declared_modules.iter();
        for module in modules.filter(|module| all_test || module.scope == Scope::Test) {
            declared.extend(module_files(&file.path, &module.path));
        }
    }
    declared.retain(|path| known.contains(path));
    declared
}

/// Where `mod name;` declared in `parent` finds its file: beside a `lib.rs`, `main.rs` or
/// `mod.rs`, and in a folder of the file's name beside any other.
fn module_files(parent: &RelPath, module_path: &[String]) -> [RelPath; 2] {
    let (folder, file) = parent
        .as_str()
        .rsplit_once('/')
        .unwrap_or(("", parent.as_str()));
    let mut base: Vec<&str> =
        folder.split('/').filter(|part| !part.is_empty()).collect();
    if !matches!(file, "lib.rs" | "main.rs" | "mod.rs") {
        base.push(file.trim_end_matches(".rs"));
    }
    base.extend(module_path.iter().map(String::as_str));
    let stem = base.join("/");
    [
        RelPath::new(format!("{stem}.rs")),
        RelPath::new(format!("{stem}/mod.rs")),
    ]
}
