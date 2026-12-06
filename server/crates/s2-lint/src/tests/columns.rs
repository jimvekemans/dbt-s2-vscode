//! `yaml-column`, `contract-column` and `select-star`.

use s2_project::Contract;

use super::*;
use crate::messages;

#[test]
fn stale_yaml_column_is_reported_with_its_reason() {
    let mut node = model(
        "dim",
        Materialization::Table,
        "select a.k from raw.a a where a.m > 0",
    );
    node.declared_columns = declared(&["k", "email", "m"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        rendered(&linted.report),
        ["yaml-column column email", "yaml-column column m"]
    );
    assert_eq!(
        messages(&linted.report),
        [
            messages::yaml_column_not_in_sql("dim", "email"),
            messages::yaml_column_dropped("dim", "m")
        ]
    );
}

#[test]
fn column_behind_an_open_star_is_not_reported() {
    let mut node = model(
        "dim",
        Materialization::View,
        "select * from raw.open_source",
    );
    node.declared_columns = declared(&["anything"]);
    let mut nodes = raw_tables();
    nodes.push(source("open_source", &[]));
    nodes.push(node);
    let found = rendered(&lint(nodes).report);
    assert!(
        !found.iter().any(|line| line.starts_with("yaml-column")),
        "{found:?}"
    );
}

#[test]
fn contract_reports_both_directions_as_errors() {
    let mut node = model(
        "fct",
        Materialization::Table,
        "select k, v as amount, m as order_ts from raw.a",
    );
    node.declared_columns = declared(&["k", "amount", "gone"]);
    node.config.contract = Contract::Enforced;
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        rendered(&linted.report),
        ["contract-column 1:24", "contract-column column gone"]
    );
    assert_eq!(
        messages(&linted.report),
        [
            messages::contract_column_in_sql("fct", "order_ts"),
            messages::contract_column_in_yaml("fct", "gone")
        ]
    );
    assert!(
        linted
            .report
            .findings
            .iter()
            .all(|finding| finding.severity == Severity::Error)
    );
}

#[test]
fn star_over_an_unknown_source_is_a_hint() {
    let mut nodes = raw_tables();
    nodes.push(source("orders_stream", &[]));
    nodes.push(model(
        "stg",
        Materialization::View,
        "select * from raw.orders_stream",
    ));
    nodes.push(model("known", Materialization::View, "select * from raw.a"));
    let linted = lint(nodes);
    assert_eq!(rendered(&linted.report), ["select-star 1:8"]);
    assert_eq!(
        messages(&linted.report),
        [messages::select_star("raw.orders_stream", "stg")]
    );
    assert_eq!(linted.report.findings[0].severity, Severity::Hint);
}

#[test]
fn star_over_an_open_model_is_not_reported_again() {
    let mut nodes = raw_tables();
    nodes.push(source("orders_stream", &[]));
    nodes.push(model(
        "stg",
        Materialization::View,
        "select * from raw.orders_stream",
    ));
    nodes.push(model(
        "downstream",
        Materialization::View,
        "select * from analytics.stg",
    ));
    let linted = lint(nodes);
    assert_eq!(rendered(&linted.report), ["select-star 1:8"]);
    assert_eq!(linted.report.findings[0].node.0, "model.p.stg");
}

#[test]
fn yaml_name_with_a_trailing_comma_names_the_returned_column() {
    let mut node = model(
        "dim",
        Materialization::Table,
        "select a.k, a.v as customer_name from raw.a a",
    );
    node.declared_columns = declared(&["k", "customer_name,"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        rendered(&linted.report),
        ["yaml-column column customer_name,"]
    );
    assert_eq!(
        messages(&linted.report),
        [messages::yaml_column_stray_end(
            "dim",
            "customer_name",
            "customer_name,",
            ","
        )]
    );
}

#[test]
fn yaml_name_one_letter_off_asks_did_you_mean() {
    let mut node = model(
        "dim",
        Materialization::Table,
        "select a.k, a.v as customer_email from raw.a a",
    );
    node.declared_columns = declared(&["k", "customer_emial"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        messages(&linted.report),
        [messages::yaml_column_not_in_sql("dim", "customer_emial")
            + &messages::did_you_mean(Some("customer_email"))]
    );
}

#[test]
fn a_column_the_yaml_lists_is_never_suggested() {
    let mut node = model(
        "dim",
        Materialization::Table,
        "select a.k, a.v as customer_email from raw.a a",
    );
    node.declared_columns = declared(&["k", "customer_email", "customer_emial"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        messages(&linted.report),
        [messages::yaml_column_not_in_sql("dim", "customer_emial")]
    );
}

#[test]
fn a_short_name_two_letters_off_gets_no_suggestion() {
    let mut node = model(
        "dim",
        Materialization::Table,
        "select a.k as key from raw.a a",
    );
    node.declared_columns = declared(&["kye"]);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(
        messages(&linted.report),
        [messages::yaml_column_not_in_sql("dim", "kye")]
    );
}

#[test]
fn a_contract_says_nothing_about_a_column_whose_name_is_unknown() {
    let mut node = model(
        "contracted",
        Materialization::Table,
        "select a.k, a.mm from raw.a a",
    );
    node.config.contract = Contract::Enforced;
    node.declared_columns = declared(&["k", "m"]);
    let mut nodes = raw_tables();
    nodes.push(node);
    let linted = lint(nodes);
    let contract: Vec<&Finding> = linted
        .report
        .findings
        .iter()
        .filter(|finding| finding.rule == Rule::ContractColumn)
        .filter(|finding| finding.message.contains("`mm`, which"))
        .collect();
    assert!(contract.is_empty(), "{contract:#?}");
}
