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
