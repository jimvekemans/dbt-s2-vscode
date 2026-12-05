//! Names in `allow` that are no rule, and model entries in YAML flow style.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use s2_project::Materialization;

use super::*;
use crate::locate_yaml_column;

fn locator_over<'s>(
    snapshot: &'s ProjectSnapshot,
    files: &[(&str, &str)],
) -> Locator<'s> {
    let files: HashMap<PathBuf, String> = files
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.to_string()))
        .collect();
    Locator::new(
        snapshot,
        Box::new(move |path: &Path| files.get(path).cloned()),
    )
}

fn place_of(file: &FilePlace) -> String {
    format!(
        "{}:{}:{}-{}:{}",
        file.file.display(),
        file.start.line,
        file.start.column,
        file.end.line,
        file.end.column
    )
}

#[test]
fn an_unknown_rule_name_in_allow_is_reported_with_the_near_name() {
    let mut in_yaml = model("m", Materialization::Table, "select 1 as a");
    in_yaml.config.allowed_rules = vec![
        "shard-kee".to_string(),
        "chunk-group".to_string(),
        "foo".to_string(),
    ];
    let mut in_config = model("c", Materialization::Table, "select 1 as a");
    in_config.config.allowed_rules =
        vec!["Chunk-Join".to_string(), "chunk-grop".to_string()];
    let snapshot = snapshot(vec![in_yaml, in_config]);
    let unknown = check_allowed_rule_names(&snapshot, &LintOptions::default());
    let mut messages: Vec<(&str, &str)> = unknown
        .iter()
        .map(|entry| (entry.node.0.as_str(), entry.message.as_str()))
        .collect();
    messages.sort();
    assert_eq!(
        messages,
        [
            (
                "model.p.c",
                "`chunk-grop` is not a lint rule, so it allows nothing. Did you mean `chunk-group`?"
            ),
            (
                "model.p.m",
                "`foo` is not a lint rule, so it allows nothing. See \"dbt S2: Explain Lint Rule\" for the names."
            ),
            (
                "model.p.m",
                "`shard-kee` is not a lint rule, so it allows nothing. Did you mean `shard-key`?"
            ),
        ]
    );
    let yaml = "version: 2\nmodels:\n  - name: m\n    config:\n      meta:\n        dbt_s2:\n          allow: [shard-kee, chunk-group, foo]\n";
    let template = "{{ config(materialized='table', meta={'dbt_s2': {'allow': ['Chunk-Join', 'chunk-grop']}}) }}\nselect 1 as a";
    let locator = locator_over(
        &snapshot,
        &[("models/schema.yml", yaml), ("models/c.sql", template)],
    );
    let places: Vec<String> = unknown
        .iter()
        .map(|entry| {
            let node = &snapshot.nodes[&entry.node];
            let found = locator.locate(node, &entry.at);
            assert_eq!(found.written, Written::WithTheModel);
            place_of(&found)
        })
        .collect();
    assert!(
        places.contains(&"models/schema.yml:7:19-7:28".to_string()),
        "{places:?}"
    );
    assert!(
        places.contains(&"models/schema.yml:7:43-7:46".to_string()),
        "{places:?}"
    );
    assert!(
        places.contains(&"models/c.sql:1:75-1:85".to_string()),
        "{places:?}"
    );
    let only_c = LintOptions {
        models: Some([NodeId("model.p.c".to_string())].into_iter().collect()),
        ..LintOptions::default()
    };
    assert_eq!(check_allowed_rule_names(&snapshot, &only_c).len(), 1);
}

const FLOW: &str = "version: 2

models:
  - {name: dim_customer, config: {materialized: table, shard_key: customer_hkey},
     columns: [{name: hub_customer_hkey}, {name: customer_email}]}
  - name: dim_order
    config: {primary_key: [hub_order_hkey]}
";

fn at(text: &str, span: Option<s2_sql::TextSpan>) -> Option<(usize, &str)> {
    let span = span?;
    let line = text[..span.start].matches('\n').count() + 1;
    Some((line, &text[span.start..span.end]))
}

#[test]
fn a_flow_style_entry_is_found() {
    let setting =
        locate_yaml_setting(FLOW, "dim_customer", "shard_key", Some("customer_hkey"));
    assert_eq!(at(FLOW, setting), Some((4, "customer_hkey")));
    let key = locate_yaml_setting(FLOW, "dim_customer", "materialized", None);
    assert_eq!(at(FLOW, key), Some((4, "materialized")));
    let column = locate_yaml_column(FLOW, "dim_customer", "customer_email");
    assert_eq!(at(FLOW, column), Some((4, "dim_customer")));
    let inline =
        locate_yaml_setting(FLOW, "dim_order", "primary_key", Some("hub_order_hkey"));
    assert_eq!(at(FLOW, inline), Some((7, "hub_order_hkey")));
    assert_eq!(
        locate_yaml_setting(FLOW, "dim_customer", "sort_key", None),
        None
    );
}

#[test]
fn a_setting_in_the_models_own_entry_is_not_called_foreign() {
    let mut node = model("dim_customer", Materialization::Table, "select 1 as a");
    node.declared_columns = declared(&["hub_customer_hkey", "customer_email"]);
    let snapshot = snapshot(vec![node]);
    let node = &snapshot.nodes[&NodeId("model.p.dim_customer".to_string())];
    let locator = locator_over(&snapshot, &[("models/schema.yml", FLOW)]);
    let shard_key = Place::Setting {
        key: "shard_key".to_string(),
        item: Some("customer_hkey".to_string()),
    };
    let found = locator.locate(node, &shard_key);
    assert_eq!(found.written, Written::WithTheModel);
    assert_eq!(place_of(&found), "models/schema.yml:4:67-4:80");
    let column = Place::DeclaredColumn {
        name: "customer_email".to_string(),
    };
    assert_eq!(
        place_of(&locator.locate(node, &column)),
        "models/schema.yml:4:12-4:24"
    );
    let elsewhere = Place::Setting {
        key: "sort_key".to_string(),
        item: None,
    };
    assert_eq!(locator.locate(node, &elsewhere).written, Written::Elsewhere);
}
