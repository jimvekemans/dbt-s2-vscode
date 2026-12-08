use super::*;

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

fn operators(node: &PlanNode, depth: usize, lines: &mut Vec<String>) {
    lines.push(format!("{}{}", "  ".repeat(depth), node.operator));
    for child in &node.children {
        operators(child, depth + 1, lines);
    }
}

#[test]
fn explain_json_becomes_a_tree() {
    let tree = read_explain_json(&fixture("explain_repartition.json")).unwrap();
    let mut lines = Vec::new();
    for root in &tree.roots {
        operators(root, 0, &mut lines);
    }
    assert_eq!(
        lines.join("\n"),
        "Gather\n  Project\n    HashGroupBy\n      TableScan\n        Repartition\n          \
         ShuffleGroupBy\n            HashJoin\n              HashTableProbe\n                \
         HashTableBuild\n                  Broadcast\n                    ColumnStoreScan\n              \
         ColumnStoreScan"
    );
    assert_eq!(tree.roots[0].estimated_rows, Some(7));
    assert_eq!(estimate_rows_read(&tree), 450_000, "both tables scanned");
}

#[test]
fn repartition_and_broadcast_are_flagged() {
    let tree = read_explain_json(&fixture("explain_repartition.json")).unwrap();
    let findings = gather_plan_findings(&tree);
    let flags: Vec<(Vec<usize>, PlanFlag)> = findings
        .iter()
        .map(|finding| (finding.path.clone(), finding.flag))
        .collect();
    assert_eq!(
        flags,
        [
            (vec![0, 0, 0, 0, 0], PlanFlag::Repartition),
            (vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0], PlanFlag::Broadcast),
        ]
    );
    assert_eq!(
        findings[0].sentence,
        "Rows are sent between leaves to be regrouped on region: the tables are not \
         sharded on the columns this step joins or groups on."
    );
    assert_eq!(
        findings[1].sentence,
        "Every row of customers is copied to every leaf, so that the join can run beside \
         the other table's rows."
    );
}

#[test]
fn scan_nodes_carry_their_relation() {
    let tree = read_explain_json(&fixture("explain_repartition.json")).unwrap();
    let join = &tree.roots[0].children[0].children[0].children[0].children[0].children
        [0]
    .children[0];
    assert_eq!(join.operator, "HashJoin");
    let orders = &join.children[1];
    assert_eq!(
        orders.scan,
        Some(ScannedTable {
            database: Some("dbt_s2_fixture".to_string()),
            table: "orders".to_string(),
            alias: Some("o".to_string()),
            estimated_table_rows: Some(400_000),
        })
    );
    assert_eq!(orders.detail.as_deref(), Some("dbt_s2_fixture.orders AS o"));
    assert_eq!(
        join.children[0].detail.as_deref(),
        Some("r1.customer_id = o.customer_id")
    );
}

#[test]
fn profile_json_adds_actual_rows_and_time() {
    let tree = read_profile_json(&fixture("profile_repartition.json")).unwrap();
    let gather = &tree.roots[0];
    assert_eq!(gather.operator, "Gather");
    assert_eq!(gather.actual_rows, Some(7));
    assert_eq!(gather.actual_millis, Some(0));
    let mut scanned = Vec::new();
    fn scans(node: &PlanNode, found: &mut Vec<(String, Option<u64>)>) {
        if let Some(scan) = &node.scan {
            found.push((scan.table.clone(), node.actual_rows));
        }
        for child in &node.children {
            scans(child, found);
        }
    }
    scans(gather, &mut scanned);
    assert_eq!(
        scanned
            .iter()
            .map(|(table, _)| table.as_str())
            .collect::<Vec<_>>(),
        ["customers", "orders"]
    );
    assert!(scanned.iter().all(|(_, rows)| rows.is_some()));
    assert_eq!(gather_plan_findings(&tree).len(), 2);
}

#[test]
fn unknown_operator_is_kept_as_is() {
    let json = r#"{"explain": [{"executor": "QuantumFold", "est_rows": "1,200",
        "inputs": [{"executor": "ColumnStoreScan", "table": "t", "db": "d"}]}]}"#;
    let tree = read_explain_json(json).unwrap();
    assert_eq!(tree.roots[0].operator, "QuantumFold");
    assert_eq!(tree.roots[0].estimated_rows, Some(1_200));
    assert_eq!(tree.roots[0].flag, None);
    assert_eq!(tree.roots[0].children[0].detail.as_deref(), Some("d.t"));
    assert_eq!(
        read_explain_json("{\"profile\": []}"),
        Err(PlanError::NoSteps("explain"))
    );
    assert!(matches!(
        read_explain_json("not json"),
        Err(PlanError::NotJson(_))
    ));
}

#[test]
fn the_estimate_never_overflows() {
    let json = r#"{"explain":[{"executor":"NestedLoopJoin","inputs":[
        {"executor":"ColumnStoreScan","table":"a","db":"d","est_table_rows":"9223372036854775808"},
        {"executor":"ColumnStoreScan","table":"b","db":"d","est_table_rows":"9223372036854775808"},
        {"executor":"ColumnStoreScan","table":"c","db":"d","est_table_rows":1e30}]}]}"#;
    let tree = read_explain_json(json).unwrap();
    assert_eq!(estimate_rows_read(&tree), u64::MAX);
}

/// A chain of `steps` steps, each the only input of the one above it.
fn nested_plan(steps: usize) -> String {
    let mut json = String::from(r#"{"explain":["#);
    for _ in 1..steps {
        json.push_str(r#"{"executor":"Project","inputs":["#);
    }
    json.push_str(r#"{"executor":"ColumnStoreScan","table":"t","db":"d","est_table_rows":"1,000"}"#);
    for _ in 1..steps {
        json.push_str("]}");
    }
    json.push_str("]}");
    json
}

fn depth_of(node: &PlanNode) -> usize {
    1 + node.children.iter().map(depth_of).max().unwrap_or(0)
}

#[test]
fn a_plan_is_read_up_to_a_thousand_steps_deep() {
    let read = std::thread::Builder::new()
        .stack_size(128 * 1024 * 1024)
        .spawn(|| {
            let tree = read_explain_json(&nested_plan(500)).unwrap();
            let deep = depth_of(&tree.roots[0]);
            let thousand = read_explain_json(&nested_plan(1_000)).map(|_| ());
            let refused = read_explain_json(&nested_plan(1_001)).unwrap_err();
            (deep, thousand, refused.to_string())
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(read.0, 500);
    assert_eq!(read.1, Ok(()));
    assert_eq!(
        read.2,
        "the plan is more than 1,000 steps deep, the most dbt S2 reads"
    );
}

#[test]
fn a_deep_value_that_is_no_step_is_not_called_steps() {
    let note = format!("{}{}", "[".repeat(2_100), "]".repeat(2_100));
    let json = format!(
        r#"{{"explain":[{{"executor":"ColumnStoreScan","table":"t","db":"d","note":{note}}}]}}"#
    );
    let refused = std::thread::Builder::new()
        .stack_size(128 * 1024 * 1024)
        .spawn(move || read_explain_json(&json).unwrap_err().to_string())
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(
        refused,
        "the plan nests more than 2,008 levels of brackets, the most dbt S2 reads"
    );
}
