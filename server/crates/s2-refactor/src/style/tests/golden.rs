//! The texts of `fixtures/edit/goldens/style.md`.

use std::path::PathBuf;

use crate::tests::vault::fixtures;

pub(crate) fn fixture(path: &str) -> String {
    std::fs::read_to_string(fixtures().join(path))
        .unwrap_or_else(|_| panic!("no fixture {path}"))
}

pub(crate) fn fixture_path(path: &str) -> PathBuf {
    fixtures().join(path)
}

/// The fenced blocks of one section, in order.
pub(crate) fn golden_blocks(name: &str) -> Vec<String> {
    let text = fixture("edit/goldens/style.md");
    let section = text
        .split(&format!("\n## {name}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {name}"));
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

pub(crate) fn golden(name: &str, index: usize) -> String {
    golden_blocks(name).remove(index)
}
