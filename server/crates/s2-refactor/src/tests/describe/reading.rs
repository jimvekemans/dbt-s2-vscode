//! What a properties file says of the descriptions of a model, read as the text each stands
//! for.

use super::*;

#[test]
fn the_entry_of_a_model_says_where_it_is_and_what_it_describes() {
    let vault = Vault::rename_vault();
    let found = read(&vault, "hub_customer");
    let entry = found.entry.as_ref().unwrap();
    assert_eq!(entry.file, Path::new(HUB));
    assert_eq!(
        &vault.text(HUB)[entry.name.start..entry.name.end],
        "hub_customer"
    );
    assert_eq!(found.writes_to, Path::new(HUB));
    assert!(!found.creates_file);
    assert_eq!(
        found.description.text,
        "One row per customer. hub_customer_hkey is the MD5 of customer_bk."
    );
    assert!(!found.description.read_only);
    assert_eq!(found.not_editable, None);
    let names: Vec<&str> = found
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["hub_customer_hkey", "customer_bk", "dv_load_ts"]);
    assert_eq!(
        found.columns[1].description.text,
        "The customer number of the source system."
    );
    assert_eq!(found.columns[0].tests, ["unique", "not_null"]);
    assert!(found.columns[1].tests.is_empty());
}

#[test]
fn a_model_without_an_entry_has_nothing_and_says_where_one_would_be_written() {
    let vault = Vault::rename_vault();
    let found = read(&vault, "customer_keys");
    assert_eq!(found.entry, None);
    assert_eq!(found.writes_to, Path::new("models/marts/customer_keys.yml"));
    assert!(found.creates_file);
    assert!(found.description.is_empty());
    assert!(found.columns.is_empty() && found.tests.is_empty());
    assert_eq!(found.not_editable, None);
    let one_list = vault.without_files(&["models/marts/marts.yml"]);
    let found = read(&one_list, "customer_keys");
    assert_eq!(
        found.writes_to,
        Path::new("models/marts/customers_current.yml")
    );
    assert!(!found.creates_file);
}
#[test]
fn every_way_of_writing_a_description_is_read_as_the_text_it_stands_for() {
    let table: &[(&str, &str)] = &[
        ("    description: plain text\n", "plain text"),
        ("    description: 'it''s quoted'\n", "it's quoted"),
        (
            "    description: \"tab\\there \\\"quoted\\\" \\\\ \\u00e9\\nnext\"\n",
            "tab\there \"quoted\" \\ é\nnext",
        ),
        ("    description: |\n      one\n      two\n", "one\ntwo\n"),
        (
            "    description: |-\n      one\n\n      two\n",
            "one\n\ntwo",
        ),
        ("    description: >\n      one\n      two\n", "one two\n"),
        ("    description: >-\n      one\n      two\n", "one two"),
        ("    description: one\n      two\n", "one two"),
        ("    description:\n      below\n", "below"),
        ("    description: ''\n", ""),
        ("    description:\n", ""),
        ("    meta:\n      description: not the entry's\n", ""),
    ];
    for (lines, expected) in table {
        let yaml = entry_with(lines, "        description: column\n");
        let vault = described(&yaml);
        let found = read(&vault, "described");
        assert_eq!(found.description.text, *expected, "{lines:?}");
        assert!(!found.description.read_only, "{lines:?}");
        let (model, _) = oracle_of(&yaml, "described");
        assert_eq!(
            model.unwrap_or_default(),
            *expected,
            "the oracle on {lines:?}"
        );
        assert_eq!(found.columns[0].description.text, "column", "{lines:?}");
    }
}

#[test]
fn a_column_without_a_description_key_has_an_empty_one_that_is_not_read_only() {
    let yaml = entry_with("", "");
    let found = read(&described(&yaml), "described");
    assert!(found.description.is_empty());
    assert_eq!(found.columns[0].description.text, "");
    assert!(found.columns[0].description.is_empty());
}

#[test]
fn a_description_with_jinja_is_read_only_and_shows_what_dbt_rendered() {
    let yaml = entry_with(
        "    description: \"{{ doc('whole') }}\"\n",
        "        description: '{{ doc(\"key\") }}'\n",
    );
    let mut vault = described(&yaml);
    let node = vault
        .project
        .snapshot
        .nodes
        .get_mut(&model_id("described"))
        .unwrap();
    node.declared_columns[0].description = "The key of the model.".to_string();
    let found = read(&vault, "described");
    // The snapshot keeps no description of a model: its own text is shown as written.
    assert_eq!(found.description.text, "{{ doc('whole') }}");
    assert!(found.description.read_only);
    assert_eq!(found.columns[0].description.text, "The key of the model.");
    assert!(found.columns[0].description.read_only);
    let block = entry_with("    description: |\n      {% docs x %}\n", "");
    let found = read(&described(&block), "described");
    assert!(found.description.read_only);
}

#[test]
fn a_description_that_is_no_text_is_read_only_as_written() {
    let yaml = entry_with("    description: [a, b]\n", "");
    let found = read(&described(&yaml), "described");
    assert!(found.description.read_only);
    assert_eq!(found.description.text, "[a, b]");
}

#[test]
fn tests_are_named_in_both_spellings_and_a_mapping_by_its_key() {
    let yaml = "version: 2\n\nmodels:\n  - name: described\n    tests:\n      - dbt_utils.unique_combination_of_columns:\n          combination_of_columns: [a, b]\n      - 'row_count'\n    data_tests: [custom_check, {accepted_values: {values: [x]}}]\n    columns:\n      - name: a\n        tests:\n          - unique\n          - relationships:\n              to: ref('hub_customer')\n              field: a\n          - not_null  # always\n      - name: b\n        data_tests:\n        - not_null\n        - accepted_values:\n            values: [1, 2]\n      - name: c\n";
    let found = read(&described(yaml), "described");
    assert_eq!(
        found.tests,
        [
            "dbt_utils.unique_combination_of_columns",
            "row_count",
            "custom_check",
            "accepted_values"
        ]
    );
    assert_eq!(
        found.columns[0].tests,
        ["unique", "relationships", "not_null"]
    );
    assert_eq!(found.columns[1].tests, ["not_null", "accepted_values"]);
    assert!(found.columns[2].tests.is_empty());
}

#[test]
fn what_a_block_scalar_holds_never_looks_like_the_structure_of_the_file() {
    let yaml = "version: 2\n\nmodels:\n  - name: described\n    description: |\n      *emphasis* first\n      - name: not_a_column\n      columns:\n      &amp; last\n    columns:\n      - name: a\n        description: |-\n          tests:\n          - not_a_test\n      - name: b\n      - name: c\n";
    let vault = described(yaml);
    let found = read(&vault, "described");
    assert_eq!(found.not_editable, None);
    let names: Vec<&str> = found
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["a", "b", "c"]);
    assert_eq!(found.columns[0].description.text, "tests:\n- not_a_test");
    assert!(found.columns[0].tests.is_empty());
}

#[test]
fn the_entry_is_found_by_the_text_on_screen_not_the_saved_file() {
    let vault = Vault::rename_vault();
    let on_screen = vault
        .text(HUB)
        .replace("One row per customer.", "On screen.");
    let found = read_after(&vault, "hub_customer", HUB, &on_screen);
    assert!(found.description.text.starts_with("On screen."));
}

#[test]
fn a_model_that_is_no_model_of_the_project_is_refused() {
    let vault = Vault::rename_vault();
    let source = crate::tests::vault::PROJECT.to_string();
    for node in [
        format!("source.{source}.raw.hub_customer"),
        format!("model.{source}.nowhere"),
    ] {
        let refusal =
            read_descriptions(&vault.world(), &s2_project::NodeId(node.clone()))
                .unwrap_err();
        assert_eq!(
            refusal,
            DescribeRefusal::NotAModel { node: node.clone() },
            "{node}"
        );
    }
}
