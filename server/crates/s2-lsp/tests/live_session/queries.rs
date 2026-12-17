//! Queries side by side in a live session on the fake warehouse: each runs on a lane of its
//! own, a new one cancels none of the others, a fifth is refused, and the time limit of
//! a query is switched while it runs.

use super::*;

pub const TESTS: [Test; 12] = [
    (
        "a_new_run_runs_beside_the_running_one",
        a_new_run_runs_beside_the_running_one,
    ),
    (
        "a_new_preview_runs_beside_the_running_one",
        a_new_preview_runs_beside_the_running_one,
    ),
    (
        "a_preview_past_its_time_limit_says_where_to_lift_it",
        a_preview_past_its_time_limit_says_where_to_lift_it,
    ),
    (
        "a_fifth_query_is_refused_and_the_four_go_on",
        a_fifth_query_is_refused_and_the_four_go_on,
    ),
    (
        "keep_query_alive_lets_a_statement_pass_its_limit_and_a_cancel_still_ends_it",
        keep_query_alive_lets_a_statement_pass_its_limit_and_a_cancel_still_ends_it,
    ),
    (
        "switching_keep_alive_off_counts_the_limit_from_then",
        switching_keep_alive_off_counts_the_limit_from_then,
    ),
    (
        "a_preview_that_waits_for_a_save_is_not_cancelled_by_another_preview",
        a_preview_that_waits_for_a_save_is_not_cancelled_by_another_preview,
    ),
    (
        "a_check_and_an_explain_are_answered_while_a_query_runs",
        a_check_and_an_explain_are_answered_while_a_query_runs,
    ),
    (
        "close_query_forgets_the_rows_and_cancels_a_running_query",
        close_query_forgets_the_rows_and_cancels_a_running_query,
    ),
    (
        "a_run_of_a_query_replaces_only_its_own_rows",
        a_run_of_a_query_replaces_only_its_own_rows,
    ),
    (
        "a_lane_closes_its_session_when_its_query_ends_except_the_first",
        a_lane_closes_its_session_when_its_query_ends_except_the_first,
    ),
    (
        "a_query_name_that_runs_cannot_be_used_again",
        a_query_name_that_runs_cannot_be_used_again,
    ),
];

/// Starts the statement on `line` of a scratch file; `more` adds to or replaces the default
/// parameters.
fn start_statement(
    client: &mut Client,
    uri: &str,
    line: u32,
    more: Value,
) -> RequestId {
    let mut params = json!({"textDocument": {"uri": uri}, "character": 0, "line": line,
                            "rowLimit": 2, "timeoutSeconds": 60});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    client.send_request("dbtS2/runScratch", params)
}

/// The lane number (from 1) and the text of every statement a lane was sent, in order.
fn sent_on_lanes(connector: &FakeConnector) -> Vec<(usize, String)> {
    let mut sent = Vec::new();
    for (channel, sql) in connector.warehouse.sent() {
        if let Channel::Query(lane) = channel {
            sent.push((lane.index() + 1, sql));
        }
    }
    sent
}

fn running_now(connector: &FakeConnector) -> usize {
    connector.warehouse.running.lock().unwrap().len()
}

fn wait_until_running_count(connector: &FakeConnector, count: usize) {
    let started = Instant::now();
    while running_now(connector) < count {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{count} statements never ran at once"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn keep_alive(client: &mut Client, token: &str, on: bool, seconds: u32) {
    client.notify(
        "dbtS2/keepQueryAlive",
        json!({"queryToken": token, "keepAlive": on, "timeoutSeconds": seconds}),
    );
}

fn the_cell(client: &mut Client, result_id: &Value) -> Result<Value, String> {
    client.ask(
        "dbtS2/cellText",
        json!({"resultId": result_id, "row": 0, "column": 0}),
    )
}

fn a_new_run_runs_beside_the_running_one() {
    let (mut client, connector) = start_live_client("run-beside");
    let uri = open_scratch(&mut client, "select sleep(30);\nselect 2 as two;\n");
    let first = start_run(&mut client, &uri, json!([]), "first");
    wait_until_sent(&connector, "sleep(");
    let quick = open_scratch_named(&mut client, "quick.sql", "select 7 as seven;\n");
    let second = start_run(&mut client, &quick, json!([]), "second");
    let new = client.wait_for_answer(&second).unwrap();
    assert_eq!(new["ended"], "finished", "{new}");
    assert_eq!(running_now(&connector), 1, "the first run goes on");
    assert_eq!(
        sent_on_lanes(&connector),
        [
            (1, "select sleep(30) limit 3".to_string()),
            (2, "select 7 as seven limit 3".to_string())
        ],
        "each run has a lane of its own"
    );
    client.cancel(&first);
    let old = client.wait_for_answer(&first).unwrap();
    assert_eq!(old["ended"], "cancelled", "{old}");
    let old_results = results_of(&steps_of(&client, "first"));
    assert_eq!(old_results[0]["outcome"], "cancelled");
    assert_eq!(
        old_results[1]["problem"]["message"],
        golden("run-cancelled").replace("{n}", "1")
    );
    let new_results = results_of(&steps_of(&client, "second"));
    assert_eq!(new_results[0]["outcome"], "rows");
    assert_eq!(
        interactive(&connector).len(),
        2,
        "the replaced run sent no more"
    );
    let log = client.request("dbtS2/statementLog", Value::Null);
    let logged = std::fs::read_to_string(log["path"].as_str().unwrap()).unwrap();
    assert!(
        logged.contains(" · query 1 · select\nselect sleep(30)"),
        "{logged}"
    );
    assert!(
        logged.contains(" · query 2 · select\nselect 7 as seven"),
        "{logged}"
    );
    client.shutdown();
}

fn a_new_preview_runs_beside_the_running_one() {
    let (mut client, connector) = start_live_with_slow_model("preview-beside");
    let slow = client.preview("models/marts/slow_orders.sql", json!({"kind": "model"}));
    wait_until_running_count(&connector, 1);
    let fast =
        client.preview("models/marts/order_payments.sql", json!({"kind": "model"}));
    let second = client.wait_for_answer(&fast).unwrap();
    assert_eq!(second["outcome"], "rows", "{second}");
    assert_eq!(
        running_now(&connector),
        1,
        "the slow preview was not cancelled"
    );
    client.cancel(&slow);
    let first = client.wait_for_answer(&slow).unwrap();
    assert_eq!(first["outcome"], "cancelled");
    assert_eq!(first["problem"], Value::Null, "the header says it");
    let lanes: Vec<usize> = sent_on_lanes(&connector)
        .iter()
        .map(|(lane, _)| *lane)
        .collect();
    assert_eq!(lanes, [1, 2], "the previews ran on lanes 1 and 2");
    client.shutdown();
}

fn a_preview_past_its_time_limit_says_where_to_lift_it() {
    let (mut client, _connector) = start_live_with_slow_model("preview-time-limit");
    let timed = client.preview_within(
        "models/marts/slow_orders.sql",
        json!({"kind": "model"}),
        1,
    );
    let result = client.wait_for_answer(&timed).unwrap();
    assert_eq!(result["outcome"], "timedOut");
    assert_eq!(
        result["header"],
        "slow_orders · default · stopped after 1 s (time limit)"
    );
    assert_eq!(
        result["problem"]["message"],
        golden("preview-time-limit").replace("60 s", "1 s")
    );
    client.shutdown();
}

fn a_fifth_query_is_refused_and_the_four_go_on() {
    let (mut client, connector) = start_live_client("fifth-query");
    let uri = open_scratch(&mut client, "select sleep(30);\nselect 1 as one;\n");
    let first_four: Vec<RequestId> = (1..=4)
        .map(|number| {
            let token = format!("query-{number}");
            start_statement(&mut client, &uri, 0, json!({"queryToken": token}))
        })
        .collect();
    wait_until_running_count(&connector, 4);
    let sentence = golden("queries-all-lanes-taken");
    let fifth = start_statement(&mut client, &uri, 1, json!({"queryToken": "query-5"}));
    assert_eq!(client.wait_for_answer(&fifth).unwrap_err(), sentence);
    let more = open_scratch_named(&mut client, "more.sql", "select 2 as two;\n");
    let run = start_run(&mut client, &more, json!([]), "refused");
    assert_eq!(client.wait_for_answer(&run).unwrap_err(), sentence);
    let preview = client.preview_with(
        "models/marts/customer_orders.sql",
        json!({"kind": "model"}),
        json!({"fallbackTarget": "slow"}),
    );
    assert_eq!(client.wait_for_answer(&preview).unwrap_err(), sentence);
    let asked = connector.shared_asks.lock().unwrap().len();
    assert_eq!(
        asked, 0,
        "nothing was looked up for a request that got no lane"
    );
    assert_eq!(running_now(&connector), 4, "the four go on");
    assert_eq!(sent_on_lanes(&connector).len(), 4, "nothing else was sent");

    client.cancel(&first_four[2]);
    let cancelled = client.wait_for_answer(&first_four[2]).unwrap();
    assert_eq!(cancelled["outcome"], "cancelled", "{cancelled}");
    let again = start_statement(&mut client, &uri, 1, json!({"queryToken": "query-6"}));
    let rows = client.wait_for_answer(&again).unwrap();
    assert_eq!(rows["outcome"], "rows", "{rows}");
    let last = sent_on_lanes(&connector).pop().unwrap();
    assert_eq!(last.0, 3, "the lane that was freed: {last:?}");
    for id in &first_four {
        client.cancel(id);
    }
    client.shutdown();
}

fn keep_query_alive_lets_a_statement_pass_its_limit_and_a_cancel_still_ends_it() {
    let (mut client, connector) = start_live_client("keep-alive");
    let uri = open_scratch(&mut client, "select sleep(30);\n");
    let more = json!({"queryToken": "keep-1", "timeoutSeconds": 1});
    let id = start_statement(&mut client, &uri, 0, more);
    wait_until_running_count(&connector, 1);
    std::thread::sleep(Duration::from_millis(300));
    keep_alive(&mut client, "keep-1", true, 1);
    std::thread::sleep(Duration::from_millis(1_700));
    assert_eq!(running_now(&connector), 1, "it passed its limit of 1 s");
    client.cancel(&id);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "cancelled", "{result}");
    let header = result["header"].as_str().unwrap();
    assert!(
        header.starts_with("scratch.sql · line 1 · default · cancelled after "),
        "{header}"
    );
    client.shutdown();
}

fn switching_keep_alive_off_counts_the_limit_from_then() {
    let (mut client, connector) = start_live_client("keep-alive-off");
    let uri = open_scratch(&mut client, "select sleep(30);\n");
    let more = json!({"queryToken": "keep-2", "keepAlive": true, "timeoutSeconds": 1});
    let id = start_statement(&mut client, &uri, 0, more);
    wait_until_running_count(&connector, 1);
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(running_now(&connector), 1, "it started with no limit");
    let switched = Instant::now();
    keep_alive(&mut client, "keep-2", false, 1);
    let result = client.wait_for_answer(&id).unwrap();
    let after = switched.elapsed();
    assert_eq!(result["outcome"], "timedOut", "{result}");
    assert!(after >= Duration::from_millis(900), "{after:?}");
    assert!(after < Duration::from_secs(4), "{after:?}");
    assert_eq!(
        result["header"],
        "scratch.sql · line 1 · default · stopped after 1 s (time limit)"
    );
    assert_eq!(
        result["problem"]["message"],
        golden("preview-time-limit").replace("60 s", "1 s")
    );
    client.shutdown();
}

fn a_preview_that_waits_for_a_save_is_not_cancelled_by_another_preview() {
    let (mut client, _connector) = start_live_client("preview-waits");
    let waiting_file = "models/staging/stg_payments.sql";
    let path = client.project.join(waiting_file);
    let saved = std::fs::read_to_string(&path)
        .unwrap()
        .replace("select *", "select payment_id, paid_amount");
    std::fs::write(&path, saved).unwrap();
    let waiting = client.preview(waiting_file, json!({"kind": "model"}));
    let other =
        client.preview("models/marts/order_payments.sql", json!({"kind": "model"}));
    assert_eq!(client.wait_for_answer(&other).unwrap()["outcome"], "rows");
    assert!(
        client.answers.iter().all(|(id, _)| *id != waiting),
        "the preview that waits was answered by the newer one"
    );
    let uri = client.uri(waiting_file);
    client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": uri}}),
    );
    let result = client.wait_for_answer(&waiting).unwrap();
    assert_eq!(result["outcome"], "rows", "{result}");
    let sql = result["sql"].as_str().unwrap();
    assert!(sql.starts_with("select payment_id, paid_amount"), "{sql}");
    client.shutdown();
}

fn a_check_and_an_explain_are_answered_while_a_query_runs() {
    let (mut client, connector) = start_live_with_slow_model("check-beside-query");
    let slow = client.preview("models/marts/slow_orders.sql", json!({"kind": "model"}));
    wait_until_running_count(&connector, 1);
    let started = Instant::now();
    let check = client.check("models/staging/stg_orders.sql");
    let checked = client.wait_for_answer(&check).unwrap();
    assert_eq!(checked["outcome"], "clean", "{checked}");
    let explain = explain_model(&mut client, "models/staging/stg_orders.sql");
    let explained = client.wait_for_answer(&explain).unwrap();
    assert_eq!(explained["outcome"], "plan", "{explained}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "they waited for the query: {:?}",
        started.elapsed()
    );
    assert_eq!(running_now(&connector), 1, "the query was not cancelled");
    assert!(client.answers.iter().all(|(id, _)| *id != slow));
    client.cancel(&slow);
    client.wait_for_answer(&slow).unwrap();
    client.shutdown();
}

fn close_query_forgets_the_rows_and_cancels_a_running_query() {
    let (mut client, connector) = start_live_client("close-query");
    let uri = open_scratch(&mut client, "select 1 as one;\nselect sleep(30);\n");
    let more = json!({"queryToken": "closing"});
    let id = start_statement(&mut client, &uri, 0, more);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rows", "{result}");
    let result_id = result["resultId"].clone();
    assert_eq!(the_cell(&mut client, &result_id).unwrap()["text"], "1");
    client.notify("dbtS2/closeQuery", json!({"queryToken": "closing"}));
    assert_eq!(
        the_cell(&mut client, &result_id).unwrap_err(),
        golden("queries-rows-not-kept"),
        "the rows of a closed query are forgotten"
    );

    let more = json!({"queryToken": "running"});
    let slow = start_statement(&mut client, &uri, 1, more);
    wait_until_running_count(&connector, 1);
    let closed_at = Instant::now();
    client.notify("dbtS2/closeQuery", json!({"queryToken": "running"}));
    let cancelled = client.wait_for_answer(&slow).unwrap();
    assert_eq!(cancelled["outcome"], "cancelled", "{cancelled}");
    assert!(closed_at.elapsed() < Duration::from_secs(3));
    client.notify("dbtS2/closeQuery", json!({"queryToken": "unknown"}));
    client.shutdown();
}

fn a_run_of_a_query_replaces_only_its_own_rows() {
    let (mut client, _connector) = start_live_client("rows-per-query");
    let uri = open_scratch(&mut client, "select 1 as one;\nselect 2 as two;\n");
    let run = |client: &mut Client, line: u32, token: &str| {
        let id = start_statement(client, &uri, line, json!({"queryToken": token}));
        client.wait_for_answer(&id).unwrap()["resultId"].clone()
    };
    let (first, second) = (run(&mut client, 0, "a"), run(&mut client, 1, "b"));
    let again = run(&mut client, 0, "a");
    assert_eq!(
        the_cell(&mut client, &first).unwrap_err(),
        golden("queries-rows-not-kept"),
        "a ran again, and its first rows went"
    );
    assert!(the_cell(&mut client, &second).is_ok(), "b was not touched");
    assert!(the_cell(&mut client, &again).is_ok());
    client.shutdown();
}

fn a_lane_closes_its_session_when_its_query_ends_except_the_first() {
    let (mut client, connector) = start_live_client("lane-sessions");
    let uri = open_scratch(&mut client, "select sleep(30);\nselect 5 as five;\n");
    let slow = start_statement(&mut client, &uri, 0, json!({}));
    wait_until_running_count(&connector, 1);
    let quick = start_statement(&mut client, &uri, 1, json!({}));
    client.wait_for_answer(&quick).unwrap();
    let second = Channel::Query(Lane::ALL[1]);
    let closed = |connector: &FakeConnector| {
        connector.warehouse.closed_sessions.lock().unwrap().clone()
    };
    assert_eq!(closed(&connector), [second], "lane 2 ended with its query");
    client.cancel(&slow);
    client.wait_for_answer(&slow).unwrap();
    assert_eq!(closed(&connector), [second], "lane 1 keeps its session");
    client.shutdown();
}

fn a_query_name_that_runs_cannot_be_used_again() {
    let (mut client, connector) = start_live_client("query-name-taken");
    let uri = open_scratch(&mut client, "select sleep(30);\nselect 1 as one;\n");
    let first = start_statement(&mut client, &uri, 0, json!({"queryToken": "same"}));
    wait_until_running_count(&connector, 1);
    let second = start_statement(&mut client, &uri, 1, json!({"queryToken": "same"}));
    let refused = client.wait_for_answer(&second).unwrap_err();
    assert!(
        refused.contains("same names a query that is running"),
        "{refused}"
    );
    assert_eq!(running_now(&connector), 1);
    client.cancel(&first);
    client.wait_for_answer(&first).unwrap();
    let third = start_statement(&mut client, &uri, 1, json!({"queryToken": "same"}));
    assert_eq!(client.wait_for_answer(&third).unwrap()["outcome"], "rows");
    client.shutdown();
}
