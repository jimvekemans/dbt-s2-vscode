//! The proof, on its own: change sets edited and built by hand.

use std::path::Path;

use s2_graph::ColumnId;
use s2_sql::{SqlText, TextSpan};

use super::column::{NEW, OLD, hub_key, other_places};
use super::vault::{Vault, model_id};
use crate::{
    ChangeSet, ColumnHolder, Edit, Proof, RenamedColumn, Standing, Verdict,
    verify_change_set,
};

fn verify(vault: &Vault, changes: &ChangeSet) -> Verdict {
    verify_change_set(&vault.world(), changes)
}

#[test]
fn verified_rename_keeps_lineage_up_to_the_name() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let verdict = verify(&vault, &changes);
    assert!(verdict.is_proven(), "{:?}", verdict.differences);
    assert_eq!(verdict.models, 8);
}

#[test]
fn verification_fails_when_any_one_edit_is_left_out() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    assert_eq!(changes.edits.len(), 28);
    for index in 0..changes.edits.len() {
        let mut fewer = changes.clone();
        let left_out = fewer.edits.remove(index);
        let verdict = verify(&vault, &fewer);
        let place = format!(
            "{}:{}:{}",
            left_out.file.display(),
            left_out.at.line,
            left_out.at.column
        );
        assert!(
            !verdict.is_proven(),
            "{place} was left out and nothing differs"
        );
        let named = verdict.differences.iter().any(|difference| {
            difference.file == left_out.file || difference.stands == Standing::AtPlace
        });
        assert!(named, "{place}: {:?}", verdict.differences);
    }
}

#[test]
fn verification_fails_when_any_other_place_is_edited_too() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let mut tried = 0;
    for place in other_places(&vault, &changes) {
        let mut parts = place.rsplitn(3, ':');
        let (column, line, file) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        // The line of the macro is for its author to change: no model is rendered from it.
        if file.starts_with("macros/") {
            continue;
        }
        let text = SqlText::new(vault.text(file));
        let at = text
            .byte_offset(s2_sql::LineColumn {
                line: line.parse().unwrap(),
                column: column.parse().unwrap(),
            })
            .unwrap();
        let mut more = changes.clone();
        let span = TextSpan::new(at, at + OLD.len());
        more.edits
            .push(Edit::replace(file.into(), &text, span, NEW, None));
        let verdict = verify(&vault, &more);
        assert!(
            !verdict.is_proven(),
            "{place} was edited too and nothing differs"
        );
        tried += 1;
    }
    // 8 places in SQL, 4 arguments of chunk filters, and 8 in YAML: the shard key, the
    // sort key, the test argument and the column of `sat_customer`, the column of the
    // link and the three columns of the sources.
    assert_eq!(tried, 20);
}

/// `sat_order.amount` to `total`, written by hand: the edits of three files and the
/// column that gets the name.
fn by_hand(vault: &Vault) -> ChangeSet {
    let mut changes = ChangeSet::new("by hand".into(), Proof::ReadAgain { models: 0 });
    changes.renamed_columns.push(RenamedColumn {
        column: ColumnId::new(&model_id("sat_order"), "amount"),
        holder: ColumnHolder::Relation,
        shown: "sat_order.amount".into(),
        new_name: "total".into(),
        why: None,
    });
    let edit = |file: &str, before: &str, from: &str, to: &str| {
        let text = vault.text(file);
        let found = text.find(before).unwrap() + before.find(from).unwrap();
        let sql = SqlText::new(text);
        Edit::replace(
            file.into(),
            &sql,
            TextSpan::new(found, found + from.len()),
            to,
            None,
        )
    };
    changes.edits.push(edit(
        "models/raw_vault/sat_order.sql",
        "amount, order_ts",
        "amount",
        "amount as total",
    ));
    changes.edits.push(edit(
        "models/marts/customer_orders.sql",
        "orders.amount,",
        "amount",
        "total as amount",
    ));
    changes.edits.push(edit(
        "models/marts/customer_orders_lost.sql",
        "sat_order.amount\n",
        "amount",
        "total as amount",
    ));
    changes
}

#[test]
fn verification_does_not_read_the_plan() {
    let vault = Vault::rename_vault();
    let changes = by_hand(&vault);
    let verdict = verify(&vault, &changes);
    assert!(verdict.is_proven(), "{:?}", verdict.differences);
    assert_eq!(verdict.models, 4);
    // The same set without one of its edits, and with one more place.
    for index in 0..changes.edits.len() {
        let mut fewer = changes.clone();
        fewer.edits.remove(index);
        assert!(!verify(&vault, &fewer).is_proven(), "edit {index}");
    }
    let mut more = changes.clone();
    let file = "models/marts/customer_orders.sql";
    let at = vault.text(file).find("sum(amount)").unwrap() + 4;
    more.edits.push(Edit::replace(
        file.into(),
        &SqlText::new(vault.text(file)),
        TextSpan::new(at, at + 6),
        "total",
        None,
    ));
    assert!(!verify(&vault, &more).is_proven());
    let _ = Path::new("");
}

pub(crate) fn verify_for_tests(vault: &Vault, changes: &ChangeSet) -> Verdict {
    verify(vault, changes)
}

#[test]
fn a_relationships_field_edited_that_should_stay_is_found() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    // The test of the link that points at `sat_order` has the same kind of `field`.
    let file = "models/raw_vault/link_customer_order.yml";
    let text = SqlText::new(vault.text(file));
    let at = vault.text(file).rfind("hub_order_hkey").unwrap();
    let mut more = changes.clone();
    let span = TextSpan::new(at, at + "hub_order_hkey".len());
    more.edits
        .push(Edit::replace(file.into(), &text, span, NEW, None));
    let verdict = verify(&vault, &more);
    let at_field = verdict
        .differences
        .iter()
        .find(|difference| difference.file == Path::new(file));
    assert_eq!(at_field.map(|found| found.at.line), Some(20));
}

#[test]
fn verification_fails_when_a_select_loses_or_gains_a_modifier() {
    let file = "models/marts/modifiers.sql";
    let text = "select distinct hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let vault = Vault::rename_vault().with_files(&[(file, text)]);
    let sql = SqlText::new(text);
    let change = |span: TextSpan, with: &str| {
        let mut changes = ChangeSet::new("by hand".to_string(), Proof::SameResult);
        changes.edits = vec![Edit::replace(file.into(), &sql, span, with, None)];
        changes
    };
    let word = TextSpan::new(7, 15);
    assert!(verify(&vault, &change(word, "distinct")).is_proven());
    for (span, with) in [
        (word, ""),
        (word, "all"),
        (word, "distinct straight_join"),
        (TextSpan::new(7, 7), "sql_no_cache "),
    ] {
        let verdict = verify(&vault, &change(span, with));
        assert!(!verdict.is_proven(), "`{with}`: {:?}", verdict.differences);
    }
}
