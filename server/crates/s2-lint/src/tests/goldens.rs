//! Every text against `fixtures/lint/goldens/messages.md`.

use std::path::Path;

use crate::messages::*;
use crate::*;

fn goldens() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/lint/goldens/messages.md");
    std::fs::read_to_string(path).unwrap()
}

/// The fenced blocks of one section, in order.
fn golden_blocks(name: &str) -> Vec<String> {
    let text = goldens();
    let section = text
        .split(&format!("\n## {name}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {name}"));
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

fn golden(name: &str) -> String {
    golden_blocks(name).remove(0)
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[test]
fn every_message_matches_its_golden() {
    let checks: Vec<(&str, usize, String)> = vec![
        (
            "chunk-join",
            0,
            chunk_join(
                "sat_order",
                "`hub_order_hkey`",
                "links",
                "`hub_customer_hkey`",
            ),
        ),
        (
            "chunk-join-second-filter",
            0,
            chunk_join_second_filter("`hub_customer_hkey`", "links", "hub_order_hkey"),
        ),
        (
            "chunk-repeat-join",
            0,
            chunk_repeat_join("customers", "LEFT JOIN"),
        ),
        ("chunk-repeat-union", 0, chunk_repeat_part("UNION")),
        ("chunk-repeat-model", 0, chunk_repeat_model("all_keys", 4)),
        ("chunk-group", 0, chunk_group("`hub_customer_hkey`")),
        ("chunk-group-whole", 0, chunk_group_whole()),
        (
            "chunk-group-distinct",
            0,
            chunk_group_distinct("`hub_customer_hkey`"),
        ),
        (
            "chunk-group-distinct",
            1,
            chunk_group_union("`hub_customer_hkey`"),
        ),
        ("chunk-window", 0, chunk_window("`hub_customer_hkey`")),
        ("chunk-window", 1, chunk_window_unpartitioned()),
        ("chunk-limit", 0, chunk_limit(4)),
        ("chunk-no-key", 0, chunk_no_key("order_facts", 4)),
        (
            "chunk-output",
            0,
            chunk_output("order_amounts", 4, "hub_order_hkey"),
        ),
        (
            "key-column",
            0,
            key_column_table("shard_key", "customer_hkey", "dim_customer")
                + &did_you_mean(Some("hub_customer_hkey")),
        ),
        (
            "key-column",
            1,
            key_column_unique_key("order_id", "order_facts"),
        ),
        (
            "key-column",
            2,
            key_column_chunk_output_by("order_id", "order_facts"),
        ),
        (
            "table-keys",
            0,
            table_keys_shard_key("primary_key", "hub_order_hkey", "order_ts"),
        ),
        (
            "table-keys",
            1,
            table_keys_unique_table_key("primary_key", "order_id", "customer_id"),
        ),
        ("table-keys", 2, table_keys_two_unique_keys()),
        ("table-keys", 3, table_keys_reference("ref_segment")),
        ("table-keys", 4, table_keys_unique_index("dim_order")),
        ("table-keys", 5, table_keys_fulltext("dim_order")),
        (
            "yaml-column",
            0,
            yaml_column_not_in_sql("dim_customer", "customer_email"),
        ),
        (
            "yaml-column",
            1,
            yaml_column_dropped("dim_customer", "customer_email"),
        ),
        (
            "yaml-column",
            2,
            yaml_column_stray_end(
                "dim_customer",
                "customer_name",
                "customer_name,",
                ",",
            ),
        ),
        (
            "yaml-column",
            3,
            yaml_column_not_in_sql("dim_customer", "customer_emial")
                + &did_you_mean(Some("customer_email")),
        ),
        (
            "contract-column",
            0,
            contract_column_in_sql("fct_order_contract", "order_ts"),
        ),
        (
            "contract-column",
            1,
            contract_column_in_yaml("fct_order_contract", "order_ts"),
        ),
        (
            "select-star",
            0,
            select_star("raw_vault.orders_stream", "stg_orders_stream"),
        ),
        ("setting-elsewhere", 0, SETTING_ELSEWHERE.to_string()),
    ];
    for (section, index, message) in checks {
        assert_eq!(message, golden_blocks(section)[index], "{section} #{index}");
    }
    let link = strings(&["link_customer_order_hkey"]);
    let customer = strings(&["hub_customer_hkey"]);
    let order = strings(&["hub_order_hkey"]);
    let none_local = ShardKeyCounts {
        table: "link_customer_order",
        shard_key: &link,
        joins: 7,
        local: 0,
        candidate: &customer,
        best: 5,
        runner_up: Some((&order, 2)),
    };
    let some_local = ShardKeyCounts {
        joins: 9,
        local: 2,
        runner_up: None,
        ..none_local
    };
    let no_shard_key = ShardKeyCounts {
        shard_key: &[],
        runner_up: None,
        ..none_local
    };
    let one_runner_up = ShardKeyCounts {
        joins: 5,
        best: 4,
        runner_up: Some((&order, 1)),
        ..none_local
    };
    let shard_goldens = golden_blocks("shard-key");
    assert_eq!(shard_key(&none_local), shard_goldens[0]);
    assert_eq!(shard_key(&some_local), shard_goldens[1]);
    assert_eq!(shard_key(&no_shard_key), shard_goldens[2]);
    assert_eq!(shard_key(&one_runner_up), shard_goldens[3]);
}

#[test]
fn every_rule_has_an_explanation_that_matches_the_golden() {
    let mut expected = golden_blocks("explain");
    expected.extend(golden_blocks("explanations"));
    let explained: Vec<String> = Rule::ALL
        .iter()
        .map(|rule| explain_rule(*rule).to_string())
        .collect();
    assert_eq!(explained, expected);
    for rule in Rule::ALL {
        let first_line = format!("{} ({})", rule.id(), rule.severity().id());
        assert!(explain_rule(rule).starts_with(&first_line), "{first_line}");
        assert_eq!(Rule::parse(&rule.id().to_uppercase()), Some(rule));
    }
    assert_eq!(Rule::describe_table(), golden("rules"));
    assert_eq!(
        describe_explain_action(Rule::ChunkJoin),
        golden("explain-action")
    );
}

#[test]
fn chunk_lens_texts_match_the_goldens() {
    use crate::plan::{FilteredInputs, Rebuild, Swap};
    let lens = golden_blocks("chunk-lens");
    let read_at = Place::Model;
    let input = |name: &str, filter: Option<&str>| ChunkPlanInput {
        name: name.to_string(),
        filter: filter.map(str::to_string),
        read_at: read_at.clone(),
    };
    let rebuild = Rebuild {
        chunks: 4,
        swap: Swap::SwappedIn,
    };
    let plan = |inputs| ChunkPlan {
        model: "customer_orders".to_string(),
        materialization: s2_project::Materialization::Table,
        setup: ChunkSetup::FilteredInputs(FilteredInputs {
            rebuild,
            inputs,
            joins: 0,
            groupings: 0,
            windows: 0,
            not_checked: Vec::new(),
            findings: 0,
        }),
    };
    let customer_orders = plan(vec![
        input("hub_customer", Some("hub_customer_hkey")),
        input("sat_customer", Some("hub_customer_hkey")),
        input("link_customer_order", Some("hub_customer_hkey")),
        input("sat_order", None),
        input("ref_country", None),
    ]);
    assert_eq!(describe_chunk_lens(&customer_orders).unwrap(), lens[0]);
    let two_keys = plan(vec![
        input("hub_customer", Some("hub_customer_hkey")),
        input("link_customer_order", Some("hub_customer_hkey")),
        input("sat_order", Some("hub_order_hkey")),
    ]);
    assert_eq!(describe_chunk_lens(&two_keys).unwrap(), lens[1]);
    let split = ChunkPlan {
        model: "order_amounts".to_string(),
        materialization: s2_project::Materialization::Incremental,
        setup: ChunkSetup::SplitResult {
            rebuild: Rebuild {
                chunks: 4,
                swap: Swap::InPlace,
            },
            by: ResultSplit::UniqueKey("hub_order_hkey".to_string()),
        },
    };
    assert_eq!(describe_chunk_lens(&split).unwrap(), lens[2]);
    let (title, lines) = describe_chunk_pick(&customer_orders).unwrap();
    let pick = [vec![title], lines].concat().join("\n");
    assert_eq!(pick, golden("chunk-lens-pick"));
}

#[test]
fn chunk_pick_checked_matches_the_goldens() {
    use crate::plan::{FilteredInputs, NotCheckedNote, Rebuild, Swap};
    let plan = |joins, groupings, windows, findings, not_checked| ChunkPlan {
        model: "customer_orders".to_string(),
        materialization: s2_project::Materialization::Table,
        setup: ChunkSetup::FilteredInputs(FilteredInputs {
            rebuild: Rebuild {
                chunks: 4,
                swap: Swap::SwappedIn,
            },
            inputs: Vec::new(),
            joins,
            groupings,
            windows,
            not_checked,
            findings,
        }),
    };
    let subquery = vec![NotCheckedNote {
        kind: NotCheckedKind::SubqueryOverChunkedRows,
        at: Place::Model,
    }];
    let line_of = |_: &Place| Some(14);
    let checked: Vec<String> = [
        plan(4, 1, 1, 0, Vec::new()),
        plan(2, 0, 0, 1, Vec::new()),
        plan(2, 0, 0, 0, subquery),
    ]
    .iter()
    .map(|plan| describe_chunk_pick_checked(plan, &line_of).unwrap())
    .collect();
    assert_eq!(checked, golden_blocks("chunk-lens-pick-checked"));
}
