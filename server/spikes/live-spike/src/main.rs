//! Throwaway spike for M6.0: how the fork's ADBC layer and the SingleStore ADBC driver behave
//! against a real engine. One subcommand per gate; findings go to FINDINGS.md.
//!
//! Credentials come from `DBT_S2_RO_USER` / `DBT_S2_RO_PASSWORD` only, and every line printed
//! goes through `redact`, which replaces the password (raw and percent-encoded) with a label.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use adbc_core::error::Error as AdbcError;
use arrow::array::{Array, ArrayRef, AsArray};
use arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use arrow::record_batch::{RecordBatch, RecordBatchReader};
use arrow::util::display::{ArrayFormatter, FormatOptions};
use clap::{Parser, Subcommand};
use dbt_adbc::{Backend, Connection, Database, Driver, LoadStrategy, Statement};
use dbt_auth::{AdapterConfig, auth_for_backend};
use serde_json::{Value as Json, json};

const WRONG_PASSWORD: &str = "not-the-password-7f3a";

static SECRETS: OnceLock<Vec<(String, &'static str)>> = OnceLock::new();

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for (secret, label) in SECRETS.get().into_iter().flatten() {
        if !secret.is_empty() {
            out = out.replace(secret.as_str(), label);
        }
    }
    out
}

macro_rules! say {
    ($($t:tt)*) => { println!("{}", redact(&format!($($t)*))) };
}

#[derive(Parser)]
struct Cli {
    /// Driver library, loaded by explicit path.
    #[arg(long, global = true, default_value = "")]
    driver: String,
    #[arg(long, global = true, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, global = true, default_value_t = 3306)]
    port: u16,
    #[arg(long, global = true, default_value = "dbt_s2_fixture")]
    database: String,
    /// Profile `ssl_mode`; absent when not given.
    #[arg(long, global = true)]
    ssl_mode: Option<String>,
    /// Profile `allow_cleartext_plugin: true`.
    #[arg(long, global = true)]
    cleartext: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Gate 1: load the driver; with --second, load again from another path in the same process.
    Driver {
        #[arg(long)]
        second: Option<String>,
    },
    /// Gate 2a: connect through dbt_auth with the profile variant given by the global flags.
    Connect,
    /// Gate 3: cancel `select sleep(30)` from a second thread.
    Cancel,
    /// Gate 4: statement shapes through the driver.
    Statements,
    /// Gate 6: Arrow types and values of the type probes.
    Types {
        #[arg(long)]
        out: String,
    },
    /// Gate 7: catalog reads for dbt_s2_scale.
    Catalog {
        #[arg(long, default_value_t = 3)]
        runs: usize,
    },
    /// Gate 8: EXPLAIN JSON, EXPLAIN, PROFILE + SHOW PROFILE JSON.
    Plans {
        #[arg(long)]
        out_dir: String,
    },
    /// Gate 9: error fields.
    Errors,
    /// Gate 11 child: print the connection id, then run `select sleep(<secs>)`.
    Sleep {
        #[arg(long, default_value_t = 60)]
        secs: u32,
    },
    /// Gate 11: SIGKILL a child mid-query and watch the processlist.
    Orphan {
        #[arg(long, default_value_t = 2000)]
        kill_after_ms: u64,
    },
    /// Batch sizes, early drop of a reader, execute_schema on a syntax error.
    Extras,
}

fn main() {
    let cli = Cli::parse();
    let password = std::env::var("DBT_S2_RO_PASSWORD").unwrap_or_default();
    let _ = SECRETS.set(vec![
        (password.clone(), "<PASSWORD>"),
        (percent_encode(&password), "<PASSWORD%>"),
        (WRONG_PASSWORD.to_string(), "<WRONG_PASSWORD>"),
    ]);
    let result = match &cli.cmd {
        Cmd::Driver { second } => cmd_driver(&cli, second.as_deref()),
        Cmd::Connect => cmd_connect(&cli),
        Cmd::Cancel => cmd_cancel(&cli),
        Cmd::Statements => cmd_statements(&cli),
        Cmd::Types { out } => cmd_types(&cli, out),
        Cmd::Catalog { runs } => cmd_catalog(&cli, *runs),
        Cmd::Plans { out_dir } => cmd_plans(&cli, out_dir),
        Cmd::Errors => cmd_errors(&cli),
        Cmd::Sleep { secs } => cmd_sleep(&cli, *secs),
        Cmd::Orphan { kill_after_ms } => cmd_orphan(&cli, *kill_after_ms),
        Cmd::Extras => cmd_extras(&cli),
    };
    if let Err(e) = result {
        say!("FAILED: {e}");
        std::process::exit(1);
    }
}

// ---------------------------------------------------------------------------------------------
// Plumbing
// ---------------------------------------------------------------------------------------------

type Res<T> = Result<T, String>;

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn sqlstate(e: &AdbcError) -> String {
    e.sqlstate
        .iter()
        .map(|&c| c as u8)
        .filter(|&b| b != 0)
        .map(char::from)
        .collect()
}

fn fmt_err(e: &AdbcError) -> String {
    let details = match &e.details {
        None => String::new(),
        Some(d) => format!(
            " details=[{}]",
            d.iter()
                .map(|(k, v)| format!("{k}: {:?}", String::from_utf8_lossy(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    format!(
        "status={:?} vendor_code={} sqlstate={:?} message={:?}{details}",
        e.status,
        e.vendor_code,
        sqlstate(e),
        e.message
    )
}

fn leak_check(text: &str) -> String {
    let password = std::env::var("DBT_S2_RO_PASSWORD").unwrap_or_default();
    format!(
        "[contains password: {}, contains wrong password: {}, contains 'mysql://': {}, contains user: {}]",
        !password.is_empty()
            && (text.contains(&password) || text.contains(&percent_encode(&password))),
        text.contains(WRONG_PASSWORD),
        text.contains("mysql://"),
        text.contains(&std::env::var("DBT_S2_RO_USER").unwrap_or_default()),
    )
}

fn load(path: &str) -> Result<Box<dyn Driver>, AdbcError> {
    dbt_adbc::driver::Builder::new(
        Backend::SingleStore,
        LoadStrategy::System(Some(path.to_string())),
    )
    .try_load()
}

fn mapping(cli: &Cli, port: u16, password: &str) -> dbt_yaml::Mapping {
    use dbt_yaml::Value as Y;
    let user = std::env::var("DBT_S2_RO_USER").unwrap_or_default();
    let mut m = dbt_yaml::Mapping::new();
    m.insert(Y::from("type"), Y::from("singlestore"));
    m.insert(Y::from("host"), Y::from(cli.host.as_str()));
    m.insert(Y::from("port"), Y::from(port as u64));
    m.insert(Y::from("user"), Y::from(user.as_str()));
    m.insert(Y::from("password"), Y::from(password));
    m.insert(Y::from("database"), Y::from(cli.database.as_str()));
    m.insert(Y::from("schema"), Y::from(cli.database.as_str()));
    m.insert(Y::from("threads"), Y::from(4u64));
    if let Some(mode) = &cli.ssl_mode {
        m.insert(Y::from("ssl_mode"), Y::from(mode.as_str()));
    }
    if cli.cleartext {
        m.insert(Y::from("allow_cleartext_plugin"), Y::from(true));
    }
    m
}

/// The fork's path: profile mapping -> dbt_auth -> database::Builder -> Database.
fn open_db_with(
    driver: &mut Box<dyn Driver>,
    cli: &Cli,
    port: u16,
    password: &str,
    verbose: bool,
) -> Res<Box<dyn Database>> {
    let config = AdapterConfig::new(mapping(cli, port, password));
    let builder = auth_for_backend(Backend::SingleStore)
        .configure(&config)
        .map_err(|e| format!("dbt_auth configure: {e:?}"))?;
    if verbose {
        let uri = builder
            .uri
            .as_ref()
            .map(|u| u.to_string())
            .unwrap_or_default();
        say!("uri (redacted here): {uri}");
        say!("fork's own Debug of database::Builder: {builder:?}");
    }
    builder
        .build(driver)
        .map_err(|e| format!("database build: {}", fmt_err(&e)))
}

fn open_db(driver: &mut Box<dyn Driver>, cli: &Cli) -> Res<Box<dyn Database>> {
    let password = std::env::var("DBT_S2_RO_PASSWORD").unwrap_or_default();
    open_db_with(driver, cli, cli.port, &password, false)
}

fn setup(cli: &Cli) -> Res<(Box<dyn Driver>, Box<dyn Database>)> {
    let mut driver =
        load(&cli.driver).map_err(|e| format!("driver load: {}", fmt_err(&e)))?;
    let db = open_db(&mut driver, cli)?;
    Ok((driver, db))
}

fn connect(db: &dyn Database) -> Res<Box<dyn Connection>> {
    db.new_connection()
        .map_err(|e| format!("new_connection: {}", fmt_err(&e)))
}

struct Out {
    schema: SchemaRef,
    batches: Vec<RecordBatch>,
}

impl Out {
    fn rows(&self) -> usize {
        self.batches.iter().map(|b| b.num_rows()).sum()
    }
    fn bytes(&self) -> usize {
        self.batches.iter().map(|b| b.get_array_memory_size()).sum()
    }
    /// Every cell as text, row by row (NULL as `NULL`).
    fn text_rows(&self) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        for b in &self.batches {
            for r in 0..b.num_rows() {
                rows.push(
                    b.columns()
                        .iter()
                        .map(|c| match cell(c, r) {
                            Json::Null => "NULL".to_string(),
                            Json::String(s) => s,
                            other => other.to_string(),
                        })
                        .collect(),
                );
            }
        }
        rows
    }
    fn first(&self) -> Option<Vec<String>> {
        self.text_rows().into_iter().next()
    }
}

#[derive(Debug)]
enum RunError {
    Adbc(AdbcError, &'static str),
    Stream(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Adbc(e, at) => write!(f, "{at}: {}", fmt_err(e)),
            RunError::Stream(e) => write!(f, "stream: {e}"),
        }
    }
}

fn run_raw(conn: &mut Box<dyn Connection>, sql: &str) -> Result<Out, RunError> {
    let mut st = conn
        .new_statement()
        .map_err(|e| RunError::Adbc(e, "new_statement"))?;
    st.set_sql_query(sql)
        .map_err(|e| RunError::Adbc(e, "set_sql_query"))?;
    let reader = st.execute().map_err(|e| RunError::Adbc(e, "execute"))?;
    let schema = reader.schema();
    let mut batches = Vec::new();
    for b in reader {
        batches.push(b.map_err(|e| RunError::Stream(e.to_string()))?);
    }
    Ok(Out { schema, batches })
}

fn run(conn: &mut Box<dyn Connection>, sql: &str) -> Res<Out> {
    run_raw(conn, sql).map_err(|e| format!("{sql}: {e}"))
}

fn hex(bytes: &[u8]) -> Json {
    Json::String(format!(
        "0x{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

fn cell(col: &ArrayRef, row: usize) -> Json {
    if col.is_null(row) {
        return Json::Null;
    }
    match col.data_type() {
        DataType::Binary => hex(col.as_binary::<i32>().value(row)),
        DataType::LargeBinary => hex(col.as_binary::<i64>().value(row)),
        DataType::FixedSizeBinary(_) => hex(col.as_fixed_size_binary().value(row)),
        DataType::BinaryView => hex(col.as_binary_view().value(row)),
        // Named zones need arrow's chrono-tz feature; an offset formats without it.
        DataType::Timestamp(unit, Some(tz)) if tz.as_ref() == "UTC" => {
            match arrow::compute::cast(
                col,
                &DataType::Timestamp(*unit, Some("+00:00".into())),
            ) {
                Ok(c) => cell(&c, row),
                Err(e) => Json::String(format!("<cannot cast: {e}>")),
            }
        }
        _ => match ArrayFormatter::try_new(col.as_ref(), &FormatOptions::default()) {
            Ok(f) => Json::String(f.value(row).to_string()),
            Err(e) => Json::String(format!("<cannot format: {e}>")),
        },
    }
}

fn field_json(f: &Field) -> Json {
    json!({
        "data_type": format!("{:?}", f.data_type()),
        "nullable": f.is_nullable(),
        "metadata": f.metadata(),
    })
}

fn show(out: &Out, max_rows: usize) {
    let names: Vec<_> = out
        .schema
        .fields()
        .iter()
        .map(|f| f.name().clone())
        .collect();
    say!("  columns: {}", names.join(" | "));
    for (i, row) in out.text_rows().into_iter().enumerate() {
        if i >= max_rows {
            say!("  … {} rows in total", out.rows());
            break;
        }
        let row: Vec<String> = row
            .into_iter()
            .map(|c| {
                if c.chars().count() > 160 {
                    format!("{}…", c.chars().take(160).collect::<String>())
                } else {
                    c
                }
            })
            .collect();
        say!("  {}", row.join(" | "));
    }
}

fn ids(conn: &mut Box<dyn Connection>) -> Res<(u64, i64)> {
    let out = run(
        conn,
        "select connection_id() :> bigint, aggregator_id() :> bigint",
    )?;
    let row = out.first().ok_or("no row")?;
    Ok((
        row[0].parse().map_err(|e| format!("{e}"))?,
        row[1].parse().unwrap_or(-1),
    ))
}

/// The processlist row of connection `id`, if its current statement text matches `like`.
fn running(
    watch: &mut Box<dyn Connection>,
    id: u64,
    like: &str,
) -> Res<Option<String>> {
    let out = run(
        watch,
        &format!(
            "select command, time, state, info from information_schema.processlist where id = {id} and info like '{like}'"
        ),
    )?;
    Ok(out.first().map(|r| r.join(" | ")))
}

fn processlist_row(watch: &mut Box<dyn Connection>, id: u64) -> Res<Option<String>> {
    let out = run(
        watch,
        &format!(
            "select command, time, state, info from information_schema.processlist where id = {id}"
        ),
    )?;
    Ok(out.first().map(|r| r.join(" | ")))
}

/// Polls until the statement of `id` no longer matches `like`; returns the time since `since`.
fn wait_gone(
    watch: &mut Box<dyn Connection>,
    id: u64,
    like: &str,
    since: Instant,
    limit: Duration,
) -> Res<Option<Duration>> {
    loop {
        if running(watch, id, like)?.is_none() {
            return Ok(Some(since.elapsed()));
        }
        if since.elapsed() > limit {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn drain(reader: Box<dyn RecordBatchReader + Send + '_>) -> String {
    let mut rows = 0;
    for b in reader {
        match b {
            Ok(b) => rows += b.num_rows(),
            Err(e) => {
                return format!("execute Ok, then stream error after {rows} rows: {e}");
            }
        }
    }
    format!("execute Ok, {rows} rows")
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

// ---------------------------------------------------------------------------------------------
// Gate 1: driver
// ---------------------------------------------------------------------------------------------

fn cmd_driver(cli: &Cli, second: Option<&str>) -> Res<()> {
    let t = Instant::now();
    let first = load(&cli.driver);
    say!(
        "load #1 {:?}: {} in {}",
        cli.driver,
        first
            .as_ref()
            .map(|_| "Ok".to_string())
            .unwrap_or_else(fmt_err),
        ms(t.elapsed())
    );
    if let Some(path) = second {
        let t = Instant::now();
        let again = load(path);
        say!(
            "load #2 {:?}: {} in {}",
            path,
            again
                .as_ref()
                .map(|_| "Ok".to_string())
                .unwrap_or_else(fmt_err),
            ms(t.elapsed())
        );
    }
    if let Ok(mut driver) = first {
        let db = open_db(&mut driver, cli)?;
        let mut conn = connect(db.as_ref())?;
        let out = run(&mut conn, "select 1")?;
        say!("select 1 -> {:?}", out.first());
        let out = run(&mut conn, "select @@memsql_version, current_user()")?;
        say!("server -> {:?}", out.first());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 2a: connection variants
// ---------------------------------------------------------------------------------------------

fn cmd_connect(cli: &Cli) -> Res<()> {
    let password = std::env::var("DBT_S2_RO_PASSWORD").unwrap_or_default();
    say!(
        "variant: ssl_mode={:?} allow_cleartext_plugin={}",
        cli.ssl_mode,
        cli.cleartext
    );
    let t = Instant::now();
    let mut driver = load(&cli.driver).map_err(|e| fmt_err(&e))?;
    let t_load = t.elapsed();
    let t = Instant::now();
    let db = match open_db_with(&mut driver, cli, cli.port, &password, true) {
        Ok(db) => db,
        Err(e) => {
            say!("refused before connecting: {e}");
            return Ok(());
        }
    };
    let t_db = t.elapsed();
    let t = Instant::now();
    let mut conn = match db.new_connection() {
        Ok(c) => c,
        Err(e) => {
            say!(
                "new_connection failed after {}: {}",
                ms(t.elapsed()),
                fmt_err(&e)
            );
            return Ok(());
        }
    };
    let t_conn = t.elapsed();
    let t = Instant::now();
    let out = run(&mut conn, "select 1")?;
    let t_q = t.elapsed();
    say!("select 1 -> {:?}", out.first());
    say!(
        "timings: driver load {}, database build {}, new_connection {}, first query {}",
        ms(t_load),
        ms(t_db),
        ms(t_conn),
        ms(t_q)
    );
    let t = Instant::now();
    let _ = run(&mut conn, "select 2")?;
    say!("second query {}", ms(t.elapsed()));
    for sql in [
        "select variable_value from information_schema.session_status where variable_name = 'SSL_CIPHER'",
        "select @@ssl_cipher",
        "select @@have_ssl",
    ] {
        match run(&mut conn, sql) {
            Ok(out) => say!("{sql} -> {:?}", out.first()),
            Err(e) => say!("{e}"),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 3: cancel
// ---------------------------------------------------------------------------------------------

struct SendPtr(*mut dyn Statement);
unsafe impl Send for SendPtr {}

fn cmd_cancel(cli: &Cli) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    let mut watch = connect(db.as_ref())?;
    let (id, agg) = ids(&mut conn)?;
    say!("connection_id={id} aggregator_id={agg}");

    // A. Connection::cancel from the main thread while a worker owns the statement.
    say!("== A. Connection::cancel from a second thread");
    let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
    st.set_sql_query("select sleep(30)")
        .map_err(|e| fmt_err(&e))?;
    let (tx, rx) = mpsc::channel();
    let t0 = Instant::now();
    let worker = thread::spawn(move || {
        let r = match st.execute() {
            Ok(reader) => {
                let returned = t0.elapsed();
                format!(
                    "execute itself returned {} after start; {}",
                    ms(returned),
                    drain(reader)
                )
            }
            Err(e) => {
                format!("execute Err after {}: {}", ms(t0.elapsed()), fmt_err(&e))
            }
        };
        tx.send((Instant::now(), r)).unwrap();
        st
    });
    thread::sleep(Duration::from_secs(1));
    say!(
        "processlist before cancel: {:?}",
        running(&mut watch, id, "select sleep%")?
    );
    let tc = Instant::now();
    let c = conn.cancel();
    let call = tc.elapsed();
    say!(
        "conn.cancel() -> {} (call took {})",
        c.as_ref().map(|_| "Ok".to_string()).unwrap_or_else(fmt_err),
        ms(call)
    );
    let (done, r) = rx
        .recv_timeout(Duration::from_secs(40))
        .map_err(|e| format!("worker: {e}"))?;
    say!(
        "execute returned {} after the cancel call started: {r}",
        ms(done.duration_since(tc))
    );
    let gone = wait_gone(&mut watch, id, "select sleep%", tc, Duration::from_secs(35))?;
    say!("gone from processlist after: {:?}", gone.map(ms));
    say!(
        "processlist row of the connection now: {:?}",
        processlist_row(&mut watch, id)?
    );
    let mut st = worker.join().map_err(|_| "worker panicked")?;
    let t = Instant::now();
    match run_raw(&mut conn, "select 1") {
        Ok(out) => say!(
            "select 1 on the same connection -> {:?} in {}",
            out.first(),
            ms(t.elapsed())
        ),
        Err(e) => say!("select 1 on the same connection -> {e}"),
    }
    st.set_sql_query("select 2").map_err(|e| fmt_err(&e))?;
    match st.execute() {
        Ok(reader) => {
            say!("the cancelled statement object reused -> {}", drain(reader))
        }
        Err(e) => say!("the cancelled statement object reused -> {}", fmt_err(&e)),
    }
    drop(st);

    // B1. Statement::cancel with the statement behind a Mutex: the worker holds the lock.
    say!("== B1. Statement behind Arc<Mutex<_>>");
    let st = conn.new_statement().map_err(|e| fmt_err(&e))?;
    let shared = Arc::new(Mutex::new(st));
    shared
        .lock()
        .unwrap()
        .set_sql_query("select sleep(30)")
        .map_err(|e| fmt_err(&e))?;
    let worker_shared = shared.clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut st = worker_shared.lock().unwrap();
        let r = match st.execute() {
            Ok(reader) => drain(reader),
            Err(e) => format!("execute Err: {}", fmt_err(&e)),
        };
        tx.send((Instant::now(), r)).unwrap();
    });
    thread::sleep(Duration::from_secs(1));
    let try_lock = shared.try_lock().is_ok();
    say!(
        "main thread try_lock while execute runs: {}",
        if try_lock { "acquired" } else { "WouldBlock" }
    );
    let tc = Instant::now();
    conn.cancel().map_err(|e| fmt_err(&e))?;
    let (done, r) = rx
        .recv_timeout(Duration::from_secs(40))
        .map_err(|e| format!("worker: {e}"))?;
    say!(
        "(ended with conn.cancel) execute returned {} after cancel: {r}",
        ms(done.duration_since(tc))
    );
    worker.join().map_err(|_| "worker panicked")?;
    wait_gone(&mut watch, id, "select sleep%", tc, Duration::from_secs(35))?;
    drop(shared);

    // B2. Statement::cancel through an aliased raw pointer, as the fork's dbt-tracked-stmt does.
    say!(
        "== B2. Statement::cancel through an aliased pointer (unsafe, as dbt-tracked-stmt)"
    );
    let mut boxed: Box<dyn Statement> =
        conn.new_statement().map_err(|e| fmt_err(&e))?;
    boxed
        .set_sql_query("select sleep(30)")
        .map_err(|e| fmt_err(&e))?;
    let raw: *mut dyn Statement = Box::into_raw(boxed);
    let for_worker = SendPtr(raw);
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let p = for_worker;
        #[allow(unsafe_code)]
        let st = unsafe { &mut *p.0 };
        let r = match st.execute() {
            Ok(reader) => drain(reader),
            Err(e) => format!("execute Err: {}", fmt_err(&e)),
        };
        tx.send((Instant::now(), r)).unwrap();
    });
    thread::sleep(Duration::from_secs(1));
    let tc = Instant::now();
    #[allow(unsafe_code)]
    let c = unsafe { (*raw).cancel() };
    say!(
        "stmt.cancel() -> {} (call took {})",
        c.as_ref().map(|_| "Ok".to_string()).unwrap_or_else(fmt_err),
        ms(tc.elapsed())
    );
    let (done, r) = rx
        .recv_timeout(Duration::from_secs(40))
        .map_err(|e| format!("worker: {e}"))?;
    say!(
        "execute returned {} after cancel: {r}",
        ms(done.duration_since(tc))
    );
    worker.join().map_err(|_| "worker panicked")?;
    let gone = wait_gone(&mut watch, id, "select sleep%", tc, Duration::from_secs(35))?;
    say!("gone from processlist after: {:?}", gone.map(ms));
    #[allow(unsafe_code)]
    drop(unsafe { Box::from_raw(raw) });

    // B3. Statement::cancel and Connection::cancel with nothing running.
    say!("== B3. cancel with nothing running");
    let mut idle = conn.new_statement().map_err(|e| fmt_err(&e))?;
    say!(
        "idle stmt.cancel() -> {}",
        idle.cancel()
            .map(|_| "Ok".to_string())
            .unwrap_or_else(|e| fmt_err(&e))
    );
    say!(
        "idle conn.cancel() -> {}",
        conn.cancel()
            .map(|_| "Ok".to_string())
            .unwrap_or_else(|e| fmt_err(&e))
    );
    drop(idle);

    // C. KILL QUERY from a second connection of the same user.
    say!("== C. KILL QUERY <id> <aggregator id> from a second connection");
    let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
    st.set_sql_query("select sleep(30)")
        .map_err(|e| fmt_err(&e))?;
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let r = match st.execute() {
            Ok(reader) => drain(reader),
            Err(e) => format!("execute Err: {}", fmt_err(&e)),
        };
        tx.send((Instant::now(), r)).unwrap();
    });
    thread::sleep(Duration::from_secs(1));
    let tc = Instant::now();
    let kill = format!("kill query {id} {agg}");
    let mut kst = watch.new_statement().map_err(|e| fmt_err(&e))?;
    kst.set_sql_query(&kill).map_err(|e| fmt_err(&e))?;
    let k = kst.execute_update();
    say!(
        "{kill} via execute_update -> {:?} in {}",
        k.as_ref().map_err(fmt_err),
        ms(tc.elapsed())
    );
    drop(kst);
    let (done, r) = rx
        .recv_timeout(Duration::from_secs(40))
        .map_err(|e| format!("worker: {e}"))?;
    say!(
        "execute returned {} after the kill: {r}",
        ms(done.duration_since(tc))
    );
    worker.join().map_err(|_| "worker panicked")?;
    let gone = wait_gone(&mut watch, id, "select sleep%", tc, Duration::from_secs(35))?;
    say!("gone from processlist after: {:?}", gone.map(ms));
    match run_raw(&mut conn, "select 1") {
        Ok(out) => say!("select 1 afterwards -> {:?}", out.first()),
        Err(e) => say!("select 1 afterwards -> {e}"),
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 4: statements
// ---------------------------------------------------------------------------------------------

fn cmd_statements(cli: &Cli) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    for sql in [
        "select 1; select 2",
        "select 1;",
        "select 1 /*! + 1 */",
        "select 1 /*!99999 + 1 */",
        "select @@session.time_zone, @@sql_mode, current_user(), @@memsql_version",
        "select now(6) as now_utc, utc_timestamp(6) as utc",
    ] {
        match run_raw(&mut conn, sql) {
            Ok(out) => {
                say!("{sql:?} -> ok");
                show(&out, 5);
            }
            Err(e) => say!("{sql:?} -> {e}"),
        }
    }

    say!("== second statement while a first result is open");
    let mut st1 = conn.new_statement().map_err(|e| fmt_err(&e))?;
    st1.set_sql_query("select order_id from orders")
        .map_err(|e| fmt_err(&e))?;
    let mut reader = st1.execute().map_err(|e| fmt_err(&e))?;
    let first = reader.next().map(|b| b.map(|b| b.num_rows()));
    say!("first batch of open result: {first:?}");
    let t = Instant::now();
    match run_raw(&mut conn, "select 1") {
        Ok(out) => say!(
            "select 1 meanwhile -> {:?} in {}",
            out.first(),
            ms(t.elapsed())
        ),
        Err(e) => say!("select 1 meanwhile -> {e} after {}", ms(t.elapsed())),
    }
    let mut rest = 0usize;
    let mut err = None;
    for b in reader {
        match b {
            Ok(b) => rest += b.num_rows(),
            Err(e) => {
                err = Some(e.to_string());
                break;
            }
        }
    }
    say!("rest of the first result: {rest} rows, error {err:?}");
    drop(st1);
    match run_raw(&mut conn, "select 1") {
        Ok(out) => say!("select 1 afterwards -> {:?}", out.first()),
        Err(e) => say!("select 1 afterwards -> {e}"),
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 6: types
// ---------------------------------------------------------------------------------------------

fn value_json(v: Json) -> Json {
    match v {
        Json::String(s) if s.chars().count() > 200 => json!({
            "chars": s.chars().count(),
            "bytes": s.len(),
            "starts_with": s.chars().take(16).collect::<String>(),
        }),
        other => other,
    }
}

fn cmd_types(cli: &Cli, out_path: &str) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    let mut tables = serde_json::Map::new();
    for table in ["type_probe", "type_probe_geography"] {
        let sql = format!("select * from {table} order by id");
        let out = run(&mut conn, &sql)?;
        let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
        st.set_sql_query(&sql).map_err(|e| fmt_err(&e))?;
        let described: Schema = st
            .execute_schema()
            .map_err(|e| format!("execute_schema: {}", fmt_err(&e)))?;
        drop(st);
        let info = run(
            &mut conn,
            &format!(
                "select column_name, column_type, is_nullable, data_type from information_schema.columns \
                 where table_schema = '{}' and table_name = '{table}' order by ordinal_position",
                cli.database
            ),
        )?;
        let info_rows = info.text_rows();
        let batch = arrow::compute::concat_batches(&out.schema, &out.batches)
            .map_err(|e| e.to_string())?;
        let mut columns = Vec::new();
        for (i, field) in out.schema.fields().iter().enumerate() {
            let info_row = info_rows.iter().find(|r| &r[0] == field.name());
            let described_field = described.field_with_name(field.name()).ok();
            let values: Vec<Json> = (0..batch.num_rows())
                .map(|r| value_json(cell(batch.column(i), r)))
                .collect();
            columns.push(json!({
                "name": field.name(),
                "information_schema": info_row.map(|r| json!({"column_type": r[1], "is_nullable": r[2], "data_type": r[3]})),
                "execute": field_json(field),
                "execute_schema": described_field.map(field_json),
                "same_in_both": described_field.map(|d| d == field.as_ref()),
                "values_by_id": values,
            }));
        }
        say!(
            "{table}: {} columns, {} rows; schema metadata {:?}",
            columns.len(),
            batch.num_rows(),
            out.schema.metadata()
        );
        tables.insert(table.to_string(), json!({ "sql": sql, "schema_metadata": out.schema.metadata(), "columns": columns }));
    }
    let doc = json!({
        "about": "Arrow fields and row values of the M6.0 type probes as the SingleStore ADBC driver (acde89b) returns them through the fork's dbt-adbc; SingleStore 10.10. Rows by id: 1 rich, 2 all NULL, 3 zero and empty. Values are exact text (binary as hex); long text is summarised.",
        "tables": tables,
    });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    std::fs::write(out_path, redact(&text) + "\n").map_err(|e| e.to_string())?;
    say!("wrote {out_path}");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 7: catalog
// ---------------------------------------------------------------------------------------------

fn names(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    range.map(|i| format!("t_{i:04}")).collect()
}

fn in_list(names: &[String]) -> String {
    names
        .iter()
        .map(|n| format!("'{n}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn tuple_list(schema: &str, names: &[String]) -> String {
    names
        .iter()
        .map(|n| format!("('{schema}', '{n}')"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn cmd_catalog(cli: &Cli, runs: usize) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    let schema = "dbt_s2_scale";
    let cols = "select table_schema, table_name, column_name, ordinal_position, column_type, is_nullable from information_schema.columns where ";
    let all = names(1..=1000);
    let (a, b) = all.split_at(500);
    let mut existence: Vec<String> = names(1..=45);
    existence.extend((1..=5).map(|i| format!("missing_{i}")));

    let forms: Vec<(&str, Vec<String>)> = vec![
        (
            "columns, schema filter only (1 stmt)",
            vec![format!("{cols}table_schema = '{schema}'")],
        ),
        (
            "columns, schema = and name in (1000) (1 stmt)",
            vec![format!(
                "{cols}table_schema = '{schema}' and table_name in ({})",
                in_list(&all)
            )],
        ),
        (
            "columns, schema = and name in (500) (2 stmts)",
            vec![
                format!(
                    "{cols}table_schema = '{schema}' and table_name in ({})",
                    in_list(a)
                ),
                format!(
                    "{cols}table_schema = '{schema}' and table_name in ({})",
                    in_list(b)
                ),
            ],
        ),
        (
            "columns, (schema, name) in ((…)) 500 (2 stmts)",
            vec![
                format!(
                    "{cols}(table_schema, table_name) in ({})",
                    tuple_list(schema, a)
                ),
                format!(
                    "{cols}(table_schema, table_name) in ({})",
                    tuple_list(schema, b)
                ),
            ],
        ),
        (
            "tables existence, schema = and name in (50)",
            vec![format!(
                "select table_schema, table_name from information_schema.tables where table_schema = '{schema}' and table_name in ({})",
                in_list(&existence)
            )],
        ),
        (
            "tables existence, (schema, name) in ((…)) 50",
            vec![format!(
                "select table_schema, table_name from information_schema.tables where (table_schema, table_name) in ({})",
                tuple_list(schema, &existence)
            )],
        ),
    ];
    let _ = run(&mut conn, "select 1")?;
    for (label, stmts) in forms {
        let mut times = Vec::new();
        let mut rows = 0;
        let mut bytes = 0;
        let mut batches = 0;
        for _ in 0..runs {
            let t = Instant::now();
            rows = 0;
            bytes = 0;
            batches = 0;
            for sql in &stmts {
                let out = run(&mut conn, sql)?;
                rows += out.rows();
                bytes += out.bytes();
                batches += out.batches.len();
            }
            times.push(t.elapsed());
        }
        let sql_len: usize = stmts.iter().map(|s| s.len()).sum();
        say!(
            "{label}: median {} (runs {}), {rows} rows, {batches} batches, {bytes} Arrow bytes, {sql_len} SQL bytes",
            ms(median(times.clone())),
            times.iter().map(|d| ms(*d)).collect::<Vec<_>>().join(", ")
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 8: plans
// ---------------------------------------------------------------------------------------------

fn collect_keys(v: &Json, keys: &mut BTreeSet<String>) {
    match v {
        Json::Object(m) => {
            for (k, v) in m {
                keys.insert(k.clone());
                collect_keys(v, keys);
            }
        }
        Json::Array(a) => a.iter().for_each(|v| collect_keys(v, keys)),
        _ => {}
    }
}

fn describe_out(label: &str, out: &Out) {
    let fields: Vec<String> = out
        .schema
        .fields()
        .iter()
        .map(|f| format!("{} {:?}", f.name(), f.data_type()))
        .collect();
    let lens: Vec<usize> = out
        .text_rows()
        .iter()
        .map(|r| r.iter().map(|c| c.len()).sum())
        .collect();
    say!(
        "{label}: columns [{}], {} rows in {} batches, text length per row (first 5) {:?}",
        fields.join(", "),
        out.rows(),
        out.batches.len(),
        &lens[..lens.len().min(5)]
    );
}

fn cmd_plans(cli: &Cli, out_dir: &str) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    let q = "select c.region, count(*) as orders, sum(o.amount) as amount \
             from orders o join customers c on o.customer_id = c.customer_id group by c.region";
    say!("query: {q}");

    let t = Instant::now();
    let ej = run(&mut conn, &format!("explain json {q}"))?;
    describe_out(&format!("EXPLAIN JSON ({})", ms(t.elapsed())), &ej);
    let ej_text: String = ej
        .text_rows()
        .into_iter()
        .map(|r| r.join("\t"))
        .collect::<Vec<_>>()
        .join("\n");
    let ej_json: Json = serde_json::from_str(&ej_text)
        .map_err(|e| format!("explain json does not parse as one document: {e}"))?;
    let mut keys = BTreeSet::new();
    collect_keys(&ej_json, &mut keys);
    say!("EXPLAIN JSON keys: {keys:?}");
    std::fs::write(
        format!("{out_dir}/explain_repartition.json"),
        serde_json::to_string_pretty(&ej_json).unwrap() + "\n",
    )
    .map_err(|e| e.to_string())?;

    let t = Instant::now();
    let et = run(&mut conn, &format!("explain {q}"))?;
    describe_out(&format!("EXPLAIN ({})", ms(t.elapsed())), &et);
    let et_text: String = et
        .text_rows()
        .into_iter()
        .map(|r| r.join("\t"))
        .collect::<Vec<_>>()
        .join("\n");
    say!("EXPLAIN text:\n{et_text}");
    std::fs::write(format!("{out_dir}/explain_repartition.txt"), et_text + "\n")
        .map_err(|e| e.to_string())?;

    let t = Instant::now();
    let p = run(&mut conn, &format!("profile {q}"))?;
    describe_out(&format!("PROFILE ({})", ms(t.elapsed())), &p);
    show(&p, 10);
    let t = Instant::now();
    let sp = run(&mut conn, "show profile json")?;
    describe_out(&format!("SHOW PROFILE JSON ({})", ms(t.elapsed())), &sp);
    let sp_text: String = sp
        .text_rows()
        .into_iter()
        .map(|r| r.join("\t"))
        .collect::<Vec<_>>()
        .join("\n");
    let sp_json: Json = serde_json::from_str(&sp_text)
        .map_err(|e| format!("profile json does not parse: {e}"))?;
    let mut keys = BTreeSet::new();
    collect_keys(&sp_json, &mut keys);
    say!("SHOW PROFILE JSON keys: {keys:?}");
    std::fs::write(
        format!("{out_dir}/profile_repartition.json"),
        serde_json::to_string_pretty(&sp_json).unwrap() + "\n",
    )
    .map_err(|e| e.to_string())?;

    match run_raw(&mut conn, "show profile") {
        Ok(out) => describe_out("SHOW PROFILE (text)", &out),
        Err(e) => say!("SHOW PROFILE (text) -> {e}"),
    }
    // A second connection has no profile of its own.
    let mut other = connect(db.as_ref())?;
    match run_raw(&mut other, "show profile json") {
        Ok(out) => describe_out("SHOW PROFILE JSON on a fresh connection", &out),
        Err(e) => say!("SHOW PROFILE JSON on a fresh connection -> {e}"),
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 9: errors
// ---------------------------------------------------------------------------------------------

fn report_err(label: &str, text: &str) {
    say!("{label}: {text}");
    say!("    {}", leak_check(text));
}

fn cmd_errors(cli: &Cli) -> Res<()> {
    let (mut driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    for (label, sql) in [
        ("syntax (1064)", "select from where"),
        (
            "unknown column (1054)",
            "select no_such_column from customers",
        ),
        ("unknown table (1146)", "select * from no_such_table"),
        ("unknown database", "select * from no_such_database.t"),
    ] {
        match run_raw(&mut conn, sql) {
            Ok(_) => say!("{label}: unexpectedly Ok"),
            Err(RunError::Adbc(e, at)) => {
                report_err(&format!("{label} at {at}"), &fmt_err(&e))
            }
            Err(e) => report_err(label, &e.to_string()),
        }
        let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
        st.set_sql_query(sql).map_err(|e| fmt_err(&e))?;
        match st.execute_schema() {
            Ok(s) => say!("    execute_schema: unexpectedly Ok {s:?}"),
            Err(e) => say!("    execute_schema: {}", fmt_err(&e)),
        }
    }
    match run_raw(&mut conn, "select 1") {
        Ok(out) => say!("select 1 after the errors -> {:?}", out.first()),
        Err(e) => say!("select 1 after the errors -> {e}"),
    }

    say!("== wrong password");
    let t = Instant::now();
    match open_db_with(&mut driver, cli, cli.port, WRONG_PASSWORD, false) {
        Err(e) => report_err("database build", &e),
        Ok(db) => match db.new_connection() {
            Ok(_) => say!("unexpectedly connected"),
            Err(e) => report_err(
                &format!("new_connection after {}", ms(t.elapsed())),
                &fmt_err(&e),
            ),
        },
    }
    say!("== unreachable port 3399");
    let password = std::env::var("DBT_S2_RO_PASSWORD").unwrap_or_default();
    let t = Instant::now();
    match open_db_with(&mut driver, cli, 3399, &password, false) {
        Err(e) => report_err("database build", &e),
        Ok(db) => match db.new_connection() {
            Ok(_) => say!("unexpectedly connected"),
            Err(e) => report_err(
                &format!("new_connection after {}", ms(t.elapsed())),
                &fmt_err(&e),
            ),
        },
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Gate 11: client killed mid-query
// ---------------------------------------------------------------------------------------------

fn cmd_sleep(cli: &Cli, secs: u32) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    let (id, agg) = ids(&mut conn)?;
    println!("RUNNING {id} {agg}");
    let out = run(&mut conn, &format!("select sleep({secs})"))?;
    say!("finished: {:?}", out.first());
    Ok(())
}

fn cmd_orphan(cli: &Cli, kill_after_ms: u64) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut watch = connect(db.as_ref())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .args([
            "--driver",
            &cli.driver,
            "--host",
            &cli.host,
            "--port",
            &cli.port.to_string(),
            "--database",
            &cli.database,
        ])
        .args(["sleep", "--secs", "60"])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let id: u64 = line
        .split_whitespace()
        .nth(1)
        .ok_or("no id")?
        .parse()
        .map_err(|e| format!("{e}"))?;
    let started = Instant::now();
    say!("child pid {} runs connection {id}", child.id());
    while running(&mut watch, id, "select sleep%")?.is_none() {
        if started.elapsed() > Duration::from_secs(10) {
            return Err("query never appeared".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(
        Duration::from_millis(kill_after_ms).saturating_sub(started.elapsed()),
    );
    say!("before kill: {:?}", processlist_row(&mut watch, id)?);
    child.kill().map_err(|e| e.to_string())?;
    let killed = Instant::now();
    let status = child.wait().map_err(|e| e.to_string())?;
    say!(
        "child SIGKILLed {} after start, exit {status}",
        ms(killed.duration_since(started))
    );
    let mut last = String::new();
    let mut query_gone = None;
    loop {
        let row = processlist_row(&mut watch, id)?;
        let now = format!("{row:?}");
        if now != last {
            say!("+{}: {now}", ms(killed.elapsed()));
            last = now;
        }
        if query_gone.is_none()
            && row.as_deref().is_none_or(|r| !r.contains("select sleep"))
        {
            query_gone = Some(killed.elapsed());
        }
        if row.is_none() || killed.elapsed() > Duration::from_secs(75) {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    say!(
        "query gone after {:?}, connection row gone after {}",
        query_gone.map(ms),
        ms(killed.elapsed())
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Extras
// ---------------------------------------------------------------------------------------------

fn cmd_extras(cli: &Cli) -> Res<()> {
    let (_driver, db) = setup(cli)?;
    let mut conn = connect(db.as_ref())?;
    let mut watch = connect(db.as_ref())?;
    let (id, _) = ids(&mut conn)?;

    say!("== where a slow statement blocks: execute or the first batch");
    for sql in [
        "select sleep(2)",
        "select count(*) from orders o cross join digits a cross join digits b",
    ] {
        let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
        st.set_sql_query(sql).map_err(|e| fmt_err(&e))?;
        let t = Instant::now();
        let mut reader = st.execute().map_err(|e| fmt_err(&e))?;
        let t_exec = t.elapsed();
        let first = reader
            .next()
            .map(|b| b.map(|b| b.num_rows()).map_err(|e| e.to_string()));
        say!(
            "{sql}: execute returned after {}, first batch {first:?} after {}",
            ms(t_exec),
            ms(t.elapsed())
        );
    }

    say!("== rows per Arrow batch");
    for sql in ["select * from orders", "select * from customers"] {
        let t = Instant::now();
        let out = run(&mut conn, sql)?;
        let sizes: BTreeSet<usize> = out.batches.iter().map(|b| b.num_rows()).collect();
        say!(
            "{sql}: {} rows, {} batches, distinct batch sizes {:?}, {} Arrow bytes, {}",
            out.rows(),
            out.batches.len(),
            sizes,
            out.bytes(),
            ms(t.elapsed())
        );
    }

    let big = "select o.order_id, o.customer_id, o.amount, o.ordered_at, d.d from orders o cross join digits d";
    say!("== full drain of the 4M-row result");
    let t = Instant::now();
    let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
    st.set_sql_query(big).map_err(|e| fmt_err(&e))?;
    let reader = st.execute().map_err(|e| fmt_err(&e))?;
    let t_first = t.elapsed();
    say!(
        "execute returned after {}; {}; total {}",
        ms(t_first),
        drain(reader),
        ms(t.elapsed())
    );
    drop(st);

    say!("== drop after one batch, no cancel");
    let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
    st.set_sql_query(big).map_err(|e| fmt_err(&e))?;
    let mut reader = st.execute().map_err(|e| fmt_err(&e))?;
    let first = reader
        .next()
        .map(|b| b.map(|b| b.num_rows()).map_err(|e| e.to_string()));
    say!(
        "first batch {first:?}; server: {:?}",
        running(&mut watch, id, "select o.order_id%")?
    );
    let t = Instant::now();
    drop(reader);
    let t_reader = t.elapsed();
    drop(st);
    say!(
        "drop(reader) took {}, drop(statement) {}",
        ms(t_reader),
        ms(t.elapsed() - t_reader)
    );
    say!(
        "server after drop: {:?}",
        running(&mut watch, id, "select o.order_id%")?
    );

    say!("== drop after one batch, conn.cancel() first");
    let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
    st.set_sql_query(big).map_err(|e| fmt_err(&e))?;
    let mut reader = st.execute().map_err(|e| fmt_err(&e))?;
    let first = reader
        .next()
        .map(|b| b.map(|b| b.num_rows()).map_err(|e| e.to_string()));
    say!("first batch {first:?}");
    let t = Instant::now();
    let c = conn.cancel();
    let t_cancel = t.elapsed();
    drop(reader);
    let t_drop = t.elapsed() - t_cancel;
    drop(st);
    say!(
        "cancel -> {} in {}, then drop(reader) {}",
        c.map(|_| "Ok".to_string()).unwrap_or_else(|e| fmt_err(&e)),
        ms(t_cancel),
        ms(t_drop)
    );
    say!(
        "server after: {:?}",
        running(&mut watch, id, "select o.order_id%")?
    );
    match run_raw(&mut conn, "select 1") {
        Ok(out) => say!("select 1 afterwards -> {:?}", out.first()),
        Err(e) => say!("select 1 afterwards -> {e}"),
    }

    say!("== reading on after cancel");
    let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
    st.set_sql_query(big).map_err(|e| fmt_err(&e))?;
    let mut reader = st.execute().map_err(|e| fmt_err(&e))?;
    let _ = reader.next();
    conn.cancel().map_err(|e| fmt_err(&e))?;
    let t = Instant::now();
    say!("{} in {}", drain(reader), ms(t.elapsed()));
    drop(st);

    say!("== execute_schema");
    for sql in [
        "select from where",
        "select c.region, count(*) from customers c group by c.region order by 2",
    ] {
        let mut st = conn.new_statement().map_err(|e| fmt_err(&e))?;
        st.set_sql_query(sql).map_err(|e| fmt_err(&e))?;
        let t = Instant::now();
        match st.execute_schema() {
            Ok(s) => say!(
                "{sql:?} -> {} fields {:?} in {}",
                s.fields().len(),
                s.fields()
                    .iter()
                    .map(|f| format!("{} {:?}", f.name(), f.data_type()))
                    .collect::<Vec<_>>(),
                ms(t.elapsed())
            ),
            Err(e) => say!("{sql:?} -> {}", fmt_err(&e)),
        }
    }
    Ok(())
}
