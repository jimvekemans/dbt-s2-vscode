//! The texts of `fixtures/edit/goldens/changes.md`.

use super::vault::fixtures;
use super::*;

fn goldens() -> String {
    std::fs::read_to_string(fixtures().join("edit/goldens/changes.md")).unwrap()
}

/// The fenced blocks of one section, in order.
pub(crate) fn golden_blocks(name: &str) -> Vec<String> {
    let text = goldens();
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

#[test]
fn renaming_the_hub_key_is_the_golden_report() {
    let vault = Vault::rename_vault();
    let world = vault.world();
    let thing = find_column(&world, "hub_customer", "hub_customer_hkey").unwrap();
    let changes = match plan_rename(&world, &thing, "customer_hkey") {
        Ok(changes) => changes,
        Err(refusal) => panic!("{}", describe_refusal(&refusal)),
    };
    assert_eq!(
        describe_change_set(&changes),
        golden("a column of a model", 0)
    );
}
