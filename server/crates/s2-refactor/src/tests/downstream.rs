//! Where the new name begins, and how far it goes downstream.

use std::path::Path;

use super::column::{NEW, OLD, Written, hostile_vault, rename_column};
use super::find::find_at;
use super::golden::{apply_change, golden};
use super::renderer::Read;
use super::star::{check_same_after, hand_over, reasons, sentence};
use super::vault::Vault;
use crate::{ChangeSet, describe_change_set, plan_rename};

const MARTS: &str = "models/marts";

/// The files a change edits, by path.
fn gather_files(changes: &ChangeSet) -> Vec<String> {
    let mut files: Vec<String> = changes
        .gather_edited_files()
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    files.sort();
    files
}

#[test]
fn a_select_that_names_the_column_begins_the_new_name_there() {
    let vault = Vault::rename_vault();
    let changes = hand_over(rename_column(&vault, "customer_keys", OLD, NEW));
    assert_eq!(
        describe_change_set(&changes),
        golden("a column of a model", 1)
    );
    // Nothing upstream: the model it reads, and the hub behind that, keep the name.
    assert_eq!(
        gather_files(&changes),
        [format!("{MARTS}/customer_keys.sql")]
    );
    check_same_after(&vault, &changes).unwrap();
}

#[test]
fn a_cte_that_returns_the_column_begins_the_new_name_in_the_cte() {
    let vault = Vault::rename_vault();
    let file = "models/marts/customer_orders.sql";
    let found = find_at(&vault, file, 34, 55).unwrap();
    let changes = hand_over(plan_rename(&vault.world(), &found.thing, NEW));
    assert_eq!(
        describe_change_set(&changes),
        golden("a column that a CTE returns", 0)
    );
    assert_eq!(
        gather_files(&changes),
        [
            format!("{MARTS}/customer_orders.sql"),
            format!("{MARTS}/marts.yml")
        ]
    );
    check_same_after(&vault, &changes).unwrap();
    // The chunk filter of line 3 reads the hub's column, upstream of the CTE.
    assert!(
        !changes
            .edits
            .iter()
            .any(|edit| edit.at.line == 3 && edit.file == Path::new(file))
    );
}

#[test]
fn a_column_a_cte_copies_into_the_last_select_renames_the_models_column() {
    let vault = Vault::rename_vault();
    let file = "models/marts/customer_orders.sql";
    // F2 on `customers.hub_customer_hkey`, the item of `joined`.
    let found = find_at(&vault, file, 22, 19).unwrap();
    let changes = hand_over(plan_rename(&vault.world(), &found.thing, NEW));
    assert_eq!(
        reasons(&changes, file),
        [
            ("hub_customer_hkey", Some("the column is named here")),
            ("hub_customer_hkey", None),
            ("hub_customer_hkey", None),
        ]
    );
    let places: Vec<(u64, u64)> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new(file))
        .map(|edit| (edit.at.line, edit.at.column))
        .collect();
    assert_eq!(places, [(22, 19), (39, 5), (47, 10)]);
    assert_eq!(reasons(&changes, "models/marts/marts.yml").len(), 1);
    check_same_after(&vault, &changes).unwrap();
}

#[test]
fn a_rename_never_writes_the_new_name_with_the_old_one_as_its_alias() {
    let vault = Vault::rename_vault();
    for (model, column, new) in [
        ("hub_customer", OLD, NEW),
        ("customers_current", OLD, NEW),
        ("raw.hub_customer", OLD, NEW),
        ("ref_country", "country_name", "title"),
    ] {
        let changes = hand_over(rename_column(&vault, model, column, new));
        for edit in &changes.edits {
            assert!(
                !edit.text.ends_with(&format!(" as {column}")),
                "{model}: {}:{} {}",
                edit.file.display(),
                edit.at.line,
                edit.text
            );
        }
        check_same_after(&vault, &changes).unwrap();
    }
}

/// What a rename that begins at `model.column` may edit: the files of that model, of
/// what reads it, and nothing it reads.
const NOTHING_UPSTREAM: [(&str, &str, &str, &[&str]); 4] = [
    (
        "customers_current",
        OLD,
        NEW,
        &[
            "models/marts/customer_keys.sql",
            "models/marts/customers_current.sql",
            "models/marts/customers_current.yml",
        ],
    ),
    (
        "customer_keys",
        OLD,
        NEW,
        &["models/marts/customer_keys.sql"],
    ),
    (
        "country_names",
        "country_name",
        "title",
        &[
            "models/marts/country_codes.sql",
            "models/marts/country_names.sql",
            "models/marts/marts.yml",
        ],
    ),
    (
        "country_ranked",
        "label",
        "caption",
        &["models/marts/country_ranked.sql"],
    ),
];

#[test]
fn nothing_upstream_of_the_column_that_is_named_is_edited() {
    let vault = Vault::rename_vault();
    for (model, column, new, files) in NOTHING_UPSTREAM {
        let changes = hand_over(rename_column(&vault, model, column, new));
        assert_eq!(gather_files(&changes), files, "{model}.{column}");
        check_same_after(&vault, &changes).unwrap();
    }
}

#[test]
fn renaming_back_leaves_the_star_written_out() {
    let vault = Vault::rename_vault();
    let changes = hand_over(rename_column(&vault, "customers_current", OLD, NEW));
    let middle = apply_change(&vault, &changes);
    let back = hand_over(rename_column(&middle, "customers_current", NEW, OLD));
    let end = apply_change(&middle, &back);
    let star = "models/marts/customers_current.sql";
    for (path, text) in &vault.files {
        match path == Path::new(star) {
            true => assert_eq!(
                end.text(star),
                "select\n    hub_customer_hkey,\n    customer_bk,\n    dv_load_ts\nfrom {{ ref('hub_customer') }}\nwhere dv_load_ts >= '2020-01-01'\n"
            ),
            false => assert_eq!(&end.files[path], text, "{}", path.display()),
        }
    }
}

/// What each item of an unaliased shape returns, as its text names it.
const UNNAMED_ITEMS: [(&str, &str); 6] = [
    (
        "upper(hub_customer_hkey), customer_bk",
        "upper(hub_customer_hkey)",
    ),
    (
        "hub_customer_hkey is null, customer_bk",
        "hub_customer_hkey is null",
    ),
    (
        "cast(hub_customer_hkey as char), customer_bk",
        "cast(hub_customer_hkey as char)",
    ),
    (
        "customer_bk, hub_customer_hkey || 'x'",
        "hub_customer_hkey || 'x'",
    ),
    (
        "customer_bk, hub_customer_hkey || hub_customer_hkey",
        "hub_customer_hkey || hub_customer_hkey",
    ),
    (
        "customer_bk, upper(hub_customer_hkey)",
        "upper(hub_customer_hkey)",
    ),
];

#[test]
fn an_item_with_no_as_that_reads_the_column_keeps_the_name_its_text_gave_it() {
    for (items, name) in UNNAMED_ITEMS {
        let sql = format!("select {items} from {{{{ ref('hub_customer') }}}}\n");
        let vault =
            Vault::rename_vault().with_files(&[("models/star/unnamed.sql", &sql)]);
        let changes = hand_over(rename_column(&vault, "hub_customer", OLD, NEW));
        let keeps: Vec<&str> = changes
            .edits
            .iter()
            .filter(|edit| edit.file == Path::new("models/star/unnamed.sql"))
            .filter(|edit| edit.reason.as_deref() == Some("unnamed keeps its column"))
            .map(|edit| edit.text.as_str())
            .collect();
        assert_eq!(keeps, [format!(" as `{name}`")], "{items}");
        check_same_after(&vault, &changes).unwrap();
        // Its column is not one that gets the new name.
        assert!(
            changes
                .renamed_columns
                .iter()
                .all(|renamed| !renamed.shown.starts_with("unnamed.")),
            "{items}"
        );
        let after = apply_change(&vault, &changes);
        let written = after.text("models/star/unnamed.sql");
        assert!(written.contains(&format!(" as `{name}`")), "{written}");
        assert!(!written.contains("hub_customer_hkey) as"), "{written}");
    }
}

#[test]
fn an_item_that_cannot_be_given_an_as_is_refused_with_its_place() {
    let suffix = "{% macro suffix() -%}'x'{%- endmacro %}\n";
    let sql = "select customer_bk, hub_customer_hkey || {{ suffix() }}\nfrom {{ ref('hub_customer') }}\n";
    let vault = Vault::rename_vault().with_files(&[
        ("macros/suffix.sql", suffix),
        ("models/star/unnamed.sql", sql),
    ]);
    assert_eq!(
        sentence(rename_column(&vault, "hub_customer", OLD, NEW)),
        "The item at models/star/unnamed.sql:1:21 returns a column named by its own text, which the rename changes, and no AS can be added there: write AS on it first."
    );
}

#[test]
fn a_join_using_the_column_where_both_sides_are_renamed_is_written_with_the_new_name() {
    // The hub on both sides, and the model that passes its column on with a `*`.
    for relation in ["hub_customer", "customers_current"] {
        let from = format!("{{{{ ref('{relation}') }}}}");
        let sql = format!(
            "select a.hub_customer_hkey, a.customer_bk from {from} as a join {from} as b using (hub_customer_hkey)\n"
        );
        let vault = Vault::rename_vault().with_files(&[("models/star/both.sql", &sql)]);
        let changes = hand_over(rename_column(&vault, "hub_customer", OLD, NEW));
        let places: Vec<(u64, u64)> = changes
            .edits
            .iter()
            .filter(|edit| edit.file == Path::new("models/star/both.sql"))
            .map(|edit| (edit.at.line, edit.at.column))
            .collect();
        assert_eq!(places.len(), 2, "{relation}: {places:?}");
        assert!(
            changes
                .by_hand
                .iter()
                .all(|place| place.file != Path::new("models/star/both.sql"))
        );
        check_same_after(&vault, &changes).unwrap();
        let after = apply_change(&vault, &changes);
        assert!(
            after
                .text("models/star/both.sql")
                .ends_with("using (customer_hkey)\n"),
            "{relation}"
        );
    }
}

/// What the engine renders for a model that reads the ephemeral model `eph`: its select
/// is wrapped, and the ephemeral model stands in front of it as a CTE.
fn render_reading_ephemeral(text: &str) -> Vec<s2_project::CompiledRender> {
    let tag = "{{ ref('eph') }}";
    let (before, after) = text.split_once(tag).unwrap();
    let mut written = Written::new();
    written.compiled.push_str(
        "with __dbt__cte__eph as (\n\nselect * from `analytics`.`hub_customer`\n)\n-- EPHEMERAL-SELECT-WRAPPER-START\nselect * from (\n",
    );
    written.literal(before);
    written.call(tag, "__dbt__cte__eph");
    written.literal(after);
    written
        .compiled
        .push_str("-- EPHEMERAL-SELECT-WRAPPER-END\n) as reads_eph");
    let source_map = s2_sourcemap::SourceMap::from_render_spans(
        &written.spans,
        &written.template,
        &written.compiled,
    );
    vec![s2_project::CompiledRender {
        variant: s2_project::RenderVariant::Normal,
        sql: written.compiled,
        compiled_path: None,
        source_map: Some(source_map),
    }]
}

#[test]
fn an_ephemeral_model_is_listed_as_itself_and_its_reader_by_its_own_name() {
    let mut files = super::vault::read_fixture_files("rename_vault");
    for (path, text) in [
        (
            "models/star/eph.sql",
            "select * from {{ ref('hub_customer') }}\n",
        ),
        (
            "models/star/eph.yml",
            "version: 2\n\nmodels:\n  - name: eph\n    config:\n      materialized: ephemeral\n",
        ),
        (
            "models/star/reads_eph.sql",
            "select f.hub_customer_hkey, f.customer_bk from {{ ref('eph') }} f\n",
        ),
    ] {
        files.insert(path.into(), text.to_string());
    }
    let mut overrides = std::collections::BTreeMap::new();
    let render: super::renderer::Override =
        std::rc::Rc::new(|text: &str| render_reading_ephemeral(text));
    overrides.insert(
        "reads_eph".to_string(),
        (render, vec![Read::Model("eph".into())]),
    );
    let vault = Vault::from_files_with(files, overrides);
    let changes = hand_over(rename_column(&vault, "hub_customer", OLD, NEW));
    let listed: Vec<(&str, Option<&str>)> = changes
        .renamed_columns
        .iter()
        .filter(|renamed| {
            renamed.shown.starts_with("eph.") || renamed.shown.starts_with("reads_eph.")
        })
        .map(|renamed| (renamed.shown.as_str(), renamed.why.as_deref()))
        .collect();
    assert_eq!(
        listed,
        [
            ("eph.hub_customer_hkey", Some("reads it with select *")),
            ("reads_eph.hub_customer_hkey", Some("copies it")),
        ]
    );
}

#[test]
fn a_place_upstream_of_where_the_new_name_begins_is_another_column_and_not_one_to_look_at()
 {
    let vault = Vault::rename_vault();
    let changes = hand_over(rename_column(&vault, "customers_current", OLD, NEW));
    // The hub's description and the macro of `customers_with_orders` are not reached.
    assert!(changes.look_at.is_empty(), "{:?}", changes.look_at);
    assert_eq!(changes.other_places.as_ref().unwrap().count, 47);

    // In a project that spells the name in every kind of place: the places that belong to
    // the hub, its tests and analyses, and its macros are left alone; the comment in the
    // model that reads `customers_current` and its YAML entry stay places to look at.
    let vault = hostile_vault();
    let changes = hand_over(rename_column(&vault, "customers_current", OLD, NEW));
    let looks: Vec<String> = changes
        .look_at
        .iter()
        .map(|look| {
            format!(
                "{}:{}:{}",
                look.file.display(),
                look.at.line,
                look.at.column
            )
        })
        .collect();
    assert_eq!(
        looks,
        [
            "models/marts/customer_keys.sql:1:16",
            "models/marts/rel.yml:15:24",
            "models/marts/rel.yml:16:61",
            "models/marts/rel.yml:19:22",
            "models/marts/rel.yml:20:32",
            "models/marts/rel.yml:23:22"
        ]
    );
}
