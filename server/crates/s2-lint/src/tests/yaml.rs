//! Finding a setting or a column where it is written.

use crate::{locate_config_call_setting, locate_yaml_column, locate_yaml_setting};

const MARTS: &str = "version: 2

models:
  - name: dim_customer_v2
    config:
      shard_key: other
  - name: dim_customer
    config:
      materialized: table
      shard_key: customer_hkey
      sort_key: [customer_bk, 'loaded_at']
      unique_key:
        - id
        - day   # the day too
    columns:
      - name: hub_customer_hkey
      - name: \"customer_email\"
        description: shard_key
  - name: dim_order
    config:
      primary_key: [hub_order_hkey]
";

/// `line:column`, 1-based, of where a span starts, and its text.
fn at(text: &str, span: Option<s2_sql::TextSpan>) -> Option<(String, &str)> {
    let span = span?;
    let before = &text[..span.start];
    let line = before.matches('\n').count() + 1;
    let column = before.len() - before.rfind('\n').map_or(0, |newline| newline + 1) + 1;
    Some((format!("{line}:{column}"), &text[span.start..span.end]))
}

#[test]
fn setting_is_found_under_its_model() {
    let found = locate_yaml_setting(MARTS, "dim_customer", "shard_key", None);
    assert_eq!(at(MARTS, found), Some(("10:7".to_string(), "shard_key")));
    let item =
        locate_yaml_setting(MARTS, "dim_customer", "shard_key", Some("customer_hkey"));
    assert_eq!(
        at(MARTS, item),
        Some(("10:18".to_string(), "customer_hkey"))
    );
    let block = locate_yaml_setting(MARTS, "dim_customer", "unique_key", Some("day"));
    assert_eq!(at(MARTS, block), Some(("14:11".to_string(), "day")));
}

#[test]
fn setting_in_a_flow_list_points_at_the_item() {
    let item =
        locate_yaml_setting(MARTS, "dim_customer", "sort_key", Some("loaded_at"));
    assert_eq!(at(MARTS, item), Some(("11:32".to_string(), "loaded_at")));
    let missing_item =
        locate_yaml_setting(MARTS, "dim_customer", "sort_key", Some("x"));
    assert_eq!(
        at(MARTS, missing_item),
        Some(("11:7".to_string(), "sort_key"))
    );
}

#[test]
fn column_entry_is_found_under_its_model() {
    let found = locate_yaml_column(MARTS, "dim_customer", "customer_email");
    assert_eq!(
        at(MARTS, found),
        Some(("17:16".to_string(), "customer_email"))
    );
    let by_case = locate_yaml_column(MARTS, "dim_customer", "HUB_customer_hkey");
    assert_eq!(
        at(MARTS, by_case),
        Some(("16:15".to_string(), "hub_customer_hkey"))
    );
}

#[test]
fn setting_not_in_the_file_is_not_found() {
    assert_eq!(
        locate_yaml_setting(MARTS, "dim_customer", "chunks", None),
        None
    );
    assert_eq!(
        locate_yaml_setting(MARTS, "no_such_model", "shard_key", None),
        None
    );
    assert_eq!(
        locate_yaml_column(MARTS, "dim_order", "customer_email"),
        None
    );
}

#[test]
fn model_names_that_start_alike_are_told_apart() {
    let found =
        locate_yaml_setting(MARTS, "dim_customer_v2", "shard_key", Some("other"));
    assert_eq!(at(MARTS, found), Some(("6:18".to_string(), "other")));
    let found = locate_yaml_setting(MARTS, "dim_order", "primary_key", None);
    assert_eq!(at(MARTS, found), Some(("21:7".to_string(), "primary_key")));
}

#[test]
fn setting_inside_a_config_call_is_found() {
    let template = "{{\n  config(\n    materialized='table',\n    shard_key=['a', \"b\"],\n    \
                    chunks = 4,\n  )\n}}\nselect a, b from {{ ref('x') }}\n";
    let key = locate_config_call_setting(template, "shard_key", None);
    assert_eq!(at(template, key), Some(("4:5".to_string(), "shard_key")));
    let item = locate_config_call_setting(template, "shard_key", Some("b"));
    assert_eq!(at(template, item), Some(("4:22".to_string(), "b")));
    let spaced = locate_config_call_setting(template, "chunks", None);
    assert_eq!(at(template, spaced), Some(("5:5".to_string(), "chunks")));
    assert_eq!(locate_config_call_setting(template, "sort_key", None), None);
    assert_eq!(locate_config_call_setting("select 1", "chunks", None), None);
}
