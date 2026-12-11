//! `imports-first` in the macro style: an import CTE written by hand becomes an entry of
//! the project's call, and what keeps one where it is.

use std::collections::BTreeSet;
use std::path::Path;

use super::golden::fixture;
use super::imports::only;
use super::pipeline::{apply, macro_settings, refactor, settings_of, style_vault};
use crate::style::pipeline::{
    FileOutcome, FileRefactoring, StyleOptions, refactor_file_tampered,
};
use crate::style::place::Place;
use crate::style::report::Connectivity;
use crate::tests::vault::Vault;
use crate::{StyleRule, StyleSettings};

fn shape(name: &str, part: &str) -> String {
    fixture(&format!("edit/style/imports/{name}.{part}.sql"))
}

/// Refactor File with only `imports-first` on a model of `text`.
fn imports_of(
    vault: &Vault,
    name: &str,
    text: &str,
    settings: &StyleSettings,
) -> (String, FileRefactoring) {
    let path = format!("models/marts/{name}.sql");
    let vault = vault.with_files(&[(&path, text)]);
    let refactoring = refactor(&vault, &path, &only(StyleRule::ImportsFirst, settings));
    let written = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => text.to_string(),
    };
    (written, refactoring)
}

/// The fixture `name`, refactored with only `imports-first` in the macro style, is its
/// hand-written after.
fn check_hand(name: &str) {
    let (after, refactoring) = imports_of(
        &style_vault(),
        name,
        &shape(name, "before"),
        &macro_settings(),
    );
    assert_eq!(
        after,
        shape(name, "after"),
        "{name}: {}",
        refactoring.report
    );
}

fn left_lines(refactoring: &FileRefactoring) -> Vec<String> {
    refactoring
        .report
        .lines()
        .skip_while(|line| !line.starts_with("Left as it was"))
        .skip(1)
        .map(|line| line.trim().to_string())
        .take_while(|line| !line.is_empty())
        .collect()
}

#[test]
fn an_import_cte_with_the_name_of_its_input_becomes_an_entry_of_the_call() {
    check_hand("hand_same_name");
}

#[test]
fn an_import_cte_with_another_name_becomes_an_entry_and_its_reads_keep_the_name_as_alias()
 {
    check_hand("hand_another_name");
}

#[test]
fn a_read_with_its_own_alias_keeps_that_alias() {
    check_hand("hand_own_alias");
}

#[test]
fn two_import_ctes_of_one_input_become_one_entry() {
    check_hand("hand_two_of_one_input");
}

#[test]
fn import_ctes_join_the_call_the_model_already_has() {
    check_hand("hand_with_a_call");
}

#[test]
fn a_model_of_only_import_ctes_and_a_select_still_reads_right() {
    check_hand("hand_only_imports");
}

#[test]
fn a_cte_that_filters_or_picks_columns_is_not_an_import() {
    check_hand("hand_not_imports");
}

#[test]
fn an_import_cte_with_a_comment_is_left_and_says_the_comment_would_be_lost() {
    let text = "with o as (\n    -- the orders of the shop\n    select * from {{ ref('stg_orders') }}\n)\n\nselect x.order_id from o as x\n";
    let (after, refactoring) =
        imports_of(&style_vault(), "commented", text, &macro_settings());
    assert_eq!(after, text);
    assert_eq!(
        left_lines(&refactoring),
        ["line 1    imports-first     the CTE `o` holds a comment, which would be lost if it became an entry of import_inputs: dbt S2 leaves it"]
            .map(String::from)
    );
}

#[test]
fn an_import_cte_with_a_select_option_is_left_and_says_the_call_cannot_write_it() {
    let text = "with stg_orders as (\n    select with (force_random_reshuffle = 1) * from {{ ref('stg_orders') }}\n)\n\nselect o.order_id from stg_orders as o\n";
    let (after, refactoring) =
        imports_of(&style_vault(), "optioned", text, &macro_settings());
    assert_eq!(after, text, "{}", refactoring.report);
    assert_eq!(
        left_lines(&refactoring),
        ["line 2    imports-first     the CTE `stg_orders` reads `ref('stg_orders')` with an option of its `select`, which a call of import_inputs cannot write: dbt S2 leaves it"]
            .map(String::from)
    );
}

#[test]
fn an_import_cte_whose_call_name_is_taken_is_left_and_named() {
    let text = "with o as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_orders as (\n    select o.order_id from o where o.status = 'paid'\n)\n\nselect s.order_id from stg_orders as s\n";
    let (after, refactoring) =
        imports_of(&style_vault(), "taken", text, &macro_settings());
    assert_eq!(after, text);
    assert_eq!(
        left_lines(&refactoring),
        ["line 1    imports-first     the name `stg_orders` that import_inputs would give `ref('stg_orders')` is taken by another CTE or table of this model: dbt S2 leaves the CTE `o`"]
            .map(String::from)
    );
}

#[test]
fn in_cte_style_hand_written_import_ctes_stay() {
    let vault = style_vault();
    let text = shape("hand_another_name", "before");
    let (after, refactoring) =
        imports_of(&vault, "cte_style", &text, &settings_of(&vault));
    assert_eq!(after, text);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.report
    );
    assert_eq!(refactoring.report, "");
}

#[test]
fn the_converted_model_refactored_again_changes_nothing() {
    let vault = style_vault();
    for name in [
        "hand_same_name",
        "hand_another_name",
        "hand_own_alias",
        "hand_two_of_one_input",
        "hand_with_a_call",
        "hand_only_imports",
        "hand_not_imports",
    ] {
        let path = format!("models/marts/{name}.sql");
        let first_vault = vault.with_files(&[(&path, &shape(name, "before"))]);
        let first = refactor(&first_vault, &path, &macro_settings());
        assert!(first.changes.is_some(), "{name}: {}", first.report);
        let written = apply(&first_vault, &path, &first);
        let again = vault.with_files(&[(&path, &written)]);
        let second = refactor(&again, &path, &macro_settings());
        assert_eq!(
            second.outcome,
            FileOutcome::NothingToDo,
            "{name}\n{written}\n{}",
            second.report
        );
    }
}

fn read_the_copy(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::ImportsFirst {
        for place in places.iter_mut() {
            for edit in &mut place.fixes[0].edits {
                edit.text = edit.text.replace(
                    "{\"input\": \"stg_orders\"}",
                    "{\"input\": \"stg_orders_copy\", \"alias\": \"stg_orders\"}",
                );
            }
        }
    }
}

#[test]
fn an_import_cte_whose_entry_would_read_another_relation_is_dropped_and_named() {
    let path = "models/marts/hand_another_name.sql";
    let vault = style_vault().with_files(&[
        (path, &shape("hand_another_name", "before")),
        (
            "models/staging/stg_orders_copy.sql",
            "select order_id, customer_id, status, amount, ordered_at\nfrom {{ source('shop', 'orders') }}\n",
        ),
    ]);
    let settings = only(StyleRule::ImportsFirst, &macro_settings());
    let switched_off = BTreeSet::new();
    let options = StyleOptions {
        settings: &settings,
        switched_off: &switched_off,
        connectivity: Connectivity::Offline,
    };
    let refactoring = refactor_file_tampered(
        &vault.world(),
        Path::new(path),
        &options,
        read_the_copy,
    );
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingProven,
        "{}",
        refactoring.report
    );
    assert!(
        refactoring.report.contains(
            "after the change the SQL is not the same query once the new CTEs are put back"
        ),
        "{}",
        refactoring.report
    );
}
