//! Renames of the names of a routine, against `procedures.md`: the files of the golden
//! stand beside `rename_vault`, whose model `sat_order` is the table `analytics.sat_order`.

use std::path::{Path, PathBuf};

use s2_sql::SqlText;

use super::vault::{PROJECT, Vault, fixtures, read_fixture_files};
use crate::{
    ChangeSet, Edit, Thing, describe_change_set, describe_refusal, find_thing,
    plan_rename, verify_routine_change,
};

const LOAD: &str = "procedures/load_orders.sql";
const RELOAD: &str = "procedures/reload_orders.sql";
const MONTH: &str = "procedures/month_end.sql";
const ORDERS_PROC: &str = "pipelines/orders_proc.sql";
const LOT_REPORT: &str = "procedures/lot_report.sql";
const TRIM: &str = "procedures/trim_audit.sql";
const RUN_DYNAMIC: &str = "procedures/run_dynamic.sql";
const AUDIT_NOTE: &str = "procedures/audit_note.sql";
const BIG_ORDERS: &str = "procedures/big_orders.sql";
const LOT_TOTAL: &str = "procedures/lot_total.sql";
const OBJECT_NAMES: &str = "procedures/object_names.sql";
const ALIAS_NAMES: &str = "procedures/alias_names.sql";
const FEE_REPORT: &str = "models/marts/fee_report.sql";

fn golden() -> String {
    std::fs::read_to_string(fixtures().join("edit/goldens/procedures.md")).unwrap()
}

/// The file `path` of the golden: the block after its heading.
fn golden_file(path: &str) -> String {
    let text = golden();
    let after = text
        .split(&format!("### `{path}`\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no file {path}"));
    let block = after.split("```sql\n").nth(1).unwrap();
    block.split("\n```\n").next().unwrap().to_string() + "\n"
}

/// The fenced blocks of the section `rename` of the golden.
fn golden_blocks() -> Vec<String> {
    let text = golden();
    let section = text.split("\n## rename\n").nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

/// The block whose first line is `title`.
fn golden_report(title: &str) -> String {
    golden_blocks()
        .into_iter()
        .find(|block| block.lines().next() == Some(title))
        .unwrap_or_else(|| panic!("no report {title}"))
}

/// `rename_vault` with the golden files `more` beside the four of the procedures.
fn vault_with(more: &[&str]) -> Vault {
    let mut files = read_fixture_files(PROJECT);
    for path in [LOAD, RELOAD, MONTH].iter().chain(more) {
        files.insert(PathBuf::from(path), golden_file(path));
    }
    Vault::from_files(files)
}

fn find_in(vault: &Vault, file: &str, marker: &str, shift: usize) -> crate::Found {
    let text = vault.text(file);
    let offset = text
        .find(marker)
        .unwrap_or_else(|| panic!("{marker} in {file}"))
        + shift;
    find_thing(&vault.world(), Path::new(file), offset)
        .unwrap_or_else(|refusal| panic!("{marker}: {}", describe_refusal(&refusal)))
}

fn plan(
    vault: &Vault,
    file: &str,
    marker: &str,
    shift: usize,
    new: &str,
) -> Result<ChangeSet, String> {
    let found = find_in(vault, file, marker, shift);
    plan_rename(&vault.world(), &found.thing, new)
        .map_err(|refusal| describe_refusal(&refusal))
}

/// `file line:column old → new`, every edit of the change.
fn describe_edits(changes: &ChangeSet) -> Vec<String> {
    changes
        .edits
        .iter()
        .map(|edit| {
            format!(
                "{} {}:{} {} → {}",
                edit.file.display(),
                edit.at.line,
                edit.at.column,
                edit.old,
                edit.text
            )
        })
        .collect()
}

#[test]
fn a_name_of_a_routine_is_found_where_it_is_declared_and_where_it_is_read() {
    let vault = vault_with(&[ORDERS_PROC]);
    for (marker, shift, name) in [
        ("batch_id BIGINT", 2, "batch_id"),
        ("batch_id, ': '", 3, "batch_id"),
        ("= total + r", 3, "total"),
        ("r.amount", 0, "r"),
        ("COLLECT(q)", 8, "q"),
    ] {
        let found = find_in(&vault, LOAD, marker, shift);
        assert_eq!(found.name, name, "{marker}");
        assert!(matches!(found.thing, Thing::Declared { .. }), "{marker}");
        assert_eq!(found.file, Path::new(LOAD));
    }
    for (file, marker, shift) in [
        (LOAD, "PROCEDURE load_orders(", 12),
        (MONTH, "CALL load_orders(7)", 8),
        (ORDERS_PROC, "INTO PROCEDURE load_orders", 18),
    ] {
        let found = find_in(&vault, file, marker, shift);
        assert_eq!(
            found.thing,
            Thing::Routine("load_orders".to_string()),
            "{file}"
        );
        assert_eq!(found.name, "load_orders");
    }
}

#[test]
fn nothing_is_found_where_no_name_of_a_routine_stands() {
    let vault = vault_with(&[ORDERS_PROC]);
    let text = vault.text(LOAD).to_string();
    let month = vault.text(MONTH).to_string();
    for (file, text, marker, shift) in [
        (LOAD, &text, "r.amount", 3),
        (LOAD, &text, "SELECT amount FROM", 8),
        (LOAD, &text, "total AS amount", 10),
        (LOAD, &text, "'batch '", 2),
        (LOAD, &text, "INTO audit", 6),
        (LOAD, &text, "DELIMITER", 2),
        (MONTH, &month, "AS fee", 4),
        (MONTH, &month, "CALL load_orders", 1),
    ] {
        let offset = text.find(marker).unwrap() + shift;
        let found = find_thing(&vault.world(), Path::new(file), offset);
        assert_eq!(
            found.map_err(|refusal| describe_refusal(&refusal)),
            Err("There is no name here to rename.".to_string()),
            "{file}: {marker}"
        );
    }
}

#[test]
fn renaming_a_variable_is_the_golden_report() {
    let vault = vault_with(&[]);
    let changes = plan(&vault, LOAD, "= total + r", 3, "grand_total").unwrap();
    assert_eq!(
        describe_change_set(&changes),
        golden_report(
            "Rename the variable total to grand_total in procedures/load_orders.sql"
        )
    );
    assert!(verify_routine_change(&vault.world(), &changes).is_ok());
}

#[test]
fn a_select_item_that_is_the_name_alone_keeps_its_column() {
    let vault = vault_with(&[LOT_REPORT]);
    let changes = plan(&vault, LOT_REPORT, "n INT", 0, "row_count").unwrap();
    assert_eq!(
        describe_change_set(&changes),
        golden_report(
            "Rename the variable n to row_count in procedures/lot_report.sql"
        )
    );
}

#[test]
fn the_alias_is_written_in_the_case_of_the_echo() {
    let mut files = read_fixture_files(PROJECT);
    files.insert(
        PathBuf::from(LOT_REPORT),
        golden_file(LOT_REPORT).to_lowercase(),
    );
    let vault = Vault::from_files(files);
    let changes = plan(&vault, LOT_REPORT, "n int", 0, "row_count").unwrap();
    assert_eq!(changes.edits[1].text, "row_count as n");
}

/// The compact reports of a block of the golden that starts with `first`: a title, and
/// its edits as `line:column old → new`.
fn golden_compact(first: &str) -> Vec<(String, Vec<String>)> {
    let block = golden_blocks()
        .into_iter()
        .find(|block| block.starts_with(first))
        .unwrap();
    block
        .split("\n\n")
        .map(|part| {
            let mut lines = part.lines();
            let title = lines.next().unwrap().to_string();
            let edits = lines
                .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect();
            (title, edits)
        })
        .collect()
}

/// The change as the compact reports say it: its title and its edits.
fn describe_compact(changes: &ChangeSet) -> (String, Vec<String>) {
    let edits = changes
        .edits
        .iter()
        .map(|edit| {
            format!(
                "{}:{} {} → {}",
                edit.at.line, edit.at.column, edit.old, edit.text
            )
        })
        .collect();
    (changes.title.clone(), edits)
}

#[test]
fn the_other_names_of_a_routine_are_the_golden_edits() {
    let vault = vault_with(&[BIG_ORDERS]);
    let asked = [
        ("batch_id BIGINT", 2, "lot_id"),
        ("n INT = 0;\n    q QUERY", 0, "cnt"),
        ("r.amount", 0, "item"),
        ("RETURN amount", 8, "base"),
    ];
    let compact = golden_compact("Rename the parameter batch_id to lot_id");
    assert_eq!(compact.len(), asked.len());
    for ((marker, shift, new), expected) in asked.iter().zip(&compact) {
        let changes = plan(&vault, LOAD, marker, *shift, new).unwrap();
        assert_eq!(&describe_compact(&changes), expected);
        assert!(verify_routine_change(&vault.world(), &changes).is_ok());
    }
}

#[test]
fn a_name_in_a_query_of_known_tables_is_renamed_when_none_has_a_column_of_it() {
    let vault = vault_with(&[BIG_ORDERS]);
    let changes =
        plan(&vault, BIG_ORDERS, "floor_amount DEC", 0, "min_amount").unwrap();
    let expected = golden_compact("Rename the parameter floor_amount to min_amount");
    assert_eq!(vec![describe_compact(&changes)], expected);
    assert_eq!(
        refused(&vault, BIG_ORDERS, "floor_amount DEC", 0, "amount"),
        golden_sentence("After the rename, amount at procedures/big_orders.sql")
    );
}

#[test]
fn a_routine_is_renamed_in_its_definition_and_every_call() {
    let vault = vault_with(&[ORDERS_PROC]);
    let changes = plan(&vault, MONTH, "CALL load_orders(7)", 8, "load_all").unwrap();
    assert_eq!(
        describe_change_set(&changes),
        golden_report("Rename the procedure load_orders to load_all")
    );
    assert!(verify_routine_change(&vault.world(), &changes).is_ok());
    let vault = vault_with(&[]);
    let changes = plan(&vault, LOAD, "FUNCTION fee(", 11, "fee_for").unwrap();
    assert_eq!(changes.title, "Rename the function fee to fee_for");
    assert_eq!(
        describe_edits(&changes),
        [
            "procedures/load_orders.sql 19:28 fee → fee_for",
            "procedures/month_end.sql 5:25 fee → fee_for"
        ]
    );
}

/// What the golden says a refusal is, by the file and place it is asked at.
fn refused(vault: &Vault, file: &str, marker: &str, shift: usize, new: &str) -> String {
    match plan(vault, file, marker, shift, new) {
        Ok(changes) => panic!("renamed: {}", describe_change_set(&changes)),
        Err(sentence) => sentence,
    }
}

/// The sentence of the golden's refusal block that holds `start`.
fn golden_sentence(start: &str) -> String {
    golden_blocks()
        .iter()
        .flat_map(|block| block.lines().map(str::to_string).collect::<Vec<_>>())
        .find(|line| line.starts_with(start))
        .unwrap_or_else(|| panic!("no sentence {start}"))
}

#[test]
fn a_rename_that_cannot_be_proven_is_refused_with_its_sentence() {
    let vault = vault_with(&[RELOAD, TRIM, RUN_DYNAMIC, AUDIT_NOTE, LOT_TOTAL]);
    assert_eq!(
        refused(&vault, LOAD, "batch_id BIGINT", 2, "n"),
        golden_sentence("load_orders already has")
    );
    assert_eq!(
        refused(&vault, RELOAD, "n INT = 0", 0, "m"),
        golden_sentence("procedures/reload_orders.sql has an error")
    );
    assert_eq!(
        refused(&vault, LOAD, "total DECIMAL", 1, "amount"),
        golden_sentence("After the rename, amount at procedures/load_orders.sql")
    );
    assert_eq!(
        refused(&vault, TRIM, "n INT", 0, "m"),
        golden_sentence("n at procedures/trim_audit.sql")
    );
    assert_eq!(
        refused(&vault, RUN_DYNAMIC, "n BIGINT", 0, "m"),
        golden_sentence("n is written inside a text at procedures/run_dynamic.sql")
    );
    assert_eq!(
        refused(&vault, AUDIT_NOTE, "audit_note(lot", 3, "audit_log"),
        golden_sentence("audit_note is written inside a text")
    );
    assert_eq!(
        refused(&vault, LOT_TOTAL, "lot INT", 0, "total"),
        golden_sentence("lot at procedures/lot_total.sql")
    );
    assert_eq!(
        refused(&vault, LOT_TOTAL, "note INT", 0, "remark"),
        golden_sentence("note is written in quotes")
    );
    assert_eq!(
        refused(&vault, LOAD, "PROCEDURE load_orders(", 12, "month_end"),
        golden_sentence("There is a procedure or function month_end already.")
    );
    assert_eq!(
        refused(&vault, LOAD, "FUNCTION fee(", 11, "concat"),
        golden_sentence("concat is a function of SingleStore.")
    );
}

#[test]
fn a_routine_that_a_model_calls_is_not_renamed() {
    let mut files = read_fixture_files(PROJECT);
    for path in [LOAD, MONTH] {
        files.insert(PathBuf::from(path), golden_file(path));
    }
    files.insert(PathBuf::from(FEE_REPORT), golden_file(FEE_REPORT));
    let vault = Vault::from_files(files);
    assert_eq!(
        refused(&vault, LOAD, "FUNCTION fee(", 11, "fee_for"),
        golden_sentence("fee is also called in models/marts/fee_report.sql")
    );
}

#[test]
fn the_sentences_of_a_name_that_is_no_name_are_those_of_a_model() {
    let vault = vault_with(&[]);
    for (new, sentence) in [
        (
            "9lives",
            "`9lives` is not a name dbt S2 writes: use letters, digits and _, and do not start with a digit.",
        ),
        ("select", "`select` is a reserved word of SingleStore."),
        ("total", "`total` is its name already."),
    ] {
        assert_eq!(
            refused(&vault, LOAD, "total DECIMAL", 1, new),
            sentence,
            "{new}"
        );
    }
}

#[test]
fn a_change_that_misses_a_place_or_adds_one_is_not_proven() {
    let vault = vault_with(&[]);
    let changes = plan(&vault, LOAD, "= total + r", 3, "grand_total").unwrap();
    // One use not changed: it would read nothing.
    let mut missed = changes.clone();
    missed.edits.pop();
    let refusal = verify_routine_change(&vault.world(), &missed).unwrap_err();
    assert!(
        describe_refusal(&refusal).starts_with("After the rename, "),
        "{}",
        describe_refusal(&refusal)
    );
    // A word that is not the name, changed too.
    let mut added = changes.clone();
    let text = vault.text(LOAD);
    let other = text.find("batch_id BIGINT").unwrap();
    added.edits.push(Edit::replace(
        PathBuf::from(LOAD),
        &SqlText::new(text),
        s2_sql::TextSpan::new(other, other + 8),
        "grand_total",
        None,
    ));
    assert!(verify_routine_change(&vault.world(), &added).is_err());
}

#[test]
fn a_word_that_names_an_object_is_not_renamed() {
    let vault = vault_with(&[OBJECT_NAMES]);
    let asked = [
        ("names_a(tmp INT)", 9, "zz"),
        ("names_b(tmp INT)", 9, "zz"),
        ("names_c(tmp INT", 9, "zz"),
        ("helper INT) AS", 1, "aid"),
    ];
    let compact =
        golden_compact("Rename the parameter tmp to zz in procedures/object_names.sql");
    assert_eq!(compact.len(), asked.len());
    for ((marker, shift, new), expected) in asked.iter().zip(&compact) {
        let changes = plan(&vault, OBJECT_NAMES, marker, *shift, new).unwrap();
        assert_eq!(&describe_compact(&changes), expected);
        assert!(verify_routine_change(&vault.world(), &changes).is_ok());
    }
}

#[test]
fn a_change_that_edits_a_word_that_names_an_object_is_not_proven() {
    let vault = vault_with(&[OBJECT_NAMES]);
    let changes = plan(&vault, OBJECT_NAMES, "names_a(tmp INT)", 9, "zz").unwrap();
    let text = vault.text(OBJECT_NAMES);
    for (marker, shift) in [
        ("DROP TABLE tmp;", 11),
        ("TRUNCATE TABLE tmp", 15),
        ("TABLE tmp (tmp", 11),
    ] {
        let at = text.find(marker).unwrap() + shift;
        let mut wrong = changes.clone();
        wrong.edits.push(Edit::replace(
            PathBuf::from(OBJECT_NAMES),
            &SqlText::new(text),
            s2_sql::TextSpan::new(at, at + 3),
            "zz",
            None,
        ));
        wrong.edits.sort_by_key(|edit| edit.span.start);
        let refusal = verify_routine_change(&vault.world(), &wrong).unwrap_err();
        let line = text[..at].matches('\n').count() + 1;
        let column = at - text[..at].rfind('\n').unwrap_or(0);
        assert_eq!(
            describe_refusal(&refusal),
            format!(
                "After the rename, names_a would not return what it returned before, at procedures/object_names.sql:{line}:{column}."
            ),
            "{marker}"
        );
    }
    assert_eq!(
        golden_sentence("After the rename, names_a would not return"),
        "After the rename, names_a would not return what it returned before, at procedures/object_names.sql:8:16."
    );
}

#[test]
fn a_name_that_a_select_list_gives_to_a_column_is_refused_with_its_sentence() {
    let vault = vault_with(&[ALIAS_NAMES]);
    for (marker, sentence) in [
        ("alias_a(tmp INT)", "tmp at procedures/alias_names.sql:3:43"),
        ("alias_b(tmp INT)", "tmp at procedures/alias_names.sql:9:19"),
        (
            "alias_c(tmp INT)",
            "tmp at procedures/alias_names.sql:14:31",
        ),
        ("alias_d(tmp INT", "tmp at procedures/alias_names.sql:22:32"),
    ] {
        assert_eq!(
            refused(&vault, ALIAS_NAMES, marker, 9, "zz"),
            golden_sentence(sentence),
            "{marker}"
        );
    }
}

#[test]
fn a_change_that_edits_a_bare_alias_is_not_proven() {
    let mut files = read_fixture_files(PROJECT);
    let text = "CREATE OR REPLACE PROCEDURE b2(tmp INT) AS\nBEGIN\n    ECHO SELECT tmp AS v;\n    ECHO SELECT 1 tmp;\nEND;\n";
    files.insert(PathBuf::from("procedures/b2.sql"), text.to_string());
    let vault = Vault::from_files(files);
    let sql = SqlText::new(text);
    let span = |marker: &str| {
        let at = text.find(marker).unwrap();
        s2_sql::TextSpan::new(at, at + 3)
    };
    let mut changes = ChangeSet::new("x".to_string(), crate::Proof::RoutineReadAgain);
    changes.renamed_names.push(crate::RenamedName {
        file: PathBuf::from("procedures/b2.sql"),
        old: "tmp".to_string(),
        new: "zz".to_string(),
    });
    for marker in ["tmp INT", "tmp AS v", "tmp;"] {
        changes.edits.push(Edit::replace(
            PathBuf::from("procedures/b2.sql"),
            &sql,
            span(marker),
            "zz",
            None,
        ));
    }
    let refusal = verify_routine_change(&vault.world(), &changes).unwrap_err();
    assert_eq!(
        describe_refusal(&refusal),
        "After the rename, b2 would not return what it returned before, at procedures/b2.sql:4:19."
    );
}
