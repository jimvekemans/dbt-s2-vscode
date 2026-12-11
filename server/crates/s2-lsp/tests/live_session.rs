//! Scripted LSP sessions on `fixtures/live_shop` that go live on a fake warehouse
//! holding the tables of `fixtures/live/warehouse/20_shop.sql`. No database is used.
//!
//! A plain `main` instead of the test harness: the profile's variables must be in the
//! environment before any thread exists, and the engine allows one project at a time
//! per process. One test runs this program again as a fresh process.

use std::collections::VecDeque;
use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use arrow::array::{StringArray, UInt64Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use lsp_server::{Message, Notification, Request, RequestId};
use s2_catalog::RelationKey;
use s2_engine::{ConnectionStatus, EngineOptions, gather_offline_environment};
use s2_lsp::{ConnectRequest, ResolvedTarget, SharedBuildError, WarehouseConnector};
use s2_warehouse::{
    CancelOutcome, Channel, ConnectionDetails, FakeAnswer, FakeWarehouse, QueryLimits,
    QueryResult, ReadOnlySql, ResultShape, SettingValue, StoppedBy, Warehouse,
    WarehouseError, list_columns_statement,
};
use serde_json::{Value, json};

const PASSWORD: &str = "fake-pass-91c3";
const DATABASE: &str = "dbt_s2_fixture";
/// Run only the fresh-process half, with the project and cache it names.
const FRESH_PROCESS: &str = "DBT_S2_TEST_FRESH_PROCESS";

type Test = (&'static str, fn());

const TESTS: [Test; 67] = [
    (
        "nothing_connects_before_an_explicit_go_live",
        nothing_connects_before_an_explicit_go_live,
    ),
    (
        "status_reports_offline_connecting_live_failed",
        status_reports_offline_connecting_live_failed,
    ),
    (
        "go_live_reads_the_warehouse_columns_and_every_column_becomes_certain",
        go_live_reads_the_warehouse_columns_and_every_column_becomes_certain,
    ),
    (
        "a_fresh_offline_process_keeps_every_column_certain",
        a_fresh_offline_process_keeps_every_column_certain,
    ),
    (
        "going_live_needs_the_accepted_host_port_and_user",
        going_live_needs_the_accepted_host_port_and_user,
    ),
    (
        "preview_rows_of_a_model_and_a_cte",
        preview_rows_of_a_model_and_a_cte,
    ),
    (
        "preview_of_a_model_whose_upstream_is_not_built_sends_nothing",
        preview_of_a_model_whose_upstream_is_not_built_sends_nothing,
    ),
    (
        "a_missing_upstream_is_computed_on_the_fly",
        a_missing_upstream_is_computed_on_the_fly,
    ),
    (
        "a_missing_upstream_uses_the_shared_build",
        a_missing_upstream_uses_the_shared_build,
    ),
    ("preview_fails_while_offline", preview_fails_while_offline),
    (
        "a_failing_shared_build_is_asked_once",
        a_failing_shared_build_is_asked_once,
    ),
    (
        "a_cancel_stops_the_look_up_of_the_shared_build",
        a_cancel_stops_the_look_up_of_the_shared_build,
    ),
    (
        "a_look_up_of_the_shared_build_is_not_started_for_a_cancelled_request",
        a_look_up_of_the_shared_build_is_not_started_for_a_cancelled_request,
    ),
    (
        "a_clean_check_feeds_the_engine_types_to_hover",
        a_clean_check_feeds_the_engine_types_to_hover,
    ),
    (
        "engine_types_go_when_a_model_computed_on_the_fly_changes",
        engine_types_go_when_a_model_computed_on_the_fly_changes,
    ),
    (
        "engine_types_go_when_the_target_changes",
        engine_types_go_when_the_target_changes,
    ),
    (
        "engine_types_of_a_check_that_ends_after_the_connection_changed_are_not_kept",
        engine_types_of_a_check_that_ends_after_the_connection_changed_are_not_kept,
    ),
    (
        "a_rejected_check_is_placed_on_the_template",
        a_rejected_check_is_placed_on_the_template,
    ),
    (
        "an_unknown_column_is_placed_on_the_reference_the_engine_names",
        an_unknown_column_is_placed_on_the_reference_the_engine_names,
    ),
    (
        "an_error_in_a_model_computed_on_the_fly_says_so",
        an_error_in_a_model_computed_on_the_fly_says_so,
    ),
    (
        "a_refused_name_that_the_checked_model_also_has_is_found_upstream",
        a_refused_name_that_the_checked_model_also_has_is_found_upstream,
    ),
    (
        "lineage_differing_from_the_warehouse_is_said",
        lineage_differing_from_the_warehouse_is_said,
    ),
    (
        "a_check_or_plan_whose_save_is_not_read_sends_nothing",
        a_check_or_plan_whose_save_is_not_read_sends_nothing,
    ),
    (
        "a_request_waiting_for_a_save_that_does_not_compile_is_refused",
        a_request_waiting_for_a_save_that_does_not_compile_is_refused,
    ),
    (
        "a_request_asked_after_the_read_failed_is_refused_at_once",
        a_request_asked_after_the_read_failed_is_refused_at_once,
    ),
    (
        "a_request_whose_second_save_is_being_read_keeps_waiting",
        a_request_whose_second_save_is_being_read_keeps_waiting,
    ),
    (
        "a_request_waiting_when_the_project_cannot_be_read_is_refused_at_once",
        a_request_waiting_when_the_project_cannot_be_read_is_refused_at_once,
    ),
    (
        "a_check_publishes_its_problems_for_the_sql_it_checked",
        a_check_publishes_its_problems_for_the_sql_it_checked,
    ),
    (
        "a_newer_save_cancels_the_older_check",
        a_newer_save_cancels_the_older_check,
    ),
    (
        "a_check_asked_before_the_save_notification_waits_for_it",
        a_check_asked_before_the_save_notification_waits_for_it,
    ),
    (
        "a_scratch_select_runs_through_the_guard",
        a_scratch_select_runs_through_the_guard,
    ),
    (
        "run_statement_answers_only_for_scratch_sql",
        run_statement_answers_only_for_scratch_sql,
    ),
    (
        "a_scratch_statement_runs_on_another_target_over_its_own_connection",
        a_scratch_statement_runs_on_another_target_over_its_own_connection,
    ),
    (
        "live_requests_after_shutdown_are_refused",
        live_requests_after_shutdown_are_refused,
    ),
    (
        "a_scratch_run_quotes_the_names_the_project_gives",
        a_scratch_run_quotes_the_names_the_project_gives,
    ),
    (
        "two_dashes_before_a_digit_are_no_comment_in_a_scratch_file",
        two_dashes_before_a_digit_are_no_comment_in_a_scratch_file,
    ),
    (
        "a_scratch_table_that_is_not_there_says_which_model_or_source_it_is",
        a_scratch_table_that_is_not_there_says_which_model_or_source_it_is,
    ),
    (
        "a_scratch_write_is_refused_with_its_reason",
        a_scratch_write_is_refused_with_its_reason,
    ),
    (
        "a_selection_runs_exactly_its_text",
        a_selection_runs_exactly_its_text,
    ),
    (
        "a_file_runs_its_statements_in_order",
        a_file_runs_its_statements_in_order,
    ),
    (
        "a_refused_statement_is_not_sent_and_the_run_goes_on",
        a_refused_statement_is_not_sent_and_the_run_goes_on,
    ),
    (
        "an_engine_error_keeps_its_code_and_the_run_goes_on",
        an_engine_error_keeps_its_code_and_the_run_goes_on,
    ),
    (
        "cancel_stops_the_rest_of_the_run",
        cancel_stops_the_rest_of_the_run,
    ),
    (
        "a_new_run_replaces_the_running_one",
        a_new_run_replaces_the_running_one,
    ),
    (
        "the_101st_statement_stops_the_whole_run_before_it_starts",
        the_101st_statement_stops_the_whole_run_before_it_starts,
    ),
    (
        "the_run_stops_keeping_results_at_its_size_limit",
        the_run_stops_keeping_results_at_its_size_limit,
    ),
    (
        "a_statement_cut_by_what_is_left_of_the_run_names_the_runs_limit",
        a_statement_cut_by_what_is_left_of_the_run_names_the_runs_limit,
    ),
    (
        "a_lost_connection_stops_the_run",
        a_lost_connection_stops_the_run,
    ),
    (
        "another_target_is_asked_about_once_per_run",
        another_target_is_asked_about_once_per_run,
    ),
    (
        "an_explain_or_profile_on_unsaved_changes_says_it_ran_the_saved_file",
        an_explain_or_profile_on_unsaved_changes_says_it_ran_the_saved_file,
    ),
    (
        "the_explain_tree_flags_repartition_and_broadcast",
        the_explain_tree_flags_repartition_and_broadcast,
    ),
    (
        "profile_asks_first_with_the_estimate",
        profile_asks_first_with_the_estimate,
    ),
    (
        "a_plan_is_read_up_to_a_thousand_steps_deep",
        a_plan_is_read_up_to_a_thousand_steps_deep,
    ),
    (
        "a_profile_runs_only_what_was_explained",
        a_profile_runs_only_what_was_explained,
    ),
    (
        "a_profile_after_an_upstream_model_computed_on_the_fly_changed_says_so",
        a_profile_after_an_upstream_model_computed_on_the_fly_changed_says_so,
    ),
    (
        "a_profile_asked_on_another_connection_is_refused",
        a_profile_asked_on_another_connection_is_refused,
    ),
    (
        "a_profile_past_the_time_limit_is_stopped",
        a_profile_past_the_time_limit_is_stopped,
    ),
    (
        "a_crash_while_answering_costs_one_answer",
        a_crash_while_answering_costs_one_answer,
    ),
    (
        "a_replaced_profile_sends_nothing",
        a_replaced_profile_sends_nothing,
    ),
    (
        "preview_right_after_a_save_runs_the_saved_text",
        preview_right_after_a_save_runs_the_saved_text,
    ),
    (
        "preview_is_answered_later_while_hover_stays_fast",
        preview_is_answered_later_while_hover_stays_fast,
    ),
    (
        "new_preview_replaces_the_running_one",
        new_preview_replaces_the_running_one,
    ),
    (
        "go_offline_cancels_the_running_preview",
        go_offline_cancels_the_running_preview,
    ),
    (
        "preview_lenses_appear_only_while_live",
        preview_lenses_appear_only_while_live,
    ),
    (
        "forget_warehouse_columns_traces_from_yaml_again",
        forget_warehouse_columns_traces_from_yaml_again,
    ),
    (
        "going_offline_closes_the_editors_warehouse_and_that_of_every_other_target",
        going_offline_closes_the_editors_warehouse_and_that_of_every_other_target,
    ),
    (
        "refactor_file_while_live_asks_singlestore_and_a_check_it_refuses_does_not_block_it",
        refactor_file_while_live_asks_singlestore_and_a_check_it_refuses_does_not_block_it,
    ),
];

fn main() {
    for (name, value) in [
        ("SINGLESTORE_HOST", "127.0.0.1"),
        ("SINGLESTORE_PORT", "3306"),
        ("SINGLESTORE_USER", "dbt_s2_dev"),
        ("SINGLESTORE_PASS", PASSWORD),
        ("SINGLESTORE_DB", DATABASE),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    let placeholders =
        gather_offline_environment(&EngineOptions::for_project(&fixture()))
            .expect("fixture environment");
    for placeholder in &placeholders {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    if let Ok(folders) = std::env::var(FRESH_PROCESS) {
        let (project, cache) = folders.split_once('\n').expect("project and cache");
        serve_the_kept_columns_offline(Path::new(project), Path::new(cache));
        return;
    }

    let filter = std::env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-'));
    let selected: Vec<&Test> = TESTS
        .iter()
        .filter(|(name, _)| {
            filter
                .as_ref()
                .is_none_or(|filter| name.contains(filter.as_str()))
        })
        .collect();
    println!("\nrunning {} tests", selected.len());
    let mut failed = Vec::new();
    for (name, test) in &selected {
        let outcome = catch_unwind(AssertUnwindSafe(test));
        println!(
            "test {name} ... {}",
            if outcome.is_ok() { "ok" } else { "FAILED" }
        );
        if outcome.is_err() {
            failed.push(*name);
        }
    }
    let _ = std::fs::remove_dir_all(scratch_root());
    let passed = selected.len() - failed.len();
    let verdict = if failed.is_empty() { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {verdict}. {passed} passed; {} failed\n",
        failed.len()
    );
    if !failed.is_empty() {
        println!("failures: {failed:?}");
        std::process::exit(101);
    }
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-lsp-live-tests-{}", std::process::id()))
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

// ----------------------------------------------------------------------------------
// The fake warehouse
// ----------------------------------------------------------------------------------

/// Name, `column_type`, nullable.
type ColumnRow = (&'static str, &'static str, bool);
type TableRows = (&'static str, &'static [ColumnRow]);

const WAREHOUSE: [TableRows; 4] = [
    (
        "raw_customers",
        &[
            ("customer_id", "bigint(20)", false),
            ("name", "varchar(100)", true),
            ("region", "varchar(20)", true),
            ("signed_up", "date", true),
            ("updated_at", "datetime(6)", true),
        ],
    ),
    (
        "raw_orders",
        &[
            ("order_id", "bigint(20)", false),
            ("customer_id", "bigint(20)", false),
            ("amount", "decimal(18,2)", true),
            ("status", "varchar(20)", true),
            ("ordered_at", "datetime(6)", true),
            ("note", "text", true),
        ],
    ),
    (
        "raw_payments",
        &[
            ("payment_id", "bigint(20)", false),
            ("order_id", "bigint(20)", false),
            ("paid_amount", "decimal(18,2)", true),
            ("method", "varchar(20)", true),
            ("paid_at", "datetime(6)", true),
        ],
    ),
    (
        "raw_payments_archive",
        &[
            ("payment_id", "bigint(20)", false),
            ("order_id", "bigint(20)", false),
            ("paid_amount", "decimal(18,2)", true),
            ("method", "varchar(20)", true),
            ("paid_at", "datetime(6)", true),
            ("archived_at", "datetime(6)", true),
        ],
    ),
];

fn columns_batch() -> RecordBatch {
    let mut rows = Vec::new();
    for (table, columns) in WAREHOUSE {
        for (position, (name, column_type, nullable)) in columns.iter().enumerate() {
            rows.push((
                table,
                *name,
                position as u64 + 1,
                *column_type,
                if *nullable { "YES" } else { "NO" },
            ));
        }
    }
    let text = |name: &str| Field::new(name, DataType::Utf8, false);
    let schema = Schema::new(vec![
        text("TABLE_SCHEMA"),
        text("TABLE_NAME"),
        text("COLUMN_NAME"),
        Field::new("ORDINAL_POSITION", DataType::UInt64, false),
        text("COLUMN_TYPE"),
        text("IS_NULLABLE"),
    ]);
    let strings = |values: Vec<&str>| Arc::new(StringArray::from(values));
    RecordBatch::try_new(
        Arc::new(schema),
        vec![
            strings(rows.iter().map(|_| DATABASE).collect()),
            strings(rows.iter().map(|row| row.0).collect()),
            strings(rows.iter().map(|row| row.1).collect()),
            Arc::new(UInt64Array::from(
                rows.iter().map(|row| row.2).collect::<Vec<_>>(),
            )),
            strings(rows.iter().map(|row| row.3).collect()),
            strings(rows.iter().map(|row| row.4).collect()),
        ],
    )
    .unwrap()
}

/// The relations live_shop syncs: its four sources and the table its macro asks about.
fn shop_warehouse() -> FakeWarehouse {
    let relations: Vec<RelationKey> = [
        "raw_customers",
        "raw_orders",
        "raw_payments",
        "raw_payments_archive",
        "raw_regions",
    ]
    .iter()
    .map(|table| RelationKey::new(DATABASE, table))
    .collect();
    let statement = list_columns_statement(&relations).remove(0);
    FakeWarehouse::new()
        .answer(statement.as_str(), FakeAnswer::Rows(vec![columns_batch()]))
}

/// A connection to the fake that notes when it was closed.
struct SharedShop {
    shop: Arc<ShopWarehouse>,
    closed: Arc<AtomicBool>,
}

impl Warehouse for SharedShop {
    fn query(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
        limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError> {
        self.shop.query(statement, channel, limits)
    }

    fn describe(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
    ) -> Result<ResultShape, WarehouseError> {
        self.shop.describe(statement, channel)
    }

    fn cancel_running(
        &self,
        channel: Channel,
    ) -> Result<CancelOutcome, WarehouseError> {
        self.shop.cancel_running(channel)
    }

    fn close(&self) -> Result<(), WarehouseError> {
        self.closed.store(true, Ordering::SeqCst);
        self.shop.close()
    }
}

/// Connects to the fake, or fails with the next queued error.
struct FakeConnector {
    warehouse: Arc<ShopWarehouse>,
    failures: Mutex<VecDeque<WarehouseError>>,
    connects: AtomicUsize,
    /// One flag per connection made, in order: set when that connection was closed.
    closed: Mutex<Vec<Arc<AtomicBool>>>,
    /// Targets whose shared build was asked for.
    shared_asks: Mutex<Vec<String>>,
    /// Targets a statement was to run on, resolved.
    resolved: Mutex<Vec<String>>,
}

impl FakeConnector {
    fn new() -> Arc<FakeConnector> {
        Arc::new(FakeConnector {
            warehouse: Arc::new(ShopWarehouse::new()),
            failures: Mutex::new(VecDeque::new()),
            connects: AtomicUsize::new(0),
            closed: Mutex::new(Vec::new()),
            shared_asks: Mutex::new(Vec::new()),
            resolved: Mutex::new(Vec::new()),
        })
    }

    fn fail_next(&self, error: WarehouseError) {
        self.failures.lock().unwrap().push_back(error);
    }

    fn connects(&self) -> usize {
        self.connects.load(Ordering::SeqCst)
    }

    /// For each connection made, in order: whether it was closed.
    fn closed(&self) -> Vec<bool> {
        let flags = self.closed.lock().unwrap();
        flags
            .iter()
            .map(|flag| flag.load(Ordering::SeqCst))
            .collect()
    }
}

impl WarehouseConnector for FakeConnector {
    fn connect(
        &self,
        request: &ConnectRequest,
    ) -> Result<Arc<dyn Warehouse>, WarehouseError> {
        self.connects.fetch_add(1, Ordering::SeqCst);
        assert_eq!(request.details.address(), "127.0.0.1:3306");
        if let Some(error) = self.failures.lock().unwrap().pop_front() {
            return Err(error);
        }
        let closed = Arc::new(AtomicBool::new(false));
        self.closed.lock().unwrap().push(closed.clone());
        let shared = SharedShop {
            shop: self.warehouse.clone(),
            closed,
        };
        let logged =
            s2_warehouse::LoggedWarehouse::new(shared, request.statement_log.clone());
        Ok(Arc::new(logged))
    }

    fn read_shared_build(
        &self,
        request: &s2_lsp::SharedBuildRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<s2_live::SharedBuild, SharedBuildError> {
        self.shared_asks
            .lock()
            .unwrap()
            .push(request.target.clone());
        if request.target == "slow" {
            let started = Instant::now();
            while !cancelled() && started.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
            return Err(SharedBuildError::Failed {
                target: request.target.clone(),
                said: "the look-up ended".into(),
            });
        }
        if request.target == "broken" {
            return Err(SharedBuildError::Failed {
                target: request.target.clone(),
                said: "no such target".into(),
            });
        }
        Ok(prepare_nightly_build(&request.target))
    }

    /// Target `locked` needs a variable; any other connects where the live one does
    /// and holds `stg_customers` as `nightly_stg_customers`.
    fn resolve_target(
        &self,
        request: &s2_lsp::SharedBuildRequest,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<ResolvedTarget, SharedBuildError> {
        self.resolved.lock().unwrap().push(request.target.clone());
        let build = prepare_nightly_build(&request.target);
        let text = |value: &str| SettingValue::Text(value.to_string());
        let details = ConnectionDetails::for_target("live_shop", &request.target)
            .with_setting("host", text("127.0.0.1"))
            .with_setting("port", SettingValue::Number("3306".to_string()))
            .with_setting("user", text("dbt_s2_dev"))
            .with_setting("password", text(PASSWORD))
            .with_setting("database", text(DATABASE));
        let connection = match request.target.as_str() {
            "locked" => {
                ConnectionStatus::NeedsVariables(vec!["LOCKED_PASS".to_string()])
            }
            _ => ConnectionStatus::Ready(details),
        };
        Ok(ResolvedTarget { build, connection })
    }
}

/// The project built under `target`, as far as `stg_customers` goes.
fn prepare_nightly_build(target: &str) -> s2_live::SharedBuild {
    let id = s2_project::NodeId("model.live_shop.stg_customers".to_string());
    let relation = RelationKey::new(DATABASE, "nightly_stg_customers");
    s2_live::SharedBuild {
        target: target.to_string(),
        relations: [(id, relation)].into(),
    }
}

/// The fixture warehouse: column lists from the fake; table lists of the tables
/// `fixture-warehouse.sh up` builds; three rows for any preview; a statement holding
/// `sleep(` runs until cancelled.
/// Cancelled yet, and its wake-up.
type Run = (Mutex<bool>, Condvar);

struct ShopWarehouse {
    columns: FakeWarehouse,
    sent: Mutex<Vec<(Channel, String)>>,
    /// Statements that run until cancelled, a check of the same text included.
    running: Mutex<Vec<Arc<Run>>>,
    /// Statements whose columns were asked for.
    described: Mutex<Vec<String>>,
    /// A table dropped since the lookup said it exists.
    dropped: Mutex<Option<String>>,
    /// A table the rows of a statement cannot be read from, though a check is not refused.
    unreadable: Mutex<Option<String>>,
    /// Whether a description of a statement holding `hold_here` may end.
    gate: Run,
    /// The size limit each scratch statement was sent with, in order.
    byte_limits: Mutex<Vec<usize>>,
}

const BUILT: [&str; 11] = [
    "nightly_stg_customers",
    "raw_customers",
    "raw_orders",
    "raw_payments",
    "raw_payments_archive",
    "stg_orders",
    "stg_payments",
    "order_payments",
    "daily_revenue",
    "orders_incremental",
    "payment_columns",
];

impl ShopWarehouse {
    fn new() -> ShopWarehouse {
        ShopWarehouse {
            columns: shop_warehouse(),
            sent: Mutex::new(Vec::new()),
            running: Mutex::new(Vec::new()),
            described: Mutex::new(Vec::new()),
            dropped: Mutex::new(None),
            unreadable: Mutex::new(None),
            gate: (Mutex::new(false), Condvar::new()),
            byte_limits: Mutex::new(Vec::new()),
        }
    }

    fn open_gate(&self) {
        *self.gate.0.lock().unwrap() = true;
        self.gate.1.notify_all();
    }

    fn sent(&self) -> Vec<(Channel, String)> {
        self.sent.lock().unwrap().clone()
    }

    fn table_rows(sql: &str) -> RecordBatch {
        let found: Vec<&str> = BUILT
            .iter()
            .copied()
            .filter(|table| sql.contains(&format!("'{table}'")))
            .collect();
        let text = |name: &str| Field::new(name, DataType::Utf8, false);
        let schema = Schema::new(vec![
            text("TABLE_SCHEMA"),
            text("TABLE_NAME"),
            text("TABLE_TYPE"),
        ]);
        RecordBatch::try_new(
            Arc::new(schema),
            vec![
                Arc::new(StringArray::from(vec![DATABASE; found.len()])),
                Arc::new(StringArray::from(found.clone())),
                Arc::new(StringArray::from(vec!["VIEW"; found.len()])),
            ],
        )
        .unwrap()
    }

    fn one_text(text: &str) -> RecordBatch {
        let schema = Schema::new(vec![Field::new("plan", DataType::Utf8, false)]);
        RecordBatch::try_new(
            Arc::new(schema),
            vec![Arc::new(StringArray::from(vec![text]))],
        )
        .unwrap()
    }

    fn three_rows() -> RecordBatch {
        let schema = Schema::new(vec![
            Field::new("order_id", DataType::UInt64, false),
            Field::new("note", DataType::Utf8, true),
        ]);
        RecordBatch::try_new(
            Arc::new(schema),
            vec![
                Arc::new(UInt64Array::from(vec![1, 2, 3])),
                Arc::new(StringArray::from(vec![
                    Some("x".repeat(2_500)),
                    None,
                    Some(String::new()),
                ])),
            ],
        )
        .unwrap()
    }

    /// A statement holding `linger` takes half a second more to end once cancelled.
    fn run_until_cancelled(&self, sql: &str, limits: &QueryLimits) -> WarehouseError {
        let run = Arc::new((Mutex::new(false), Condvar::new()));
        self.running.lock().unwrap().push(run.clone());
        let started = Instant::now();
        let mut cancelled = run.0.lock().unwrap();
        while !*cancelled && started.elapsed() < limits.timeout {
            let left = limits.timeout.saturating_sub(started.elapsed());
            cancelled = run.1.wait_timeout(cancelled, left).unwrap().0;
        }
        let was_cancelled = *cancelled;
        drop(cancelled);
        self.running
            .lock()
            .unwrap()
            .retain(|running| !Arc::ptr_eq(running, &run));
        if was_cancelled && sql.contains("linger") {
            std::thread::sleep(Duration::from_millis(500));
        }
        match was_cancelled {
            true => WarehouseError::Cancelled,
            false => WarehouseError::TimedOut {
                after: started.elapsed(),
            },
        }
    }
}

impl Warehouse for ShopWarehouse {
    fn query(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
        limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError> {
        let sql = statement.as_str();
        if sql.contains("information_schema.columns") {
            let result = self.columns.query(statement, channel, limits);
            self.sent.lock().unwrap().push((channel, sql.to_string()));
            return result;
        }
        self.sent.lock().unwrap().push((channel, sql.to_string()));
        let unreadable = self.unreadable.lock().unwrap().clone();
        if let Some(table) = unreadable.filter(|table| sql.contains(table.as_str())) {
            return Err(WarehouseError::Rejected {
                code: 1146,
                sqlstate: "42S02".to_string(),
                message: format!("Table '{DATABASE}.{table}' doesn't exist"),
            });
        }
        assert!(
            !sql.contains("crash_here"),
            "the fake warehouse crashed on purpose"
        );
        if sql.contains("nosuch_col") {
            return Err(WarehouseError::Rejected {
                code: 1054,
                sqlstate: "42S22".to_string(),
                message: "Unknown column 'nosuch_col' in 'field list'".to_string(),
            });
        }
        if sql.contains("drop_connection") {
            return Err(WarehouseError::Unreachable {
                address: "127.0.0.1:3306".to_string(),
                reason: "reset by peer".to_string(),
            });
        }
        if let Some(size) = sql.split("big_result_").nth(1) {
            // `big_result_50`: a result that holds 50 MiB, whatever the limits say;
            // `big_result_50_cut`: one of 50 MiB that is read up to the byte limit.
            let mebibytes: usize = size
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap();
            self.byte_limits.lock().unwrap().push(limits.max_bytes);
            let whole = mebibytes * 1024 * 1024;
            let (bytes, stopped_by) =
                match size.contains("_cut") && whole > limits.max_bytes {
                    true => (limits.max_bytes, StoppedBy::ByteCap),
                    false => (whole, StoppedBy::EndOfResult),
                };
            let batch = Self::three_rows();
            return Ok(QueryResult {
                schema: batch.schema(),
                rows: batch.num_rows(),
                bytes,
                batches: vec![batch],
                stopped_by,
                elapsed: Duration::from_millis(400),
            });
        }
        let batch = match sql {
            _ if sql.contains("information_schema.tables") => Self::table_rows(sql),
            _ if sql.starts_with("explain json ") && sql.contains("deep_plan_") => {
                let steps = sql
                    .split("deep_plan_")
                    .nth(1)
                    .and_then(|rest| rest.split('\'').next())
                    .and_then(|steps| steps.parse().ok())
                    .unwrap_or(1);
                Self::one_text(&nested_plan(steps))
            }
            _ if sql.starts_with("explain json ") => {
                Self::one_text(&plan_fixture("explain"))
            }
            _ if sql.starts_with("profile ") && sql.contains("sleep(") => {
                return Err(self.run_until_cancelled(sql, limits));
            }
            _ if sql == "show profile json" => Self::one_text(&plan_fixture("profile")),
            _ if sql.contains("sleep(") => {
                return Err(self.run_until_cancelled(sql, limits));
            }
            _ => Self::three_rows(),
        };
        Ok(QueryResult {
            schema: batch.schema(),
            rows: batch.num_rows(),
            bytes: batch.get_array_memory_size(),
            batches: vec![batch],
            stopped_by: StoppedBy::EndOfResult,
            elapsed: Duration::from_millis(400),
        })
    }

    /// The checks' answers: rejections for the statements the tests write, the
    /// columns of stg_orders and stg_payments (with one more than lineage traces).
    fn describe(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
    ) -> Result<ResultShape, WarehouseError> {
        let sql = statement.as_str();
        self.described.lock().unwrap().push(sql.to_string());
        let rejected = |code: i32, message: &str| WarehouseError::Rejected {
            code,
            sqlstate: "42000".to_string(),
            message: message.to_string(),
        };
        let dropped = self.dropped.lock().unwrap().clone();
        if let Some(table) = dropped.filter(|table| sql.contains(table.as_str())) {
            let message = format!("Table '{DATABASE}.{table}' doesn't exist");
            return Err(rejected(1146, &message));
        }
        if sql.contains("sleep(") {
            return Err(self.run_until_cancelled(sql, &QueryLimits::preview()));
        }
        if sql.contains("linger") {
            std::thread::sleep(Duration::from_millis(1_500));
        }
        if sql.contains("hold_here") {
            let started = Instant::now();
            let mut open = self.gate.0.lock().unwrap();
            while !*open && started.elapsed() < Duration::from_secs(20) {
                open = self
                    .gate
                    .1
                    .wait_timeout(open, Duration::from_millis(100))
                    .unwrap()
                    .0;
            }
        }
        if sql.contains("nosuch_up") {
            return Err(rejected(1054, "Unknown column 'nosuch_up' in 'field list'"));
        }
        if sql.contains("x.region") {
            return Err(rejected(1054, "Unknown column 'x.region' in 'field list'"));
        }
        if sql.contains("o.region") {
            return Err(rejected(1054, "Unknown column 'o.region' in 'field list'"));
        }
        if sql.contains("statuss") {
            return Err(rejected(1054, "Unknown column 'statuss' in 'field list'"));
        }
        if sql.contains("state_name") {
            let message = "You have an error in your SQL syntax; check the manual that \
                           corresponds to your MySQL server version for the right syntax \
                           to use near 'state_name\nfrom `dbt_s2_fixture`.`raw_orders`' at \
                           line 6";
            return Err(rejected(1064, message));
        }
        let engine = |name: &str, data_type: DataType, engine_type: &str| {
            Field::new(name, data_type, true).with_metadata(
                [(
                    "sql.database_type_name".to_string(),
                    engine_type.to_string(),
                )]
                .into(),
            )
        };
        let fields = match sql {
            _ if sql.contains("__s2__stg_customers") => vec![
                engine("region", DataType::Utf8, "MEDIUMTEXT"),
                engine("orders", DataType::Int64, "BIGINT"),
                engine("amount", DataType::Decimal128(20, 4), "DECIMAL"),
            ],
            _ if sql.contains("raw_orders") => vec![
                engine("order_id", DataType::Int64, "BIGINT"),
                engine("customer_id", DataType::Int64, "BIGINT"),
                engine("amount", DataType::Decimal128(20, 4), "DECIMAL").with_metadata(
                    [
                        ("sql.database_type_name", "DECIMAL"),
                        ("sql.precision", "20"),
                        ("sql.scale", "4"),
                    ]
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .into(),
                ),
                engine("status", DataType::Utf8, "VARCHAR"),
                engine("ordered_at", DataType::Utf8, "DATETIME"),
            ],
            _ if sql.contains("raw_payments") => vec![
                engine("payment_id", DataType::Int64, "BIGINT"),
                engine("order_id", DataType::Int64, "BIGINT"),
                engine("paid_amount", DataType::Decimal128(18, 2), "DECIMAL"),
                engine("method", DataType::Utf8, "VARCHAR"),
                engine("paid_at", DataType::Utf8, "DATETIME"),
                engine("note", DataType::Utf8, "TEXT"),
            ],
            _ => return self.columns.describe(statement, channel),
        };
        Ok(ResultShape {
            schema: Arc::new(Schema::new(fields)),
        })
    }

    fn cancel_running(
        &self,
        channel: Channel,
    ) -> Result<CancelOutcome, WarehouseError> {
        if channel != Channel::Interactive {
            return Ok(CancelOutcome::NothingRunning);
        }
        let running = self.running.lock().unwrap().clone();
        if running.is_empty() {
            return Ok(CancelOutcome::NothingRunning);
        }
        for run in running {
            *run.0.lock().unwrap() = true;
            run.1.notify_all();
        }
        Ok(CancelOutcome::Cancelled)
    }

    fn close(&self) -> Result<(), WarehouseError> {
        self.cancel_running(Channel::Interactive)?;
        Ok(())
    }
}

// ----------------------------------------------------------------------------------
// The client
// ----------------------------------------------------------------------------------

struct Client {
    project: PathBuf,
    cache: PathBuf,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
    notifications: Vec<Notification>,
    /// Answers that arrived while another was awaited.
    answers: Vec<(RequestId, Result<Value, String>)>,
    /// Methods of the requests the server sent.
    requests: Vec<String>,
    server: Option<JoinHandle<()>>,
}

impl Client {
    /// Serves `project` with `cache`; both are made when missing.
    fn start_in(
        scratch: &Path,
        project: &Path,
        cache: &Path,
        connector: Arc<dyn WarehouseConnector>,
    ) -> Client {
        if !project.exists() {
            copy_directory(&fixture(), project);
        }
        std::fs::create_dir_all(scratch).unwrap();
        let socket = scratch.join("lsp.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let session = s2_lsp::connect_to_pipe(&socket).unwrap();
            session.serve(&[], connector).unwrap();
        });
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(120)))
            .unwrap();
        let mut client = Client {
            project: project.to_path_buf(),
            cache: cache.to_path_buf(),
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next_id: 0,
            notifications: Vec::new(),
            answers: Vec::new(),
            requests: Vec::new(),
            server: Some(server),
        };
        let options = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": cache.display().to_string(),
            "debounceMs": 50,
        });
        client.request(
            "initialize",
            json!({"processId": null, "rootUri": null,
                   "capabilities": {"workspace": {"codeLens": {"refreshSupport": true}}},
                   "initializationOptions": options}),
        );
        client.notify("initialized", json!({}));
        client
    }

    fn start(name: &str, connector: Arc<dyn WarehouseConnector>) -> Client {
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        let cache = scratch.join("cache");
        Client::start_in(&scratch, &project, &cache, connector)
    }

    fn send(&mut self, message: Message) {
        message.write(&mut self.writer).unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(Notification::new(method.to_string(), params).into());
    }

    /// As `Message::read`, without serde_json's limit on nesting: a plan may be 1,000
    /// steps deep.
    fn receive(&mut self) -> Message {
        use serde::Deserialize;
        use std::io::{BufRead, Read};
        let mut length = None;
        loop {
            let mut line = String::new();
            let read = self.reader.read_line(&mut line).unwrap();
            assert!(read > 0, "the server hung up");
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length: ") {
                length = Some(value.parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; length.expect("a Content-Length header")];
        self.reader.read_exact(&mut body).unwrap();
        let mut deserializer = serde_json::Deserializer::from_slice(&body);
        deserializer.disable_recursion_limit();
        Message::deserialize(&mut deserializer).unwrap()
    }

    /// The result, or the error message.
    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.send_request(method, params);
        self.wait_for_answer(&id)
    }

    fn send_request(&mut self, method: &str, params: Value) -> RequestId {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        id
    }

    /// The answer to an earlier request; other answers that arrive are kept.
    fn wait_for_answer(&mut self, id: &RequestId) -> Result<Value, String> {
        if let Some(position) = self.answers.iter().position(|(known, _)| known == id) {
            return self.answers.remove(position).1;
        }
        loop {
            match self.receive() {
                Message::Response(response) if response.id == *id => {
                    return response.response_result.map_err(|error| error.message);
                }
                Message::Response(response) => self.answers.push((
                    response.id,
                    response.response_result.map_err(|error| error.message),
                )),
                Message::Notification(note) => self.notifications.push(note),
                Message::Request(request) => self.requests.push(request.method),
            }
        }
    }

    fn cancel(&mut self, id: &RequestId) {
        self.notify("$/cancelRequest", json!({ "id": id }));
    }

    fn uri(&self, relative: &str) -> String {
        format!("file://{}", self.project.join(relative).display())
    }

    fn preview(&mut self, relative: &str, scope: Value) -> RequestId {
        self.preview_within(relative, scope, 60)
    }

    fn preview_within(
        &mut self,
        relative: &str,
        scope: Value,
        seconds: u32,
    ) -> RequestId {
        self.preview_with(relative, scope, json!({"timeoutSeconds": seconds}))
    }

    /// `more` adds to or replaces the default parameters.
    fn preview_with(&mut self, relative: &str, scope: Value, more: Value) -> RequestId {
        let mut params = json!({
            "textDocument": {"uri": self.uri(relative)},
            "scope": scope,
            "rowLimit": 2,
            "timeoutSeconds": 60,
            "unsaved": false,
        });
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        self.send_request("dbtS2/previewRows", params)
    }

    /// Saves the file with `from` replaced by `to`, and tells the server.
    fn save_replacing(&mut self, relative: &str, from: &str, to: &str) {
        let file = self.project.join(relative);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(from), "{relative} lacks {from:?}");
        std::fs::write(&file, text.replace(from, to)).unwrap();
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didSave",
            json!({"textDocument": {"uri": uri}}),
        );
    }

    fn check(&mut self, relative: &str) -> RequestId {
        let params = json!({"textDocument": {"uri": self.uri(relative)}});
        self.send_request("dbtS2/checkModel", params)
    }

    /// The last diagnostics published for the file from the warehouse.
    fn warehouse_problems(&self, relative: &str) -> Vec<Value> {
        let uri = self.uri(relative);
        let published = self.notifications.iter().rev().find(|note| {
            note.method == "textDocument/publishDiagnostics"
                && note.params["uri"] == uri
        });
        published
            .and_then(|note| note.params["diagnostics"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|diagnostic| diagnostic["source"] == "dbt S2 (warehouse)")
            .collect()
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.ask(method, params)
            .unwrap_or_else(|message| panic!("{method} failed: {message}"))
    }

    /// The first status not yet consumed that matches; earlier ones are dropped.
    fn wait_for_status(
        &mut self,
        what: &str,
        matches: impl Fn(&Value) -> bool,
    ) -> Value {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let position = self.notifications.iter().position(|note| {
                note.method == "dbtS2/status" && matches(&note.params)
            });
            if let Some(position) = position {
                let found = self.notifications.remove(position);
                let mut index = 0;
                self.notifications.retain(|note| {
                    index += 1;
                    index > position || note.method != "dbtS2/status"
                });
                return found.params;
            }
            assert!(Instant::now() < deadline, "no status {what}");
            if let Message::Notification(note) = self.receive() {
                self.notifications.push(note);
            }
        }
    }

    fn wait_until_ready(&mut self) -> Value {
        self.wait_for_status("ready", |status| status["phase"] == "ready")
    }

    fn wait_for_connection(&mut self, phase: &str) -> Value {
        self.wait_for_status(phase, |status| status["connection"]["phase"] == phase)
    }

    fn shutdown(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
    }
}

fn certain_share(status: &Value) -> f64 {
    status["certainShare"].as_f64().unwrap()
}

/// No file under `folder` holds the password.
fn assert_no_password(folder: &Path) {
    let mut holding = 0;
    let mut stack = vec![folder.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                holding +=
                    usize::from(String::from_utf8_lossy(&bytes).contains(PASSWORD));
            }
        }
    }
    assert_eq!(holding, 0, "files holding the password");
}

// ----------------------------------------------------------------------------------
// Tests
// ----------------------------------------------------------------------------------

fn nothing_connects_before_an_explicit_go_live() {
    let connector = FakeConnector::new();
    let mut client = Client::start("nothing-before-go-live", connector.clone());
    let ready = client.wait_until_ready();
    assert_eq!(ready["connection"]["phase"], "offline");
    let logged: Vec<&str> = client
        .notifications
        .iter()
        .filter(|note| note.method == "window/logMessage")
        .filter_map(|note| note.params["message"].as_str())
        .collect();
    let unknown = golden("columns-unknown");
    assert_eq!(
        logged.iter().filter(|line| **line == unknown).count(),
        1,
        "{logged:?}"
    );
    assert!(
        !logged.iter().any(|line| line.contains("Sidecar")),
        "{logged:?}"
    );
    let target = client.request("dbtS2/connectionTarget", Value::Null);
    assert_eq!(
        target,
        json!({"kind": "ready", "host": "127.0.0.1", "port": "3306", "user": "dbt_s2_dev",
               "profile": "live_shop", "target": "default", "database": DATABASE})
    );
    let refused = client.ask("dbtS2/syncCatalog", Value::Null).unwrap_err();
    assert!(
        refused.starts_with("dbt S2 is offline. Go live first"),
        "{refused}"
    );
    assert_eq!(connector.connects(), 0);
    assert!(connector.warehouse.sent().is_empty());
    assert!(!client.cache.join("live/statements.sql").exists());
    assert!(!client.cache.join("warehouse").exists());

    let live = client.request("dbtS2/goLive", accepted());
    assert_eq!(live["connection"]["phase"], "live");
    assert_eq!(connector.connects(), 1);
    client.shutdown();
}

fn status_reports_offline_connecting_live_failed() {
    let connector = FakeConnector::new();
    let mut client = Client::start("status-phases", connector.clone());
    let ready = client.wait_until_ready();
    assert_eq!(ready["connection"]["phase"], "offline");
    assert_eq!(ready["connection"]["target"], "default");

    client.request("dbtS2/goLive", accepted());
    let connecting = client.wait_for_connection("connecting");
    assert_eq!(
        connecting["connection"]["message"],
        "Connecting to 127.0.0.1:3306 as dbt_s2_dev…"
    );
    let live = client.wait_for_connection("live");
    assert!(
        live["connection"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Live on 127.0.0.1:3306 as dbt_s2_dev."),
        "{live}"
    );
    assert_eq!(live["models"], ready["models"], "the counts stay");

    let offline = client.request("dbtS2/goOffline", Value::Null);
    assert_eq!(offline["phase"], "offline");
    client.wait_for_connection("offline");

    connector.fail_next(WarehouseError::Unreachable {
        address: "127.0.0.1:3399".to_string(),
        reason: "connection refused".to_string(),
    });
    let failed = client.request("dbtS2/goLive", accepted());
    assert_eq!(failed["connection"]["phase"], "failed");
    assert_eq!(failed["sync"], Value::Null);
    client.wait_for_connection("connecting");
    let failed = client.wait_for_connection("failed");
    assert_eq!(
        failed["connection"]["message"],
        "Cannot reach 127.0.0.1:3399 (connection refused). dbt S2 stays offline."
    );
    let refused = client.ask("dbtS2/syncCatalog", Value::Null).unwrap_err();
    assert!(refused.starts_with("dbt S2 is offline."), "{refused}");
    client.shutdown();
}

fn golden_report() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/sync_report.md");
    std::fs::read_to_string(path).unwrap()
}

/// The report without its third line, which holds the time of reading.
fn without_time(report: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = report.lines().collect();
    let header = lines.remove(2);
    assert!(
        header
            .starts_with("Read from 127.0.0.1:3306 as dbt_s2_dev (target default) on "),
        "{header}"
    );
    lines
}

fn go_live_reads_the_warehouse_columns_and_every_column_becomes_certain() {
    let connector = FakeConnector::new();
    let mut client = Client::start("go-live-sync", connector.clone());
    let ready = client.wait_until_ready();
    let before = certain_share(&ready);
    assert!((before - 27.0 / 34.0).abs() < 1e-9, "{ready}");
    assert_eq!(ready["connection"]["columnsReadAt"], Value::Null);

    let went_live = client.request("dbtS2/goLive", accepted());
    assert_eq!(went_live["connection"]["phase"], "live");
    let first = &went_live["sync"];
    assert_eq!(
        without_time(first["markdown"].as_str().unwrap()),
        without_time(&golden_report())
    );
    assert_eq!(
        (
            &first["tablesAsked"],
            &first["found"],
            &first["notFound"],
            &first["declaredButAbsent"],
            &first["undeclared"],
        ),
        (&json!(5), &json!(4), &json!(1), &json!(1), &json!(8))
    );
    assert_eq!(first["certainWithWarehouse"], 1.0);
    let synced = client.wait_for_status("every column certain", |status| {
        status["certainShare"] == 1.0
    });
    assert_eq!(synced["columns"], 39);
    assert_eq!(synced["connection"]["phase"], "live");
    assert!(
        synced["connection"]["columnsReadAt"].is_string(),
        "{synced}"
    );
    assert_eq!(connector.warehouse.sent().len(), 1, "one column list");

    let again = client.request("dbtS2/syncCatalog", Value::Null);
    assert_eq!(
        without_time(again["markdown"].as_str().unwrap()),
        without_time(first["markdown"].as_str().unwrap()),
        "a second sync reports the same two shares"
    );
    for share in ["certainFromYaml", "certainWithWarehouse"] {
        assert_eq!(again[share], first[share], "{share}");
    }
    assert!((first["certainFromYaml"].as_f64().unwrap() - 27.0 / 34.0).abs() < 1e-9);

    let kept = std::fs::read_dir(client.cache.join("warehouse"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(kept.len(), 1);
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&kept[0]).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let log =
        std::fs::read_to_string(client.cache.join("live/statements.sql")).unwrap();
    assert_eq!(log.matches("from information_schema.columns").count(), 2);
    let scratch = client.project.parent().unwrap().to_path_buf();
    client.shutdown();
    assert_no_password(&scratch);
}

/// Goes live once, then serves the same project and cache from another process that
/// never connects.
fn a_fresh_offline_process_keeps_every_column_certain() {
    let connector = FakeConnector::new();
    let mut client = Client::start("fresh-process", connector.clone());
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    client.wait_for_status("every column certain", |status| {
        status["certainShare"] == 1.0
    });
    let (project, cache) = (client.project.clone(), client.cache.clone());
    client.shutdown();

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env(
            FRESH_PROCESS,
            format!("{}\n{}", project.display(), cache.display()),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        said.contains("served offline with every column certain"),
        "{said}"
    );
}

/// The fresh process: no connection may be opened, and the kept columns are used.
fn serve_the_kept_columns_offline(project: &Path, cache: &Path) {
    let connector = FakeConnector::new();
    let scratch = cache.parent().unwrap().join("fresh");
    let mut client = Client::start_in(&scratch, project, cache, connector.clone());
    let ready = client.wait_until_ready();
    assert_eq!(certain_share(&ready), 1.0, "{ready}");
    assert_eq!(ready["connection"]["phase"], "offline");
    assert!(ready["connection"]["columnsReadAt"].is_string(), "{ready}");
    assert!(ready["connection"]["columnsAgeSeconds"].as_f64().unwrap() < 600.0);
    client.shutdown();
    assert_eq!(connector.connects(), 0);
    println!("served offline with every column certain");
}

// ----------------------------------------------------------------------------------
// Preview
// ----------------------------------------------------------------------------------

fn accepted() -> Value {
    json!({"accepted": {"host": "127.0.0.1", "port": "3306", "user": "dbt_s2_dev"}})
}

fn golden(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/messages.md");
    let text = std::fs::read_to_string(path).unwrap();
    let section = text.split(&format!("\n## {name}\n")).nth(1).unwrap();
    section
        .split("```\n")
        .nth(1)
        .unwrap()
        .trim_end()
        .to_string()
}

/// The fixture plus a model that runs until cancelled, live on the fake.
fn start_live_with_slow_model(name: &str) -> (Client, Arc<FakeConnector>) {
    let scratch = scratch_root().join(name);
    let _ = std::fs::remove_dir_all(&scratch);
    let project = scratch.join("project");
    copy_directory(&fixture(), &project);
    std::fs::write(
        project.join("models/marts/slow_orders.sql"),
        "select sleep(30) as slept, order_id\nfrom {{ ref('stg_orders') }}\n",
    )
    .unwrap();
    let connector = FakeConnector::new();
    let mut client = Client::start_in(
        &scratch,
        &project,
        &scratch.join("cache"),
        connector.clone(),
    );
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    (client, connector)
}

fn going_live_needs_the_accepted_host_port_and_user() {
    let connector = FakeConnector::new();
    let mut client = Client::start("accepted-target", connector.clone());
    client.wait_until_ready();
    let refused = client.ask("dbtS2/goLive", Value::Null).unwrap_err();
    assert!(
        refused.contains("needs the host, port and user"),
        "{refused}"
    );
    let other = json!({"accepted": {"host": "127.0.0.1", "port": "3307", "user": "dbt_s2_dev"}});
    let refused = client.ask("dbtS2/goLive", other).unwrap_err();
    assert_eq!(
        refused,
        golden("target-changed").replace("3307", "3306"),
        "the text names where the profile points now"
    );
    assert_eq!(connector.connects(), 0);
    client.shutdown();
}

fn preview_rows_of_a_model_and_a_cte() {
    let connector = FakeConnector::new();
    let mut client = Client::start("preview-rows", connector.clone());
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());

    let id =
        client.preview("models/marts/order_payments.sql", json!({"kind": "model"}));
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rows", "{result}");
    assert_eq!(
        result["header"],
        "order_payments · default · 2 rows, more exist · 0.4 s"
    );
    assert_eq!(result["node"], "model.live_shop.order_payments");
    assert_eq!(result["moreRows"], true);
    assert!(
        result.get("stale").is_none(),
        "a preview is never stale: {result}"
    );
    let page = &result["page"];
    assert_eq!(
        page["columns"][0],
        json!({"name": "order_id", "type": "uint64", "kind": "number"})
    );
    assert_eq!(page["rows"].as_array().unwrap().len(), 2);
    assert_eq!(page["rows"][0][1]["length"], 2_500);
    assert_eq!(page["rows"][1][1], Value::Null);
    let sql = result["sql"].as_str().unwrap();
    assert!(sql.starts_with("with orders as ("), "{sql}");
    assert!(
        sql.ends_with("left join paid p on p.order_id = o.order_id limit 3"),
        "{sql}"
    );

    let cell = client.request(
        "dbtS2/cellText",
        json!({"resultId": result["resultId"], "row": 0, "column": 1}),
    );
    assert_eq!(cell["text"].as_str().unwrap().len(), 2_500);

    let id = client.preview(
        "models/marts/order_payments.sql",
        json!({"kind": "at", "position": {"line": 12, "character": 8}}),
    );
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["cte"], "paid");
    assert_eq!(result["node"], Value::Null);
    assert!(
        result["header"]
            .as_str()
            .unwrap()
            .starts_with("paid · order_payments · default · "),
        "{result}"
    );
    assert!(
        result["sql"]
            .as_str()
            .unwrap()
            .ends_with("select * from paid limit 3")
    );
    let replaced = client
        .ask(
            "dbtS2/cellText",
            json!({"resultId": 1, "row": 0, "column": 1}),
        )
        .unwrap_err();
    assert_eq!(replaced, "A newer preview replaced this result.");

    let lookups: Vec<String> = connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, sql)| {
            *channel == Channel::Metadata && sql.contains("information_schema.tables")
        })
        .map(|(_, sql)| sql)
        .collect();
    assert_eq!(lookups.len(), 2, "one table lookup per preview");

    let log = client.request("dbtS2/statementLog", Value::Null);
    assert_eq!(log["exists"], true);
    let logged = std::fs::read_to_string(log["path"].as_str().unwrap()).unwrap();
    assert!(logged.contains("select * from paid limit 3;"), "{logged}");
    client.shutdown();
}

fn preview_of_a_model_whose_upstream_is_not_built_sends_nothing() {
    let connector = FakeConnector::new();
    let mut client = Client::start("preview-missing", connector.clone());
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    let id = client.preview_with(
        "models/marts/customer_orders.sql",
        json!({"kind": "model"}),
        json!({"inlineLimit": 0}),
    );
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "tableMissing");
    assert_eq!(result["header"], golden("result-header-not-sent"));
    let golden_text = golden("upstream-missing");
    let (message, command) = golden_text.split_once('\n').unwrap();
    assert_eq!(result["problem"]["message"], message);
    assert_eq!(result["problem"]["command"], command);
    let previews = connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, _)| *channel == Channel::Interactive)
        .count();
    assert_eq!(previews, 0, "nothing was sent on the interactive session");
    client.shutdown();
}

fn a_missing_upstream_is_computed_on_the_fly() {
    let connector = FakeConnector::new();
    let mut client = Client::start("preview-on-the-fly", connector.clone());
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    let id =
        client.preview("models/marts/customer_orders.sql", json!({"kind": "model"}));
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rows", "{result}");
    let header = result["header"].as_str().unwrap();
    assert!(header.ends_with(" · 1 computed on the fly"), "{header}");
    let sql = result["sql"].as_str().unwrap();
    assert!(sql.starts_with("with `__s2__stg_customers` as ("), "{sql}");
    client.shutdown();
}

fn a_missing_upstream_uses_the_shared_build() {
    let connector = FakeConnector::new();
    let mut client = Client::start("preview-shared", connector.clone());
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    let id = client.preview_with(
        "models/marts/customer_orders.sql",
        json!({"kind": "model"}),
        json!({"fallbackTarget": "run"}),
    );
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rows", "{result}");
    let header = result["header"].as_str().unwrap();
    assert!(
        header.ends_with(" · 1 table from the shared build (run)"),
        "{header}"
    );
    let sql = result["sql"].as_str().unwrap();
    assert!(
        sql.contains("`dbt_s2_fixture`.`nightly_stg_customers`"),
        "{sql}"
    );
    assert_eq!(*connector.shared_asks.lock().unwrap(), ["run"]);
    let again = client.preview_with(
        "models/marts/customer_orders.sql",
        json!({"kind": "model"}),
        json!({"fallbackTarget": "run"}),
    );
    client.wait_for_answer(&again).unwrap();
    assert_eq!(
        connector.shared_asks.lock().unwrap().len(),
        1,
        "read once until the project is read whole again"
    );
    client.shutdown();
}

fn a_failing_shared_build_is_asked_once() {
    let (mut client, connector) = start_live_client("shared-broken");
    for _ in 0..3 {
        let id = client.preview_with(
            "models/marts/customer_orders.sql",
            json!({"kind": "model"}),
            json!({"fallbackTarget": "broken"}),
        );
        let result = client.wait_for_answer(&id).unwrap();
        assert_eq!(result["outcome"], "rows", "computed on the fly: {result}");
    }
    assert_eq!(*connector.shared_asks.lock().unwrap(), ["broken"]);
    let warnings = client
        .notifications
        .iter()
        .filter(|note| {
            note.method == "window/logMessage"
                && note.params["message"].as_str().is_some_and(|line| {
                    line.starts_with("The shared build is not used")
                })
        })
        .count();
    assert_eq!(warnings, 1, "logged once per failure kept");
    let logged = client
        .notifications
        .iter()
        .find_map(|note| {
            note.params["message"]
                .as_str()
                .filter(|line| line.starts_with("The shared build is not used"))
        })
        .unwrap();
    assert_eq!(
        logged,
        golden("shared-build-not-used").replace(
            "dbt-s2 relations gave no answer within 30 s and was stopped",
            "cannot resolve the project under target broken: no such target"
        )
    );
    let id = client.preview_with(
        "models/marts/customer_orders.sql",
        json!({"kind": "model"}),
        json!({"fallbackTarget": "run"}),
    );
    client.wait_for_answer(&id).unwrap();
    assert_eq!(
        *connector.shared_asks.lock().unwrap(),
        ["broken", "run"],
        "asked again for another target"
    );
    let preview_broken = |client: &mut Client| {
        let id = client.preview_with(
            "models/marts/customer_orders.sql",
            json!({"kind": "model"}),
            json!({"fallbackTarget": "broken"}),
        );
        client.wait_for_answer(&id).unwrap();
    };
    preview_broken(&mut client);
    preview_broken(&mut client);
    assert_eq!(connector.shared_asks.lock().unwrap().len(), 3, "kept again");
    client.save_replacing("profiles.yml", "threads: 2", "threads: 3");
    preview_broken(&mut client);
    assert_eq!(
        *connector.shared_asks.lock().unwrap(),
        ["broken", "run", "broken", "broken"],
        "asked again after profiles.yml was saved"
    );
    client.shutdown();
}

fn a_cancel_stops_the_look_up_of_the_shared_build() {
    let (mut client, connector) = start_live_client("shared-cancel");
    let id = client.preview_with(
        "models/marts/customer_orders.sql",
        json!({"kind": "model"}),
        json!({"fallbackTarget": "slow"}),
    );
    let started = Instant::now();
    while connector.shared_asks.lock().unwrap().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20), "never asked");
        std::thread::sleep(Duration::from_millis(10));
    }
    let cancelled_at = Instant::now();
    client.cancel(&id);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "cancelled", "{result}");
    assert!(
        cancelled_at.elapsed() < Duration::from_millis(1_500),
        "the look-up went on for {:?}",
        cancelled_at.elapsed()
    );
    let warnings = client
        .notifications
        .iter()
        .filter(|note| {
            note.method == "window/logMessage"
                && note.params["message"].as_str().is_some_and(|line| {
                    line.starts_with("The shared build is not used")
                })
        })
        .count();
    assert_eq!(
        warnings, 0,
        "a cancelled look-up is no failure to log or keep"
    );
    client.shutdown();
}

fn a_look_up_of_the_shared_build_is_not_started_for_a_cancelled_request() {
    let (mut client, connector) = start_live_client("shared-cancelled-before");
    let uri = open_scratch(
        &mut client,
        "select sleep(30) as linger;\nselect 1 as one;\n",
    );
    let run = |client: &mut Client, line: u32| {
        let params = json!({"textDocument": {"uri": uri}, "character": 0, "line": line, "rowLimit": 2,
                            "timeoutSeconds": 60});
        client.send_request("dbtS2/runScratch", params)
    };
    let slow = run(&mut client, 0);
    wait_until_running(&connector);
    let queued = client.preview_with(
        "models/marts/customer_orders.sql",
        json!({"kind": "model"}),
        json!({"fallbackTarget": "slow"}),
    );
    let fast = run(&mut client, 1);
    client.wait_for_answer(&slow).unwrap();
    let replaced = client.wait_for_answer(&queued).unwrap();
    assert_eq!(replaced["outcome"], "cancelled", "{replaced}");
    assert_eq!(client.wait_for_answer(&fast).unwrap()["outcome"], "rows");
    assert!(
        connector.shared_asks.lock().unwrap().is_empty(),
        "nothing was looked up for a request nobody waits for"
    );
    client.shutdown();
}

fn start_live_client(name: &str) -> (Client, Arc<FakeConnector>) {
    let connector = FakeConnector::new();
    let mut client = Client::start(name, connector.clone());
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    (client, connector)
}

fn a_clean_check_feeds_the_engine_types_to_hover() {
    let (mut client, _) = start_live_client("check-clean");
    let file = "models/staging/stg_orders.sql";
    let hover_on_amount = |client: &mut Client| {
        let at = json!({"textDocument": {"uri": client.uri(file)},
                        "position": {"line": 3, "character": 6}});
        client.request("textDocument/hover", at)["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    assert!(!hover_on_amount(&mut client).contains("decimal(20,4)"));
    let id = client.check(file);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "clean", "{result}");
    assert_eq!(
        result["columns"][2],
        json!({"name": "amount", "type": "decimal(20,4)"})
    );
    assert!(client.warehouse_problems(file).is_empty());
    let card = hover_on_amount(&mut client);
    assert!(card.contains("decimal(20,4)"), "{card}");
    client.shutdown();
}

fn engine_types_go_when_a_model_computed_on_the_fly_changes() {
    let (mut client, _) = start_live_client("check-upstream-types");
    let file = "models/marts/customer_orders.sql";
    let hover_on_region = |client: &mut Client| {
        let at = json!({"textDocument": {"uri": client.uri(file)},
                        "position": {"line": 1, "character": 7}});
        client.request("textDocument/hover", at)["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let id = client.check(file);
    client.wait_for_answer(&id).unwrap();
    assert!(hover_on_region(&mut client).contains("mediumtext"));
    client.request("dbtS2/goOffline", Value::Null);
    assert!(
        hover_on_region(&mut client).contains("mediumtext"),
        "they stay offline"
    );
    client.request("dbtS2/goLive", accepted());
    let upstream = "models/staging/stg_customers.sql";
    client.save_replacing(upstream, "    region,\n", "    upper(region) as region,\n");
    let id = client.check(upstream);
    let _ = client.wait_for_answer(&id);
    let card = hover_on_region(&mut client);
    assert!(!card.contains("mediumtext"), "{card}");
    client.shutdown();
}

fn engine_types_go_when_the_target_changes() {
    let (mut client, _) = start_live_client("check-target-types");
    let file = "models/staging/stg_orders.sql";
    let hover_on_amount = |client: &mut Client| {
        let at = json!({"textDocument": {"uri": client.uri(file)},
                        "position": {"line": 3, "character": 6}});
        client.request("textDocument/hover", at)["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let id = client.check(file);
    client.wait_for_answer(&id).unwrap();
    assert!(hover_on_amount(&mut client).contains("decimal(20,4)"));
    client.save_replacing("models/staging/stg_payments.sql", "select *", "select  *");
    client.request("dbtS2/reindex", Value::Null);
    client.wait_for_status("indexing", |status| status["phase"] == "indexing");
    client.wait_until_ready();
    assert!(
        hover_on_amount(&mut client).contains("decimal(20,4)"),
        "an unrelated save and a reindex keep the types"
    );
    let profiles = client.project.join("profiles.yml");
    let text = std::fs::read_to_string(&profiles).unwrap();
    std::fs::write(
        &profiles,
        text.replace("  target: default\n", "  target: run\n"),
    )
    .unwrap();
    client.request("dbtS2/reindex", Value::Null);
    let started = Instant::now();
    while hover_on_amount(&mut client).contains("decimal(20,4)") {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the types stayed"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    client.shutdown();
}

fn engine_types_of_a_check_that_ends_after_the_connection_changed_are_not_kept() {
    let (mut client, connector) = start_live_client("check-switched");
    let file = "models/staging/stg_orders.sql";
    client.save_replacing(
        file,
        "    ordered_at\n",
        "    ordered_at,\n    'hold_here' as h\n",
    );
    let id = client.check(file);
    let started = Instant::now();
    while !connector
        .warehouse
        .described
        .lock()
        .unwrap()
        .iter()
        .any(|sql| sql.contains("hold_here"))
    {
        assert!(started.elapsed() < Duration::from_secs(20), "never checked");
        std::thread::sleep(Duration::from_millis(20));
    }
    let profiles = client.project.join("profiles.yml");
    let text = std::fs::read_to_string(&profiles).unwrap();
    std::fs::write(
        &profiles,
        text.replace("  target: default\n", "  target: run\n"),
    )
    .unwrap();
    client.request("dbtS2/reindex", Value::Null);
    client.wait_for_status("the new target", |status| {
        status["connection"]["target"] == "run"
    });
    connector.warehouse.open_gate();
    client.wait_for_answer(&id).unwrap();
    let at = json!({"textDocument": {"uri": client.uri(file)},
                    "position": {"line": 3, "character": 6}});
    let card = client.request("textDocument/hover", at)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!card.contains("decimal(20,4)"), "{card}");
    client.shutdown();
}

fn a_rejected_check_is_placed_on_the_template() {
    let (mut client, connector) = start_live_client("check-rejected");
    let file = "models/staging/stg_orders.sql";
    client.save_replacing(file, "    status,\n", "    statuss,\n");
    let id = client.check(file);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rejected", "{result}");
    let problems = client.warehouse_problems(file);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(
        problems[0]["message"],
        "Unknown column 'statuss' in 'field list' (SingleStore 1054)"
    );
    assert_eq!(problems[0]["severity"], 1);
    assert_eq!(
        problems[0]["range"],
        json!({"start": {"line": 4, "character": 4}, "end": {"line": 4, "character": 11}})
    );

    client.save_replacing(file, "    statuss,\n", "    status as state_name,\n");
    let id = client.check(file);
    client.wait_for_answer(&id).unwrap();
    let problems = client.warehouse_problems(file);
    assert_eq!(
        problems[0]["message"],
        "Syntax error near 'state_name\nfrom `dbt_s2_fixture`.`raw_orders`' (SingleStore 1064)"
    );
    assert_eq!(
        problems[0]["range"]["start"],
        json!({"line": 4, "character": 14})
    );

    *connector.warehouse.dropped.lock().unwrap() = Some("raw_payments".to_string());
    let payments = "models/staging/stg_payments.sql";
    let id = client.check(payments);
    client.wait_for_answer(&id).unwrap();
    let problems = client.warehouse_problems(payments);
    assert_eq!(
        problems[0]["message"],
        "Table 'dbt_s2_fixture.raw_payments' doesn't exist (SingleStore 1146)"
    );
    let line = std::fs::read_to_string(client.project.join(payments))
        .unwrap()
        .lines()
        .position(|line| line.contains("source("))
        .unwrap();
    assert_eq!(
        problems[0]["range"]["start"]["line"], line as u64,
        "on the source call"
    );

    client.save_replacing(file, "    status as state_name,\n", "    status,\n");
    let id = client.check(file);
    assert_eq!(client.wait_for_answer(&id).unwrap()["outcome"], "clean");
    assert!(
        client.warehouse_problems(file).is_empty(),
        "fixed, then gone"
    );
    client.shutdown();
}

fn an_unknown_column_is_placed_on_the_reference_the_engine_names() {
    let (mut client, _) = start_live_client("check-qualified");
    let file = "models/marts/customer_orders.sql";
    client.save_replacing(
        file,
        "    c.region,\n",
        "    c.region,\n    o.region as order_region,\n",
    );
    let id = client.check(file);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rejected", "{result}");
    let problems = client.warehouse_problems(file);
    assert_eq!(
        problems[0]["range"],
        json!({"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 12}}),
        "{problems:?}"
    );
    client.shutdown();
}

fn an_error_in_a_model_computed_on_the_fly_says_so() {
    let (mut client, _) = start_live_client("check-upstream-error");
    let upstream = "models/staging/stg_customers.sql";
    client.save_replacing(upstream, "    region,\n", "    region,\n    nosuch_up,\n");
    let id = client.check(upstream);
    assert_eq!(client.wait_for_answer(&id).unwrap()["outcome"], "rejected");
    let file = "models/marts/customer_orders.sql";
    let id = client.check(file);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rejected", "{result}");
    let problems = client.warehouse_problems(file);
    assert_eq!(
        problems[0]["message"],
        golden("diagnostic-upstream-on-the-fly")
    );
    assert_eq!(result["message"], golden("diagnostic-upstream-on-the-fly"));
    assert_eq!(
        problems[0]["range"]["start"],
        json!({"line": 4, "character": 8}),
        "on the ref of stg_customers: {problems:?}"
    );
    client.shutdown();
}

fn a_refused_name_that_the_checked_model_also_has_is_found_upstream() {
    let (mut client, _) = start_live_client("check-upstream-qualified");
    let upstream = "models/staging/stg_customers.sql";
    client.save_replacing(upstream, "    region,\n", "    x.region,\n");
    client.save_replacing(
        upstream,
        "{{ source('shop', 'raw_customers') }}",
        "{{ source('shop', 'raw_customers') }} x",
    );
    let id = client.check(upstream);
    assert_eq!(client.wait_for_answer(&id).unwrap()["outcome"], "rejected");
    let file = "models/marts/customer_orders.sql";
    let id = client.check(file);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rejected", "{result}");
    let sentence =
        golden("diagnostic-upstream-on-the-fly").replace("nosuch_up", "x.region");
    assert_eq!(result["message"], sentence);
    let problems = client.warehouse_problems(file);
    assert_eq!(problems[0]["message"], sentence);
    assert_eq!(
        problems[0]["range"]["start"],
        json!({"line": 4, "character": 8}),
        "on the ref of stg_customers, not on c.region: {problems:?}"
    );
    client.shutdown();
}

fn lineage_differing_from_the_warehouse_is_said() {
    let (mut client, _) = start_live_client("check-differs");
    let file = "models/staging/stg_payments.sql";
    let id = client.check(file);
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "differs", "{result}");
    let problems = client.warehouse_problems(file);
    assert_eq!(problems[0]["message"], golden("diagnostic-lineage-differs"));
    assert_eq!(problems[0]["severity"], 2);
    assert_eq!(
        problems[0]["range"]["start"],
        json!({"line": 0, "character": 0})
    );
    client.shutdown();
}

fn a_check_asked_before_the_save_notification_waits_for_it() {
    let (mut client, _) = start_live_client("check-before-save");
    let file = "models/staging/stg_orders.sql";
    let clean = client.check(file);
    let started = Instant::now();
    assert_eq!(client.wait_for_answer(&clean).unwrap()["outcome"], "clean");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "an unchanged file does not wait"
    );
    let path = client.project.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("    status,\n", "    statuss,\n")).unwrap();
    let id = client.check(file);
    std::thread::sleep(Duration::from_millis(300));
    let uri = client.uri(file);
    client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": uri}}),
    );
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(
        result["outcome"], "rejected",
        "the saved text was checked: {result}"
    );
    client.shutdown();
}

fn a_check_or_plan_whose_save_is_not_read_sends_nothing() {
    let (mut client, connector) = start_live_client("check-save-unread");
    let file = "models/staging/stg_orders.sql";
    let path = client.project.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("    status,\n", "    statuss,\n")).unwrap();
    let described = connector.warehouse.described.lock().unwrap().len();
    let sent = connector.warehouse.sent().len();
    let started = Instant::now();
    let id = client.check(file);
    let refused = client.wait_for_answer(&id).unwrap_err();
    assert!(started.elapsed() >= Duration::from_secs(5));
    let sentence = golden("save-not-read").replace("{file}", file);
    assert_eq!(refused, sentence);
    let params = json!({"textDocument": {"uri": client.uri(file)},
                        "scope": {"kind": "model"}, "timeoutSeconds": 60});
    let id = client.send_request("dbtS2/explainQuery", params);
    assert_eq!(client.wait_for_answer(&id).unwrap_err(), sentence);
    assert_eq!(
        connector.warehouse.described.lock().unwrap().len(),
        described
    );
    assert_eq!(connector.warehouse.sent().len(), sent, "nothing was sent");
    client.shutdown();
}

fn explain_model(client: &mut Client, relative: &str) -> RequestId {
    let params = json!({"textDocument": {"uri": client.uri(relative)},
                        "scope": {"kind": "model"}, "timeoutSeconds": 60});
    client.send_request("dbtS2/explainQuery", params)
}

fn a_request_waiting_for_a_save_that_does_not_compile_is_refused() {
    let (mut client, connector) = start_live_client("save-broken");
    let file = "models/staging/stg_orders.sql";
    let sentence = golden("save-not-compiling").replace("{file}", file);
    let described = connector.warehouse.described.lock().unwrap().len();
    let sent = connector.warehouse.sent().len();
    client.save_replacing(
        file,
        "{{ source('shop', 'raw_orders') }}",
        "{{ source('shop', 'raw_orders') }} {{ ref('no_such_model_f') }}",
    );
    let started = Instant::now();
    let check = client.check(file);
    let explain = explain_model(&mut client, file);
    let preview = client.preview(file, json!({"kind": "model"}));
    for id in [&check, &explain, &preview] {
        assert_eq!(client.wait_for_answer(id).unwrap_err(), sentence);
    }
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "refused when the reading failed, not when the time ran out"
    );
    let status = client.wait_for_status("stale", |status| status["phase"] == "stale");
    assert!(
        status["message"]
            .as_str()
            .unwrap()
            .contains("did not compile")
    );

    assert_eq!(
        connector.warehouse.described.lock().unwrap().len(),
        described,
        "nothing was checked"
    );
    assert_eq!(connector.warehouse.sent().len(), sent, "nothing was sent");

    client.save_replacing(file, " {{ ref('no_such_model_f') }}", "");
    client.save_replacing(file, "    status,\n", "    status as order_status,\n");
    let check = client.check(file);
    let explain = explain_model(&mut client, file);
    let checked = client.wait_for_answer(&check).unwrap();
    assert_ne!(checked["outcome"], "cancelled", "{checked}");
    assert!(
        checked["sql"].as_str().unwrap().contains("order_status"),
        "the new SQL was checked: {checked}"
    );
    let planned = client.wait_for_answer(&explain).unwrap();
    assert_eq!(planned["outcome"], "plan", "{planned}");
    assert!(
        planned["sql"].as_str().unwrap().contains("order_status"),
        "the new SQL was explained: {planned}"
    );
    client.shutdown();
}

fn a_request_asked_after_the_read_failed_is_refused_at_once() {
    let (mut client, connector) = start_live_client("asked-after-failed-read");
    let file = "models/staging/stg_orders.sql";
    let sentence = golden("save-not-compiling").replace("{file}", file);
    client.save_replacing(file, "    status,\n", "    status as v5_old_marker,\n");
    let read = client.check(file);
    client.wait_for_answer(&read).unwrap();
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 60);
    client.save_replacing(
        file,
        "{{ source('shop', 'raw_orders') }}",
        "{{ source('shop', 'raw_orders') }} {{ ref('no_such_model_f') }} -- v5_new_marker",
    );
    client.wait_for_status("stale", |status| status["phase"] == "stale");
    let described = connector.warehouse.described.lock().unwrap().len();
    let sent = connector.warehouse.sent().len();

    for kind in ["preview", "check", "explain", "profile"] {
        let started = Instant::now();
        let id = match kind {
            "preview" => client.preview(file, json!({"kind": "model"})),
            "check" => client.check(file),
            "explain" => explain_model(&mut client, file),
            _ => profile_explained(&mut client, file, 60, &explained),
        };
        assert_eq!(client.wait_for_answer(&id).unwrap_err(), sentence, "{kind}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{kind} is refused when asked, not when the 5 s run out: {:?}",
            started.elapsed()
        );
    }
    assert_eq!(
        connector.warehouse.described.lock().unwrap().len(),
        described,
        "nothing was checked"
    );
    assert_eq!(connector.warehouse.sent().len(), sent, "nothing was sent");
    client.shutdown();
}

fn a_request_whose_second_save_is_being_read_keeps_waiting() {
    let (mut client, _) = start_live_client("second-save-in-flight");
    let file = "models/staging/stg_orders.sql";
    let broken = " {{ ref('no_such_model_f') }}";
    client.save_replacing(
        file,
        "{{ source('shop', 'raw_orders') }}",
        &format!("{{{{ source('shop', 'raw_orders') }}}}{broken}"),
    );
    // After the 50 ms the server waits for more saves, while the first is being read.
    std::thread::sleep(Duration::from_millis(110));
    client.save_replacing(file, broken, "");
    client.save_replacing(file, "    status,\n", "    status as second_save,\n");
    let check = client.check(file);
    let result = client.wait_for_answer(&check).unwrap();
    assert!(
        result["sql"].as_str().unwrap().contains("second_save"),
        "the second save was checked: {result}"
    );
    client.shutdown();
}

fn a_request_waiting_when_the_project_cannot_be_read_is_refused_at_once() {
    let (mut client, connector) = start_live_client("project-unreadable");
    let file = "models/staging/stg_orders.sql";
    let sentence = golden("save-not-compiling").replace("{file}", file);
    let sent = connector.warehouse.sent().len();
    let path = client.project.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("    status,\n", "    status as other,\n"),
    )
    .unwrap();
    std::fs::write(client.project.join("dbt_project.yml"), "name: [broken\n").unwrap();
    let started = Instant::now();
    let check = client.check(file);
    let explain = explain_model(&mut client, file);
    client.request("dbtS2/reindex", Value::Null);
    for id in [&check, &explain] {
        assert_eq!(client.wait_for_answer(id).unwrap_err(), sentence);
    }
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(connector.warehouse.sent().len(), sent, "nothing was sent");
    client.shutdown();
}

fn a_check_publishes_its_problems_for_the_sql_it_checked() {
    let (mut client, connector) = start_live_client("check-moved-on");
    let file = "models/staging/stg_orders.sql";
    client.save_replacing(file, "    status,\n", "    statuss, 'linger' as l,\n");
    let id = client.check(file);
    let started = Instant::now();
    while !connector
        .warehouse
        .described
        .lock()
        .unwrap()
        .iter()
        .any(|sql| sql.contains("linger"))
    {
        assert!(started.elapsed() < Duration::from_secs(20), "never checked");
        std::thread::sleep(Duration::from_millis(20));
    }
    client.save_replacing(file, "    statuss, 'linger' as l,\n", "    status,\n");
    let result = client.wait_for_answer(&id).unwrap();
    assert_eq!(result["outcome"], "rejected", "{result}");
    let ask = json!({"textDocument": {"uri": client.uri(file)},
                     "position": {"line": 0, "character": 0}});
    client.request("textDocument/hover", ask);
    assert!(
        client.warehouse_problems(file).is_empty(),
        "{:?}",
        client.warehouse_problems(file)
    );
    client.shutdown();
}

fn a_newer_save_cancels_the_older_check() {
    let (mut client, connector) = start_live_client("check-newer");
    let file = "models/staging/stg_orders.sql";
    client.save_replacing(
        file,
        "    ordered_at\n",
        "    ordered_at,\n    sleep(30) as nap\n",
    );
    let older = client.check(file);
    let started = Instant::now();
    while !connector
        .warehouse
        .described
        .lock()
        .unwrap()
        .iter()
        .any(|sql| sql.contains("sleep("))
    {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the check never ran"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    client.save_replacing(
        file,
        "    ordered_at,\n    sleep(30) as nap\n",
        "    ordered_at\n",
    );
    let newer = client.check(file);
    let cancelled = client.wait_for_answer(&older).unwrap();
    assert_eq!(cancelled["outcome"], "cancelled", "{cancelled}");
    assert!(started.elapsed() < Duration::from_secs(10));
    let result = client.wait_for_answer(&newer).unwrap();
    assert_eq!(result["outcome"], "clean", "{result}");
    client.shutdown();
}

/// Opens `scratch.sql` at the project's root, which is no model.
fn open_scratch(client: &mut Client, text: &str) -> String {
    open_scratch_named(client, "scratch.sql", text)
}

fn open_scratch_named(client: &mut Client, name: &str, text: &str) -> String {
    let path = client.project.join(name);
    std::fs::write(&path, text).unwrap();
    let uri = client.uri(name);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "sql", "version": 1, "text": text}}),
    );
    uri
}

fn run_scratch(client: &mut Client, uri: &str, line: u32) -> Value {
    let params = json!({"textDocument": {"uri": uri}, "character": 0, "line": line, "rowLimit": 2,
                        "timeoutSeconds": 60});
    let id = client.send_request("dbtS2/runScratch", params);
    client.wait_for_answer(&id).unwrap()
}

fn a_scratch_select_runs_through_the_guard() {
    let (mut client, connector) = start_live_client("scratch-run");
    let text = "select 1 as one;\n\n-- the orders\nselect order_id\nfrom {{ ref('stg_orders') }}\n";
    let uri = open_scratch(&mut client, text);
    let mut lenses = Value::Null;
    let started = Instant::now();
    while lenses.as_array().is_none_or(|lenses| lenses.len() < 4) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "no lenses: {lenses}"
        );
        lenses = client.request(
            "textDocument/codeLens",
            json!({"textDocument": {"uri": uri}}),
        );
    }
    let lines: Vec<&Value> = lenses
        .as_array()
        .unwrap()
        .iter()
        .map(|lens| &lens["range"]["start"]["line"])
        .collect();
    assert_eq!(
        lines,
        [&json!(0), &json!(0), &json!(3), &json!(3)],
        "{lenses}"
    );
    assert_eq!(lenses[2]["command"]["title"], "Run");
    assert_eq!(lenses[2]["command"]["arguments"], json!([uri, 3, 0]));
    assert_eq!(lenses[3]["command"]["title"], "Explain");

    let result = run_scratch(&mut client, &uri, 4);
    assert_eq!(result["outcome"], "rows", "{result}");
    let header = result["header"].as_str().unwrap();
    assert!(
        header.starts_with("scratch.sql · line 4 · default · 2 rows, more exist · "),
        "{header}"
    );
    let sent = "select order_id\nfrom `dbt_s2_fixture`.`stg_orders` limit 3";
    assert_eq!(result["sql"], sent);
    let interactive: Vec<String> = connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, _)| *channel == Channel::Interactive)
        .map(|(_, sql)| sql)
        .collect();
    assert_eq!(interactive, [sent]);
    client.shutdown();
}

/// Waits for the server's word on the open file's text.
fn wait_for_text_analysed(client: &mut Client, uri: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let found = client.notifications.iter().find(|note| {
            note.method == "dbtS2/textAnalysed" && note.params["uri"] == uri
        });
        if let Some(note) = found {
            return note.params.clone();
        }
        assert!(Instant::now() < deadline, "no textAnalysed for {uri}");
        if let Message::Notification(note) = client.receive() {
            client.notifications.push(note);
        }
    }
}

/// Runs the first statement of the file on `target`; `accepted` is left out when null.
fn run_scratch_on(
    client: &mut Client,
    uri: &str,
    target: &str,
    accepted: Value,
) -> Result<Value, String> {
    let mut params = json!({"textDocument": {"uri": uri}, "character": 0, "line": 0,
                            "rowLimit": 2, "timeoutSeconds": 60, "target": target});
    if !accepted.is_null() {
        params["accepted"] = accepted;
    }
    let id = client.send_request("dbtS2/runScratch", params);
    client.wait_for_answer(&id)
}

fn a_scratch_statement_runs_on_another_target_over_its_own_connection() {
    let (mut client, connector) = start_live_client("scratch-other-target");
    let text = "select customer_id\nfrom {{ ref('stg_customers') }}\n";
    let uri = open_scratch(&mut client, text);
    let analysed = wait_for_text_analysed(&mut client, &uri);
    assert_eq!(analysed["scratch"], true, "{analysed}");
    let model = "models/staging/stg_orders.sql";
    let model_text = std::fs::read_to_string(client.project.join(model)).unwrap();
    let model_uri = client.uri(model);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": model_uri, "languageId": "sql", "version": 1,
                                "text": model_text}}),
    );
    let analysed = wait_for_text_analysed(&mut client, &model_uri);
    assert_eq!(analysed["scratch"], false, "{analysed}");

    let editor = client.request("dbtS2/runTarget", json!({"target": "default"}));
    assert_eq!(editor["kind"], "ready", "{editor}");
    assert_eq!(editor["target"], "default", "{editor}");
    let nightly = client.request("dbtS2/runTarget", json!({"target": "nightly"}));
    let expected = json!({"kind": "ready", "host": "127.0.0.1", "port": "3306",
                          "user": "dbt_s2_dev", "profile": "live_shop",
                          "target": "nightly", "database": DATABASE});
    assert_eq!(nightly, expected);
    let locked = client.request("dbtS2/runTarget", json!({"target": "locked"}));
    assert_eq!(locked["kind"], "needsVariables", "{locked}");
    assert_eq!(
        *connector.resolved.lock().unwrap(),
        ["nightly", "locked"],
        "the editor's target is known already"
    );

    let unasked = run_scratch_on(&mut client, &uri, "nightly", Value::Null);
    assert!(
        unasked
            .as_ref()
            .unwrap_err()
            .contains("needs the host, port and user"),
        "{unasked:?}"
    );
    let mut elsewhere = accepted()["accepted"].clone();
    elsewhere["host"] = json!("10.0.0.9");
    assert_eq!(
        run_scratch_on(&mut client, &uri, "nightly", elsewhere).unwrap_err(),
        "Not run: target nightly now connects to 127.0.0.1:3306 as dbt_s2_dev, not \
         where you said yes to. Run the statement again to be asked."
    );
    let refused =
        run_scratch_on(&mut client, &uri, "locked", accepted()["accepted"].clone());
    let refused = refused.unwrap_err();
    assert!(
        refused.starts_with(
            "Cannot run on target locked: the dbt profile needs LOCKED_PASS"
        ),
        "{refused}"
    );
    assert_eq!(
        connector.connects(),
        1,
        "nothing connected for a refused run"
    );

    let result =
        run_scratch_on(&mut client, &uri, "nightly", accepted()["accepted"].clone())
            .unwrap();
    assert_eq!(result["outcome"], "rows", "{result}");
    let header = result["header"].as_str().unwrap();
    assert!(
        header.starts_with("scratch.sql · line 1 · nightly · "),
        "{header}"
    );
    let sent =
        "select customer_id\nfrom `dbt_s2_fixture`.`nightly_stg_customers` limit 3";
    assert_eq!(result["sql"], sent);
    assert_eq!(connector.connects(), 2, "a connection of the target's own");
    let again =
        run_scratch_on(&mut client, &uri, "nightly", accepted()["accepted"].clone())
            .unwrap();
    assert_eq!(again["sql"], sent);
    assert_eq!(connector.connects(), 2, "kept for the next statement");
    let editor_run = run_scratch(&mut client, &uri, 0);
    let header = editor_run["header"].as_str().unwrap();
    assert!(
        header.starts_with("scratch.sql · line 1 · default · "),
        "{header}"
    );
    assert_eq!(
        editor_run["sql"],
        "select customer_id\nfrom `dbt_s2_fixture`.`stg_customers` limit 3"
    );
    assert_eq!(
        *connector.resolved.lock().unwrap(),
        ["nightly", "locked"],
        "resolved once per read of the project"
    );

    client.request("dbtS2/goOffline", Value::Null);
    let offline =
        run_scratch_on(&mut client, &uri, "nightly", accepted()["accepted"].clone());
    assert!(offline.is_err(), "{offline:?}");
    client.request("dbtS2/goLive", accepted());
    assert_eq!(connector.connects(), 3);
    run_scratch_on(&mut client, &uri, "nightly", accepted()["accepted"].clone())
        .unwrap();
    assert_eq!(
        connector.connects(),
        4,
        "going offline closed the target's connection"
    );
    client.shutdown();
}

fn run_statement_answers_only_for_scratch_sql() {
    let (mut client, connector) = start_live_client("scratch-kinds");
    let ask = |client: &mut Client, relative: &str| {
        let params = json!({"textDocument": {"uri": client.uri(relative)}, "line": 0, "character": 0,
                            "rowLimit": 2, "timeoutSeconds": 60});
        let id = client.send_request("dbtS2/runScratch", params);
        client.wait_for_answer(&id)
    };
    assert_eq!(
        ask(&mut client, "models/staging/stg_orders.sql").unwrap_err(),
        golden("run-statement-model")
            .replace("{file}", "stg_orders.sql")
            .replace("{kind}", "model")
    );
    assert_eq!(
        ask(&mut client, "dbt_project.yml").unwrap_err(),
        golden("run-statement-not-sql").replace("{file}", "dbt_project.yml")
    );
    let interactive = connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, _)| *channel == Channel::Interactive)
        .count();
    assert_eq!(interactive, 0);
    std::fs::create_dir_all(client.project.join("analyses")).unwrap();
    std::fs::write(
        client.project.join("analyses/look.sql"),
        "select 1 as one\n",
    )
    .unwrap();
    assert_eq!(
        ask(&mut client, "analyses/look.sql").unwrap()["outcome"],
        "rows"
    );
    std::fs::write(client.project.join("analyses/none.sql"), "-- nothing yet\n")
        .unwrap();
    assert_eq!(
        ask(&mut client, "analyses/none.sql").unwrap_err(),
        golden("run-statement-none")
    );
    std::fs::write(
        client.project.join("analyses/open.sql"),
        "select 1 as one;\nselect * from {{ ref('stg_orders'\n",
    )
    .unwrap();
    assert_eq!(
        ask(&mut client, "analyses/open.sql").unwrap_err(),
        golden("run-statement-open-tag")
    );
    client.shutdown();
}

fn live_requests_after_shutdown_are_refused() {
    let (mut client, connector) = start_live_client("live-after-shutdown");
    let uri = open_scratch(&mut client, "select 1 as one;\n");
    let sent = connector.warehouse.sent().len();
    client.request("shutdown", Value::Null);
    let scratch = json!({"textDocument": {"uri": uri}, "character": 0, "line": 0, "rowLimit": 2,
                         "timeoutSeconds": 60});
    let refused = client.ask("dbtS2/runScratch", scratch).unwrap_err();
    assert_eq!(refused, "shutting down");
    for method in ["dbtS2/explainQuery", "dbtS2/profileQuery"] {
        let params = json!({"textDocument": {"uri": client.uri("models/marts/order_payments.sql")},
                            "scope": {"kind": "model"}, "timeoutSeconds": 60});
        assert_eq!(client.ask(method, params).unwrap_err(), "shutting down");
    }
    assert_eq!(connector.warehouse.sent().len(), sent, "nothing was sent");
    client.notify("exit", Value::Null);
    client.server.take().unwrap().join().unwrap();
}

fn a_scratch_run_quotes_the_names_the_project_gives() {
    let (mut client, _) = start_live_client("scratch-quoting");
    client.save_replacing(
        "models/sources.yml",
        "      - name: raw_payments\n",
        "      - name: raw_payments\n      - name: odd_table\n        identifier: \"odd-name\"\n",
    );
    let uri = open_scratch(
        &mut client,
        "select * from {{ source('shop', 'odd_table') }}\n",
    );
    let started = Instant::now();
    let result = loop {
        let result = run_scratch(&mut client, &uri, 0);
        if result["sql"]
            .as_str()
            .is_some_and(|sql| sql.contains("dbt_s2_fixture"))
        {
            break result;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "{result}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let sent = result["sql"].as_str().unwrap();
    assert!(
        sent.starts_with("select * from `dbt_s2_fixture`.`odd-name`"),
        "{sent}"
    );
    client.shutdown();
}

fn a_scratch_table_that_is_not_there_says_which_model_or_source_it_is() {
    let (mut client, connector) = start_live_client("scratch-missing");
    let text = "select * from {{ ref('stg_customers') }};\n\
                select * from `dbt_s2_fixture`.`stg_customers`;\n\
                select * from {{ source('shop', 'raw_regions') }}\n";
    let uri = open_scratch(&mut client, text);
    *connector.warehouse.unreadable.lock().unwrap() = Some("stg_customers".to_string());
    let started = Instant::now();
    let by_ref = loop {
        let result = run_scratch(&mut client, &uri, 0);
        if result["sql"]
            .as_str()
            .is_some_and(|sql| sql.contains("`dbt_s2_fixture`.`stg_customers`"))
        {
            break result;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "{result}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(by_ref["outcome"], "rejected", "{by_ref}");
    assert_eq!(
        by_ref["problem"]["message"],
        golden("scratch-model-not-built")
    );
    assert_eq!(by_ref["problem"]["code"], 1146);
    let typed = run_scratch(&mut client, &uri, 1);
    assert_eq!(
        typed["problem"]["message"],
        "Table 'dbt_s2_fixture.stg_customers' doesn't exist (SingleStore 1146)",
        "a table the statement names itself keeps the engine's text"
    );
    *connector.warehouse.unreadable.lock().unwrap() = Some("raw_regions".to_string());
    let by_source = run_scratch(&mut client, &uri, 2);
    assert_eq!(
        by_source["problem"]["message"],
        golden("scratch-source-not-found")
    );
    client.shutdown();
}

fn two_dashes_before_a_digit_are_no_comment_in_a_scratch_file() {
    let (mut client, connector) = start_live_client("scratch-dashes");
    let text = "select 2 --1; select 78 as marker\n";
    let uri = open_scratch(&mut client, text);
    let run_at = |client: &mut Client, character: u32| {
        let params = json!({"textDocument": {"uri": uri}, "character": character,
                            "line": 0, "rowLimit": 2, "timeoutSeconds": 60});
        let id = client.send_request("dbtS2/runScratch", params);
        client.wait_for_answer(&id).unwrap()
    };
    let first = run_at(&mut client, 0);
    assert_eq!(first["sql"], "select 2 --1 limit 3", "{first}");
    let second = run_at(&mut client, 20);
    assert_eq!(second["sql"], "select 78 as marker limit 3", "{second}");
    let sent: Vec<String> = connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, _)| *channel == Channel::Interactive)
        .map(|(_, sql)| sql)
        .collect();
    assert_eq!(sent.len(), 2, "{sent:?}");
    client.shutdown();
}

fn a_scratch_write_is_refused_with_its_reason() {
    let (mut client, connector) = start_live_client("scratch-write");
    let uri = open_scratch(&mut client, "delete from {{ ref('stg_orders') }}\n");
    let result = run_scratch(&mut client, &uri, 0);
    assert_eq!(result["outcome"], "notSent", "{result}");
    assert_eq!(
        result["header"],
        "scratch.sql · line 1 · default · not sent"
    );
    assert_eq!(
        result["problem"]["message"],
        "Not sent: this statement starts with DELETE. dbt S2 only sends SELECT."
    );
    let uri = open_scratch(&mut client, "select 1;\nselect 2 into @x\n");
    let result = run_scratch(&mut client, &uri, 1);
    assert_eq!(
        result["problem"]["message"],
        "Not sent: this SELECT writes its result somewhere (INTO). dbt S2 only sends a \
         SELECT that returns rows."
    );
    let result = run_scratch(&mut client, &uri, 0);
    assert_eq!(
        result["outcome"], "rows",
        "the first statement alone: {result}"
    );
    let interactive = connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, sql)| {
            *channel == Channel::Interactive && sql.contains("delete")
        })
        .count();
    assert_eq!(interactive, 0, "nothing of the write was sent");
    client.shutdown();
}

/// The ranges of `(start line, start column, end line, end column)`.
fn selected(ranges: &[(u32, u32, u32, u32)]) -> Value {
    let ranges: Vec<Value> = ranges
        .iter()
        .map(|(l1, c1, l2, c2)| {
            json!({"start": {"line": l1, "character": c1}, "end": {"line": l2, "character": c2}})
        })
        .collect();
    Value::Array(ranges)
}

/// Starts a run of the scratch file; `selections` null or an array of ranges.
fn start_run(
    client: &mut Client,
    uri: &str,
    selections: Value,
    token: &str,
) -> RequestId {
    start_run_on(client, uri, selections, token, json!({}))
}

fn start_run_on(
    client: &mut Client,
    uri: &str,
    selections: Value,
    token: &str,
    more: Value,
) -> RequestId {
    let mut params = json!({"textDocument": {"uri": uri}, "selections": selections,
                            "rowLimit": 2, "timeoutSeconds": 60, "progressToken": token});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    client.send_request("dbtS2/runScratchFile", params)
}

/// The steps of the run `token` told, in the order they came.
fn steps_of(client: &Client, token: &str) -> Vec<Value> {
    client
        .notifications
        .iter()
        .filter(|note| {
            note.method == "dbtS2/scratchRunProgress"
                && note.params["progressToken"] == token
        })
        .map(|note| note.params["step"].clone())
        .collect()
}

/// The result of each statement, by its index.
fn results_of(steps: &[Value]) -> Vec<Value> {
    let mut results = Vec::new();
    for step in steps.iter().filter(|step| step["kind"] == "done") {
        let index = step["index"].as_u64().unwrap() as usize;
        assert_eq!(index, results.len(), "results come in order: {steps:?}");
        results.push(step["result"].clone());
    }
    results
}

fn run_file(
    client: &mut Client,
    uri: &str,
    selections: Value,
    token: &str,
) -> (Value, Vec<Value>) {
    let id = start_run(client, uri, selections, token);
    let end = client.wait_for_answer(&id).unwrap();
    (end, steps_of(client, token))
}

/// What the interactive channel was sent, in order.
fn interactive(connector: &FakeConnector) -> Vec<String> {
    connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, _)| *channel == Channel::Interactive)
        .map(|(_, sql)| sql)
        .collect()
}

fn a_selection_runs_exactly_its_text() {
    let (mut client, connector) = start_live_client("run-selection");
    let text =
        "select 1 as one;\nselect 2 as two;\nselect 3 as three from t where a = 1;\n";
    let uri = open_scratch(&mut client, text);
    // Out of order, the second cut in the middle of its statement.
    let ranges = selected(&[(2, 0, 2, 24), (1, 0, 1, 15)]);
    let (end, steps) = run_file(&mut client, &uri, ranges, "selection");
    assert_eq!(end["ended"], "finished", "{end}");
    assert_eq!(
        interactive(&connector),
        [
            "select 2 as two limit 3",
            "select 3 as three from t limit 3"
        ]
    );
    assert_eq!(steps[0]["kind"], "planned", "{steps:?}");
    assert_eq!(steps[0]["file"], "scratch.sql");
    let planned = steps[0]["statements"].as_array().unwrap();
    assert_eq!(planned.len(), 2);
    assert_eq!(
        planned[0]["range"]["start"],
        json!({"line": 1, "character": 0})
    );
    assert_eq!(planned[0]["excerpt"], "select 2 as two");
    assert_eq!(
        planned[1]["range"]["start"],
        json!({"line": 2, "character": 0})
    );
    let results = results_of(&steps);
    let header = results[1]["header"].as_str().unwrap();
    assert!(
        header.starts_with("scratch.sql · line 3 · default · "),
        "{header}"
    );

    // A caret selects nothing: the whole file runs.
    let (end, steps) =
        run_file(&mut client, &uri, selected(&[(0, 16, 0, 16)]), "caret");
    assert_eq!(end["ended"], "finished");
    assert_eq!(results_of(&steps).len(), 3, "a caret selects nothing");

    // White space alone, or only a comment: nothing is sent, and the reason is the golden's.
    let sent = interactive(&connector).len();
    let blank = open_scratch(&mut client, "select 4;\n\n\n-- a comment\n");
    for (selection, token) in [((1, 0, 2, 0), "blank"), ((3, 0, 3, 12), "comment")] {
        let id = start_run(&mut client, &blank, selected(&[selection]), token);
        assert_eq!(
            client.wait_for_answer(&id).unwrap_err(),
            golden("run-selection-none"),
            "{token}"
        );
    }
    // A selection the text does not hold, past the end of its line: nothing runs, not
    // the whole file either.
    let id = start_run(&mut client, &blank, selected(&[(0, 0, 0, 400)]), "unread");
    assert_eq!(
        client.wait_for_answer(&id).unwrap_err(),
        golden("run-selection-unreadable")
    );
    assert_eq!(interactive(&connector).len(), sent, "nothing was sent");
    client.shutdown();
}

fn a_file_runs_its_statements_in_order() {
    let (mut client, connector) = start_live_client("run-file-order");
    let text = "select 1 as one;\n\n-- the orders\nselect order_id\nfrom {{ ref('stg_orders') }};\nselect 3 as three\n";
    let uri = open_scratch(&mut client, text);
    let (end, steps) = run_file(&mut client, &uri, json!([]), "whole");
    assert_eq!(end["ended"], "finished", "{end}");
    assert!(end["elapsedMs"].as_u64().is_some(), "{end}");
    let kinds: Vec<String> = steps
        .iter()
        .map(|step| match step["index"].as_u64() {
            Some(index) => format!("{} {index}", step["kind"].as_str().unwrap()),
            None => step["kind"].as_str().unwrap().to_string(),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "planned",
            "running 0",
            "done 0",
            "running 1",
            "done 1",
            "running 2",
            "done 2"
        ]
    );
    assert_eq!(steps[0]["target"], "default");
    let lines: Vec<&Value> = steps[0]["statements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|statement| &statement["range"]["start"]["line"])
        .collect();
    assert_eq!(lines, [&json!(0), &json!(3), &json!(5)]);
    assert_eq!(steps[0]["statements"][1]["excerpt"], "select order_id…");
    assert_eq!(
        interactive(&connector),
        [
            "select 1 as one limit 3",
            "select order_id\nfrom `dbt_s2_fixture`.`stg_orders` limit 3",
            "select 3 as three limit 3",
        ]
    );
    let results = results_of(&steps);
    let ids: Vec<u64> = results
        .iter()
        .map(|result| result["resultId"].as_u64().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids[0] < ids[1] && ids[1] < ids[2], "{ids:?}");
    let header = results[1]["header"].as_str().unwrap();
    assert!(
        header.starts_with("scratch.sql · line 4 · default · 2 rows, more exist · "),
        "{header}"
    );
    // Every result of the run keeps its rows for the cell detail.
    for result in &results {
        let id = result["resultId"].clone();
        let cell = client.request(
            "dbtS2/cellText",
            json!({"resultId": id, "row": 0, "column": 1}),
        );
        assert_eq!(cell["text"].as_str().unwrap().len(), 2_500, "{cell}");
    }
    client.shutdown();
}

fn a_refused_statement_is_not_sent_and_the_run_goes_on() {
    let (mut client, connector) = start_live_client("run-refused");
    let text = "select 1 as one;\n\
                delete from {{ ref('stg_orders') }};\n\
                select 2 into @x;\n\
                select 4 as four;\n";
    let uri = open_scratch(&mut client, text);
    let (end, steps) = run_file(&mut client, &uri, json!([]), "refused");
    assert_eq!(end["ended"], "finished", "{end}");
    let results = results_of(&steps);
    let outcomes: Vec<&Value> =
        results.iter().map(|result| &result["outcome"]).collect();
    assert_eq!(outcomes, ["rows", "notSent", "notSent", "rows"]);
    assert_eq!(
        results[1]["problem"]["message"],
        "Not sent: this statement starts with DELETE. dbt S2 only sends SELECT."
    );
    assert_eq!(
        results[1]["header"],
        "scratch.sql · line 2 · default · not sent"
    );
    assert_eq!(
        results[2]["problem"]["message"],
        "Not sent: this SELECT writes its result somewhere (INTO). dbt S2 only sends a \
         SELECT that returns rows."
    );
    assert_eq!(
        interactive(&connector),
        ["select 1 as one limit 3", "select 4 as four limit 3"],
        "only what the guard lets through was sent"
    );
    client.shutdown();
}

fn an_engine_error_keeps_its_code_and_the_run_goes_on() {
    let (mut client, connector) = start_live_client("run-engine-error");
    let text = "select 1 as one;\nselect nosuch_col from t;\nselect 3 as three;\n";
    let uri = open_scratch(&mut client, text);
    let (end, steps) = run_file(&mut client, &uri, json!([]), "engine");
    assert_eq!(end["ended"], "finished", "{end}");
    let results = results_of(&steps);
    assert_eq!(results[1]["outcome"], "rejected", "{}", results[1]);
    assert_eq!(
        results[1]["problem"]["message"],
        "Unknown column 'nosuch_col' in 'field list' (SingleStore 1054)"
    );
    assert_eq!(results[1]["problem"]["code"], 1054);
    assert_eq!(results[2]["outcome"], "rows", "the run went on");
    assert_eq!(interactive(&connector).len(), 3);
    client.shutdown();
}

fn cancel_stops_the_rest_of_the_run() {
    let (mut client, connector) = start_live_client("run-cancel");
    let text =
        "select 1 as one;\nselect sleep(30);\nselect 3 as three;\nselect 4 as four;\n";
    let uri = open_scratch(&mut client, text);
    let id = start_run(&mut client, &uri, json!([]), "cancelled");
    wait_until_sent(&connector, "sleep(");
    let asked = Instant::now();
    client.cancel(&id);
    let end = client.wait_for_answer(&id).unwrap();
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(end["ended"], "cancelled", "{end}");
    let results = results_of(&steps_of(&client, "cancelled"));
    let outcomes: Vec<&Value> =
        results.iter().map(|result| &result["outcome"]).collect();
    assert_eq!(outcomes, ["rows", "cancelled", "notRun", "notRun"]);
    assert!(results[0]["page"].is_object(), "the first keeps its rows");
    let reason = golden("run-cancelled").replace("{n}", "2");
    assert_eq!(results[2]["problem"]["message"], reason);
    assert_eq!(results[3]["problem"]["message"], reason);
    assert_eq!(
        results[2]["header"],
        "scratch.sql · line 3 · default · not run"
    );
    assert_eq!(
        interactive(&connector).len(),
        2,
        "the statements after the cancelled one were not sent"
    );
    client.shutdown();
}

fn a_new_run_replaces_the_running_one() {
    let (mut client, connector) = start_live_client("run-replaced");
    let text = "select sleep(30);\nselect 2 as two;\n";
    let uri = open_scratch(&mut client, text);
    let first = start_run(&mut client, &uri, json!([]), "first");
    wait_until_sent(&connector, "sleep(");
    let quick = open_scratch_named(&mut client, "quick.sql", "select 7 as seven;\n");
    let second = start_run(&mut client, &quick, json!([]), "second");
    let old = client.wait_for_answer(&first).unwrap();
    assert_eq!(old["ended"], "cancelled", "{old}");
    let new = client.wait_for_answer(&second).unwrap();
    assert_eq!(new["ended"], "finished", "{new}");
    let old_results = results_of(&steps_of(&client, "first"));
    assert_eq!(old_results[0]["outcome"], "cancelled");
    assert_eq!(
        old_results[1]["problem"]["message"],
        golden("run-cancelled").replace("{n}", "1")
    );
    let new_results = results_of(&steps_of(&client, "second"));
    assert_eq!(new_results[0]["outcome"], "rows");
    assert_eq!(
        interactive(&connector),
        ["select sleep(30) limit 3", "select 7 as seven limit 3"],
        "the second statement of the replaced run was never sent"
    );
    client.shutdown();
}

fn the_101st_statement_stops_the_whole_run_before_it_starts() {
    let (mut client, connector) = start_live_client("run-too-many");
    let many = |count: usize| -> String {
        (0..count).map(|n| format!("select {n} as n;\n")).collect()
    };
    let uri = open_scratch(&mut client, &many(101));
    let id = start_run(&mut client, &uri, json!([]), "many");
    let refused = client.wait_for_answer(&id).unwrap_err();
    assert_eq!(
        refused,
        golden("run-too-many-statements")
            .replace("{file}", "scratch.sql")
            .replace("{count}", "101")
    );
    assert!(
        steps_of(&client, "many").is_empty(),
        "no statement was told"
    );
    assert!(interactive(&connector).is_empty(), "nothing was sent");
    let selected_all = selected(&[(0, 0, 101, 0)]);
    let id = start_run(&mut client, &uri, selected_all, "selected-many");
    assert_eq!(
        client.wait_for_answer(&id).unwrap_err(),
        golden("run-too-many-statements")
            .replace("{file}", "The selection")
            .replace("{count}", "101")
    );
    let ok = open_scratch_named(&mut client, "hundred.sql", &many(100));
    let (end, steps) = run_file(&mut client, &ok, json!([]), "hundred");
    assert_eq!(end["ended"], "finished", "{end}");
    assert_eq!(results_of(&steps).len(), 100);
    assert_eq!(interactive(&connector).len(), 100);
    client.shutdown();
}

fn the_run_stops_keeping_results_at_its_size_limit() {
    let (mut client, connector) = start_live_client("run-size-limit");
    let text =
        "select 'big_result_50' as a;\nselect 'big_result_20' as b;\nselect 3 as c;\n";
    let uri = open_scratch(&mut client, text);
    let (end, steps) = run_file(&mut client, &uri, json!([]), "size");
    assert_eq!(end["ended"], "sizeLimit", "{end}");
    let results = results_of(&steps);
    assert_eq!(results[0]["outcome"], "rows");
    assert_eq!(results[1]["outcome"], "rows");
    assert_eq!(results[2]["outcome"], "notRun", "{}", results[2]);
    assert_eq!(results[2]["problem"]["message"], golden("run-size-limit"));
    assert_eq!(interactive(&connector).len(), 2, "the third was not sent");
    let mebibyte = 1024 * 1024;
    assert_eq!(
        *connector.warehouse.byte_limits.lock().unwrap(),
        [16 * mebibyte, 14 * mebibyte],
        "a statement is read up to what is left of the 64 MiB"
    );
    client.shutdown();
}

fn a_statement_cut_by_what_is_left_of_the_run_names_the_runs_limit() {
    let (mut client, connector) = start_live_client("run-size-limit-statement");
    let text = "select 'big_result_30_cut' as a;\nselect 'big_result_40' as b;\n\
                select 'big_result_30_cut' as c;\nselect 4 as d;\n";
    let uri = open_scratch(&mut client, text);
    let (end, steps) = run_file(&mut client, &uri, json!([]), "cut");
    assert_eq!(end["ended"], "sizeLimit", "{end}");
    let mebibyte = 1024 * 1024;
    assert_eq!(
        *connector.warehouse.byte_limits.lock().unwrap(),
        [16 * mebibyte, 16 * mebibyte, 8 * mebibyte]
    );
    let results = results_of(&steps);
    // Cut at its own 16 MB, as a single statement says it.
    assert_eq!(
        results[0]["problem"]["message"],
        "Stopped at 16 MB of rows: the page shows the rows read until then."
    );
    assert_eq!(results[1]["problem"], Value::Null, "{}", results[1]);
    // Cut at the 8 MiB the run had left: the run's limit, not 8 MB of its own.
    assert_eq!(results[2]["outcome"], "rows", "{}", results[2]);
    assert_eq!(
        results[2]["problem"]["message"],
        golden("run-size-limit-statement"),
        "{}",
        results[2]
    );
    assert_eq!(results[3]["problem"]["message"], golden("run-size-limit"));
    client.shutdown();
}

fn a_lost_connection_stops_the_run() {
    let (mut client, connector) = start_live_client("run-connection-lost");
    let text = "select 1 as one;\nselect 'drop_connection';\nselect 3 as three;\nselect 4 as four;\n";
    let uri = open_scratch(&mut client, text);
    let (end, steps) = run_file(&mut client, &uri, json!([]), "lost");
    assert_eq!(end["ended"], "connectionLost", "{end}");
    let results = results_of(&steps);
    let outcomes: Vec<&Value> =
        results.iter().map(|result| &result["outcome"]).collect();
    assert_eq!(outcomes, ["rows", "connectionLost", "notRun", "notRun"]);
    let reason = golden("run-connection-lost").replace("{n}", "2");
    assert_eq!(results[2]["problem"]["message"], reason);
    assert_eq!(results[3]["problem"]["message"], reason);
    assert_eq!(interactive(&connector).len(), 2);
    client.shutdown();
}

fn another_target_is_asked_about_once_per_run() {
    let (mut client, connector) = start_live_client("run-other-target");
    let text = "select customer_id\nfrom {{ ref('stg_customers') }};\n\
                select * from {{ ref('stg_customers') }};\nselect 3 as three;\n";
    let uri = open_scratch(&mut client, text);
    wait_for_text_analysed(&mut client, &uri);
    let nightly = client.request("dbtS2/runTarget", json!({"target": "nightly"}));
    assert_eq!(nightly["kind"], "ready", "{nightly}");
    assert_eq!(*connector.resolved.lock().unwrap(), ["nightly"]);
    let connects = connector.connects();
    let more = json!({"target": "nightly", "accepted": accepted()["accepted"].clone()});
    let id = start_run_on(&mut client, &uri, json!([]), "nightly-run", more);
    let end = client.wait_for_answer(&id).unwrap();
    assert_eq!(end["ended"], "finished", "{end}");
    let steps = steps_of(&client, "nightly-run");
    assert_eq!(steps[0]["target"], "nightly");
    let results = results_of(&steps);
    assert_eq!(results.len(), 3);
    for result in &results {
        let header = result["header"].as_str().unwrap();
        assert!(header.contains(" · nightly · "), "{header}");
    }
    assert_eq!(
        results[0]["sql"],
        "select customer_id\nfrom `dbt_s2_fixture`.`nightly_stg_customers` limit 3"
    );
    assert_eq!(
        *connector.resolved.lock().unwrap(),
        ["nightly"],
        "the target was resolved once, for the question and the three statements"
    );
    assert_eq!(
        connector.connects(),
        connects + 1,
        "one connection of its own"
    );
    client.shutdown();
}

/// The engine's plan of a repartitioning join, its `orders` table renamed to the
/// fixture's stg_orders so that the scan links to that model.
fn plan_fixture(kind: &str) -> String {
    let path = fixture().join(format!("../live/{kind}_repartition.json"));
    std::fs::read_to_string(path)
        .unwrap()
        .replace("\"table\": \"orders\"", "\"table\": \"stg_orders\"")
}

fn plan(client: &mut Client, method: &str, relative: &str, timeout: u32) -> Value {
    let params = json!({"textDocument": {"uri": client.uri(relative)},
                        "scope": {"kind": "model"}, "timeoutSeconds": timeout});
    let id = client.send_request(method, params);
    client.wait_for_answer(&id).unwrap()
}

/// A profile of what the explain that answered `explained` explained.
fn profile_explained(
    client: &mut Client,
    relative: &str,
    timeout: u32,
    explained: &Value,
) -> RequestId {
    let params = json!({"textDocument": {"uri": client.uri(relative)},
                        "scope": {"kind": "model"}, "timeoutSeconds": timeout,
                        "explained": explained["statementToken"]});
    client.send_request("dbtS2/profileQuery", params)
}

fn a_profile_runs_only_what_was_explained() {
    let (mut client, connector) = start_live_client("profile-token");
    let file = "models/marts/order_payments.sql";
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 60);
    assert!(explained["statementToken"].is_string(), "{explained}");
    let refused = client
        .ask(
            "dbtS2/profileQuery",
            json!({"textDocument": {"uri": client.uri(file)},
                   "scope": {"kind": "model"}, "timeoutSeconds": 60}),
        )
        .unwrap_err();
    assert_eq!(refused, golden("profile-not-explained"));
    client.save_replacing(file, "o.order_id,", "o.order_id, o.customer_id,");
    let id = profile_explained(&mut client, file, 60, &explained);
    let changed = client.wait_for_answer(&id).unwrap();
    assert_eq!(changed["outcome"], "notSent", "{changed}");
    assert_eq!(
        changed["problem"]["message"],
        golden("profile-changed").replace("{model}", "order_payments")
    );
    let profiled = connector
        .warehouse
        .sent()
        .iter()
        .filter(|(_, sql)| sql.starts_with("profile "))
        .count();
    assert_eq!(profiled, 0);
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 60);
    let id = profile_explained(&mut client, file, 60, &explained);
    assert_eq!(client.wait_for_answer(&id).unwrap()["outcome"], "plan");
    client.shutdown();
}

fn a_profile_after_an_upstream_model_computed_on_the_fly_changed_says_so() {
    let (mut client, connector) = start_live_client("profile-upstream-changed");
    let file = "models/marts/customer_orders.sql";
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 60);
    assert!(explained["statementToken"].is_string(), "{explained}");
    let upstream = "models/staging/stg_customers.sql";
    client.save_replacing(upstream, "    region,\n", "    upper(region) as region,\n");
    let read = client.check(upstream);
    let _ = client.wait_for_answer(&read);
    let id = profile_explained(&mut client, file, 60, &explained);
    let changed = client.wait_for_answer(&id).unwrap();
    assert_eq!(changed["outcome"], "notSent", "{changed}");
    assert_eq!(
        changed["problem"]["message"],
        golden("profile-changed").replace("{model}", "customer_orders")
    );
    let profiled = connector
        .warehouse
        .sent()
        .iter()
        .filter(|(_, sql)| sql.starts_with("profile "))
        .count();
    assert_eq!(profiled, 0);
    client.shutdown();
}

fn a_profile_asked_on_another_connection_is_refused() {
    let (mut client, connector) = start_live_client("profile-other-connection");
    let file = "models/marts/order_payments.sql";
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 60);
    client.request("dbtS2/goOffline", Value::Null);
    let profiles = client.project.join("profiles.yml");
    let text = std::fs::read_to_string(&profiles).unwrap();
    std::fs::write(
        &profiles,
        text.replace("  target: default\n", "  target: run\n"),
    )
    .unwrap();
    client.request("dbtS2/reindex", Value::Null);
    client.wait_for_status("indexing", |status| status["phase"] == "indexing");
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    let id = profile_explained(&mut client, file, 60, &explained);
    let refused = client.wait_for_answer(&id).unwrap();
    assert_eq!(refused["outcome"], "notSent", "{refused}");
    assert_eq!(
        refused["problem"]["message"],
        golden("profile-changed").replace("{model}", "order_payments")
    );
    let profiled = connector
        .warehouse
        .sent()
        .iter()
        .filter(|(_, sql)| sql.starts_with("profile "))
        .count();
    assert_eq!(profiled, 0, "nothing was profiled on the other connection");
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 60);
    let id = profile_explained(&mut client, file, 60, &explained);
    assert_eq!(client.wait_for_answer(&id).unwrap()["outcome"], "plan");
    client.shutdown();
}

fn an_explain_or_profile_on_unsaved_changes_says_it_ran_the_saved_file() {
    let (mut client, _) = start_live_client("plan-unsaved");
    let file = "models/marts/order_payments.sql";
    let shown = |result: &Value| {
        let header = result["header"].as_str().unwrap();
        let mut segments: Vec<&str> = header.split(" · ").collect();
        let at = segments
            .iter()
            .position(|segment| segment.ends_with(" s"))
            .unwrap();
        segments[at] = "0.1 s";
        segments.join(" · ")
    };
    let saved = plan(&mut client, "dbtS2/explainQuery", file, 60);
    assert!(
        !saved["header"].as_str().unwrap().contains("last saved"),
        "{saved}"
    );
    let uri = client.uri(file);
    let params = |extra: Value| {
        let mut params = json!({"textDocument": {"uri": uri},
                                "scope": {"kind": "model"}, "timeoutSeconds": 60,
                                "unsaved": true});
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    let explain = params(json!({}));
    let id = client.send_request("dbtS2/explainQuery", explain);
    let explained = client.wait_for_answer(&id).unwrap();
    assert_eq!(
        shown(&explained),
        golden("plan-header-unsaved"),
        "{explained}"
    );
    let profile = params(json!({"explained": explained["statementToken"]}));
    let id = client.send_request("dbtS2/profileQuery", profile);
    let profiled = client.wait_for_answer(&id).unwrap();
    assert!(
        profiled["header"]
            .as_str()
            .unwrap()
            .ends_with(" · last saved version"),
        "{profiled}"
    );
    let scratch = open_scratch(&mut client, "select 1 as one;\n");
    let started = Instant::now();
    while client
        .request(
            "textDocument/codeLens",
            json!({"textDocument": {"uri": scratch}}),
        )
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(started.elapsed() < Duration::from_secs(20), "never scratch");
    }
    let mut on_screen = params(json!({"line": 0, "character": 0}));
    on_screen["textDocument"] = json!({"uri": scratch});
    let id = client.send_request("dbtS2/explainQuery", on_screen);
    let planned = client.wait_for_answer(&id).unwrap();
    assert_eq!(planned["outcome"], "plan", "{planned}");
    assert!(
        !planned["header"].as_str().unwrap().contains("last saved"),
        "a scratch statement is the text on screen: {planned}"
    );
    client.shutdown();
}

fn the_explain_tree_flags_repartition_and_broadcast() {
    let (mut client, connector) = start_live_client("explain-tree");
    let file = "models/marts/order_payments.sql";
    let lenses = client.request(
        "textDocument/codeLens",
        json!({"textDocument": {"uri": client.uri(file)}}),
    );
    let titles: Vec<&str> = lenses
        .as_array()
        .unwrap()
        .iter()
        .filter(|lens| lens["range"]["start"]["line"] == 0)
        .filter_map(|lens| lens["command"]["title"].as_str())
        .collect();
    assert!(
        titles.windows(2).any(|pair| pair == ["Preview", "Explain"]),
        "{titles:?}"
    );
    let result = plan(&mut client, "dbtS2/explainQuery", file, 60);
    assert_eq!(result["outcome"], "plan", "{result}");
    assert!(
        result["header"]
            .as_str()
            .unwrap()
            .starts_with("order_payments · default · plan · "),
        "{result}"
    );
    assert!(
        result["raw"]
            .as_str()
            .unwrap()
            .contains("\"executor\": \"Gather\"")
    );
    let mut flagged = Vec::new();
    let mut links = Vec::new();
    fn walk(
        step: &Value,
        flagged: &mut Vec<(String, String)>,
        links: &mut Vec<String>,
    ) {
        if let Some(finding) = step["finding"].as_str() {
            flagged.push((
                step["operator"].as_str().unwrap().to_string(),
                finding.to_string(),
            ));
        }
        if let Some(uri) = step["location"]["uri"].as_str() {
            links.push(uri.to_string());
        }
        for child in step["children"].as_array().unwrap() {
            walk(child, flagged, links);
        }
    }
    walk(&result["steps"][0], &mut flagged, &mut links);
    assert_eq!(flagged.len(), 2, "{flagged:?}");
    assert_eq!(flagged[0].0, "Repartition");
    assert_eq!(flagged[1].0, "Broadcast");
    assert_eq!(links, [client.uri("models/staging/stg_orders.sql")]);
    let explained = connector
        .warehouse
        .sent()
        .into_iter()
        .filter(|(channel, sql)| {
            *channel == Channel::Interactive && sql.starts_with("explain json ")
        })
        .count();
    assert_eq!(explained, 1);
    client.shutdown();
}

fn profile_asks_first_with_the_estimate() {
    let (mut client, connector) = start_live_client("profile");
    let file = "models/marts/customer_orders.sql";
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 120);
    assert_eq!(
        explained["profilePrompt"],
        "Profile customer_orders?\n\nThis runs the whole query: about 450,000 rows are \
         read and then discarded. It stops after 120 s."
    );
    let sent_before = connector.warehouse.sent().len();
    let id = profile_explained(&mut client, file, 120, &explained);
    let profiled = client.wait_for_answer(&id).unwrap();
    assert_eq!(profiled["outcome"], "plan", "{profiled}");
    assert!(
        profiled["header"]
            .as_str()
            .unwrap()
            .starts_with("customer_orders · default · profile, 3 rows · "),
        "{profiled}"
    );
    assert_eq!(profiled["steps"][0]["actualRows"], 7);
    let sent: Vec<String> = connector.warehouse.sent()[sent_before..]
        .iter()
        .filter(|(channel, _)| *channel == Channel::Interactive)
        .map(|(_, sql)| sql.clone())
        .collect();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[0].starts_with("profile with `__s2__stg_customers` as ("),
        "{sent:?}"
    );
    assert_eq!(sent[1], "show profile json");
    client.shutdown();
}

/// A chain of `steps` steps, each the only input of the one above it.
fn nested_plan(steps: usize) -> String {
    let mut json = String::from(r#"{"explain":["#);
    for _ in 1..steps {
        json.push_str(r#"{"executor":"Project","inputs":["#);
    }
    json.push_str(r#"{"executor":"ColumnStoreScan","table":"t","db":"d"}"#);
    for _ in 1..steps {
        json.push_str("]}");
    }
    json.push_str("]}");
    json
}

fn a_plan_is_read_up_to_a_thousand_steps_deep() {
    let (mut client, _) = start_live_client("deep-plan");
    let uri = open_scratch(
        &mut client,
        "select 'deep_plan_1000' as d;\nselect 'deep_plan_1001' as d;\nselect 'deep_plan_1100' as d;\n",
    );
    let started = Instant::now();
    while client
        .request(
            "textDocument/codeLens",
            json!({"textDocument": {"uri": uri}}),
        )
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(started.elapsed() < Duration::from_secs(20), "never scratch");
    }
    let explain = |client: &mut Client, line: u32| {
        let params = json!({"textDocument": {"uri": uri}, "line": line,
                            "scope": {"kind": "model"}, "timeoutSeconds": 60});
        let id = client.send_request("dbtS2/explainQuery", params);
        client.wait_for_answer(&id).unwrap()
    };
    let result = explain(&mut client, 0);
    assert_eq!(result["outcome"], "plan", "{}", result["problem"]);
    let mut depth = 0;
    let mut step = &result["steps"][0];
    while step.is_object() {
        depth += 1;
        step = &step["children"][0];
    }
    assert_eq!(depth, 1_000);
    let result = explain(&mut client, 1);
    assert_eq!(result["problem"]["message"], golden("plan-too-deep"));
    let result = explain(&mut client, 2);
    assert_eq!(result["problem"]["message"], golden("plan-too-nested"));
    client.shutdown();
}

fn a_profile_past_the_time_limit_is_stopped() {
    let (mut client, _) = start_live_client("profile-time-limit");
    let file = "models/staging/stg_payments.sql";
    client.save_replacing(file, "select *", "select *, sleep(30) as nap");
    let explained = plan(&mut client, "dbtS2/explainQuery", file, 1);
    let started = Instant::now();
    let id = profile_explained(&mut client, file, 1, &explained);
    let profiled = client.wait_for_answer(&id).unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(profiled["outcome"], "timedOut", "{profiled}");
    assert_eq!(
        profiled["header"],
        "stg_payments · default · stopped after 1 s (time limit)"
    );
    assert_eq!(
        profiled["problem"]["message"],
        "Stopped after 1 s, the time limit in dbtS2.live.timeoutSeconds. The statement \
         was cancelled on the server."
    );
    client.shutdown();
}

fn wait_until_running(connector: &FakeConnector) {
    let started = Instant::now();
    while connector.warehouse.running.lock().unwrap().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20), "it never ran");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until the interactive channel was sent a statement holding `text`, and it runs.
fn wait_until_sent(connector: &FakeConnector, text: &str) {
    let started = Instant::now();
    while !connector
        .warehouse
        .sent()
        .iter()
        .any(|(channel, sql)| *channel == Channel::Interactive && sql.contains(text))
    {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{text} was not sent"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
}

fn a_crash_while_answering_costs_one_answer() {
    let (mut client, _) = start_live_client("live-crash");
    let uri =
        open_scratch(&mut client, "select 'crash_here' as c;\nselect 1 as one;\n");
    let params = json!({"textDocument": {"uri": uri}, "character": 0, "line": 0, "rowLimit": 2,
                        "timeoutSeconds": 60});
    let id = client.send_request("dbtS2/runScratch", params);
    let started = Instant::now();
    assert_eq!(
        client.wait_for_answer(&id).unwrap_err(),
        golden("live-crash")
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let logged = client.notifications.iter().any(|note| {
        note.method == "window/logMessage"
            && note.params["message"].as_str().is_some_and(|line| {
                line.contains("the fake warehouse crashed on purpose")
            })
    });
    assert!(logged, "the log has the panic");
    assert_eq!(run_scratch(&mut client, &uri, 1)["outcome"], "rows");
    client.shutdown();
}

fn a_replaced_profile_sends_nothing() {
    let (mut client, connector) = start_live_client("profile-replaced");
    let uri = open_scratch(
        &mut client,
        "select sleep(30) as linger;\nselect 1 as one;\n",
    );
    let run = |client: &mut Client, line: u32| {
        let params = json!({"textDocument": {"uri": uri}, "character": 0, "line": line, "rowLimit": 2,
                            "timeoutSeconds": 60});
        client.send_request("dbtS2/runScratch", params)
    };
    let explained = plan(
        &mut client,
        "dbtS2/explainQuery",
        "models/marts/customer_orders.sql",
        60,
    );
    let profile = |client: &mut Client| {
        profile_explained(client, "models/marts/customer_orders.sql", 60, &explained)
    };
    let slow = run(&mut client, 0);
    wait_until_running(&connector);
    let queued = profile(&mut client);
    let fast = run(&mut client, 1);
    assert_eq!(
        client.wait_for_answer(&slow).unwrap()["outcome"],
        "cancelled"
    );
    let replaced = client.wait_for_answer(&queued).unwrap();
    assert_eq!(replaced["outcome"], "cancelled", "{replaced}");
    assert_eq!(client.wait_for_answer(&fast).unwrap()["outcome"], "rows");

    let slow = run(&mut client, 0);
    wait_until_running(&connector);
    let queued = run(&mut client, 1);
    let fast = run(&mut client, 1);
    client.wait_for_answer(&slow).unwrap();
    let replaced = client.wait_for_answer(&queued).unwrap();
    assert_eq!(replaced["outcome"], "cancelled", "{replaced}");
    assert_eq!(client.wait_for_answer(&fast).unwrap()["outcome"], "rows");
    let ones = connector
        .warehouse
        .sent()
        .iter()
        .filter(|(_, sql)| sql.contains("1 as one"))
        .count();
    assert_eq!(ones, 2, "the replaced run was not sent");

    let path = client.project.join("models/marts/customer_orders.sql");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{text}\n")).unwrap();
    let started = Instant::now();
    let waiting = profile(&mut client);
    let fast = run(&mut client, 1);
    let replaced = client.wait_for_answer(&waiting).unwrap();
    assert_eq!(replaced["outcome"], "cancelled", "{replaced}");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "taken out of the ones that wait"
    );
    assert_eq!(client.wait_for_answer(&fast).unwrap()["outcome"], "rows");
    std::thread::sleep(Duration::from_millis(5_500));
    let log = client.request("dbtS2/statementLog", Value::Null);
    let logged = std::fs::read_to_string(log["path"].as_str().unwrap()).unwrap();
    assert!(!logged.contains("profile"), "{logged}");
    client.shutdown();
}

fn preview_fails_while_offline() {
    let connector = FakeConnector::new();
    let mut client = Client::start("preview-offline", connector.clone());
    client.wait_until_ready();
    let id =
        client.preview("models/marts/order_payments.sql", json!({"kind": "model"}));
    assert_eq!(
        client.wait_for_answer(&id).unwrap_err(),
        golden("preview-offline")
    );
    assert_eq!(connector.connects(), 0);
    client.shutdown();
}

fn preview_is_answered_later_while_hover_stays_fast() {
    let (mut client, connector) = start_live_with_slow_model("preview-later");
    let id = client.preview("models/marts/slow_orders.sql", json!({"kind": "model"}));
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    let hover = client.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": client.uri("models/marts/order_payments.sql")},
               "position": {"line": 1, "character": 12}}),
    );
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    assert!(hover.is_object(), "{hover}");

    let started = Instant::now();
    client.cancel(&id);
    let result = client.wait_for_answer(&id).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(result["outcome"], "cancelled");
    let header = result["header"].as_str().unwrap();
    assert!(
        header.starts_with("slow_orders · default · cancelled after "),
        "{header}"
    );
    assert!(connector.warehouse.running.lock().unwrap().is_empty());
    client.shutdown();
}

fn new_preview_replaces_the_running_one() {
    let (mut client, _connector) = start_live_with_slow_model("preview-replaced");
    let slow = client.preview("models/marts/slow_orders.sql", json!({"kind": "model"}));
    std::thread::sleep(Duration::from_millis(300));
    let fast =
        client.preview("models/marts/order_payments.sql", json!({"kind": "model"}));
    let first = client.wait_for_answer(&slow).unwrap();
    assert_eq!(first["outcome"], "cancelled");
    let second = client.wait_for_answer(&fast).unwrap();
    assert_eq!(second["outcome"], "rows");
    assert_eq!(first["problem"], Value::Null, "the header says it");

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

fn go_offline_cancels_the_running_preview() {
    let (mut client, _connector) = start_live_with_slow_model("preview-offline-cancel");
    let slow = client.preview("models/marts/slow_orders.sql", json!({"kind": "model"}));
    std::thread::sleep(Duration::from_millis(300));
    client.request("dbtS2/goOffline", Value::Null);
    let result = client.wait_for_answer(&slow).unwrap();
    assert_eq!(result["outcome"], "cancelled");

    client.request("dbtS2/goLive", accepted());
    let slow = client.preview("models/marts/slow_orders.sql", json!({"kind": "model"}));
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    client.shutdown();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "shutdown waited for it"
    );
    let _ = slow;
}

fn preview_lenses_appear_only_while_live() {
    let connector = FakeConnector::new();
    let mut client = Client::start("code-lenses", connector);
    client.wait_until_ready();
    let params =
        json!({"textDocument": {"uri": client.uri("models/marts/order_payments.sql")}});
    let uri = client.uri("models/marts/order_payments.sql");
    let build = json!({"range": {"start": {"line": 0, "character": 0},
                                  "end": {"line": 0, "character": 0}},
                       "command": {"title": "Build", "command": "dbtS2.buildModel",
                                   "arguments": [uri]}});
    assert_eq!(
        client.request("textDocument/codeLens", params.clone()),
        json!([build])
    );
    client.request("dbtS2/goLive", accepted());
    client.wait_for_connection("live");
    let lenses = client.request("textDocument/codeLens", params);
    let shown: Vec<(u64, String, Value)> = lenses
        .as_array()
        .unwrap()
        .iter()
        .map(|lens| {
            (
                lens["range"]["start"]["line"].as_u64().unwrap(),
                lens["command"]["title"].as_str().unwrap().to_string(),
                lens["command"]["arguments"].clone(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (0, "Build".to_string(), json!([uri])),
            (0, "Preview".to_string(), json!([uri])),
            (0, "Explain".to_string(), json!([uri])),
            (0, "Preview orders".to_string(), json!([uri, "orders"])),
            (5, "Preview payments".to_string(), json!([uri, "payments"])),
            (10, "Preview paid".to_string(), json!([uri, "paid"])),
        ]
    );
    assert_eq!(lenses[3]["command"]["command"], "dbtS2.previewCte");
    assert!(
        client
            .requests
            .iter()
            .any(|method| method == "workspace/codeLens/refresh"),
        "{:?}",
        client.requests
    );
    client.shutdown();
}

fn forget_warehouse_columns_traces_from_yaml_again() {
    let connector = FakeConnector::new();
    let mut client = Client::start("forget-columns", connector);
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    client.wait_for_status("every column certain", |status| {
        status["certainShare"] == 1.0
    });
    assert_eq!(
        std::fs::read_dir(client.cache.join("warehouse"))
            .unwrap()
            .count(),
        1
    );
    assert_eq!(
        client.request("dbtS2/forgetWarehouseColumns", Value::Null),
        Value::Null
    );
    let status = client.wait_for_status("traced from YAML", |status| {
        status["phase"] == "ready" && status["certainShare"] != 1.0
    });
    assert!(
        (certain_share(&status) - 27.0 / 34.0).abs() < 1e-9,
        "{status}"
    );
    assert_eq!(status["connection"]["columnsReadAt"], Value::Null);
    assert_eq!(
        std::fs::read_dir(client.cache.join("warehouse"))
            .unwrap()
            .count(),
        0
    );
    client.shutdown();
}

fn preview_right_after_a_save_runs_the_saved_text() {
    let connector = FakeConnector::new();
    let mut client = Client::start("preview-after-save", connector);
    client.wait_until_ready();
    client.request("dbtS2/goLive", accepted());
    let file = client.project.join("models/staging/stg_payments.sql");
    let saved = std::fs::read_to_string(&file)
        .unwrap()
        .replace("select *", "select payment_id, paid_amount");
    std::fs::write(&file, saved).unwrap();
    let uri = client.uri("models/staging/stg_payments.sql");
    client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": uri}}),
    );
    let id =
        client.preview("models/staging/stg_payments.sql", json!({"kind": "model"}));
    let result = client.wait_for_answer(&id).unwrap();
    assert!(
        result["sql"]
            .as_str()
            .unwrap()
            .starts_with("select payment_id, paid_amount"),
        "{result}"
    );
    assert!(
        result.get("stale").is_none(),
        "a preview is never stale: {result}"
    );
    client.shutdown();
}

fn going_offline_closes_the_editors_warehouse_and_that_of_every_other_target() {
    let (mut client, connector) = start_live_client("offline-closes-all");
    let uri = open_scratch(
        &mut client,
        "select customer_id\nfrom {{ ref('stg_customers') }}\n",
    );
    wait_for_text_analysed(&mut client, &uri);
    client.request("dbtS2/runTarget", json!({"target": "nightly"}));
    run_scratch_on(&mut client, &uri, "nightly", accepted()["accepted"].clone())
        .unwrap();
    assert_eq!(
        connector.closed(),
        [false, false],
        "the editor's and the target's"
    );
    client.request("dbtS2/goOffline", Value::Null);
    assert_eq!(connector.closed(), [true, true]);
    client.request("dbtS2/goLive", accepted());
    assert_eq!(
        connector.closed(),
        [true, true, false],
        "a new connection is open"
    );
    client.shutdown();
    assert_eq!(
        connector.closed(),
        [true, true, true],
        "shutting down closes it"
    );
}

/// The fake describes only statements that name a raw table; this model's compiled
/// statement reads the built `stg_orders`, so SingleStore's check refuses it.
fn refactor_file_while_live_asks_singlestore_and_a_check_it_refuses_does_not_block_it()
{
    let (mut client, connector) = start_live_client("refactor-types");
    let file = "models/marts/order_payments.sql";
    let described = connector.warehouse.described.lock().unwrap().len();
    let uri = client.uri(file);
    let answer = client.request("dbtS2/refactorFile", json!({"uri": uri}));
    assert_eq!(answer["outcome"], "changes", "{answer}");
    let report = answer["report"].as_str().unwrap_or_default();
    assert!(
        report.ends_with(
            "\n  Types were not checked: SingleStore refused the model (error 1064).",
        ),
        "{answer}"
    );
    let asked: Vec<String> =
        connector.warehouse.described.lock().unwrap()[described..].to_vec();
    assert_eq!(
        asked.len(),
        1,
        "a check that failed is not asked again: {asked:?}"
    );
    assert!(
        asked[0].trim_start().starts_with("with orders as ("),
        "{asked:?}"
    );
    client.shutdown();
}
