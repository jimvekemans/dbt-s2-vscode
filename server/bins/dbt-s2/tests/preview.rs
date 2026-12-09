//! `dbt-s2 preview`, `corpus --guard` previews, and a preview over a language-server
//! session. The tests marked ignored need the local warehouse: run them through
//! `server/scripts/fixture-warehouse.sh run`.

use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use lsp_server::{Message, Notification, Request, RequestId};
use serde_json::{Value, json};

const VARIABLES: [&str; 5] = [
    "SINGLESTORE_HOST",
    "SINGLESTORE_PORT",
    "SINGLESTORE_USER",
    "SINGLESTORE_PASS",
    "SINGLESTORE_DB",
];

const OFFLINE_PROFILE: [(&str, &str); 4] = [
    ("SINGLESTORE_HOST", "127.0.0.1"),
    ("SINGLESTORE_USER", "dbt_s2_dev"),
    ("SINGLESTORE_PASS", "not-used-77d2"),
    ("SINGLESTORE_DB", "dbt_s2_fixture"),
];

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-preview-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    root
}

/// A copy of the fixture project and a cache directory beside it.
fn prepare_copy(fixture: &str, name: &str) -> (PathBuf, PathBuf) {
    let root = scratch(name);
    copy_directory(&fixtures().join(fixture), &root.join("project"));
    (root.join("project"), root.join("cache"))
}

fn copy_directory(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_directory(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// `environment` set on top of the inherited one, or replacing every SINGLESTORE_*
/// when `Profile::Offline`.
fn run(arguments: &[&str], profile: Profile) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command.args(arguments);
    if profile == Profile::Offline {
        command.env_remove("DBT_S2_DRIVER");
        for name in VARIABLES {
            command.env_remove(name);
        }
        for (name, value) in OFFLINE_PROFILE {
            command.env(name, value);
        }
    }
    let output = command.output().unwrap();
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: without_engine_lines(&String::from_utf8(output.stdout).unwrap()),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Offline,
    Live,
}

/// Debug builds of the fork print a `debug:warning=` line, and the engine its
/// warnings block, to stdout.
fn without_engine_lines(text: &str) -> String {
    let mut kept = String::new();
    let mut in_block = false;
    for line in text.lines() {
        if line.starts_with("=================== Errors and Warnings") {
            in_block = true;
            continue;
        }
        if in_block {
            in_block = !line.is_empty();
            continue;
        }
        if line.starts_with("debug:warning=") || line.is_empty() {
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    kept
}

fn golden(name: &str) -> String {
    let text =
        std::fs::read_to_string(fixtures().join("live/goldens/messages.md")).unwrap();
    let section = text.split(&format!("\n## {name}\n")).nth(1).unwrap();
    section
        .split("```\n")
        .nth(1)
        .unwrap()
        .trim_end()
        .to_string()
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn every_fixture_model_and_cte_resolves_to_a_statement_that_passes_the_guard() {
    for fixture in ["live_shop", "mini_vault", "oracle_probe"] {
        let (project, cache) = prepare_copy(fixture, &format!("guard-{fixture}"));
        let ran = run(
            &[
                "corpus",
                "--project",
                text(&project),
                "--cache-dir",
                text(&cache),
                "--guard",
                "--format",
                "json",
            ],
            Profile::Offline,
        );
        assert_eq!(ran.code, 0, "{fixture}: {}", ran.stderr);
        let totals: Value = serde_json::from_str(&ran.stdout).unwrap();
        let previews = &totals["guard"]["previews"];
        assert!(
            previews["models"].as_u64().unwrap() > 0,
            "{fixture}: {previews}"
        );
        assert_eq!(previews["models_passed"], previews["models"], "{fixture}");
        assert_eq!(previews["ctes_passed"], previews["ctes"], "{fixture}");
    }
    let shop = fixtures().join("artifacts/shop");
    let ran = run(
        &[
            "--project-dir",
            text(&shop),
            "corpus",
            "--artifacts",
            text(&shop.join("target")),
            "--guard",
            "--format",
            "json",
        ],
        Profile::Offline,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let totals: Value = serde_json::from_str(&ran.stdout).unwrap();
    let previews = &totals["guard"]["previews"];
    assert_eq!(previews["models_passed"], previews["models"], "{previews}");
    assert_eq!(previews["ctes_passed"], previews["ctes"], "{previews}");
}

#[test]
fn print_sql_opens_no_connection() {
    let (project, cache) = prepare_copy("live_shop", "print-sql");
    let ran = run(
        &[
            "preview",
            "order_payments",
            "--cte",
            "paid",
            "--limit",
            "50",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
            "--print-sql",
        ],
        Profile::Offline,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let expected = "\
-- dbt-s2 preview: what would be sent to 127.0.0.1:3306 as dbt_s2_dev. No connection was opened; every table is assumed to exist.
select table_schema, table_name, table_type
from information_schema.tables
where table_schema = 'dbt_s2_fixture' and lower(table_name) in ('stg_orders', 'stg_payments');
with orders as (
    select order_id, customer_id, amount, ordered_at
    from `dbt_s2_fixture`.`stg_orders`
),
payments as (
    select order_id, paid_amount, paid_at
    from `dbt_s2_fixture`.`stg_payments`
),
paid as (
    select
        order_id,
        sum(paid_amount) as paid_amount,
        max(paid_at) as last_paid_at
    from payments
    group by order_id
)
select * from paid limit 51;
";
    assert_eq!(ran.stdout, expected);
    assert!(
        !cache.join("live/statements.sql").exists(),
        "nothing was sent"
    );
}

#[test]
fn an_unknown_cte_is_named_with_the_ones_there_are() {
    let (project, cache) = prepare_copy("live_shop", "unknown-cte");
    let ran = run(
        &[
            "preview",
            "order_payments",
            "--cte",
            "nope",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
            "--print-sql",
        ],
        Profile::Offline,
    );
    assert_eq!(ran.code, 1);
    assert!(
        ran.stderr.contains("order_payments has no CTE nope in its main query; it has orders, payments, paid."),
        "{}",
        ran.stderr
    );
}

#[test]
fn impact_and_compiled_take_warehouse_columns() {
    let (project, cache) = prepare_copy("live_shop", "warehouse-columns");
    for arguments in [
        vec!["compiled", "--warehouse-columns", "ignore", "stg_orders"],
        vec![
            "impact",
            "--warehouse-columns",
            "kept",
            "--model",
            "stg_orders",
            "--column",
            "order_id",
        ],
    ] {
        let mut full = arguments.clone();
        full.extend(["--project", text(&project), "--cache-dir", text(&cache)]);
        let ran = run(&full, Profile::Offline);
        assert_eq!(ran.code, 0, "{arguments:?}: {}", ran.stderr);
    }
}

// ----------------------------------------------------------------------------------
// Live
// ----------------------------------------------------------------------------------

fn live_preview(name: &str, arguments: &[&str]) -> Run {
    let (project, cache) = prepare_copy("live_shop", name);
    live_preview_in(&project, &cache, arguments)
}

fn live_preview_in(project: &Path, cache: &Path, arguments: &[&str]) -> Run {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let mut full = vec!["preview"];
    full.extend(arguments);
    full.extend(["--project", text(project), "--cache-dir", text(cache)]);
    let ran = run(&full, Profile::Live);
    let password = std::env::var("SINGLESTORE_PASS").unwrap();
    assert!(!ran.stdout.contains(&password) && !ran.stderr.contains(&password));
    let log =
        std::fs::read_to_string(cache.join("live/statements.sql")).unwrap_or_default();
    assert!(
        !log.contains(&password),
        "the statement log holds the password"
    );
    ran
}

/// The golden header with the time replaced by what ran.
fn assert_header(line: &str, golden_form: &str) {
    let (shown, _) = line.rsplit_once(" · ").unwrap();
    let (expected, _) = golden_form.rsplit_once(" · ").unwrap();
    assert_eq!(shown, expected, "{line}");
    let time = line.rsplit_once(" · ").unwrap().1;
    assert!(time.ends_with(" s"), "{line}");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn preview_of_a_model_prints_its_header_and_rows() {
    let ran = live_preview("live-model", &["order_payments", "--limit", "5"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let mut lines = ran.stdout.lines();
    let header = lines.next().unwrap();
    assert_header(
        header,
        "order_payments · default · 5 rows, more exist · 0.4 s",
    );
    let columns = lines.next().unwrap();
    assert!(columns.starts_with("order_id  customer_id"), "{columns}");
    assert_eq!(ran.stdout.lines().count(), 1 + 2 + 5);
    eprintln!("{}", ran.stdout);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn preview_of_a_cte_names_it_first() {
    let ran = live_preview(
        "live-cte",
        &["order_payments", "--cte", "paid", "--output", "json"],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let (header, page) = ran.stdout.split_once('\n').unwrap();
    assert_header(header, &golden("result-header-cte-capped"));
    let page: Value = serde_json::from_str(page).unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 200);
    assert_eq!(page["columns"][1]["type"], "decimal(40,2)");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn preview_of_an_incremental_model_runs_incrementally_when_its_table_exists() {
    let ran = live_preview(
        "live-incremental",
        &["orders_incremental", "--output", "csv"],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let header = ran.stdout.lines().next().unwrap();
    assert!(
        header
            .starts_with("orders_incremental · default · incremental run · 0 rows · "),
        "{header}"
    );
    let ran = live_preview(
        "live-full-refresh",
        &[
            "orders_incremental",
            "--variant",
            "full-refresh",
            "--limit",
            "3",
        ],
    );
    let header = ran.stdout.lines().next().unwrap();
    assert!(
        header.starts_with(
            "orders_incremental · default · full refresh · 3 rows, more exist · "
        ),
        "{header}"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn preview_of_a_model_whose_upstream_is_not_built_sends_nothing() {
    let ran = live_preview("live-missing", &["customer_orders", "--inline-limit", "0"]);
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("result-header-not-sent"));
    let said: Vec<&str> = ran.stderr.trim_end().lines().collect();
    assert_eq!(
        said[said.len() - 2..].join("\n"),
        golden("upstream-missing"),
        "the last two lines, after the engine's warnings"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_missing_upstream_without_a_shared_build_is_computed_on_the_fly() {
    let ran = live_preview("live-on-the-fly", &["customer_orders", "--output", "csv"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let mut lines = ran.stdout.lines();
    let header = lines.next().unwrap();
    assert!(
        header.starts_with("customer_orders · default · ")
            && header.ends_with(" · 1 computed on the fly"),
        "{header}"
    );
    assert_eq!(lines.next(), Some("region,orders,amount"));
    assert!(lines.count() > 0, "rows of every region");
}

/// The shared build's stg_customers is the source table itself: under target `shared`
/// the copy's stg_customers is aliased to raw_customers, which exists.
#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_missing_upstream_uses_the_shared_build() {
    let (project, cache) = prepare_copy("live_shop", "live-shared");
    let model = project.join("models/staging/stg_customers.sql");
    let sql = std::fs::read_to_string(&model).unwrap();
    let alias = "{{ config(alias=('raw_customers' if target.name == 'shared' else 'stg_customers')) }}\n";
    std::fs::write(&model, format!("{alias}{sql}")).unwrap();
    let profiles = project.join("profiles.yml");
    let text_of_profiles = std::fs::read_to_string(&profiles).unwrap();
    let (head, run_target) = text_of_profiles.split_once("    run:\n").unwrap();
    let default_target = head.split_once("    default:\n").unwrap().1;
    std::fs::write(
        &profiles,
        format!("{head}    run:\n{run_target}    shared:\n{default_target}"),
    )
    .unwrap();
    let ran = live_preview_in(
        &project,
        &cache,
        &["customer_orders", "--fallback-target", "shared"],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let header = ran.stdout.lines().next().unwrap();
    assert!(
        header.ends_with(" · 1 table from the shared build (shared)"),
        "{header}"
    );
    let log = std::fs::read_to_string(cache.join("live/statements.sql")).unwrap();
    assert!(log.contains("`dbt_s2_fixture`.`raw_customers` c"), "{log}");
}

/// `dbt-s2 check` with the probe model's SQL, on the live warehouse.
fn live_check(name: &str, probe: &str, arguments: &[&str]) -> Run {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let (project, cache) = prepare_copy("live_shop", name);
    std::fs::write(project.join("models/staging/probe.sql"), probe).unwrap();
    let mut full = vec!["check"];
    full.extend(arguments);
    full.extend(["--project", text(&project), "--cache-dir", text(&cache)]);
    run(&full, Profile::Live)
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_rejected_check_is_placed_on_the_template_from_the_command_line() {
    let unknown = "select\n    order_id,\n    statuss\nfrom {{ ref('stg_orders') }}\n";
    let ran = live_check("check-1054", unknown, &["probe"]);
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    assert_eq!(
        ran.stdout.trim_end(),
        "probe · rejected\n  models/staging/probe.sql:3:5: Unknown column 'statuss' in \
         'field list' (SingleStore 1054)"
    );
    let syntax = "select order_id\nfrom {{ ref('stg_orders') }}\n\
                  qualify row_number() over (order by order_id) = 1\n";
    let ran = live_check("check-1064", syntax, &["probe"]);
    assert_eq!(
        ran.stdout.trim_end(),
        "probe · rejected\n  models/staging/probe.sql:3:9: Syntax error near \
         'row_number() over (order by order_id) = 1' (SingleStore 1064)"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn check_all_passes_the_fixture_and_computes_what_is_not_built() {
    let ran = live_check("check-all", "select 1 as one\n", &["--all"]);
    assert_eq!(ran.code, 0, "{}\n{}", ran.stdout, ran.stderr);
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(lines.len(), 9, "{}", ran.stdout);
    assert!(lines.contains(&"customer_orders · clean · 3 columns"));
    assert!(lines.contains(&"probe · clean · 1 column"));
}

#[test]
fn check_print_sql_opens_no_connection() {
    let (project, cache) = prepare_copy("live_shop", "check-print-sql");
    let ran = run(
        &[
            "check",
            "stg_orders",
            "--print-sql",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
        ],
        Profile::Offline,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stdout
            .starts_with("-- dbt-s2 check: what would be sent to 127.0.0.1:3306")
    );
    assert!(
        ran.stdout.contains("from `dbt_s2_fixture`.`raw_orders`;"),
        "{}",
        ran.stdout
    );
}

/// `dbt-s2 <command>` on a copy with the probe model, on the live warehouse.
fn live_plan(name: &str, probe: &str, arguments: &[&str]) -> (Run, PathBuf) {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let (project, cache) = prepare_copy("live_shop", name);
    std::fs::write(project.join("models/staging/probe.sql"), probe).unwrap();
    let mut full = arguments.to_vec();
    full.extend(["--project", text(&project), "--cache-dir", text(&cache)]);
    (run(&full, Profile::Live), cache)
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn the_explain_tree_flags_repartition_and_broadcast() {
    let (ran, _) = live_plan(
        "explain-tree",
        "select 1 as one\n",
        &["explain", "customer_orders"],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert!(
        lines[0].starts_with("customer_orders · default · plan · "),
        "{}",
        ran.stdout
    );
    let flagged: Vec<&str> = lines
        .iter()
        .filter(|line| line.trim_start().starts_with("! "))
        .copied()
        .collect();
    assert_eq!(flagged.len(), 2, "{}", ran.stdout);
    assert!(
        flagged[0].contains("Rows are sent between leaves to be regrouped on region")
    );
    assert!(flagged[1].contains("Every row of raw_customers is copied to every leaf"));
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn profile_asks_first_with_the_estimate_from_the_command_line() {
    let (ran, cache) = live_plan(
        "profile-asks",
        "select 1 as one\n",
        &["profile", "order_payments"],
    );
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    assert!(
        ran.stderr.contains(
            "Profile order_payments?\n\nThis runs the whole query: about 700,000 rows are \
             read and then discarded. It stops after 60 s.\nNot run: add --yes to run it."
        ),
        "{}",
        ran.stderr
    );
    let log = std::fs::read_to_string(cache.join("live/statements.sql")).unwrap();
    assert!(log.contains("explain json "), "{log}");
    assert!(!log.contains("\nprofile "), "nothing was profiled: {log}");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_profile_past_the_time_limit_is_stopped_on_the_warehouse() {
    let probe = "select sleep(30) as slept_l4\n";
    let started = Instant::now();
    let (ran, _) = live_plan(
        "profile-time-limit",
        probe,
        &["profile", "probe", "--yes", "--timeout", "1"],
    );
    let took = started.elapsed();
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    assert!(
        ran.stderr.contains("Stopped after 1 s, the time limit."),
        "{}",
        ran.stderr
    );
    let gone_by = Instant::now() + Duration::from_secs(2);
    while count_running_queries("slept_l4") > 0 {
        assert!(Instant::now() < gone_by, "still on the server");
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!("profile stopped; the command took {took:?}");
}

#[test]
fn relations_for_another_target_are_listed_without_rendering() {
    let (project, cache) = prepare_copy("live_shop", "relations");
    let profiles = project.join("profiles.yml");
    let text_of_profiles = std::fs::read_to_string(&profiles).unwrap();
    let (head, run_target) = text_of_profiles.split_once("    run:\n").unwrap();
    let run_target = run_target.replace(
        "database: \"{{ env_var('SINGLESTORE_DB') }}\"",
        "database: dbt_s2_nightly",
    );
    std::fs::write(&profiles, format!("{head}    run:\n{run_target}")).unwrap();
    let ran = run(
        &[
            "relations",
            "--project",
            text(&project),
            "--target",
            "run",
            "--cache-dir",
            text(&cache),
            "--output",
            "json",
        ],
        Profile::Offline,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let line = ran
        .stdout
        .lines()
        .rev()
        .find(|line| line.starts_with('{'))
        .unwrap();
    let listed: Value = serde_json::from_str(line).unwrap();
    assert_eq!(listed["target"], "run");
    assert_eq!(
        listed["relations"]["model.live_shop.stg_orders"],
        json!({"database": "dbt_s2_nightly", "table": "stg_orders"})
    );
    assert!(
        listed["relations"]
            .get("model.live_shop.paid_orders")
            .is_none(),
        "an ephemeral model has no table"
    );
    let mut rendered = Vec::new();
    let mut folders = vec![cache.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => folders.push(path),
                false if path.extension().is_some_and(|ext| ext == "sql") => {
                    rendered.push(path)
                }
                false => {}
            }
        }
    }
    assert!(rendered.is_empty(), "rendered: {rendered:?}");
}

#[test]
fn relations_for_a_target_the_profile_lacks_end_naming_it() {
    let (project, cache) = prepare_copy("live_shop", "relations-no-target");
    let ran = run(
        &[
            "relations",
            "--project",
            text(&project),
            "--target",
            "nope",
            "--cache-dir",
            text(&cache),
            "--output",
            "json",
        ],
        Profile::Offline,
    );
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    let said = ran
        .stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty());
    assert!(
        said.unwrap()
            .ends_with("target 'nope' not found in profile 'live_shop'"),
        "the server tells a missing target by this sentence: {}",
        ran.stderr
    );
}

#[test]
fn relations_for_the_editor_carry_where_the_target_connects() {
    let (project, cache) = prepare_copy("live_shop", "relations-editor");
    let ran = run(
        &[
            "relations",
            "--project",
            text(&project),
            "--target",
            "run",
            "--cache-dir",
            text(&cache),
            "--output",
            "editor",
        ],
        Profile::Offline,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let line = ran
        .stdout
        .lines()
        .rev()
        .find(|line| line.starts_with('{'))
        .unwrap();
    let listed: Value = serde_json::from_str(line).unwrap();
    assert_eq!(listed["target"], "run");
    assert!(listed["relations"]["model.live_shop.stg_orders"].is_object());
    let connection = &listed["connection"];
    assert_eq!(connection["kind"], "ready", "{connection}");
    assert_eq!(connection["profile"], "live_shop");
    assert_eq!(connection["target"], "run");
    let settings = &connection["settings"];
    assert_eq!(settings["host"], json!({"text": "127.0.0.1"}));
    assert_eq!(settings["user"], json!({"text": "dbt_s2_dev"}));
    assert_eq!(settings["password"], json!({"secret": "not-used-77d2"}));
}

// ----------------------------------------------------------------------------------
// Live, over a language-server session
// ----------------------------------------------------------------------------------

struct Session {
    child: Child,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
}

impl Session {
    fn start(project: &Path, cache: &Path) -> Session {
        let socket = cache.parent().unwrap().join("lsp.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
            .args(["lsp", "--pipe", text(&socket)])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(120)))
            .unwrap();
        let mut session = Session {
            child,
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next_id: 0,
        };
        let options = json!({"projectDir": text(project), "cacheDir": text(cache)});
        let id = session.send_request(
            "initialize",
            json!({"processId": null, "rootUri": null, "capabilities": {},
                   "initializationOptions": options}),
        );
        session.wait_for(&id).unwrap();
        session.notify("initialized", json!({}));
        session
    }

    fn send_request(&mut self, method: &str, params: Value) -> RequestId {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        Message::from(Request::new(id.clone(), method.to_string(), params))
            .write(&mut self.writer)
            .unwrap();
        id
    }

    fn notify(&mut self, method: &str, params: Value) {
        Message::from(Notification::new(method.to_string(), params))
            .write(&mut self.writer)
            .unwrap();
    }

    fn wait_for(&mut self, id: &RequestId) -> Result<Value, String> {
        loop {
            let message = Message::read(&mut self.reader)
                .unwrap()
                .expect("server left");
            if let Message::Response(response) = message
                && response.id == *id
            {
                return response.response_result.map_err(|error| error.message);
            }
        }
    }

    fn wait_until_ready(&mut self) {
        loop {
            let message = Message::read(&mut self.reader)
                .unwrap()
                .expect("server left");
            if let Message::Notification(note) = message
                && note.method == "dbtS2/status"
                && note.params["phase"] == "ready"
            {
                return;
            }
        }
    }

    fn shutdown(mut self) {
        let id = self.send_request("shutdown", Value::Null);
        let _ = self.wait_for(&id);
        self.notify("exit", Value::Null);
        let _ = self.child.wait();
    }
}

/// Queries of other sessions of this user whose text holds `marker`.
fn count_running_queries(marker: &str) -> usize {
    use arrow::array::AsArray;
    use s2_warehouse::{
        Channel, ConnectionDetails, QueryLimits, SessionSetup, SettingValue, Warehouse,
        prepare_read_only_statement,
    };
    let env = |name: &str| std::env::var(name).unwrap();
    let details = ConnectionDetails::for_target("live_shop", "default")
        .with_setting("host", SettingValue::Text(env("SINGLESTORE_HOST")))
        .with_setting("port", SettingValue::Number(env("SINGLESTORE_PORT")))
        .with_setting("user", SettingValue::Text(env("SINGLESTORE_USER")))
        .with_setting("password", SettingValue::Text(env("SINGLESTORE_PASS")))
        .with_setting("database", SettingValue::Text(env("SINGLESTORE_DB")));
    let driver_path = PathBuf::from(env("DBT_S2_DRIVER"));
    let driver =
        s2_adbc::locate_driver(Some(&driver_path), Path::new("/nonexistent/x"))
            .unwrap();
    let warehouse =
        s2_adbc::AdbcWarehouse::connect(&details, &driver, &SessionSetup::default())
            .unwrap();
    let sql = format!(
        "select cast(count(*) as char) from information_schema.processlist \
         where command = 'Query' and info like '%{marker}%' and id <> connection_id()"
    );
    let statement = prepare_read_only_statement(&sql).unwrap();
    let result = warehouse
        .query(&statement, Channel::Metadata, &QueryLimits::catalog())
        .unwrap();
    let _ = warehouse.close();
    let column = result.batches[0]
        .column(0)
        .as_string::<i32>()
        .value(0)
        .to_string();
    column.parse().unwrap()
}

/// Previews `model_sql` as a new model over a language-server session, cancels it
/// once it runs on the server, and measures: the answer, and the query's end there.
fn cancel_over_a_session(
    name: &str,
    model_sql: &str,
    marker: &str,
) -> (Duration, Duration) {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let (project, cache) = prepare_copy("live_shop", name);
    std::fs::write(project.join("models/marts/slow_orders.sql"), model_sql).unwrap();
    let mut session = Session::start(&project, &cache);
    session.wait_until_ready();
    let accepted = json!({
        "accepted": {
            "host": std::env::var("SINGLESTORE_HOST").unwrap(),
            "port": std::env::var("SINGLESTORE_PORT").unwrap(),
            "user": std::env::var("SINGLESTORE_USER").unwrap(),
        },
        "driverPath": std::env::var("DBT_S2_DRIVER").unwrap(),
    });
    let id = session.send_request("dbtS2/goLive", accepted);
    let live = session.wait_for(&id).unwrap();
    assert_eq!(live["connection"]["phase"], "live", "{live}");

    let uri = format!(
        "file://{}",
        project.join("models/marts/slow_orders.sql").display()
    );
    let preview = session.send_request(
        "dbtS2/previewRows",
        json!({"textDocument": {"uri": uri}, "scope": {"kind": "model"},
               "rowLimit": 10, "timeoutSeconds": 30, "unsaved": false}),
    );
    let started = Instant::now();
    while count_running_queries(marker) == 0 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the statement never ran"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(500));
    let cancelled_at = Instant::now();
    session.notify("$/cancelRequest", json!({"id": preview}));
    let result = session.wait_for(&preview).unwrap();
    let answered = cancelled_at.elapsed();
    assert_eq!(result["outcome"], "cancelled", "{result}");
    assert!(
        result["header"]
            .as_str()
            .unwrap()
            .starts_with("slow_orders · default · cancelled after "),
        "{result}"
    );
    while count_running_queries(marker) > 0 {
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(5),
            "still on the server after {:?}",
            cancelled_at.elapsed()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let gone = cancelled_at.elapsed();
    session.shutdown();
    (answered, gone)
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_cancelled_preview_answers_within_a_second_and_leaves_the_server() {
    let (answered, gone) =
        cancel_over_a_session("lsp-cancel", "select sleep(30) as slept\n", "sleep(30)");
    eprintln!(
        "sleep: answered after {answered:?}, gone from the server after {gone:?}"
    );
    assert!(
        answered < Duration::from_secs(1),
        "answered after {answered:?}"
    );
    assert!(gone < Duration::from_secs(2), "gone after {gone:?}");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_cancelled_join_on_the_leaves_leaves_the_server_within_two_seconds() {
    let model = "select count(*) as s2_heavy_probe\n\
                 from {{ ref('stg_orders') }} a\n\
                 join {{ ref('stg_orders') }} b on a.amount < b.amount\n";
    let (answered, gone) =
        cancel_over_a_session("lsp-cancel-join", model, "s2_heavy_probe");
    eprintln!("join: answered after {answered:?}, gone from the server after {gone:?}");
    assert!(
        answered < Duration::from_secs(2),
        "answered after {answered:?}"
    );
    assert!(gone < Duration::from_secs(2), "gone after {gone:?}");
}

#[test]
fn the_engine_speaks_only_through_our_own_lines() {
    let (project, cache) = prepare_copy("live_shop", "engine-output");
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .args(["compiled", "payment_columns", "--project", text(&project)])
        .args(["--cache-dir", text(&cache)])
        .env_remove("DBT_ALLOW_EXPERIMENTAL_ADAPTERS");
    for name in VARIABLES {
        command.env_remove(name);
    }
    for (name, value) in OFFLINE_PROFILE {
        command.env(name, value);
    }
    let output = command.output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let golden_line = golden("columns-unknown");
    assert_eq!(stderr.matches(&golden_line).count(), 1, "{stderr}");
    for said in [&stdout, &stderr] {
        for word in [
            "Sidecar",
            "compute database",
            "dbt pull",
            "offline placeholder  variable=DBT_ALLOW_EXPERIMENTAL_ADAPTERS",
            "debug:warning",
            "Errors and Warnings",
        ] {
            assert!(!said.contains(word), "{word}: {said}");
        }
    }
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_preview_that_reaches_16_mb_shows_the_rows_read_until_then() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let (project, cache) = prepare_copy("live_shop", "size-limit");
    std::fs::write(
        project.join("models/marts/wide_orders.sql"),
        "select order_id, lpad('', 20000, 'x') as filler\nfrom {{ ref('stg_orders') }}\n",
    )
    .unwrap();
    let mut session = Session::start(&project, &cache);
    session.wait_until_ready();
    let accepted = json!({
        "accepted": {
            "host": std::env::var("SINGLESTORE_HOST").unwrap(),
            "port": std::env::var("SINGLESTORE_PORT").unwrap(),
            "user": std::env::var("SINGLESTORE_USER").unwrap(),
        },
        "driverPath": std::env::var("DBT_S2_DRIVER").unwrap(),
    });
    let id = session.send_request("dbtS2/goLive", accepted);
    session.wait_for(&id).unwrap();
    let uri = format!(
        "file://{}",
        project.join("models/marts/wide_orders.sql").display()
    );
    let preview = session.send_request(
        "dbtS2/previewRows",
        json!({"textDocument": {"uri": uri}, "scope": {"kind": "model"},
               "rowLimit": 5000, "timeoutSeconds": 60, "unsaved": false}),
    );
    let result = session.wait_for(&preview).unwrap();
    session.shutdown();
    assert_eq!(result["outcome"], "rows", "{}", result["problem"]);
    assert_eq!(result["moreRows"], true);
    assert_eq!(result["problem"]["message"], golden("preview-size-limit"));
    let shown = result["page"]["rows"].as_array().unwrap().len();
    assert!(shown > 0 && shown < 5000, "{shown}");
    let header = result["header"].as_str().unwrap();
    let expected_start = format!(
        "wide_orders · default · {} rows, stopped at 16 MB · ",
        group(shown)
    );
    assert!(header.starts_with(&expected_start), "{header}");
    assert!(header.ends_with(" s"), "{header}");
    eprintln!("{header}");
}

fn group(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn explain_previews_counts_what_singlestore_accepts() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let (project, cache) = prepare_copy("live_shop", "explain-previews");
    let report = cache.parent().unwrap().join("report.json");
    let driver = std::env::var("DBT_S2_DRIVER").unwrap();
    let ran = run(
        &[
            "corpus",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
            "--explain-previews",
            "--report",
            text(&report),
            "--driver",
            &driver,
        ],
        Profile::Live,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(
        lines[1].trim(),
        "models: 9 total, 9 resolved, 0 not sent, 0 table missing, 0 not resolved, 9 \
         accepted by SingleStore, 0 rejected",
        "customer_orders computes the unbuilt stg_customers on the fly"
    );
    assert_eq!(
        lines[2].trim(),
        "main-query CTEs: 3 total, 3 resolved, 0 not sent, 0 table missing, 0 not \
         resolved, 3 accepted by SingleStore, 0 rejected"
    );
    assert_eq!(lines[3].trim(), "shapes: limit appended 12");
    assert_eq!(
        lines[4].trim(),
        "statements naming a table without its database: 0"
    );
    assert!(!ran.stdout.contains("stg_") && !ran.stderr.contains("stg_"));
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&report).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let entries: Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(entries["explain_previews"].as_array().unwrap().len(), 12);
    let log = std::fs::read_to_string(cache.join("live/statements.sql")).unwrap();
    assert_eq!(
        log.matches("from information_schema.tables").count(),
        1,
        "one lookup"
    );
    assert_eq!(log.matches("explain json").count(), 12);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_model_in_another_database_reads_unqualified_tables_from_the_session() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let scale = std::env::var("DBT_S2_SCALE_DB").unwrap();
    let (project, cache) = prepare_copy("live_shop", "session-database");
    std::fs::write(
        project.join("models/marts/elsewhere.sql"),
        format!(
            "{{{{ config(database='{scale}') }}}}\nselect order_id, status\nfrom raw_orders\n"
        ),
    )
    .unwrap();
    let compiled = run(
        &[
            "compiled",
            "elsewhere",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
        ],
        Profile::Live,
    );
    assert!(
        compiled.stdout.contains("from raw_orders"),
        "{}",
        compiled.stdout
    );
    let ran = run(
        &[
            "preview",
            "elsewhere",
            "--limit",
            "3",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
        ],
        Profile::Live,
    );
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    let header = ran.stdout.lines().next().unwrap();
    assert!(
        header.starts_with("elsewhere · default · 3 rows, more exist · "),
        "{header}"
    );
    let log = std::fs::read_to_string(cache.join("live/statements.sql")).unwrap();
    let database = std::env::var("SINGLESTORE_DB").unwrap();
    assert!(
        log.contains(&format!(
            "where table_schema = '{database}' and lower(table_name) in ('raw_orders')"
        )),
        "the lookup asks the session's database"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_model_reading_the_engines_own_tables_in_their_own_case_previews_rows() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let database = std::env::var("SINGLESTORE_DB").unwrap();
    let (project, cache) = prepare_copy("live_shop", "information-schema");
    std::fs::write(
        project.join("models/marts/known_tables.sql"),
        format!(
            "select table_name, table_type\nfrom information_schema.TABLES\n\
             where table_schema = '{database}' and table_name = 'raw_orders'\n"
        ),
    )
    .unwrap();
    let ran = run(
        &[
            "preview",
            "known_tables",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
        ],
        Profile::Live,
    );
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    let header = ran.stdout.lines().next().unwrap();
    assert!(
        header.starts_with("known_tables · default · 1 row · "),
        "{header}"
    );
    let log = std::fs::read_to_string(cache.join("live/statements.sql")).unwrap();
    assert!(
        log.contains(
            "where table_schema = 'information_schema' and lower(table_name) in ('tables')"
        ),
        "{log}"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_source_on_an_engine_table_declared_in_lowercase_gets_its_columns() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let (project, cache) = prepare_copy("live_shop", "information-schema-source");
    let sources = std::fs::read_to_string(project.join("models/sources.yml")).unwrap();
    let engine_source = "  - name: engine\n    database: information_schema\n    \
                         schema: information_schema\n    tables:\n      - name: tables\n";
    std::fs::write(
        project.join("models/sources.yml"),
        format!("{sources}{engine_source}"),
    )
    .unwrap();
    let report = cache.parent().unwrap().join("report.md");
    let ran = run(
        &[
            "sync",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
            "--report",
            text(&report),
        ],
        Profile::Live,
    );
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    assert!(
        ran.stdout
            .starts_with("6 tables asked for, 5 found, 1 not found."),
        "only raw_regions is missing: {}",
        ran.stdout
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_table_named_in_the_wrong_case_is_sent_and_the_engine_answers() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let database = std::env::var("SINGLESTORE_DB").unwrap();
    let (project, cache) = prepare_copy("live_shop", "wrong-case");
    std::fs::write(
        project.join("models/marts/shouting.sql"),
        format!("select order_id\nfrom {database}.RAW_ORDERS\n"),
    )
    .unwrap();
    let ran = run(
        &[
            "preview",
            "shouting",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
        ],
        Profile::Live,
    );
    assert_eq!(ran.code, 1, "{}{}", ran.stdout, ran.stderr);
    let header = ran.stdout.lines().next().unwrap();
    assert!(
        header.starts_with("shouting · default · failed after "),
        "{header}"
    );
    assert!(ran.stderr.contains("(SingleStore 1146)"), "{}", ran.stderr);
}

const OPTED_OUT: &str = "{{ config(materialized='incremental', full_refresh=false) }}

select order_id, ordered_at
from {{ ref('stg_orders') }}
{% if is_incremental() %}
where ordered_at > (select max(ordered_at) from {{ this }})
{% endif %}
";

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_model_that_opts_out_of_full_refresh_previews_its_first_build_while_unbuilt() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let (project, cache) = prepare_copy("live_shop", "opted-out");
    std::fs::write(project.join("models/marts/opted_out.sql"), OPTED_OUT).unwrap();
    let ran = run(
        &[
            "preview",
            "opted_out",
            "--limit",
            "3",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
        ],
        Profile::Live,
    );
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    let header = ran.stdout.lines().next().unwrap();
    assert!(
        header
            .starts_with("opted_out · default · full refresh · 3 rows, more exist · "),
        "{header}"
    );

    let refused = run(
        &[
            "preview",
            "opted_out",
            "--variant",
            "incremental",
            "--project",
            text(&project),
            "--cache-dir",
            text(&cache),
        ],
        Profile::Live,
    );
    assert_eq!(refused.code, 1, "{}{}", refused.stdout, refused.stderr);
    let database = std::env::var("SINGLESTORE_DB").unwrap();
    let said: Vec<&str> = refused.stderr.trim_end().lines().collect();
    assert_eq!(
        said[said.len() - 2..].join("\n"),
        format!(
            "Cannot preview opted_out as an incremental run: it is not built on target \
             default (no table {database}.opted_out), so there is no table to run \
             incrementally against.\ndbt run --select opted_out"
        )
    );
}
