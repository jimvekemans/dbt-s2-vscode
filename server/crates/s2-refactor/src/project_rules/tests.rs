//! The model, the project file's `rules:`, the settings as places, and the texts.

mod custom_rules;
mod house;
mod manifest;
mod model;
mod robust;
mod settings;
mod texts;
mod turn_off;

use crate::tests::vault::fixtures;

/// A fenced block of a section of `fixtures/edit/goldens/rules.md`; a `## ` line inside
/// a fence is part of the block.
pub(crate) fn rules_golden(section: &str, index: usize) -> String {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/rules.md")).unwrap();
    let heading = format!("## {section}");
    let mut blocks: Vec<String> = Vec::new();
    let mut in_section = false;
    let mut block: Option<String> = None;
    for line in text.lines() {
        match (&mut block, line.starts_with("```")) {
            (Some(lines), false) => {
                lines.push_str(line);
                lines.push('\n');
            }
            (Some(_), true) => blocks.extend(block.take()),
            (None, true) if in_section => block = Some(String::new()),
            (None, _) if line.starts_with("## ") => in_section = line == heading,
            (None, _) => {}
        }
    }
    blocks
        .into_iter()
        .nth(index)
        .unwrap_or_else(|| panic!("no block {index} in section {section}"))
        .trim_end()
        .to_string()
}
