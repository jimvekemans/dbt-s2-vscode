//! The texts of `fixtures/edit/goldens/changes.md`.

use s2_catalog::SchemaLookup;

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

/// The project's files with the edits of a change applied.
pub(crate) fn apply_change(vault: &Vault, changes: &crate::ChangeSet) -> Vault {
    let mut files = vault.files.clone();
    for file in changes.gather_edited_files() {
        let edits: Vec<crate::Edit> = changes
            .edits
            .iter()
            .filter(|edit| &edit.file == file)
            .cloned()
            .collect();
        let text = crate::apply_edits(&files[file], &edits);
        files.insert(file.clone(), text);
    }
    Vault::from_files(files)
}

#[test]
#[ignore]
fn explore_every_column() {
    let vault = Vault::rename_vault();
    let world = vault.world();
    for node in vault.project.snapshot.enabled_nodes() {
        for column in vault.project.catalog.find_relation(&node.relation).map(|(_, s)| s.columns.clone()).unwrap_or_default() {
            let Ok(thing) = find_column(&world, &node.name, &column.name) else {
                println!("{}.{} -> not found", node.name, column.name);
                continue;
            };
            let new = format!("{}_x", column.name);
            match plan_rename(&world, &thing, &new) {
                Ok(changes) => {
                    let ok = crate::verify_change_set(&world, &changes);
                    println!("{}.{} -> {} edits, {} by hand, {} models, verdict {} differences", node.name, column.name, changes.edits.len(), changes.by_hand.len(), ok.models, ok.differences.len());
                }
                Err(refusal) => println!("{}.{} -> {}", node.name, column.name, describe_refusal(&refusal)),
            }
        }
    }
}

#[test]
fn renaming_a_column_follows_it_downstream_and_into_yaml() {
    let vault = Vault::rename_vault();
    let world = vault.world();
    let thing = find_column(&world, "sat_customer", "dv_load_ts").unwrap();
    let changes = match plan_rename(&world, &thing, "loaded_at") {
        Ok(changes) => changes,
        Err(refusal) => panic!("{}", describe_refusal(&refusal)),
    };
    assert_eq!(describe_change_set(&changes), golden("a column in YAML only", 0));
}
