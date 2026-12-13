//! The sessions of the chunk plan: what each chunk of a rebuild reads, and the lens that
//! shows it.

use super::*;

/// The tests of this module, run by the main of `session` after its own.
pub(super) const TESTS: &[Test] = &[
    (
        "chunk_plan_is_answered_for_a_chunked_model",
        chunk_plan_is_answered_for_a_chunked_model,
    ),
    (
        "chunk_plan_of_an_unchunked_model_says_so",
        chunk_plan_of_an_unchunked_model_says_so,
    ),
    (
        "chunk_lens_shows_offline_and_matches_the_golden",
        chunk_lens_shows_offline_and_matches_the_golden,
    ),
    ("chunk_lens_follows_an_edit", chunk_lens_follows_an_edit),
];

fn chunk_plan_is_answered_for_a_chunked_model() {
    let mut client = start_lint_vault("chunk-plan", &[], json!({}));
    let uri = client.uri("models/marts/customer_orders.sql");
    let plan = client.request("dbtS2/chunkPlan", json!({"uri": uri}));
    assert_eq!(plan["model"], "customer_orders");
    assert_eq!(plan["notChunked"], Value::Null);
    let summary = lint_golden_blocks("chunk-plan").remove(0);
    assert_eq!(plan["summary"], summary.lines().next().unwrap());
    assert_eq!(plan["lens"], lint_golden_blocks("chunk-lens")[0].as_str());
    let pick = lint_golden_blocks("chunk-lens-pick").remove(0);
    let mut pick_lines = pick.lines();
    assert_eq!(plan["pickTitle"], pick_lines.next().unwrap());
    let checked = lint_golden_blocks("chunk-lens-pick-checked");
    assert_eq!(plan["checked"], checked[0].as_str());
    let inputs: Vec<String> = plan["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| {
            let name = input["name"].as_str().unwrap();
            format!("{name:<24}{}", input["detail"].as_str().unwrap())
        })
        .collect();
    assert_eq!(inputs, pick_lines.collect::<Vec<_>>());
    let first = &plan["inputs"][0];
    assert_eq!(first["uri"], uri.as_str());
    assert_eq!(first["range"]["start"], json!({"line": 1, "character": 26}));
    assert_eq!(first["range"]["end"], json!({"line": 1, "character": 38}));

    let lost = client.request("dbtS2/chunkPlan", json!({"uri": client.uri(LOST)}));
    assert_eq!(lost["checked"], checked[1].as_str());
    let macro_file = client.uri("macros/import_chunked.sql");
    let none = client.request("dbtS2/chunkPlan", json!({"uri": macro_file}));
    assert_eq!(none, Value::Null);
    client.shutdown();
}

fn chunk_plan_of_an_unchunked_model_says_so() {
    let mut client = start_lint_vault("chunk-plan-none", &[], json!({}));
    let uri = client.uri("models/marts/dim_customer.sql");
    let plan = client.request("dbtS2/chunkPlan", json!({"uri": uri}));
    let golden = lint_golden_blocks("chunk-plan-none").remove(0);
    assert_eq!(plan["notChunked"], golden.as_str());
    assert_eq!(plan["lens"], "");
    assert_eq!(plan["inputs"], json!([]));
    client.shutdown();
}

fn chunk_lenses(client: &mut Client, relative: &str) -> Vec<(u64, String, Value)> {
    let uri = client.uri(relative);
    let lenses = client.request(
        "textDocument/codeLens",
        json!({"textDocument": {"uri": uri}}),
    );
    lenses
        .as_array()
        .unwrap()
        .iter()
        .filter(|lens| lens["command"]["command"] != "dbtS2.buildModel")
        .map(|lens| {
            let command = &lens["command"];
            assert_eq!(command["command"], "dbtS2.showChunkPlan");
            assert_eq!(command["arguments"], json!([uri]));
            (
                lens["range"]["start"]["line"].as_u64().unwrap(),
                command["title"].as_str().unwrap().to_string(),
                command["arguments"].clone(),
            )
        })
        .collect()
}

fn chunk_lens_shows_offline_and_matches_the_golden() {
    let mut client = start_lint_vault("chunk-lens", &[], json!({}));
    let lens = lint_golden_blocks("chunk-lens");
    for (relative, golden) in [
        ("models/marts/customer_orders.sql", &lens[0]),
        (LOST, &lens[1]),
        ("models/marts/order_amounts.sql", &lens[2]),
    ] {
        let found = chunk_lenses(&mut client, relative);
        assert_eq!(found.len(), 1, "{relative}");
        assert_eq!(
            (found[0].0, found[0].1.as_str()),
            (0, golden.as_str()),
            "{relative}"
        );
    }
    assert!(chunk_lenses(&mut client, "models/marts/dim_customer.sql").is_empty());
    client.shutdown();
}

fn chunk_lens_follows_an_edit() {
    let mut client = start_lint_vault("chunk-lens-edit", &[], json!({}));
    assert_eq!(
        chunk_lenses(&mut client, LOST)[0].1,
        lint_golden_blocks("chunk-lens")[1]
    );
    fix_lost_model(&mut client);
    assert_eq!(
        chunk_lenses(&mut client, LOST)[0].1,
        "4 chunks · 2 inputs filtered on hub_customer_hkey · 1 read in full"
    );
    client.shutdown();
}
