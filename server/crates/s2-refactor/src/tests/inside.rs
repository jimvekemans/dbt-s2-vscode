//! Renames inside one file.

use super::find::find_at;
use super::golden::golden;
use super::vault::Vault;
use crate::{describe_change_set, describe_refusal, plan_rename};

const ORDERS: &str = "models/marts/customer_orders.sql";

fn rename(vault: &Vault, file: &str, line: u64, column: u64, new: &str) -> Result<crate::ChangeSet, String> {
    let found = find_at(vault, file, line, column)?;
    plan_rename(&vault.world(), &found.thing, new).map_err(|refusal| describe_refusal(&refusal))
}

#[test]
fn renaming_a_cte_changes_every_use_in_the_file() {
    let vault = Vault::rename_vault();
    let changes = rename(&vault, ORDERS, 1, 6, "hubs").unwrap();
    assert_eq!(describe_change_set(&changes), golden("a name inside one file", 0));
    let places: Vec<(u64, u64)> = changes.edits.iter().map(|edit| (edit.at.line, edit.at.column)).collect();
    let highlights = [(1, 6), (22, 9), (23, 9), (29, 26), (32, 10), (33, 49), (34, 45)];
    assert_eq!(places, highlights);
}

#[test]
fn renaming_a_column_a_cte_names_stays_in_the_file() {
    let vault = Vault::rename_vault();
    let changes = rename(&vault, ORDERS, 45, 19, "nth_order").unwrap();
    let places: Vec<(u64, u64)> = changes.edits.iter().map(|edit| (edit.at.line, edit.at.column)).collect();
    assert_eq!(places, [(31, 14), (45, 19)]);
    assert_eq!(changes.gather_edited_files().len(), 1);
}

#[test]
fn explore_inside() {
    let vault = Vault::rename_vault();
    let changes = rename(&vault, ORDERS, 45, 19, "nth_order").unwrap();
    println!("{}", describe_change_set(&changes));
}

#[test]
fn renaming_a_model_file_updates_every_ref() {
    let vault = Vault::rename_vault();
    let found = find_at(&vault, "models/marts/customer_orders.sql", 15, 27).unwrap();
    let changes = plan_rename(&vault.world(), &found.thing, "sat_order_v2").unwrap();
    assert_eq!(describe_change_set(&changes), golden("a model's name", 0));
}

#[test]
fn renaming_a_macro_changes_its_definition_and_its_calls() {
    let vault = Vault::rename_vault();
    for (file, line, column) in [("macros/import_chunked.sql", 2, 10), ("models/marts/customer_orders_lost.sql", 9, 4)] {
        let found = find_at(&vault, file, line, column).unwrap();
        let changes = plan_rename(&vault.world(), &found.thing, "import_cte").unwrap();
        assert_eq!(describe_change_set(&changes), golden("a macro's name", 0));
    }
}
