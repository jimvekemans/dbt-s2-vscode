//! The other changes: a `*` written out, the table name before columns, columns in YAML.

use std::path::Path;

use s2_sql::{LineColumn, SqlText};

use super::golden::{apply_change, golden};
use super::vault::Vault;
use crate::{
    ChangeSet, Refusal, describe_change_set, describe_refusal, plan_expand_star,
    plan_qualify, verify_change_set,
};

const ORDERS: &str = "models/marts/customer_orders.sql";

fn offset_of(vault: &Vault, file: &str, line: u64, column: u64) -> usize {
    SqlText::new(vault.text(file))
        .byte_offset(LineColumn { line, column })
        .unwrap()
}

fn expand(
    vault: &Vault,
    file: &str,
    line: u64,
    column: u64,
) -> Result<ChangeSet, Refusal> {
    let offset = offset_of(vault, file, line, column);
    plan_expand_star(&vault.world(), Path::new(file), offset)
}

/// What a model returns: each column with where it reads from and how.
fn returns(vault: &Vault, model: &str) -> Vec<String> {
    vault
        .lineage(model)
        .variants
        .iter()
        .flat_map(|variant| {
            variant.lineage.outputs.iter().map(|output| {
                let inputs: Vec<String> = output
                    .inputs
                    .iter()
                    .map(|input| {
                        format!(
                            "{}.{}",
                            input.column.relation.table, input.column.column
                        )
                    })
                    .collect();
                format!("{} {:?} {inputs:?}", output.name, output.transform)
            })
        })
        .collect()
}

#[test]
fn expanding_a_star_keeps_lineage_identical() {
    let vault = Vault::rename_vault();
    let changes = expand(&vault, ORDERS, 2, 12).unwrap();
    assert_eq!(changes.title, "Expand `*` to 3 columns");
    let after = apply_change(&vault, &changes);
    let expected = golden("expand `*`", 0);
    let written: Vec<&str> = after.text(ORDERS).lines().skip(1).take(5).collect();
    assert_eq!(written.join("\n"), expected);
    for model in ["customer_orders", "customers_current"] {
        assert_eq!(returns(&vault, model), returns(&after, model), "{model}");
    }
    let verdict = verify_change_set(&vault.world(), &changes);
    assert!(verdict.is_proven(), "{:?}", verdict.differences);
    println!("{}", describe_change_set(&changes));
}

#[test]
fn a_star_over_unknown_columns_is_not_expanded_and_says_why() {
    let vault = Vault::rename_vault();
    let sources = format!(
        "{}      - name: orders_stream\n",
        vault.text("models/sources.yml")
    );
    let stream = "select * from {{ source('raw', 'orders_stream') }}\n";
    let vault = vault.with_files(&[
        ("models/sources.yml", &sources),
        ("models/marts/stream_copy.sql", stream),
    ]);
    let refusal = expand(&vault, "models/marts/stream_copy.sql", 1, 8).unwrap_err();
    assert_eq!(
        describe_refusal(&refusal),
        golden("expand `*`", 1).replace("{relation}", "raw.orders_stream")
    );
}

#[test]
fn adding_the_table_name_keeps_lineage_identical() {
    let vault = Vault::rename_vault();
    let file = "models/marts/customer_countries.sql";
    let offset = offset_of(&vault, file, 1, 8);
    let changes = plan_qualify(&vault.world(), Path::new(file), offset).unwrap();
    assert_eq!(changes.title, "Add the table name to 2 columns");
    let after = apply_change(&vault, &changes);
    assert_eq!(
        after.text(file).lines().next().unwrap(),
        golden("qualify columns", 0)
    );
    assert_eq!(
        returns(&vault, "customer_countries"),
        returns(&after, "customer_countries")
    );
    assert!(verify_change_set(&vault.world(), &changes).is_proven());
}

use super::vault::model_id;
use crate::plan_yaml_columns;

#[test]
fn yaml_columns_are_added_the_way_their_neighbours_are_written() {
    let vault = Vault::rename_vault();
    let changes =
        plan_yaml_columns(&vault.world(), &model_id("customers_current")).unwrap();
    assert_eq!(changes.title, "Add 1 column to customers_current.yml");
    let after = apply_change(&vault, &changes);
    let file = "models/marts/customers_current.yml";
    let lines: Vec<&str> = after.text(file).lines().collect();
    assert_eq!(lines[11..13].join("\n"), golden("columns in YAML", 0));
    assert_eq!(lines.len(), 13);

    let hub_yaml = vault.text("models/raw_vault/hub_customer.yml");
    let cut = hub_yaml.find("      - name: dv_load_ts").unwrap();
    let vault =
        vault.with_files(&[("models/raw_vault/hub_customer.yml", &hub_yaml[..cut])]);
    let changes = plan_yaml_columns(&vault.world(), &model_id("hub_customer")).unwrap();
    let after = apply_change(&vault, &changes);
    let text = after.text("models/raw_vault/hub_customer.yml");
    assert!(text.ends_with(
        "      - name: dv_load_ts\n        description: \"\"\n        data_type: datetime(6)\n"
    ), "{text}");
}

#[test]
fn a_new_yaml_entry_goes_next_to_the_model() {
    let vault = Vault::rename_vault();
    let changes =
        plan_yaml_columns(&vault.world(), &model_id("customer_keys")).unwrap();
    assert_eq!(changes.title, "Describe customer_keys in customer_keys.yml");
    assert_eq!(changes.new_files.len(), 1);
    assert_eq!(
        changes.new_files[0].path,
        Path::new("models/marts/customer_keys.yml")
    );
    assert_eq!(
        changes.new_files[0].text.trim_end(),
        golden("columns in YAML", 1)
    );
}

#[test]
fn or_into_the_one_yaml_file_of_its_folder() {
    let vault = Vault::rename_vault().without_files(&["models/marts/marts.yml"]);
    let changes =
        plan_yaml_columns(&vault.world(), &model_id("customer_keys")).unwrap();
    assert!(changes.new_files.is_empty());
    assert_eq!(
        changes.title,
        "Describe customer_keys in customers_current.yml"
    );
    let after = apply_change(&vault, &changes);
    let text = after.text("models/marts/customers_current.yml");
    assert!(text.ends_with(
        "  - name: customer_keys\n    description: \"\"\n    columns:\n      - name: hub_customer_hkey\n        description: \"\"\n      - name: customer_bk\n        description: \"\"\n"
    ), "{text}");
}

#[test]
fn expanding_a_star_keeps_what_stands_between_select_and_the_star() {
    let columns = "\n    hub_customer_hkey,\n    customer_bk,\n    dv_load_ts\nfrom {{ ref('hub_customer') }}\n";
    for kept in [
        " distinct",
        " all",
        " straight_join",
        " sql_no_cache",
        " distinct straight_join",
        " -- note",
        " /*+ hint */",
        " {# why #}",
    ] {
        let text = format!("select{kept}\n  * from {{{{ ref('hub_customer') }}}}\n");
        let vault = Vault::rename_vault()
            .with_files(&[("models/marts/star_modifiers.sql", &text)]);
        let changes = expand(&vault, "models/marts/star_modifiers.sql", 2, 3)
            .unwrap_or_else(|refusal| panic!("{kept}: {}", describe_refusal(&refusal)));
        let after = apply_change(&vault, &changes);
        assert_eq!(
            after.text("models/marts/star_modifiers.sql"),
            format!("select{kept}{columns}"),
            "{kept}"
        );
    }
}

#[test]
fn a_star_after_a_distinct_on_one_line_is_expanded_in_place() {
    let text = "select distinct * from {{ ref('hub_customer') }} limit 5\n";
    let vault =
        Vault::rename_vault().with_files(&[("models/marts/star_distinct.sql", text)]);
    let changes = expand(&vault, "models/marts/star_distinct.sql", 1, 17).unwrap();
    let after = apply_change(&vault, &changes);
    assert_eq!(
        after.text("models/marts/star_distinct.sql"),
        "select distinct\n    hub_customer_hkey,\n    customer_bk,\n    dv_load_ts\nfrom {{ ref('hub_customer') }} limit 5\n"
    );
}

/// The `name:` of each column of the one entry of `models:`, as a YAML reader has them.
fn read_column_names(yaml: &str) -> Vec<String> {
    let document: dbt_yaml::Value = dbt_yaml::from_str(yaml)
        .unwrap_or_else(|error| panic!("{error}: not YAML:\n{yaml}"));
    let columns = document["models"][0]["columns"]
        .as_sequence()
        .unwrap_or_else(|| panic!("no columns in\n{yaml}"));
    columns
        .iter()
        .map(|column| match &column["name"] {
            dbt_yaml::Value::String(name, ..) => name.clone(),
            other => panic!("a name that reads as {other:?} in\n{yaml}"),
        })
        .collect()
}

const ODD_NAMES: &str = "select hub_customer_hkey as `#id`, customer_bk as `% share`, dv_load_ts as `a: b`, customer_bk as `null`, customer_bk as `1st`, customer_bk as `it's \"x\"`, customer_bk as `yes`, customer_bk as `a #b`, customer_bk as `- x`, customer_bk as `é ü` from {{ ref('hub_customer') }}\n";
const ODD_COLUMNS: [&str; 10] = [
    "#id",
    "% share",
    "a: b",
    "null",
    "1st",
    "it's \"x\"",
    "yes",
    "a #b",
    "- x",
    "é ü",
];

#[test]
fn a_new_yaml_file_reads_back_the_names_it_was_written_from() {
    let vault =
        Vault::rename_vault().with_files(&[("models/marts/odd_names.sql", ODD_NAMES)]);
    let changes = plan_yaml_columns(&vault.world(), &model_id("odd_names")).unwrap();
    let text = &changes.new_files[0].text;
    assert_eq!(read_column_names(text), ODD_COLUMNS, "{text}");
}

#[test]
fn columns_added_to_an_entry_read_back_the_names_they_were_written_from() {
    let yaml = "version: 2\n\nmodels:\n  - name: odd_names\n    columns:\n      - name: plain\n";
    let vault = Vault::rename_vault().with_files(&[
        ("models/marts/odd_names.sql", ODD_NAMES),
        ("models/marts/odd_names.yml", yaml),
    ]);
    let changes = plan_yaml_columns(&vault.world(), &model_id("odd_names")).unwrap();
    let after = apply_change(&vault, &changes);
    let text = after.text("models/marts/odd_names.yml");
    let mut expected = vec!["plain"];
    expected.extend(ODD_COLUMNS);
    assert_eq!(read_column_names(text), expected, "{text}");
}

#[test]
fn a_value_that_yaml_would_not_read_back_as_the_same_string_is_quoted() {
    use crate::yaml_columns::write_scalar;
    for value in [
        "datetime(6)",
        "decimal(18,2)",
        "varchar(20)",
        "bigint unsigned",
        "enum('a','b')",
        "enum('a: b')",
        "varchar(20) # note",
        "null",
        "Null",
        "~",
        "true",
        "yes",
        "No",
        "on",
        "0x1f",
        "1e3",
        "12",
        "2020-01-01",
        "12:30",
        ".inf",
        "- a",
        "? a",
        "a:",
        "a ",
        " a",
        "",
        "@a",
        "`a`",
        "{a}",
        "[a]",
        "*a",
        "&a",
        "!a",
        "|a",
        ">a",
        "%a",
        "tab\there",
        "new\nline",
        "back\\slash",
        "q\"uote",
        "bell\u{7}",
        "line\u{2028}break",
        "日本",
    ] {
        let written = write_scalar(value);
        let yaml = format!("key: {written}\n");
        let read: dbt_yaml::Value = dbt_yaml::from_str(&yaml)
            .unwrap_or_else(|error| panic!("{value:?} as {written}: {error}"));
        assert_eq!(read["key"].as_str(), Some(value), "{value:?} as {written}");
    }
    assert_eq!(write_scalar("datetime(6)"), "datetime(6)");
    assert_eq!(write_scalar("decimal(18,2)"), "decimal(18,2)");
    assert_eq!(write_scalar("hub_customer_hkey"), "hub_customer_hkey");
}

#[test]
fn words_are_found_at_the_offsets_of_the_text_whatever_lowercasing_does_to_it() {
    use crate::names::find_words;
    fn found<'t>(text: &'t str, word: &str) -> Vec<&'t str> {
        find_words(text, word)
            .into_iter()
            .map(|at| &text[at..at + word.len()])
            .collect()
    }
    // U+0130 grows by a byte when lowercased, U+212A shrinks by two.
    assert_eq!(find_words("select \u{130} as old", "old"), [13]);
    assert_eq!(find_words("select \u{212a} as old", "old"), [14]);
    assert_eq!(find_words("\u{130}\u{130} x \u{212a}", "x"), [5]);
    assert_eq!(find_words("\u{130}\u{130} \u{212a} x X", "x"), [9, 11]);
    assert_eq!(found("Old OLD old_x xold", "old"), ["Old", "OLD"]);
    assert_eq!(found("`Ölçü` ölçü", "ölçü"), ["Ölçü", "ölçü"]);
    // A match that is not made of whole characters is none.
    assert!(find_words("\u{212a}", "k").is_empty());
    assert!(find_words("\u{130}", "i").is_empty());
    assert!(find_words("old", "").is_empty());
}

#[test]
fn the_model_entry_at_a_place_of_a_properties_file() {
    let vault = Vault::rename_vault();
    let text = vault.text("models/marts/marts.yml");
    let at = |marker: &str| text.find(marker).unwrap();
    let found = |offset| crate::find_model_entry_at(text, offset);
    assert_eq!(found(at("chunks: 4")), Some("customer_orders".to_string()));
    assert_eq!(found(at("all_keys")), Some("all_keys".to_string()));
    assert_eq!(found(at("version")), None);
}

#[test]
fn a_star_over_columns_named_like_reserved_words_writes_them_quoted() {
    let ord = "select hub_customer_hkey as `order`, customer_bk as `key`, dv_load_ts \
               from {{ ref('hub_customer') }}\n";
    let vault = Vault::rename_vault().with_files(&[
        ("models/marts/ord.sql", ord),
        (
            "models/marts/ord_copy.sql",
            "select * from {{ ref('ord') }}\n",
        ),
    ]);
    let changes = expand(&vault, "models/marts/ord_copy.sql", 1, 8).unwrap();
    let after = apply_change(&vault, &changes);
    assert_eq!(
        after.text("models/marts/ord_copy.sql"),
        "select\n    `order`,\n    `key`,\n    dv_load_ts\nfrom {{ ref('ord') }}\n"
    );
}

#[test]
fn a_model_named_like_the_project_is_renamed_in_the_model_argument_of_ref_only() {
    let vault = Vault::rename_vault().with_files(&[
        ("models/marts/rename_vault.sql", "select 1 as one\n"),
        (
            "analyses/orders.sql",
            "select * from {{ ref('rename_vault', 'sat_order') }}\n\
             union all select * from {{ ref('rename_vault', 'rename_vault') }}\n",
        ),
    ]);
    let thing = crate::Thing::Model(model_id("rename_vault"));
    let changes = crate::plan_rename(&vault.world(), &thing, "rv").unwrap();
    let edits: Vec<(String, u64, u64)> = changes
        .edits
        .iter()
        .map(|edit| {
            (
                edit.file.display().to_string(),
                edit.at.line,
                edit.at.column,
            )
        })
        .collect();
    assert_eq!(edits, [("analyses/orders.sql".to_string(), 2, 49)]);
}

#[test]
fn columns_written_as_an_empty_list_get_the_list_and_no_second_key() {
    let yaml = "version: 2\n\nmodels:\n  - name: customer_keys\n    columns: []\n";
    let vault = Vault::rename_vault().with_files(&[("models/marts/keys.yml", yaml)]);
    let changes =
        plan_yaml_columns(&vault.world(), &model_id("customer_keys")).unwrap();
    let after = apply_change(&vault, &changes);
    assert_eq!(
        after.text("models/marts/keys.yml"),
        "version: 2\n\nmodels:\n  - name: customer_keys\n    columns:\n      \
         - name: hub_customer_hkey\n      - name: customer_bk\n"
    );

    let yaml = "version: 2\n\nmodels:\n  - name: customer_keys\n    columns: [{name: \
                customer_bk}]\n";
    let vault = Vault::rename_vault().with_files(&[("models/marts/keys.yml", yaml)]);
    let refusal =
        plan_yaml_columns(&vault.world(), &model_id("customer_keys")).unwrap_err();
    assert_eq!(
        describe_refusal(&refusal),
        "keys.yml lists the columns of customer_keys in brackets: add them there by \
         hand."
    );
}

#[test]
fn a_star_over_a_source_declared_in_yaml_is_refused_with_why() {
    let file = "models/marts/countries_copy.sql";
    let vault = Vault::rename_vault()
        .with_files(&[(file, "select * from {{ source('raw', 'countries') }}\n")]);
    let refusal = expand(&vault, file, 1, 8).unwrap_err();
    assert_eq!(
        describe_refusal(&refusal),
        "raw.countries declares its columns in YAML, and that order need not be the \
         table's: the list could be in the wrong order."
    );
}

#[test]
fn the_table_names_are_added_where_a_name_is_ambiguous() {
    let file = "models/marts/customer_countries.sql";
    let model = "select hub_customer_hkey, customer_name\nfrom {{ ref('hub_customer') }} \
                 as h\njoin {{ ref('sat_customer') }} as s on s.hub_customer_hkey = \
                 h.hub_customer_hkey\n";
    let vault = Vault::rename_vault().with_files(&[(file, model)]);
    let offset = offset_of(&vault, file, 1, 8);
    let changes = plan_qualify(&vault.world(), Path::new(file), offset).unwrap();
    let after = apply_change(&vault, &changes);
    assert!(
        after
            .text(file)
            .starts_with("select hub_customer_hkey, s.customer_name\n"),
        "{}",
        after.text(file)
    );
    // A change that is not a rename does not speak of one.
    let broken = "select nothing_here\nfrom {{ ref('hub_customer') }}\n";
    let vault = Vault::rename_vault().with_files(&[(file, broken)]);
    let offset = offset_of(&vault, file, 1, 8);
    let refusal = plan_qualify(&vault.world(), Path::new(file), offset).unwrap_err();
    assert_eq!(
        describe_refusal(&refusal),
        "models/marts/customer_countries.sql has an error on line 1. Fix it first: a \
         change is only proven on models that are read without one."
    );
}
