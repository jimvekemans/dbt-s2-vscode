//! What is refused, with its sentence.

use std::path::{Path, PathBuf};

use super::column::{NEW, OLD, rename_column};
use super::find::find_at;
use super::golden::golden;
use super::vault::{Screen, Vault};
use crate::{FileLine, Refusal, Thing, describe_refusal, plan_rename};

/// `line:column` of the `nth` (from 0) place of `needle` in a file.
pub(crate) fn find_place(
    vault: &Vault,
    file: &str,
    needle: &str,
    nth: usize,
) -> (u64, u64) {
    let text = vault.text(file);
    let at = text.match_indices(needle).nth(nth).unwrap().0;
    let place = s2_sql::SqlText::new(text).line_column(at);
    (place.line, place.column)
}

/// The golden wraps its long sentences in the block; the sentence is one line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn sentence(refusal: Result<crate::ChangeSet, Refusal>) -> String {
    match refusal {
        Ok(changes) => panic!("not refused: {}", changes.title),
        Err(refusal) => describe_refusal(&refusal),
    }
}

fn rename_at(
    vault: &Vault,
    file: &str,
    line: u64,
    column: u64,
    new: &str,
) -> Result<crate::ChangeSet, Refusal> {
    let found =
        find_at(vault, file, line, column).unwrap_or_else(|why| panic!("{why}"));
    plan_rename(&vault.world(), &found.thing, new)
}

#[test]
fn a_name_that_exists_already_is_refused() {
    let vault = Vault::rename_vault();
    let column = rename_column(&vault, "hub_customer", OLD, "customer_bk");
    assert_eq!(sentence(column), golden("refused", 0));

    let orders = "models/marts/customer_orders.sql";
    let cte = rename_at(&vault, orders, 1, 6, "orders");
    assert_eq!(sentence(cte), "This statement already has a CTE orders.");

    let dim = "models/marts/dim_customer.sql";
    let (line, column) = find_place(&vault, dim, "as customers", 0);
    let alias = rename_at(&vault, dim, line, column + 3, "details");
    assert_eq!(
        sentence(alias),
        "details already names a table in this select."
    );

    let same = rename_column(&vault, "hub_customer", OLD, "Hub_Customer_Hkey");
    assert_eq!(sentence(same), "`hub_customer_hkey` is its name already.");
}

#[test]
fn a_new_name_dbt_s2_cannot_write_is_refused() {
    let vault = Vault::rename_vault();
    let digit = rename_column(&vault, "hub_customer", OLD, "1st");
    assert_eq!(
        sentence(digit),
        "`1st` is not a name dbt S2 writes: use letters, digits and _, and do not start with a digit."
    );
    let word = rename_column(&vault, "hub_customer", OLD, "select");
    assert_eq!(
        sentence(word),
        "`select` is a reserved word of SingleStore."
    );
}

#[test]
fn a_rename_that_would_capture_a_name_is_refused() {
    let vault = Vault::rename_vault();
    let capture = "select h.customer_bk\nfrom {{ ref('hub_customer') }} as h\nwhere exists (select 1 from {{ ref('sat_order') }} as o where o.amount > 0 and customer_bk is not null)\n";
    let vault = vault.with_files(&[("models/marts/capture.sql", capture)]);
    let (line, column) =
        find_place(&vault, "models/marts/capture.sql", "and customer_bk", 0);
    let refused = rename_column(&vault, "sat_order", "order_ts", "customer_bk");
    assert_eq!(
        sentence(refused),
        golden_line("After the rename, {name} at {file}:{line}:{column} would read {other} instead.")
            .replace("{name}", "customer_bk")
            .replace("{file}", "models/marts/capture.sql")
            .replace("{line}", &line.to_string())
            .replace("{column}", &(column + 4).to_string())
            .replace("{other}", "sat_order.customer_bk")
    );
}

#[test]
fn a_rename_that_makes_a_name_ambiguous_is_refused() {
    let vault = Vault::rename_vault();
    let refused =
        rename_column(&vault, "sat_customer", "customer_name", "country_name");
    assert_eq!(sentence(refused), one_line(&golden("refused", 1)));
}

#[test]
fn a_cte_a_macro_writes_is_refused() {
    let vault = Vault::rename_vault();
    let refused =
        find_at(&vault, "models/marts/customer_orders_lost.sql", 12, 5).unwrap_err();
    assert_eq!(refused, one_line(&golden("refused", 2)));
}

/// The line of the list of sentences of the golden that has these words.
fn golden_line(template: &str) -> String {
    let lines = golden("refused", 3);
    let found = lines.lines().find(|line| *line == template);
    found
        .unwrap_or_else(|| panic!("the golden has no {template}"))
        .to_string()
}

#[test]
fn every_refusal_has_its_golden_sentence() {
    let at = FileLine {
        file: PathBuf::from("{file}"),
        line: 0,
        column: 0,
    };
    let refusals = [
        Refusal::NotAName {
            new: "{new}".into(),
        },
        Refusal::ReservedWord {
            new: "{new}".into(),
        },
        Refusal::SameName {
            name: "{name}".into(),
        },
        Refusal::CteExists {
            new: "{new}".into(),
        },
        Refusal::AliasExists {
            new: "{new}".into(),
        },
        Refusal::NoName,
        Refusal::Function {
            name: "{name}".into(),
        },
        Refusal::Package {
            name: "{name}".into(),
            package: "{package}".into(),
        },
        Refusal::ComesWithDbt {
            name: "{name}".into(),
        },
        Refusal::Seed {
            seed: "{seed}".into(),
            column: "{column}".into(),
            file: "{file}".into(),
        },
        Refusal::FileError {
            file: "{file}".into(),
            line: 0,
        },
        Refusal::ColumnsNotDeclared {
            model: "{model}".into(),
            relation: "{relation}".into(),
        },
        Refusal::Unsaved {
            file: "{file}".into(),
        },
        Refusal::Captured {
            name: "{name}".into(),
            at: at.clone(),
            other: "{other}".into(),
        },
        Refusal::TwoColumnsNamed {
            model: "{model}".into(),
            name: "{name}".into(),
            at: at.clone(),
        },
        Refusal::UsingUnderStar {
            model: "{model}".into(),
            name: "{name}".into(),
            at: at.clone(),
        },
        Refusal::StarToWrite {
            name: "{name}".into(),
            at: at.clone(),
            why: "{reason}".into(),
        },
        Refusal::ItemWithoutAs { at },
    ];
    let written: Vec<String> = refusals
        .iter()
        .map(|refusal| {
            describe_refusal(refusal)
                .replace(" on line 0.", " on line {line}.")
                .replace("{file}:0:0", "{file}:{line}:{column}")
        })
        .collect();
    let golden_lines: Vec<String> =
        golden("refused", 3).lines().map(str::to_string).collect();
    assert_eq!(written, golden_lines);
}

#[test]
fn a_using_join_is_listed_for_change_by_hand() {
    let vault = Vault::rename_vault();
    let changes =
        rename_column(&vault, "ref_country", "country_code", "iso_code").unwrap();
    assert_eq!(changes.by_hand.len(), 1);
    let place = &changes.by_hand[0];
    assert_eq!(place.file, Path::new("models/marts/customer_countries.sql"));
    assert_eq!(
        place.reason,
        golden("refused", 3).lines().next().map(|_| "using (country_code) needs the column under one name in both tables: write the join with on.").unwrap()
    );
    assert_eq!((place.at.line, place.at.column), (3, 51));
}

#[test]
fn a_file_with_an_error_refuses_the_rename() {
    let vault = Vault::rename_vault();
    let broken =
        "select hub_customer_hkey, missing from {{ ref('customers_current') }}\n";
    let vault = vault.with_files(&[("models/marts/customer_keys.sql", broken)]);
    let refused = rename_column(&vault, "hub_customer", OLD, NEW);
    assert_eq!(
        sentence(refused),
        "models/marts/customer_keys.sql has an error on line 1. Fix it first: a rename is only proven on models that are read without one."
    );
    let found = find_at(&vault, "models/marts/customer_keys.sql", 1, 8).unwrap_err();
    assert!(found.contains("has an error on line 1"), "{found}");
}

#[test]
fn a_source_column_is_renamed_in_its_yaml_and_where_it_is_read() {
    let vault = Vault::rename_vault();
    let changes =
        rename_column(&vault, "raw.hub_customer", "customer_bk", "customer_number")
            .unwrap();
    let places: Vec<(String, u64, Option<String>)> = changes
        .edits
        .iter()
        .map(|edit| {
            (
                edit.file.display().to_string(),
                edit.at.line,
                edit.reason.clone(),
            )
        })
        .collect();
    assert!(
        places.contains(&("models/sources.yml".into(), 12, Some("column".into()))),
        "{places:?}"
    );
    assert!(places.iter().any(|(file, line, _)| file
        == "models/raw_vault/hub_customer.sql"
        && *line == 1));
    assert_eq!(
        changes.title,
        "Rename raw.hub_customer.customer_bk to customer_number"
    );
    let reads = changes
        .edits
        .iter()
        .find(|edit| edit.file == Path::new("models/raw_vault/hub_customer.sql"))
        .unwrap();
    // `hub_customer` copies the column, so its column gets the new name too.
    assert_eq!(reads.text, "customer_number");
    assert_eq!(reads.reason, None);
}

#[test]
fn a_reader_without_a_written_ref_is_listed() {
    let vault = Vault::rename_vault();
    let orders_table =
        "{% macro orders_table() -%}\n{{ ref('sat_order') }}\n{%- endmacro %}\n";
    let vault = vault.with_files(&[
        ("macros/orders_table.sql", orders_table),
        (
            "models/marts/via_macro.sql",
            "select amount from {{ orders_table() }}\n",
        ),
    ]);
    let found = find_at(&vault, "models/marts/customer_orders.sql", 15, 27).unwrap();
    let changes = plan_rename(&vault.world(), &found.thing, "sat_order_v2").unwrap();
    let place = changes
        .by_hand
        .iter()
        .find(|place| place.file == Path::new("models/marts/via_macro.sql"))
        .unwrap();
    assert_eq!(
        place.reason,
        "reads the model, and no ref('sat_order') is written in the file."
    );
    assert_eq!((place.at.line, place.at.column), (1, 1));
}

#[test]
fn a_rename_that_leaves_the_file_needs_the_files_it_changes_saved() {
    let vault = Vault::rename_vault();
    let text = vault
        .text("models/marts/dim_customer.sql")
        .replace("customer_bk,", "customer_bk, -- note\n");
    let screen = Screen::open(&vault, "models/marts/dim_customer.sql", &text);
    let world = screen.world();
    let thing = crate::find_column(&world, "hub_customer", OLD).unwrap();
    let refused = plan_rename(&world, &thing, NEW).unwrap_err();
    assert_eq!(
        describe_refusal(&refused),
        "models/marts/dim_customer.sql has changes that are not saved. A rename that leaves the file reads the saved project."
    );
    let _ = Thing::Macro(String::new());
}

#[test]
fn a_cte_column_that_reaches_the_yaml_leaves_the_file_and_needs_it_saved() {
    let vault = Vault::rename_vault();
    let file = "models/marts/customer_orders.sql";
    let text = vault
        .text(file)
        .replacen("details as (", "-- note\ndetails as (", 1);
    let screen = Screen::open(&vault, file, &text);
    let world = screen.world();
    let offset = text
        .match_indices("customers.hub_customer_hkey")
        .nth(3)
        .unwrap()
        .0
        + 10;
    let found = crate::find_thing(&world, Path::new(file), offset).unwrap();
    assert!(
        matches!(found.thing, Thing::FileColumn { .. }),
        "{:?}",
        found.thing
    );
    let refused = plan_rename(&world, &found.thing, NEW).unwrap_err();
    assert_eq!(
        describe_refusal(&refused),
        "models/marts/customer_orders.sql has changes that are not saved. A rename that leaves the file reads the saved project."
    );
}
