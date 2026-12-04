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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use arrow::array::{StringArray, UInt64Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use lsp_server::{Message, Notification, Request, RequestId};
use s2_catalog::RelationKey;
use s2_engine::{EngineOptions, gather_offline_environment};
use s2_lsp::{ConnectRequest, WarehouseConnector};
use s2_warehouse::{
    CancelOutcome, Channel, FakeAnswer, FakeWarehouse, QueryLimits, QueryResult,
    ReadOnlySql, ResultShape, Warehouse, WarehouseError, list_columns_statement,
};
use serde_json::{Value, json};

const PASSWORD: &str = "fake-pass-91c3";
const DATABASE: &str = "dbt_s2_fixture";
/// Run only the fresh-process half, with the project and cache it names.
const FRESH_PROCESS: &str = "DBT_S2_TEST_FRESH_PROCESS";

type Test = (&'static str, fn());

const TESTS: [Test; 4] = [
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

struct SharedFake(Arc<FakeWarehouse>);

impl Warehouse for SharedFake {
    fn query(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
        limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError> {
        self.0.query(statement, channel, limits)
    }

    fn describe(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
    ) -> Result<ResultShape, WarehouseError> {
        self.0.describe(statement, channel)
    }

    fn cancel_running(
        &self,
        channel: Channel,
    ) -> Result<CancelOutcome, WarehouseError> {
        self.0.cancel_running(channel)
    }

    fn close(&self) -> Result<(), WarehouseError> {
        self.0.close()
    }
}

/// Connects to the fake, or fails with the next queued error.
struct FakeConnector {
    warehouse: Arc<FakeWarehouse>,
    failures: Mutex<VecDeque<WarehouseError>>,
    connects: AtomicUsize,
}

impl FakeConnector {
    fn new() -> Arc<FakeConnector> {
        Arc::new(FakeConnector {
            warehouse: Arc::new(shop_warehouse()),
            failures: Mutex::new(VecDeque::new()),
            connects: AtomicUsize::new(0),
        })
    }

    fn fail_next(&self, error: WarehouseError) {
        self.failures.lock().unwrap().push_back(error);
    }

    fn connects(&self) -> usize {
        self.connects.load(Ordering::SeqCst)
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
        let shared = SharedFake(self.warehouse.clone());
        let logged =
            s2_warehouse::LoggedWarehouse::new(shared, request.statement_log.clone());
        Ok(Arc::new(logged))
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
            server: Some(server),
        };
        let options = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": cache.display().to_string(),
            "debounceMs": 50,
        });
        client.request(
            "initialize",
            json!({"processId": null, "rootUri": null, "capabilities": {},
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

    fn receive(&mut self) -> Message {
        Message::read(&mut self.reader)
            .unwrap()
            .expect("the server hung up")
    }

    /// The result, or the error message.
    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        loop {
            match self.receive() {
                Message::Response(response) if response.id == id => {
                    return response.response_result.map_err(|error| error.message);
                }
                Message::Notification(note) => self.notifications.push(note),
                _ => {}
            }
        }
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

    let live = client.request("dbtS2/goLive", Value::Null);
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

    client.request("dbtS2/goLive", json!({}));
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
    let failed = client.request("dbtS2/goLive", Value::Null);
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

    let went_live = client.request("dbtS2/goLive", Value::Null);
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
    client.request("dbtS2/goLive", Value::Null);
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
