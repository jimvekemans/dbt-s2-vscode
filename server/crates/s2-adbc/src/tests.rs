use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use adbc_core::error::{Error as AdbcError, Status};
use arrow::array::{Array, AsArray};
use arrow::compute::cast;
use arrow::datatypes::DataType;

use s2_warehouse::{
    CancelOutcome, Channel, ConnectionDetails, ConversionLevel, Lane, QueryLimits,
    QueryResult, SessionSetup, SettingValue, StoppedBy, TimeLimit, Warehouse,
    WarehouseError, check_port_contract, prepare_read_only_statement,
};

use crate::driver::remember_first_load;
use crate::errors::{
    Failure, classify_connect_failure, classify_statement_failure, parse_error_text,
    scrub_secrets,
};
use crate::uri::check_uri;
use crate::*;

fn details(password: &str) -> ConnectionDetails {
    ConnectionDetails::for_target("live_shop", "default")
        .with_setting("host", SettingValue::Text("127.0.0.1".to_string()))
        .with_setting("port", SettingValue::Number("3306".to_string()))
        .with_setting("user", SettingValue::Text("dbt_s2_dev".to_string()))
        .with_setting("password", SettingValue::Text(password.to_string()))
        .with_setting("database", SettingValue::Text("dbt_s2_fixture".to_string()))
        .with_setting("schema", SettingValue::Text("dbt_s2_dev".to_string()))
        .with_setting("threads", SettingValue::Number("2".to_string()))
}

fn with(details: ConnectionDetails, key: &str, value: &str) -> ConnectionDetails {
    details.with_setting(key, SettingValue::Text(value.to_string()))
}

const ODD_PASSWORD: &str = "p@ss:/?#% w0rd&x=1";

#[test]
fn connection_details_become_the_uri_dbt_builds() {
    let plain = prepare_connection(&details(ODD_PASSWORD)).unwrap();
    assert_eq!(plain.shown_uri, "mysql://127.0.0.1:3306/dbt%5Fs2%5Ffixture");
    assert_eq!(plain.tls, None);
    let full = plain.builder.uri.as_ref().unwrap();
    assert_eq!(full.username(), "dbt%5Fs2%5Fdev");
    assert_eq!(
        full.query(),
        None,
        "the password is encoded, not a parameter"
    );

    for (mode, tls, query) in [
        ("disabled", "false", "tls=false"),
        ("preferred", "preferred", "tls=preferred"),
        ("required", "skip-verify", "tls=skip-verify"),
        ("verify_full", "true", "tls=true"),
    ] {
        let plan = prepare_connection(&with(details("x"), "ssl_mode", mode)).unwrap();
        assert_eq!(plan.tls.as_deref(), Some(tls), "{mode}");
        assert_eq!(
            plan.shown_uri,
            format!("mysql://127.0.0.1:3306/dbt%5Fs2%5Ffixture?{query}")
        );
    }
    let cleartext_tls = with(details("x"), "ssl_mode", "required")
        .with_setting("allow_cleartext_plugin", SettingValue::Flag(true));
    assert_eq!(
        prepare_connection(&cleartext_tls).unwrap().shown_uri,
        "mysql://127.0.0.1:3306/dbt%5Fs2%5Ffixture?tls=skip-verify&allowCleartextPasswords=true"
    );
    let verify_ca = with(
        with(details("x"), "ssl_mode", "verify_ca"),
        "ssl_ca",
        "/etc/ssl/certs/ca.pem",
    );
    assert_eq!(
        prepare_connection(&verify_ca).unwrap().shown_uri,
        "mysql://127.0.0.1:3306/dbt%5Fs2%5Ffixture?tls=verify_ca&ssl_ca=/etc/ssl/certs/ca.pem"
    );
    let cleartext_alone =
        details("x").with_setting("allow_cleartext_plugin", SettingValue::Flag(true));
    assert!(matches!(
        prepare_connection(&cleartext_alone),
        Err(WarehouseError::Profile { .. })
    ));
}

#[test]
fn connection_string_with_an_unknown_parameter_is_refused() {
    for (key, value) in [
        ("ssl_ca", "/certs/ca.pem&multiStatements=true"),
        ("ssl_cert", "/certs/c.pem?x"),
        ("ssl_key", "/certs/k.pem#x"),
        ("ssl_ca", "/certs/%26multiStatements=true"),
        ("ssl_ca", "/my certs/ca.pem"),
        ("ssl_ca", "/certs/ca.pem;multiStatements=true"),
        ("timeout", "5s&sql_mode=ANSI_QUOTES"),
        ("connect_timeout", "5\n"),
        ("host", "db.example.com:3306/x?multiStatements=true"),
        ("host", "user@db.example.com"),
        ("host", ""),
        ("port", "3306?multiStatements=true"),
        ("port", "99999"),
    ] {
        let refused = prepare_connection(&with(details("x"), key, value));
        match refused {
            Err(WarehouseError::UnsafeSetting { key: named, .. }) => {
                assert_eq!(named, key, "{key} = {value:?}")
            }
            Err(other) => panic!("{key} = {value:?}: {other}"),
            Ok(plan) => panic!("{key} = {value:?} accepted: {}", plan.shown_uri),
        }
    }
    let good = details("x");
    for query in [
        "multiStatements=true",
        "tls=false&sql_mode=%27ANSI_QUOTES%27",
        "interpolateParams=true",
    ] {
        let uri = url::Url::parse(&format!(
            "mysql://u:p@127.0.0.1:3306/dbt%5Fs2%5Ffixture?{query}"
        ))
        .unwrap();
        assert!(
            matches!(
                check_uri(&uri, &good),
                Err(WarehouseError::UnsafeSetting { .. })
            ),
            "{query}"
        );
    }
    let other_host = url::Url::parse("mysql://u:p@elsewhere:3306/db").unwrap();
    assert!(check_uri(&other_host, &good).is_err());
    for host in ["db-1.example.com", "10.0.0.7", "[::1]", "localhost"] {
        assert!(
            prepare_connection(&with(details("x"), "host", host)).is_ok(),
            "{host}"
        );
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("s2-adbc-tests-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"not really a driver").unwrap();
}

#[test]
fn driver_is_loaded_once_from_the_first_file_that_exists() {
    let root = scratch("locate");
    let executable = root.join("server/bin/dbt-s2");
    let bundled = root.join("server/lib/dbt").join(DRIVER_FILE_NAME);
    let setting = root.join("chosen").join(DRIVER_FILE_NAME);
    touch(&bundled);

    let found = locate_driver(Some(&setting), &executable).unwrap();
    assert_eq!(
        found.path, bundled,
        "a missing setting falls through to the bundled file"
    );
    assert_eq!(found.tried, [setting.clone(), bundled.clone()]);

    touch(&setting);
    let found = locate_driver(Some(&setting), &executable).unwrap();
    assert_eq!((found.path, found.tried.len()), (setting.clone(), 1));

    let relative = Path::new("lib").join(DRIVER_FILE_NAME);
    let found = locate_driver(Some(&relative), &executable).unwrap();
    assert_eq!(found.path, bundled, "a relative setting is never loaded");

    let mut first = None;
    remember_first_load(&mut first, &bundled).unwrap();
    remember_first_load(&mut first, &bundled).unwrap();
    let refused = remember_first_load(&mut first, &setting).unwrap_err();
    assert_eq!(
        refused,
        WarehouseError::DriverAlreadyLoaded {
            loaded: bundled.clone(),
            requested: setting.clone()
        }
    );
    assert!(refused.to_string().contains("restart the dbt S2 server"));
}

#[test]
fn missing_driver_file_names_every_path_it_tried() {
    let root = scratch("missing");
    let setting = root.join("nowhere").join(DRIVER_FILE_NAME);
    let executable = root.join("server/bin/dbt-s2");
    let error = locate_driver(Some(&setting), &executable).unwrap_err();
    let expected = vec![
        setting.clone(),
        root.join("server/lib/dbt").join(DRIVER_FILE_NAME),
    ];
    assert_eq!(
        error,
        WarehouseError::DriverNotFound {
            tried: expected.clone()
        }
    );
    let message = error.to_string();
    for path in &expected {
        assert!(
            message.contains(&format!("\n  {}", path.display())),
            "{message}"
        );
    }
    assert!(!message.contains("/usr/local/lib/dbt"), "{message}");
    assert!(
        message.starts_with("Cannot go live: the SingleStore driver was not found.")
    );
}

fn adbc_error(message: &str, status: Status, vendor_code: i32) -> Failure {
    let mut error = AdbcError::with_message_and_status(message, status);
    error.vendor_code = vendor_code;
    Failure::Adbc(error)
}

#[test]
fn engine_errors_are_read_from_the_driver_text() {
    let parsed = parse_error_text(
        "[singlestore] Error 1064 (42000): You have an error in your SQL syntax; \
         near 'from where) AS subquery LIMIT 0' at line 1",
    )
    .unwrap();
    assert_eq!((parsed.code, parsed.sqlstate.as_str()), (1064, "42000"));
    assert!(parsed.message.starts_with("You have an error"));

    let described = adbc_error(
        "[singlestore] Error 1054 (42S22): Unknown column 'x' in 'field list'",
        Status::Unknown,
        i32::MIN,
    );
    assert_eq!(
        classify_statement_failure(&described),
        WarehouseError::Rejected {
            code: 1054,
            sqlstate: "42S22".to_string(),
            message: "Unknown column 'x' in 'field list'".to_string()
        }
    );
    let streamed = Failure::Stream(
        "C Data interface error: [singlestore] Error 1317 (70100): Query execution was \
         interrupted"
            .to_string(),
    );
    assert!(matches!(
        classify_statement_failure(&streamed),
        WarehouseError::Rejected { code: 1317, .. }
    ));
    let lost = adbc_error("[singlestore] invalid connection", Status::IO, i32::MIN);
    assert!(matches!(
        classify_statement_failure(&lost),
        WarehouseError::Lost { .. }
    ));
}

#[test]
fn connect_errors_name_the_server_and_the_user() {
    let details = with(details("x"), "port", "3399");
    let refused = adbc_error(
        "[SingleStore] failed to ping database: dial tcp 127.0.0.1:3399: connect: \
         connection refused",
        Status::IO,
        i32::MIN,
    );
    assert_eq!(
        classify_connect_failure(&refused, &details).to_string(),
        "Cannot reach 127.0.0.1:3399 (connection refused). dbt S2 stays offline."
    );
    let tls = adbc_error(
        "[SingleStore] failed to ping database: TLS requested but server does not \
         support TLS",
        Status::IO,
        i32::MIN,
    );
    assert!(matches!(
        classify_connect_failure(&tls, &details),
        WarehouseError::Tls { .. }
    ));
    let denied = adbc_error(
        "[singlestore] [SingleStore] failed to ping database: Error 1045 (28000): Access \
         denied for user 'dbt_s2_dev'@'localhost' (using password: YES)",
        Status::Unauthenticated,
        1045,
    );
    assert_eq!(
        classify_connect_failure(&denied, &details),
        WarehouseError::AccessDenied {
            user: "dbt_s2_dev".to_string(),
            address: "127.0.0.1:3399".to_string(),
            code: 1045
        }
    );
}

#[test]
fn secrets_are_scrubbed_from_every_message() {
    let details = details(ODD_PASSWORD);
    let encoded = percent_encoding::utf8_percent_encode(
        ODD_PASSWORD,
        percent_encoding::NON_ALPHANUMERIC,
    )
    .to_string();
    let leaky = WarehouseError::Rejected {
        code: 1,
        sqlstate: String::new(),
        message: format!("raw {ODD_PASSWORD} and encoded {encoded}"),
    };
    let scrubbed = scrub_secrets(leaky, &details).to_string();
    assert_eq!(
        scrubbed,
        "raw <hidden> and encoded <hidden> (SingleStore 1)"
    );
}

// ----------------------------------------------------------------------------------
// Live: through server/scripts/fixture-warehouse.sh run [--as dev|ro]
// ----------------------------------------------------------------------------------

fn live_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is not set: run through server/scripts/fixture-warehouse.sh run")
    })
}

fn live_details() -> ConnectionDetails {
    assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1", "DBT_S2_LIVE_TESTS");
    ConnectionDetails::for_target("live_shop", "default")
        .with_setting("host", SettingValue::Text(live_env("SINGLESTORE_HOST")))
        .with_setting("port", SettingValue::Number(live_env("SINGLESTORE_PORT")))
        .with_setting("user", SettingValue::Text(live_env("SINGLESTORE_USER")))
        .with_setting("password", SettingValue::Text(live_env("SINGLESTORE_PASS")))
        .with_setting("database", SettingValue::Text(live_env("SINGLESTORE_DB")))
}

fn live_driver() -> DriverLocation {
    let setting = PathBuf::from(live_env("DBT_S2_DRIVER"));
    let location =
        locate_driver(Some(&setting), Path::new("/nonexistent/bin/x")).unwrap();
    assert_eq!(location.path, setting);
    location
}

fn connect_live() -> AdbcWarehouse {
    AdbcWarehouse::connect(&live_details(), &live_driver(), &SessionSetup::default())
        .unwrap_or_else(|error| panic!("connect: {error}"))
}

fn query(warehouse: &AdbcWarehouse, sql: &str, channel: Channel) -> QueryResult {
    let statement = prepare_read_only_statement(sql).unwrap();
    warehouse
        .query(&statement, channel, &QueryLimits::catalog())
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

fn first_cell(result: &QueryResult) -> Option<String> {
    let batch = result.batches.iter().find(|batch| batch.num_rows() > 0)?;
    let column = cast(batch.column(0), &DataType::Utf8).unwrap();
    (!column.is_null(0)).then(|| column.as_string::<i32>().value(0).to_string())
}

fn connection_id(warehouse: &AdbcWarehouse, channel: Channel) -> String {
    first_cell(&query(warehouse, "select connection_id()", channel)).unwrap()
}

/// Polls the processlist from the metadata session until connection `id` runs no
/// query; the time it took.
fn wait_until_idle_on_server(warehouse: &AdbcWarehouse, id: &str) -> Duration {
    let started = Instant::now();
    let sql = format!(
        "select count(*) from information_schema.processlist \
         where id = {id} and command = 'Query'"
    );
    loop {
        let running = first_cell(&query(warehouse, &sql, Channel::Metadata)).unwrap();
        if running == "0" {
            return started.elapsed();
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "connection {id} still runs a query on the server"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn adbc_warehouse_passes_the_port_contract() {
    let warehouse = connect_live();
    check_port_contract(&warehouse);
    let identity = warehouse.identify().unwrap();
    assert!(
        identity
            .current_user
            .starts_with(&live_env("SINGLESTORE_USER"))
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn the_session_reports_a_conversion_level() {
    let warehouse = connect_live();
    let identity = warehouse.identify().unwrap();
    let asked = first_cell(&query(
        &warehouse,
        "select @@data_conversion_compatibility_level",
        Channel::Interactive,
    ))
    .unwrap();
    assert_eq!(
        identity.conversion_level,
        ConversionLevel::read(&asked),
        "{asked}"
    );
    assert_eq!(identity.conversion_level, Some(ConversionLevel::new(8, 0)));
    assert_eq!(warehouse.conversion_level(), identity.conversion_level);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn query_stops_at_the_row_cap() {
    let warehouse = connect_live();
    let orders = prepare_read_only_statement("select * from orders").unwrap();
    let started = Instant::now();
    let result = warehouse
        .query(
            &orders,
            Channel::Interactive,
            &QueryLimits::preview().max_rows(200),
        )
        .unwrap();
    assert_eq!((result.rows, result.stopped_by), (200, StoppedBy::RowCap));
    let kept: usize = result.batches.iter().map(|batch| batch.num_rows()).sum();
    assert_eq!(kept, 200);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let id = connection_id(&warehouse, Channel::Interactive);
    wait_until_idle_on_server(&warehouse, &id);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn query_stops_at_the_byte_cap() {
    let warehouse = connect_live();
    let orders = prepare_read_only_statement("select * from orders").unwrap();
    let limits = QueryLimits::preview()
        .max_rows(usize::MAX)
        .max_bytes(256 * 1024);
    let result = warehouse
        .query(&orders, Channel::Interactive, &limits)
        .unwrap();
    assert_eq!(result.stopped_by, StoppedBy::ByteCap);
    assert!(result.bytes <= 256 * 1024, "{}", result.bytes);
    assert!(result.rows > 0 && result.rows < 400_000, "{}", result.rows);
    assert_eq!(query(&warehouse, "select 1", Channel::Interactive).rows, 1);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn byte_cap_kills_before_releasing_the_result() {
    let warehouse = connect_live();
    let id = connection_id(&warehouse, Channel::Interactive);
    let four_million = prepare_read_only_statement(
        "select o.order_id, o.amount, d.d from orders o cross join digits d",
    )
    .unwrap();
    let limits = QueryLimits::preview()
        .max_rows(usize::MAX)
        .max_bytes(64 * 1024);
    let started = Instant::now();
    let result = warehouse
        .query(&four_million, Channel::Interactive, &limits)
        .unwrap();
    let returned_after = started.elapsed();
    assert_eq!(result.stopped_by, StoppedBy::ByteCap);
    assert!(
        returned_after < Duration::from_secs(1),
        "a drained result takes seconds; this took {returned_after:?}"
    );
    let idle_after = wait_until_idle_on_server(&warehouse, &id);
    assert!(idle_after < Duration::from_secs(2), "{idle_after:?}");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn query_times_out_and_kills_the_statement() {
    let warehouse = connect_live();
    let id = connection_id(&warehouse, Channel::Interactive);
    let slow = prepare_read_only_statement("select sleep(30)").unwrap();
    let limits = QueryLimits::preview().timeout(Duration::from_secs(1));
    let started = Instant::now();
    let outcome = warehouse.query(&slow, Channel::Interactive, &limits);
    assert!(
        matches!(outcome, Err(WarehouseError::TimedOut { .. })),
        "{outcome:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let idle_after = wait_until_idle_on_server(&warehouse, &id);
    assert!(idle_after < Duration::from_secs(2), "{idle_after:?}");
    assert_eq!(query(&warehouse, "select 1", Channel::Interactive).rows, 1);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cancel_from_another_thread_kills_the_query_on_the_server() {
    let warehouse = connect_live();
    let id = connection_id(&warehouse, Channel::Interactive);
    let slow = prepare_read_only_statement("select sleep(30)").unwrap();
    thread::scope(|scope| {
        let running = scope.spawn(|| {
            warehouse.query(&slow, Channel::Interactive, &QueryLimits::preview())
        });
        thread::sleep(Duration::from_millis(500));
        let cancelled_at = Instant::now();
        let outcome = warehouse.cancel_running(Channel::Interactive).unwrap();
        assert_eq!(outcome, CancelOutcome::Cancelled);
        let result = running.join().unwrap();
        assert!(
            matches!(result, Err(WarehouseError::Cancelled)),
            "{result:?}"
        );
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(1),
            "{:?}",
            cancelled_at.elapsed()
        );
        let idle_after = wait_until_idle_on_server(&warehouse, &id);
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(2),
            "{idle_after:?}"
        );
    });
    assert_eq!(
        connection_id(&warehouse, Channel::Interactive),
        id,
        "same session"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn describe_returns_names_and_types_without_rows() {
    let warehouse = connect_live();
    let statement = prepare_read_only_statement(
        "select customer_id, region, signed_up from customers",
    )
    .unwrap();
    let shape = warehouse.describe(&statement, Channel::Metadata).unwrap();
    assert_eq!(
        shape.columns(),
        [
            ("customer_id".to_string(), "BIGINT".to_string()),
            ("region".to_string(), "VARCHAR".to_string()),
            ("signed_up".to_string(), "DATE".to_string()),
        ]
    );
    let missing = prepare_read_only_statement("select nope from customers").unwrap();
    assert!(matches!(
        warehouse.describe(&missing, Channel::Metadata),
        Err(WarehouseError::Rejected { code: 1054, .. })
    ));
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn server_refuses_two_statements_even_without_the_guard() {
    let warehouse = connect_live();
    let refused = warehouse.query_unguarded("select 1; select 2", Channel::Interactive);
    match refused {
        Err(WarehouseError::Rejected {
            code: 1064,
            message,
            ..
        }) => {
            assert!(message.contains("Additional statements"), "{message}")
        }
        other => panic!("{other:?}"),
    }
}

/// `name=value` of the first row's cells, sorted by name.
fn describe_first_row(result: &QueryResult) -> String {
    let Some(batch) = result.batches.iter().find(|batch| batch.num_rows() > 0) else {
        return "no rows".to_string();
    };
    let mut cells: Vec<String> = batch
        .schema()
        .fields()
        .iter()
        .zip(batch.columns())
        .map(|(field, column)| {
            let text = cast(column, &DataType::Utf8).unwrap();
            format!("{}={}", field.name(), text.as_string::<i32>().value(0))
        })
        .collect();
    cells.sort();
    cells.join("; ")
}

fn describe_recorded_answer(answer: &serde_json::Value) -> String {
    let Some(row) = answer.get(0).and_then(|row| row.as_object()) else {
        return answer.as_str().unwrap_or("no rows").to_string();
    };
    let mut cells: Vec<String> = row
        .iter()
        .map(|(name, value)| match value.as_str() {
            Some(text) => format!("{name}={text}"),
            None => format!("{name}={value}"),
        })
        .collect();
    cells.sort();
    cells.join("; ")
}

/// The guard's second reader rests on these answers; they were recorded over HTTP
/// and must be the same through the driver.
#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn singlestore_reads_text_as_the_guard_assumes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/guard/engine_reading.json");
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = recorded["cases"].as_array().unwrap();
    assert!(cases.len() >= 39, "{} cases", cases.len());
    let warehouse = connect_live();
    let mut wrong = Vec::new();
    for case in cases {
        let sql = case["sql"].as_str().unwrap();
        let now = match warehouse.query_unguarded(sql, Channel::Interactive) {
            Ok(result) => describe_first_row(&result),
            Err(WarehouseError::Rejected { code, .. }) => format!("error {code}"),
            Err(other) => format!("{other:?}"),
        };
        let then = describe_recorded_answer(&case["answer"]);
        if now != then {
            wrong.push(format!("{}: recorded {then:?}, now {now:?}", case["what"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn wrong_password_is_reported_without_echoing_it() {
    let right = live_env("SINGLESTORE_PASS");
    let wrong = format!("wrong-{}-{}", std::process::id(), right.len());
    let details =
        live_details().with_setting("password", SettingValue::Text(wrong.clone()));
    let error =
        AdbcWarehouse::connect(&details, &live_driver(), &SessionSetup::default())
            .err()
            .expect("a wrong password is refused");
    assert_eq!(
        error,
        WarehouseError::AccessDenied {
            user: live_env("SINGLESTORE_USER"),
            address: details.address(),
            code: 1045
        }
    );
    for shown in [
        error.to_string(),
        format!("{error:?}"),
        format!("{details:?}"),
    ] {
        assert!(
            !shown.contains(&wrong) && !shown.contains(&right),
            "{shown}"
        );
        assert!(!shown.contains("mysql://"), "{shown}");
    }
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn unreachable_port_is_named_with_the_reason() {
    let details =
        live_details().with_setting("port", SettingValue::Number("3399".into()));
    let error =
        AdbcWarehouse::connect(&details, &live_driver(), &SessionSetup::default())
            .err()
            .expect("nothing listens on 3399");
    assert_eq!(
        error,
        WarehouseError::Unreachable {
            address: details.address(),
            reason: "connection refused".to_string()
        }
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn live_is_refused_when_sql_mode_changes_string_rules() {
    let details = live_details();
    let mut plan = prepare_connection(&details).unwrap();
    // What the allow-list keeps out: the driver turns an unknown parameter into a
    // session setting.
    plan.builder
        .uri
        .as_mut()
        .unwrap()
        .query_pairs_mut()
        .append_pair("sql_mode", "'ANSI_QUOTES'");
    let warehouse = AdbcWarehouse::connect_planned(
        plan,
        &details,
        &live_driver(),
        &SessionSetup::default(),
    )
    .unwrap();
    let refused = warehouse.identify().unwrap_err();
    assert_eq!(
        refused,
        WarehouseError::StringRules {
            mode: "ANSI_QUOTES".to_string()
        }
    );
    let statement = prepare_read_only_statement("select 1").unwrap();
    assert!(
        warehouse
            .query(&statement, Channel::Metadata, &QueryLimits::preview())
            .is_err(),
        "no session opens under these rules"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn idle_sessions_close_and_reopen_on_the_next_statement() {
    let log_path = scratch("idle").join("statements.sql");
    let log = std::sync::Arc::new(s2_warehouse::StatementLog::open(&log_path).unwrap());
    let setup = SessionSetup::default().statement_log(log);
    let warehouse =
        AdbcWarehouse::connect(&live_details(), &live_driver(), &setup).unwrap();
    let new_sessions = || {
        std::fs::read_to_string(&log_path)
            .unwrap()
            .matches("identify (new session)")
            .count()
    };
    connection_id(&warehouse, Channel::Interactive);
    assert_eq!(new_sessions(), 1);
    assert_eq!(warehouse.close_idle_sessions(Duration::from_secs(3600)), 0);
    assert_eq!(warehouse.close_idle_sessions(Duration::ZERO), 1);
    connection_id(&warehouse, Channel::Interactive);
    assert_eq!(new_sessions(), 2, "the next statement opened a new session");
    let text = std::fs::read_to_string(&log_path).unwrap();
    assert!(!text.contains(&live_env("SINGLESTORE_PASS")));
}

/// Lane `number` (from 0) as a channel.
fn lane(number: usize) -> Channel {
    Channel::Query(Lane::new(number).expect("a lane that exists"))
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn lanes_run_side_by_side_each_on_a_session_of_its_own() {
    let warehouse = connect_live();
    let first = connection_id(&warehouse, lane(0));
    let second = connection_id(&warehouse, lane(1));
    assert_ne!(first, second, "one session per lane");
    let slow = prepare_read_only_statement("select sleep(30)").unwrap();
    thread::scope(|scope| {
        let running =
            scope.spawn(|| warehouse.query(&slow, lane(0), &QueryLimits::preview()));
        thread::sleep(Duration::from_millis(500));
        let asked = Instant::now();
        assert_eq!(connection_id(&warehouse, lane(1)), second, "same session");
        assert!(
            asked.elapsed() < Duration::from_secs(2),
            "lane 2 waited {:?} for lane 1",
            asked.elapsed()
        );
        let outcome = warehouse.cancel_running(lane(1)).unwrap();
        assert_eq!(outcome, CancelOutcome::NothingRunning, "a cancel of lane 2");
        assert!(!running.is_finished(), "lane 1 goes on");
        assert_eq!(
            warehouse.cancel_running(lane(0)).unwrap(),
            CancelOutcome::Cancelled
        );
        let result = running.join().unwrap();
        assert!(
            matches!(result, Err(WarehouseError::Cancelled)),
            "{result:?}"
        );
    });
    assert_eq!(connection_id(&warehouse, lane(0)), first, "same session");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_closed_lane_leaves_no_session_on_the_server_and_opens_again() {
    let observer = connect_live();
    let warehouse = connect_live();
    let before = connection_id(&warehouse, lane(2));
    let ids = [before.clone()];
    assert_eq!(
        count_on_server(&observer, &ids),
        1,
        "the lane's session is open"
    );
    warehouse.close_session(lane(2)).unwrap();
    assert_eq!(count_left_on_server(&observer, &ids), 0, "session {before}");
    let after = connection_id(&warehouse, lane(2));
    assert_ne!(after, before, "the next statement opened a new session");
    warehouse.close_session(lane(2)).unwrap();
    let left = count_left_on_server(&observer, std::slice::from_ref(&after));
    assert_eq!(left, 0, "{after}");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_session_with_a_statement_running_is_not_closed() {
    let warehouse = connect_live();
    let id = connection_id(&warehouse, lane(3));
    let slow = prepare_read_only_statement("select sleep(30)").unwrap();
    thread::scope(|scope| {
        let running =
            scope.spawn(|| warehouse.query(&slow, lane(3), &QueryLimits::preview()));
        thread::sleep(Duration::from_millis(500));
        warehouse.close_session(lane(3)).unwrap();
        assert!(!running.is_finished(), "the statement runs on");
        assert_eq!(
            warehouse.cancel_running(lane(3)).unwrap(),
            CancelOutcome::Cancelled
        );
        let result = running.join().unwrap();
        assert!(
            matches!(result, Err(WarehouseError::Cancelled)),
            "{result:?}"
        );
    });
    assert_eq!(connection_id(&warehouse, lane(3)), id, "same session");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_statement_with_no_time_limit_runs_past_the_old_limit_and_a_cancel_ends_it() {
    let warehouse = connect_live();
    let id = connection_id(&warehouse, lane(0));
    let slow = prepare_read_only_statement("select sleep(30)").unwrap();
    let limits = QueryLimits::preview().no_time_limit();
    thread::scope(|scope| {
        let running = scope.spawn(|| warehouse.query(&slow, lane(0), &limits));
        thread::sleep(Duration::from_millis(2_500));
        assert!(!running.is_finished(), "the clock stopped it");
        let cancelled_at = Instant::now();
        assert_eq!(
            warehouse.cancel_running(lane(0)).unwrap(),
            CancelOutcome::Cancelled
        );
        let result = running.join().unwrap();
        assert!(
            matches!(result, Err(WarehouseError::Cancelled)),
            "{result:?}"
        );
        let idle_after = wait_until_idle_on_server(&warehouse, &id);
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(2),
            "{idle_after:?}"
        );
    });
}

#[test]
fn a_watchdog_with_no_time_limit_stops_nothing_by_itself() {
    use crate::warehouse::{RunControl, SharedConnection, StopRequest, run_watched};
    use std::sync::{Arc, Mutex};

    let ends_by = |limit: TimeLimit| {
        let connection: SharedConnection =
            Arc::new(Mutex::new(Box::new(EmptyConnection)));
        let control = Arc::new(RunControl::new(connection));
        let running = Mutex::new(None);
        run_watched(&running, &control, limit, || {
            thread::sleep(Duration::from_millis(300))
        });
        control.stop_requested()
    };
    assert_eq!(ends_by(TimeLimit::Unlimited), None);
    let limit = TimeLimit::Within(Duration::from_millis(50));
    assert!(matches!(ends_by(limit), Some(StopRequest::Timeout(_))));
}

/// The ids of both sessions of `warehouse`, after a read on each channel.
fn open_both_sessions(warehouse: &AdbcWarehouse) -> Vec<String> {
    [Channel::Interactive, Channel::Metadata]
        .into_iter()
        .map(|channel| connection_id(warehouse, channel))
        .collect()
}

fn count_on_server(observer: &AdbcWarehouse, ids: &[String]) -> usize {
    let sql = format!(
        "select count(*) from information_schema.processlist where id in ({})",
        ids.join(", ")
    );
    first_cell(&query(observer, &sql, Channel::Metadata))
        .unwrap()
        .parse()
        .unwrap()
}

/// How many of `ids` are still sessions on the server after the server had time to
/// see the sockets close.
fn count_left_on_server(observer: &AdbcWarehouse, ids: &[String]) -> usize {
    let started = Instant::now();
    loop {
        let left = count_on_server(observer, ids);
        if left == 0 || started.elapsed() > Duration::from_secs(3) {
            return left;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn close_ends_every_session_of_the_warehouse_on_the_server() {
    let observer = connect_live();
    let warehouse = connect_live();
    let ids = open_both_sessions(&warehouse);
    assert_eq!(
        count_on_server(&observer, &ids),
        2,
        "both sessions are open"
    );
    warehouse.close().unwrap();
    assert_eq!(count_left_on_server(&observer, &ids), 0, "sessions {ids:?}");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_warehouse_works_again_on_new_sessions_after_close() {
    let observer = connect_live();
    let warehouse = connect_live();
    let before = open_both_sessions(&warehouse);
    warehouse.close().unwrap();
    let after = open_both_sessions(&warehouse);
    assert!(
        after.iter().all(|id| !before.contains(id)),
        "{before:?} {after:?}"
    );
    assert_eq!(
        count_on_server(&observer, &after),
        2,
        "both sessions are open"
    );
    assert_eq!(
        count_left_on_server(&observer, &before),
        0,
        "sessions {before:?}"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn dropping_a_warehouse_ends_its_sessions_on_the_server() {
    let observer = connect_live();
    let warehouse = connect_live();
    let ids = open_both_sessions(&warehouse);
    assert_eq!(
        count_on_server(&observer, &ids),
        2,
        "both sessions are open"
    );
    drop(warehouse);
    assert_eq!(count_left_on_server(&observer, &ids), 0, "sessions {ids:?}");
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn releasing_a_connection_ends_its_session_while_its_database_handle_is_kept() {
    let observer = connect_live();
    let plan = prepare_connection(&live_details()).unwrap();
    let mut driver = crate::driver::load_driver(&live_driver()).unwrap();
    let database = plan.builder.build(&mut driver).unwrap();
    let mut connection = database.new_connection().unwrap();
    let mut statement = connection.new_statement().unwrap();
    statement.set_sql_query("select connection_id()").unwrap();
    let batch = statement.execute().unwrap().next().unwrap().unwrap();
    drop(statement);
    let id = cast(batch.column(0), &DataType::Utf8).unwrap();
    let ids = vec![id.as_string::<i32>().value(0).to_string()];
    assert_eq!(count_on_server(&observer, &ids), 1, "the session is open");
    drop(connection);
    assert_eq!(count_left_on_server(&observer, &ids), 0, "session {ids:?}");
    drop(database);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn idle_close_ends_the_idle_session_on_the_server() {
    let observer = connect_live();
    let warehouse = connect_live();
    let ids = open_both_sessions(&warehouse);
    assert_eq!(warehouse.close_idle_sessions(Duration::ZERO), 2);
    assert_eq!(count_left_on_server(&observer, &ids), 0, "sessions {ids:?}");
    let again = connection_id(&warehouse, Channel::Interactive);
    assert!(
        !ids.contains(&again),
        "the next statement opened a new session"
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn statement_log_lists_a_new_session_before_the_statement_that_opened_it() {
    let log_path = scratch("log-order").join("statements.sql");
    let log = std::sync::Arc::new(s2_warehouse::StatementLog::open(&log_path).unwrap());
    let setup = SessionSetup::default().statement_log(log);
    let warehouse =
        AdbcWarehouse::connect(&live_details(), &live_driver(), &setup).unwrap();
    let statement = prepare_read_only_statement("select 42 as answer").unwrap();
    for channel in [Channel::Metadata, Channel::Interactive, Channel::Metadata] {
        warehouse
            .query(&statement, channel, &QueryLimits::preview())
            .unwrap();
    }
    let text = std::fs::read_to_string(&log_path).unwrap();
    let kinds: Vec<String> = text
        .lines()
        .filter_map(|line| line.strip_prefix("-- "))
        .map(|header| header.split(" · ").skip(1).collect::<Vec<_>>().join(" · "))
        .collect();
    assert_eq!(
        kinds,
        [
            "metadata · identify (new session)",
            "metadata · reading check (new session)",
            "metadata · select",
            "interactive · identify (new session)",
            "interactive · reading check (new session)",
            "interactive · select",
            "metadata · select",
        ]
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn reading_check_passes_on_the_local_warehouse() {
    let warehouse = connect_live();
    let statement = s2_warehouse::reading_check_statement();
    let result = warehouse
        .query(&statement, Channel::Metadata, &QueryLimits::preview())
        .unwrap();
    let address = live_details().address();
    assert_eq!(
        s2_warehouse::check_reading_answer(&result, &address),
        Ok(())
    );
}

// ----------------------------------------------------------------------------------
// No server: a connection that holds nothing
// ----------------------------------------------------------------------------------

struct EmptyConnection;

impl dbt_adbc::Connection for EmptyConnection {
    fn new_statement(
        &mut self,
    ) -> adbc_core::error::Result<Box<dyn dbt_adbc::Statement>> {
        Err(AdbcError::with_message_and_status(
            "no statements here",
            Status::NotImplemented,
        ))
    }

    fn cancel(&mut self) -> adbc_core::error::Result<()> {
        Ok(())
    }

    fn commit(&mut self) -> adbc_core::error::Result<()> {
        Ok(())
    }

    fn rollback(&mut self) -> adbc_core::error::Result<()> {
        Ok(())
    }
}

#[test]
fn a_panic_in_a_statement_ends_its_watchdog_and_frees_the_session() {
    use crate::warehouse::{RunControl, SharedConnection, run_watched};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::{Arc, Mutex, mpsc};

    let connection: SharedConnection = Arc::new(Mutex::new(Box::new(EmptyConnection)));
    let running = Arc::new(Mutex::new(None));
    let control = Arc::new(RunControl::new(connection));
    let (ended, answers) = mpsc::channel();
    let (slot, run) = (running.clone(), control.clone());
    thread::spawn(move || {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            run_watched(
                &slot,
                &run,
                TimeLimit::Within(Duration::from_millis(100)),
                || panic!("the statement failed on purpose"),
            )
        }));
        let _ = ended.send(outcome.is_err());
    });
    let panicked = answers
        .recv_timeout(Duration::from_secs(5))
        .expect("the watchdog never ended: the run waits for it for good");
    assert!(panicked, "the panic reaches the caller");
    assert!(
        running.lock().unwrap().is_none(),
        "the session is free again"
    );
}
