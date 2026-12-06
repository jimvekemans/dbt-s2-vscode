//! Renaming a column of the vault: what changes, what stays, and why.

use std::path::Path;

use s2_sql::SqlText;

use super::golden::apply_change;
use super::vault::Vault;
use crate::{ChangeSet, Refusal, Thing, find_column, plan_rename};

pub(crate) const OLD: &str = "hub_customer_hkey";
pub(crate) const NEW: &str = "customer_hkey";

pub(crate) fn rename_column(vault: &Vault, model: &str, column: &str, new: &str) -> Result<ChangeSet, Refusal> {
    let world = vault.world();
    let thing: Thing = find_column(&world, model, column)?;
    plan_rename(&world, &thing, new)
}

pub(crate) fn hub_key(vault: &Vault) -> ChangeSet {
    match rename_column(vault, "hub_customer", OLD, NEW) {
        Ok(changes) => changes,
        Err(refusal) => panic!("{}", crate::describe_refusal(&refusal)),
    }
}

/// `file:line:column` of every whole-word place of the name in the project files that
/// the change does not edit, nor list.
pub(crate) fn other_places(vault: &Vault, changes: &ChangeSet) -> Vec<String> {
    let mut found = Vec::new();
    for (file, text) in &vault.files {
        let sql = SqlText::new(text);
        for at in crate::names_for_tests::find_words(text, OLD) {
            let span = s2_sql::TextSpan::new(at, at + OLD.len());
            let taken = changes.edits.iter().any(|edit| &edit.file == file && edit.span.contains(span))
                || changes.look_at.iter().any(|place| &place.file == file && place.span.contains(span));
            if !taken {
                let place = sql.line_column(at);
                found.push(format!("{}:{}:{}", file.display(), place.line, place.column));
            }
        }
    }
    found
}


pub(crate) use super::golden::apply_change as apply_change_for_tests;

/// The 23 places that spell the name and stay, and the line of the macro.
const STAY: [&str; 24] = [
    "macros/without_ghost_customer.sql:3:7",
    "models/marts/customer_orders.sql:7:21",
    "models/marts/customer_orders.sql:12:19",
    "models/marts/customer_orders.sql:33:29",
    "models/marts/customer_orders.sql:34:25",
    "models/marts/customer_orders.sql:39:5",
    "models/marts/customer_orders.sql:47:10",
    "models/marts/customer_orders_lost.sql:7:21",
    "models/marts/customer_orders_lost.sql:15:21",
    "models/marts/customers_with_orders.sql:7:21",
    "models/marts/customers_with_orders.sql:14:26",
    "models/marts/dim_customer.sql:7:54",
    "models/marts/marts.yml:9:19",
    "models/raw_vault/hub_customer.sql:4:7",
    "models/raw_vault/link_customer_order.sql:1:34",
    "models/raw_vault/link_customer_order.yml:9:15",
    "models/raw_vault/sat_customer.sql:1:8",
    "models/raw_vault/sat_customer.yml:7:19",
    "models/raw_vault/sat_customer.yml:8:18",
    "models/raw_vault/sat_customer.yml:12:38",
    "models/raw_vault/sat_customer.yml:14:15",
    "models/sources.yml:10:19",
    "models/sources.yml:18:19",
    "models/sources.yml:32:19",
];

#[test]
fn a_same_named_column_of_another_table_is_never_touched() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let stays = other_places(&vault, &changes);
    assert_eq!(stays, STAY);
    assert_eq!(changes.other_places.as_ref().unwrap().count, 23);
    let after = apply_change(&vault, &changes);
    for place in STAY {
        let (file, rest) = place.split_once(".sql:").or_else(|| place.split_once(".yml:")).unwrap();
        let extension = &place[file.len()..file.len() + 4];
        let (line, _) = rest.split_once(':').unwrap();
        let line: usize = line.parse().unwrap();
        let path = format!("{file}{extension}");
        let before = vault.text(&path).lines().nth(line - 1).unwrap();
        let now = after.text(&path).lines().nth(line - 1).unwrap();
        // The other places of a line may change; this one stays under the old name.
        assert!(now.contains(OLD), "{place}: {before} -> {now}");
    }
}

#[test]
fn a_reader_keeps_its_own_column_names() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let after = apply_change(&vault, &changes);
    let names = |vault: &Vault, model: &str| -> Vec<Vec<String>> {
        vault
            .lineage(model)
            .variants
            .iter()
            .map(|variant| variant.lineage.outputs.iter().map(|output| output.name.clone()).collect())
            .collect()
    };
    for reader in [
        "customer_keys",
        "customer_orders",
        "customer_orders_lost",
        "customers_with_orders",
        "dim_customer",
        "all_keys",
    ] {
        assert_eq!(names(&vault, reader), names(&after, reader), "{reader}");
    }
    assert_eq!(names(&after, "hub_customer")[0], ["customer_hkey", "customer_bk", "dv_load_ts"]);
}

#[test]
fn a_star_at_the_end_of_a_model_passes_the_new_name_on() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let shown: Vec<(&str, Option<&str>)> = changes
        .renamed_columns
        .iter()
        .map(|renamed| (renamed.shown.as_str(), renamed.why.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("hub_customer.hub_customer_hkey", None),
            ("customers_current.hub_customer_hkey", Some("reads it with select *")),
        ]
    );
    let files: Vec<&Path> = changes.edits.iter().map(|edit| edit.file.as_path()).collect();
    assert!(!files.contains(&Path::new("models/marts/customers_current.sql")));
    assert!(files.contains(&Path::new("models/marts/customers_current.yml")));
    let after = apply_change(&vault, &changes);
    let names: Vec<&str> = after
        .lineage("customers_current")
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["customer_hkey", "customer_bk", "dv_load_ts"]);
    // F2 on the star's column renames the hub's.
    let thing = find_column(&vault.world(), "customers_current", OLD).unwrap();
    assert_eq!(plan_rename(&vault.world(), &thing, NEW).unwrap(), changes);
}

fn reason_of<'c>(changes: &'c ChangeSet, file: &str, line: u64, column: u64) -> Option<&'c str> {
    let edit = changes
        .edits
        .iter()
        .find(|edit| edit.file == Path::new(file) && edit.at.line == line && edit.at.column == column)
        .unwrap_or_else(|| panic!("no edit at {file}:{line}:{column}"));
    edit.reason.as_deref()
}

#[test]
fn a_name_in_a_macro_argument_is_changed_when_rendering_proves_it() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    for (file, line) in [
        ("models/marts/all_keys.sql", 3),
        ("models/marts/customer_orders.sql", 3),
        ("models/marts/customer_orders_lost.sql", 3),
    ] {
        assert_eq!(reason_of(&changes, file, line, 21), Some("argument of chunk_where"));
    }
    // The chunk filters of the other tables spell the name and stay.
    for (file, line) in [("models/marts/customer_orders.sql", 7), ("models/marts/customer_orders.sql", 12)] {
        assert!(!changes.edits.iter().any(|edit| edit.file == Path::new(file) && edit.at.line == line));
    }
    // A macro that takes the column as an argument of its own.
    let changes = rename_column(&vault, "sat_order", "hub_order_hkey", "order_hkey").unwrap();
    let lost = changes
        .edits
        .iter()
        .find(|edit| edit.reason.as_deref() == Some("argument of import_chunked"))
        .unwrap();
    assert_eq!((lost.file.as_path(), lost.at.line, lost.old.as_str()), (Path::new("models/marts/customer_orders_lost.sql"), 9, "hub_order_hkey"));
    let after = apply_change(&vault, &changes);
    let sql = &after.lineage("customer_orders_lost").variants[0].lineage;
    assert!(sql.issues.is_empty(), "{:?}", sql.issues);
    assert!(after.project.snapshot.nodes[&super::vault::model_id("customer_orders_lost")].renders[0]
        .sql
        .contains("crc32(order_hkey)"));
}

#[test]
fn an_argument_that_does_not_prove_is_listed_and_not_edited() {
    let vault = Vault::rename_vault();
    let both = "select h.customer_bk, s.customer_name\nfrom {{ ref('hub_customer') }} as h\njoin {{ ref('sat_customer') }} as s on {{ key_equal('hub_customer_hkey') }}\n";
    let key_equal = "{% macro key_equal(name) -%}\nh.{{ name }} = s.{{ name }}\n{%- endmacro %}\n";
    let vault = vault.with_files(&[("models/marts/both.sql", both), ("macros/key_equal.sql", key_equal)]);
    let renders_before = vault.renderer.renders.get();
    let changes = hub_key(&vault);
    let renders = vault.renderer.renders.get() - renders_before;
    let place = changes
        .by_hand
        .iter()
        .find(|place| place.file == Path::new("models/marts/both.sql"))
        .unwrap();
    assert!(place.reason.starts_with("{{ key_equal('hub_customer_hkey') }} writes hub_customer_hkey here"), "{}", place.reason);
    assert!(!changes.edits.iter().any(|edit| edit.file == Path::new("models/marts/both.sql")));
    // The 7 files with edits once, and this one once, with its argument changed.
    assert_eq!(renders, 7 + 1);
}

#[test]
fn a_use_inside_a_macro_rendering_is_listed_not_edited() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    assert_eq!(changes.by_hand.len(), 1);
    let place = &changes.by_hand[0];
    assert_eq!(place.file, Path::new("models/marts/customers_with_orders.sql"));
    assert_eq!((place.at.line, place.at.column), (3, 5));
    assert!(place.reason.contains("macros/without_ghost_customer.sql:3:7"));
    assert!(!changes.edits.iter().any(|edit| edit.file.starts_with("macros")));
}

#[test]
fn an_incremental_model_reads_its_own_new_name_and_says_what_to_rebuild() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let own = changes
        .edits
        .iter()
        .find(|edit| edit.file == Path::new("models/raw_vault/hub_customer.sql") && edit.at.line == 4)
        .unwrap();
    assert_eq!((own.at.column, own.text.as_str()), (40, NEW));
    assert_eq!(
        changes.notes,
        ["hub_customer is built incrementally and its table still has hub_customer_hkey: build it once with --full-refresh."]
    );
    let after = apply_change(&vault, &changes);
    for variant in &after.lineage("hub_customer").variants {
        assert!(variant.lineage.issues.is_empty());
    }
}

#[test]
fn a_subquery_that_is_only_compared_gets_no_alias() {
    let vault = Vault::rename_vault();
    let compared = "select h.customer_bk\nfrom {{ ref('hub_customer') }} as h\nwhere h.hub_customer_hkey in (select hub_customer_hkey from {{ ref('link_customer_order') }})\n  and exists (select hub_customer_hkey from {{ ref('hub_customer') }} as x where x.dv_load_ts > h.dv_load_ts)\n  and h.dv_load_ts = (select max(dv_load_ts) from {{ ref('hub_customer') }})\n";
    let vault = vault.with_files(&[("models/marts/compared.sql", compared)]);
    let changes = hub_key(&vault);
    let edits: Vec<_> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new("models/marts/compared.sql"))
        .map(|edit| (edit.at.line, edit.at.column, edit.text.as_str(), edit.reason.as_deref()))
        .collect();
    // Line 3 reads the link's column, line 4 the hub's: no `as` after it.
    assert_eq!(edits, [(3, 9, NEW, None), (4, 22, NEW, None)]);
}

/// The files of the project with a name in its macros changed, the way a person
/// changes what the change lists under *change by hand*.
fn fix_macros(vault: &Vault, from: &str, to: &str) -> Vault {
    let mut files = vault.files.clone();
    for (path, text) in files.iter_mut() {
        if !path.starts_with("macros") {
            continue;
        }
        for at in crate::names_for_tests::find_words(text, from).into_iter().rev() {
            text.replace_range(at..at + from.len(), to);
        }
    }
    Vault::from_files(files)
}

/// Rename, change by hand what is listed, rename back, change by hand again: the
/// project in the middle and the project at the end. `None` when something listed is
/// not a macro.
pub(crate) fn round_trip(vault: &Vault, node: &str, column: &str, new: &str) -> Option<(Vault, Vault)> {
    let changes = rename_column(vault, node, column, new).unwrap();
    let only_macros = changes.by_hand.iter().all(|place| place.reason.contains("macros/"));
    if !only_macros {
        return None;
    }
    let middle = apply_change(vault, &changes);
    let middle = match changes.by_hand.is_empty() {
        true => middle,
        false => fix_macros(&middle, column, new),
    };
    let back = match rename_column(&middle, node, new, column) {
        Ok(back) => back,
        Err(refusal) => panic!("{node}.{column}: back: {}", crate::describe_refusal(&refusal)),
    };
    let end = apply_change(&middle, &back);
    let end = match back.by_hand.is_empty() {
        true => end,
        false => fix_macros(&end, new, column),
    };
    Some((middle, end))
}

/// A `x as x` in the text: an alias that repeats the name before it.
pub(crate) fn find_x_as_x(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).filter(|word| !word.is_empty()).collect();
    words.windows(3).find_map(|three| {
        let bare = three[0].rsplit('.').next().unwrap_or(three[0]);
        (three[1].eq_ignore_ascii_case("as") && bare.eq_ignore_ascii_case(three[2]))
            .then(|| three.join(" "))
    })
}

#[test]
fn renaming_back_gives_the_files_of_the_fixture() {
    let vault = Vault::rename_vault();
    let (middle, end) = round_trip(&vault, "hub_customer", OLD, NEW).unwrap();
    assert_ne!(middle.files, vault.files);
    for (path, text) in &vault.files {
        assert_eq!(&end.files[path], text, "{}", path.display());
    }
    assert_eq!(end.files, vault.files);
}

#[test]
fn x_as_x_is_never_written() {
    let vault = Vault::rename_vault();
    let (middle, end) = round_trip(&vault, "hub_customer", OLD, NEW).unwrap();
    for vault in [&middle, &end] {
        for (path, text) in &vault.files {
            assert_eq!(find_x_as_x(text), None, "{}", path.display());
        }
    }
    // A new name that an item already gives its column: the alias goes.
    let changes = rename_column(&vault, "hub_customer", OLD, "hkey").unwrap();
    let all_keys = changes
        .edits
        .iter()
        .find(|edit| edit.file == Path::new("models/marts/all_keys.sql") && edit.at.line == 5)
        .unwrap();
    assert_eq!((all_keys.old.as_str(), all_keys.text.as_str()), ("hub_customer_hkey as hkey", "hkey"));
    let after = apply_change(&vault, &changes);
    for (path, text) in &after.files {
        assert_eq!(find_x_as_x(text), None, "{}", path.display());
    }
}

#[test]
fn a_relationships_test_elsewhere_follows_the_column() {
    let vault = Vault::rename_vault();
    let changes = rename_column(&vault, "sat_order", "hub_order_hkey", "order_hkey").unwrap();
    let edit = changes
        .edits
        .iter()
        .find(|edit| edit.file == Path::new("models/raw_vault/link_customer_order.yml"))
        .unwrap();
    assert_eq!((edit.at.line, edit.at.column), (20, 24));
    assert_eq!(edit.reason.as_deref(), Some("relationships test, field"));
    // The test of the same column name that points at the hub stays.
    assert!(!changes
        .edits
        .iter()
        .any(|edit| edit.file == Path::new("models/raw_vault/link_customer_order.yml") && edit.at.line == 14));
}

#[test]
fn yaml_lists_in_brackets_and_in_blocks_are_both_edited() {
    let vault = Vault::rename_vault();
    let yaml = "version: 2\n\nmodels:\n  - name: hub_customer\n    config:\n      materialized: incremental\n      unique_key:\n        - hub_customer_hkey\n      shard_key:\n        - \"hub_customer_hkey\"\n      sort_key: ['dv_load_ts', \"hub_customer_hkey\"]\n      indexes:\n        - columns: [customer_bk, hub_customer_hkey]\n    columns:\n      - name: hub_customer_hkey\n      - name: customer_bk\n      - name: dv_load_ts\n";
    let vault = vault.with_files(&[("models/raw_vault/hub_customer.yml", yaml)]);
    let changes = hub_key(&vault);
    let yaml_edits: Vec<(u64, String)> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new("models/raw_vault/hub_customer.yml"))
        .map(|edit| (edit.at.line, edit.reason.clone().unwrap()))
        .collect();
    assert_eq!(
        yaml_edits,
        [
            (8, "unique_key".to_string()),
            (10, "shard_key".to_string()),
            (11, "sort_key".to_string()),
            (13, "index columns".to_string()),
            (15, "column".to_string()),
        ]
    );
    let after = apply_change(&vault, &changes);
    let text = after.text("models/raw_vault/hub_customer.yml");
    assert!(text.contains("        - \"customer_hkey\"\n"));
    assert!(text.contains("sort_key: ['dv_load_ts', \"customer_hkey\"]"));
    assert!(text.contains("columns: [customer_bk, customer_hkey]"));
}

#[test]
fn other_text_in_the_yaml_entry_is_listed_to_look_at() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    assert_eq!(changes.look_at.len(), 1);
    let place = &changes.look_at[0];
    assert_eq!(place.file, Path::new("models/raw_vault/hub_customer.yml"));
    assert_eq!((place.at.line, place.at.column), (5, 40));
    assert_eq!(place.text, "description: One row per customer. hub_customer_hkey is the MD5 of customer_bk.");
}
