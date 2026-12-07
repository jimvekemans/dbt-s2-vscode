//! `chunk-no-key`, `chunk-output`, `key-column` and `table-keys`.

use s2_project::{IndexSetting, Storage, TableKind, Uniqueness};

use super::*;
use crate::messages;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn incremental(name: &str, sql: &str) -> ProjectNode {
    let mut node = model(name, Materialization::Incremental, sql);
    node.config.chunks = Some(4);
    node
}

fn table(name: &str, sql: &str) -> ProjectNode {
    model(name, Materialization::Table, sql)
}

#[test]
fn chunks_without_filters_or_key_is_an_error() {
    let mut node = incremental("facts", "select k, m from raw.a");
    node.config.unique_key = strings(&["k", "m"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), ["chunk-no-key setting chunks"]);
    assert_eq!(
        messages(&linted.report),
        [messages::chunk_no_key("facts", 4)]
    );
    assert_eq!(linted.report.findings[0].severity, Severity::Error);
}

#[test]
fn chunks_split_on_a_single_unique_key_warn() {
    let mut node =
        incremental("amounts", "select k, sum(v) as v from raw.a group by k");
    node.config.unique_key = strings(&["k"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), ["chunk-output setting chunks"]);
    assert_eq!(
        messages(&linted.report),
        [messages::chunk_output("amounts", 4, "k")]
    );
    let mut microbatch = incremental("batched", "select k from raw.a");
    microbatch.config.unique_key = strings(&["k"]);
    microbatch.config.incremental_strategy = Some("microbatch".to_string());
    assert!(lint_with_raw(vec![microbatch]).report.findings.is_empty());
}

#[test]
fn chunk_output_by_silences_the_warning() {
    let mut node =
        incremental("amounts", "select k, sum(v) as v from raw.a group by k");
    node.config.unique_key = strings(&["k"]);
    node.config.chunk_output_by = Some("k".to_string());
    assert!(lint_with_raw(vec![node]).report.findings.is_empty());
}

#[test]
fn key_naming_a_missing_column_is_reported_with_the_nearest_name() {
    let mut node = table(
        "dim",
        "select k as hub_customer_hkey, m as customer_bk from raw.a",
    );
    node.config.shard_key = strings(&["customer_hkey"]);
    node.config.sort_key = strings(&["customer_bk", "zzz"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        rendered(&linted.report),
        [
            "key-column setting shard_key customer_hkey",
            "key-column setting sort_key zzz"
        ]
    );
    let first = messages::key_column_table("shard_key", "customer_hkey", "dim")
        + &messages::did_you_mean(Some("hub_customer_hkey"));
    let second = messages::key_column_table("sort_key", "zzz", "dim");
    assert_eq!(messages(&linted.report), [first, second]);
    let mut typo = table("t", "select k, m as amount from raw.a");
    typo.config.primary_key = strings(&["amonut"]);
    assert!(
        lint_with_raw(vec![typo]).report.findings[0]
            .message
            .ends_with(" Did you mean `amount`?")
    );
}

#[test]
fn key_names_are_compared_without_case() {
    let mut node = table("t", "select k as Id, m from raw.a");
    node.config.shard_key = strings(&["ID"]);
    node.config.sort_key = strings(&["`m`"]);
    node.config.primary_key = strings(&["\"id\""]);
    node.config.indexes = vec![IndexSetting {
        columns: strings(&["M", "lower(m)"]),
        unique: Uniqueness::NotUnique,
    }];
    assert_eq!(
        rendered(&lint_with_raw(vec![node]).report),
        Vec::<String>::new()
    );
}

#[test]
fn keys_of_views_are_not_checked() {
    let mut node = model("v", Materialization::View, "select k from raw.a");
    node.config.shard_key = strings(&["missing"]);
    assert_eq!(
        rendered(&lint_with_raw(vec![node]).report),
        Vec::<String>::new()
    );
}

#[test]
fn keys_are_not_checked_when_columns_are_unknown() {
    let mut node = table("t", "select * from raw.open_source");
    node.config.shard_key = strings(&["missing"]);
    let mut nodes = raw_tables();
    nodes.push(source("open_source", &[]));
    nodes.push(node);
    let found = rendered(&lint(nodes).report);
    assert!(
        !found.iter().any(|line| line.starts_with("key-column")),
        "{found:?}"
    );
}

#[test]
fn unique_key_is_checked_for_incremental_models_only() {
    let mut as_table = table("t", "select k from raw.a");
    as_table.config.unique_key = strings(&["order_id"]);
    assert_eq!(
        rendered(&lint_with_raw(vec![as_table]).report),
        Vec::<String>::new()
    );
    let mut node = model("i", Materialization::Incremental, "select k from raw.a");
    node.config.unique_key = strings(&["order_id"]);
    node.config.chunks = Some(4);
    node.config.chunk_output_by = Some("order_id".to_string());
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        rendered(&linted.report),
        [
            "key-column setting unique_key order_id",
            "key-column setting chunk_output_by order_id"
        ]
    );
    assert_eq!(
        messages(&linted.report),
        [
            messages::key_column_unique_key("order_id", "i"),
            messages::key_column_chunk_output_by("order_id", "i")
        ]
    );
}

#[test]
fn primary_key_must_contain_the_shard_key() {
    let mut node = table(
        "dim_order",
        "select k as hub_order_hkey, v as order_ts from raw.a",
    );
    node.config.primary_key = strings(&["hub_order_hkey"]);
    node.config.shard_key = strings(&["order_ts"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), ["table-keys setting primary_key"]);
    assert_eq!(
        messages(&linted.report),
        [messages::table_keys_shard_key(
            "primary_key",
            "hub_order_hkey",
            "order_ts"
        )]
    );
    let mut fine = table("t", "select k, m from raw.a");
    fine.config.primary_key = strings(&["K", "m"]);
    fine.config.shard_key = strings(&["k"]);
    assert_eq!(
        rendered(&lint_with_raw(vec![fine]).report),
        Vec::<String>::new()
    );
}

#[test]
fn shard_key_taken_from_unique_table_key() {
    let mut node = table("t", "select k as order_id, m as customer_id from raw.a");
    node.config.primary_key = strings(&["order_id"]);
    node.config.unique_table_key = strings(&["customer_id"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), ["table-keys setting primary_key"]);
    assert_eq!(
        messages(&linted.report),
        [messages::table_keys_unique_table_key(
            "primary_key",
            "order_id",
            "customer_id"
        )]
    );
}

#[test]
fn two_unique_keys_on_a_columnstore_table() {
    let mut node = table("t", "select k, m, v from raw.a");
    node.config.shard_key = strings(&["k"]);
    node.config.primary_key = strings(&["k"]);
    node.config.unique_table_key = strings(&["k", "m"]);
    let linted = lint_with_raw(vec![node.clone()]);
    assert_eq!(rendered(&linted.report), ["table-keys setting primary_key"]);
    assert_eq!(
        messages(&linted.report),
        [messages::table_keys_two_unique_keys()]
    );
    node.config.storage = Storage::Rowstore;
    assert_eq!(
        rendered(&lint_with_raw(vec![node]).report),
        Vec::<String>::new()
    );
}

#[test]
fn reference_table_with_a_shard_key() {
    let mut node = table("ref_segment", "select k as segment from raw.a");
    node.config.table_kind = TableKind::Reference;
    node.config.shard_key = strings(&["segment"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), ["table-keys setting shard_key"]);
    assert_eq!(
        messages(&linted.report),
        [messages::table_keys_reference("ref_segment")]
    );
}

#[test]
fn unique_index_on_a_columnstore_table() {
    let mut node = table("dim_order", "select k, m from raw.a");
    node.config.indexes = vec![IndexSetting {
        columns: strings(&["k"]),
        unique: Uniqueness::Unique,
    }];
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), ["table-keys setting indexes"]);
    assert_eq!(
        messages(&linted.report),
        [messages::table_keys_unique_index("dim_order")]
    );
}

#[test]
fn fulltext_key_on_a_rowstore_table() {
    let mut node = table("dim_order", "select k, m from raw.a");
    node.config.fulltext_key = strings(&["m"]);
    node.config.storage = Storage::Rowstore;
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        rendered(&linted.report),
        ["table-keys setting fulltext_key"]
    );
    assert_eq!(
        messages(&linted.report),
        [messages::table_keys_fulltext("dim_order")]
    );
}

/// What the engine leaves of a setting that something reading the environment set.
fn not_kept(node: &mut ProjectNode, key: &str) {
    node.config.drop_setting(key, None);
}

#[test]
fn a_chunked_model_whose_unique_key_the_environment_set_gets_no_chunk_no_key() {
    let mut node = incremental("facts", "select k, m from raw.a");
    let linted = lint_with_raw(vec![node.clone()]);
    assert_eq!(rendered(&linted.report), ["chunk-no-key setting chunks"]);
    not_kept(&mut node, "unique_key");
    assert!(lint_with_raw(vec![node]).report.findings.is_empty());
}

#[test]
fn a_table_whose_shard_key_the_environment_set_gets_no_finding_that_needs_the_key() {
    let mut node = table("t", "select k as order_id, m as customer_id from raw.a");
    node.config.primary_key = strings(&["order_id"]);
    node.config.unique_table_key = strings(&["customer_id"]);
    let linted = lint_with_raw(vec![node.clone()]);
    assert_eq!(rendered(&linted.report), ["table-keys setting primary_key"]);
    not_kept(&mut node, "shard_key");
    assert!(lint_with_raw(vec![node]).report.findings.is_empty());
}

#[test]
fn a_table_whose_sort_key_the_environment_set_still_gets_the_finding_that_does_not_need_it()
 {
    let mut node = table("t", "select k as order_id, m as customer_id from raw.a");
    node.config.shard_key = strings(&["order_id"]);
    node.config.primary_key = strings(&["customer_id"]);
    let linted = lint_with_raw(vec![node.clone()]);
    assert_eq!(rendered(&linted.report), ["table-keys setting primary_key"]);
    for key in [
        "sort_key",
        "storage_type",
        "fulltext_key",
        "unique_table_key",
    ] {
        let mut other = node.clone();
        not_kept(&mut other, key);
        assert_eq!(
            rendered(&lint_with_raw(vec![other]).report),
            ["table-keys setting primary_key"],
            "{key}"
        );
    }
    for key in ["shard_key", "primary_key", "reference"] {
        let mut other = node.clone();
        not_kept(&mut other, key);
        assert!(
            lint_with_raw(vec![other]).report.findings.is_empty(),
            "{key}"
        );
    }
}

#[test]
fn a_table_whose_storage_the_environment_set_gets_no_finding_that_needs_it() {
    let mut node = table("t", "select k as a, m as b, v as c from raw.a");
    node.config.primary_key = strings(&["a", "b"]);
    node.config.unique_table_key = strings(&["a"]);
    let linted = lint_with_raw(vec![node.clone()]);
    assert_eq!(
        messages(&linted.report),
        [messages::table_keys_two_unique_keys()]
    );
    let mut sorted = node.clone();
    not_kept(&mut sorted, "sort_key");
    assert_eq!(
        rendered(&lint_with_raw(vec![sorted]).report),
        ["table-keys setting primary_key"]
    );
    not_kept(&mut node, "storage_type");
    let found = lint_with_raw(vec![node]);
    assert!(
        found.report.findings.is_empty(),
        "{:?}",
        rendered(&found.report)
    );
}

#[test]
fn indexes_the_environment_set_are_in_no_message() {
    let mut node = table("t", "select k as order_id, m as customer_id from raw.a");
    node.config.shard_key = strings(&["order_id"]);
    node.config.indexes = vec![IndexSetting {
        columns: strings(&["tok_from_the_environment"]),
        unique: Uniqueness::Unique,
    }];
    let linted = lint_with_raw(vec![node.clone()]);
    assert!(
        messages(&linted.report)
            .iter()
            .any(|message| message.contains("tok_from_the_environment")),
        "a finding names the column"
    );
    assert!(!linted.report.findings.is_empty());
    not_kept(&mut node, "indexes");
    assert!(lint_with_raw(vec![node]).report.findings.is_empty());
}
