//! `dbt-s2 ping`: connect with the project's profile, or print what would be sent.

use crate::exit::Exit;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use miette::{IntoDiagnostic, miette};
use s2_adbc::{
    AdbcWarehouse, ConnectionPlan, DriverLocation, locate_driver, prepare_connection,
};
use s2_engine::{
    ConnectionStatus, EngineOptions, EngineProject, gather_profile_variables,
};
use s2_lsp::{
    ConnectRequest, ResolvedTarget, SharedBuildError, SharedBuildRequest,
    WarehouseConnector,
};
use s2_warehouse::{
    Channel, ConnectionDetails, PrintSqlWarehouse, QueryLimits, SessionDetails,
    SessionSetup, StatementLog, Warehouse, WarehouseError, WarehouseIdentity,
    identify_statement, reading_check_statement, session_details_statement,
};
use sha2::{Digest, Sha256};

use crate::cli::{Cli, PingArgs};
use crate::env_files::Origin;
use crate::source::{
    PreparedEnvironment, engine_messages, find_cache_dir, prepare_engine_options,
};

/// Label, value: one line of the ping report.
pub(crate) type Line = (&'static str, String);

/// How the language server goes live: the bundled driver, by the same rules as ping.
pub struct AdbcConnector;

impl WarehouseConnector for AdbcConnector {
    fn connect(
        &self,
        request: &ConnectRequest,
    ) -> Result<Arc<dyn Warehouse>, WarehouseError> {
        // Without its own path, only the setting and the system location are tried.
        let executable = std::env::current_exe().unwrap_or_default();
        let driver = locate_driver(request.driver_path.as_deref(), &executable)?;
        let setup =
            SessionSetup::default().statement_log(request.statement_log.clone());
        let warehouse = AdbcWarehouse::connect(&request.details, &driver, &setup)?;
        warehouse.identify()?;
        Ok(Arc::new(warehouse))
    }

    fn read_shared_build(
        &self,
        request: &SharedBuildRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<s2_live::SharedBuild, SharedBuildError> {
        let ask = crate::relations::SharedBuildAsk {
            project_dir: &request.project_dir,
            profiles_dir: request.profiles_dir.as_deref(),
            vars: request.vars.as_deref(),
            target: &request.target,
            cache_dir: &request.cache_dir,
        };
        crate::relations::read_shared_build(&ask, cancelled)
            .map_err(SharedBuildError::Failed)
    }

    fn resolve_target(
        &self,
        request: &SharedBuildRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ResolvedTarget, SharedBuildError> {
        let ask = crate::relations::SharedBuildAsk {
            project_dir: &request.project_dir,
            profiles_dir: request.profiles_dir.as_deref(),
            vars: request.vars.as_deref(),
            target: &request.target,
            cache_dir: &request.cache_dir,
        };
        let (build, connection) = crate::relations::resolve_target(&ask, cancelled)
            .map_err(SharedBuildError::Failed)?;
        Ok(ResolvedTarget { build, connection })
    }
}

pub fn run_ping(
    cli: &Cli,
    args: &PingArgs,
    environment: &PreparedEnvironment,
) -> miette::Result<Exit> {
    let options = prepare_engine_options(&args.engine, &args.project)
        .messages(engine_messages(cli));
    let variables = describe_variables(&options, environment);
    let engine = EngineProject::open(options).into_diagnostic()?;
    let details = match engine.connection_details().into_diagnostic()? {
        ConnectionStatus::Ready(details) => details,
        refused => {
            if cli.verbose {
                eprint!("{}", render_lines(&variables));
            }
            let message = refused
                .describe_refusal_on_the_command_line()
                .unwrap_or_default();
            return Err(miette!("{message}"));
        }
    };
    let plan = prepare_connection(&details).map_err(|error| miette!("{error}"))?;
    if args.print_sql {
        return print_ping_sql(cli, &details, &plan, &variables);
    }
    let mut known = describe_profile(&details, &plan);
    known.extend(variables);
    let executable = std::env::current_exe().into_diagnostic()?;
    let driver = match locate_driver(args.driver.as_deref(), &executable) {
        Ok(driver) => driver,
        Err(error) => return report_failure(cli, &known, error),
    };
    known.extend(describe_driver(&driver));
    let log_path =
        find_cache_dir(&args.engine, &args.project).join("live/statements.sql");
    let log = StatementLog::open(&log_path)
        .map(Arc::new)
        .map_err(|error| {
            miette!(
                "cannot write the statement log {}: {error}; nothing was sent",
                log_path.display()
            )
        })?;
    let setup = SessionSetup::default().statement_log(log);
    let warehouse = match AdbcWarehouse::connect(&details, &driver, &setup) {
        Ok(warehouse) => warehouse,
        Err(error) => return report_failure(cli, &known, error),
    };
    let started = Instant::now();
    let identity = match warehouse.identify() {
        Ok(identity) => identity,
        Err(error) => return report_failure(cli, &known, error),
    };
    let first_query = started.elapsed();
    let session = match cli.verbose {
        true => Some(read_session_details(&warehouse)),
        false => None,
    };
    let timings = warehouse.timings();
    let timing = format!(
        "driver {}, connect {}, first query {}",
        format_ms(timings.driver_load),
        format_ms(timings.connect),
        format_ms(first_query)
    );
    say!("{}", render_connected(&details, &identity, &driver, timing));
    if let Some(session) = session {
        known.push(("session", describe_session(&session, &identity)));
        say!("{}", render_lines(&known));
    }
    let _ = warehouse.close();
    Ok(Exit::Done)
}

fn print_ping_sql(
    cli: &Cli,
    details: &ConnectionDetails,
    plan: &ConnectionPlan,
    variables: &[Line],
) -> miette::Result<Exit> {
    sayln!(
        "-- dbt-s2 ping: what would be sent to {} as {}. No connection was opened.",
        details.address(),
        details.user()
    );
    if cli.verbose {
        let mut known = describe_profile(details, plan);
        known.extend(variables.iter().cloned());
        for line in render_lines(&known).lines() {
            sayln!("-- {}", line.trim_start());
        }
    }
    let printer = PrintSqlWarehouse::new(std::io::stdout());
    let limits = QueryLimits::preview();
    printer
        .query(&identify_statement(), Channel::Interactive, &limits)
        .map_err(|error| miette!("{error}"))?;
    printer
        .query(&reading_check_statement(), Channel::Interactive, &limits)
        .map_err(|error| miette!("{error}"))?;
    if cli.verbose {
        printer
            .query(&session_details_statement(), Channel::Interactive, &limits)
            .map_err(|error| miette!("{error}"))?;
    }
    Ok(Exit::Done)
}

/// The error on stderr, after what was known before it (with --verbose). Exit code 3
/// when the server could not be reached or refused the login, 1 otherwise.
pub(crate) fn report_failure(
    cli: &Cli,
    known: &[Line],
    error: WarehouseError,
) -> miette::Result<Exit> {
    if cli.verbose {
        eprint!("{}", render_lines(known));
    }
    let cannot_connect = matches!(
        error,
        WarehouseError::Unreachable { .. }
            | WarehouseError::AccessDenied { .. }
            | WarehouseError::Tls { .. }
            | WarehouseError::Rejected { .. }
            | WarehouseError::Lost { .. }
            | WarehouseError::TimedOut { .. }
    );
    if !cannot_connect {
        return Err(miette!("{error}"));
    }
    eprintln!("{:?}", miette!("{error}"));
    Ok(Exit::CannotConnect)
}

fn render_connected(
    details: &ConnectionDetails,
    identity: &WarehouseIdentity,
    driver: &DriverLocation,
    timing: String,
) -> String {
    let mut text = format!(
        "Connected to {} as {} (target {} of profile {})\n",
        details.address(),
        details.user(),
        details.target(),
        details.profile()
    );
    text.push_str(&render_lines(&[
        ("database", details.database()),
        ("server", format!("SingleStore {}", identity.version)),
        ("encryption", details.encryption().to_string()),
        ("sql_mode", identity.sql_mode.clone()),
        (
            "reading",
            "comments and strings are read as expected".to_string(),
        ),
        ("driver", driver.path.display().to_string()),
        ("timing", timing),
    ]));
    text
}

fn render_lines(lines: &[Line]) -> String {
    let mut text = String::new();
    for (label, value) in lines {
        let _ = writeln!(text, "  {label:<12}{value}");
    }
    text
}

/// Where each variable the profile needs got its value: names and files, never a
/// value.
fn describe_variables(
    options: &EngineOptions,
    environment: &PreparedEnvironment,
) -> Vec<Line> {
    let names = gather_profile_variables(options).unwrap_or_default();
    names
        .into_iter()
        .map(|name| {
            let origin = match environment.find_origin(&name) {
                Some(Origin::Shell) => "from the shell".to_string(),
                Some(Origin::File(file)) => format!("from {}", file.display()),
                None => "not set (an offline placeholder stands in)".to_string(),
            };
            ("variable", format!("{name} {origin}"))
        })
        .collect()
}

/// Key names and the connection string, never a value of the profile's secrets.
pub(crate) fn describe_profile(
    details: &ConnectionDetails,
    plan: &ConnectionPlan,
) -> Vec<Line> {
    let password = match details.key_names().contains(&"password") {
        true => "password set (not shown)",
        false => "no password",
    };
    let ssl_mode = match (details.ssl_mode(), &plan.tls) {
        (None, None) => "not set, so no tls= parameter".to_string(),
        (Some(mode), Some(tls)) => format!("{mode}, so tls={tls}"),
        (Some(mode), None) => format!("{mode}, so no tls= parameter"),
        (None, Some(tls)) => format!("not set, certificates give tls={tls}"),
    };
    vec![
        (
            "profile",
            format!("keys {}", details.key_names().join(", ")),
        ),
        (
            "connection",
            format!("{}, user {}, {password}", plan.shown_uri, details.user()),
        ),
        ("ssl_mode", ssl_mode),
    ]
}

pub(crate) fn describe_driver(driver: &DriverLocation) -> Vec<Line> {
    let mut lines: Vec<Line> = driver
        .tried
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let label = if index == 0 { "tried" } else { "" };
            (label, path.display().to_string())
        })
        .collect();
    lines.push(("driver file", describe_file(&driver.path)));
    lines
}

fn describe_file(path: &Path) -> String {
    let Ok(mut file) = std::fs::File::open(path) else {
        return "cannot be read".to_string();
    };
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    let mut size: u64 = 0;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                hasher.update(&buffer[..read]);
                size += read as u64;
            }
            Err(error) => return format!("cannot be read: {error}"),
        }
    }
    format!(
        "{} bytes, sha256 {:x}",
        group_thousands(size),
        hasher.finalize()
    )
}

fn read_session_details(
    warehouse: &dyn Warehouse,
) -> Result<SessionDetails, WarehouseError> {
    let result = warehouse.query(
        &session_details_statement(),
        Channel::Interactive,
        &QueryLimits::preview(),
    )?;
    SessionDetails::read(&result)
}

fn describe_session(
    session: &Result<SessionDetails, WarehouseError>,
    identity: &WarehouseIdentity,
) -> String {
    match session {
        Ok(session) => format!(
            "connection {}, aggregator {}, time zone {}, user {}",
            session.connection_id,
            session.aggregator_id,
            session.time_zone,
            identity.current_user
        ),
        Err(error) => format!("not read: {error}"),
    }
}

/// Whole milliseconds, rounded up: a step that ran shows at least `1 ms`.
fn format_ms(duration: Duration) -> String {
    format!("{} ms", (duration.as_secs_f64() * 1000.0).ceil() as u64)
}

fn group_thousands(number: u64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_times_read_as_the_goldens_write_them() {
        assert_eq!(group_thousands(54_193_784), "54,193,784");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(format_ms(Duration::from_micros(700)), "1 ms");
        assert_eq!(format_ms(Duration::from_micros(4_100)), "5 ms");
    }
}

#[cfg(test)]
mod connector_tests {
    use std::path::PathBuf;

    use s2_warehouse::{SettingValue, WarehouseIdentity};

    use super::*;

    fn live_env(name: &str) -> String {
        std::env::var(name).unwrap_or_else(|_| {
            panic!(
                "{name} is not set: run through server/scripts/fixture-warehouse.sh run"
            )
        })
    }

    #[test]
    #[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
    fn adbc_connector_answers_and_logs_every_statement() {
        assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1");
        let text = |name: &str| SettingValue::Text(live_env(name));
        let details = ConnectionDetails::for_target("live_shop", "default")
            .with_setting("host", text("SINGLESTORE_HOST"))
            .with_setting("port", SettingValue::Number(live_env("SINGLESTORE_PORT")))
            .with_setting("user", text("SINGLESTORE_USER"))
            .with_setting("password", text("SINGLESTORE_PASS"))
            .with_setting("database", text("SINGLESTORE_DB"));
        let scratch = std::env::temp_dir()
            .join(format!("dbt-s2-connector-test-{}", std::process::id()));
        let log_path = scratch.join("live/statements.sql");
        let request = ConnectRequest {
            details,
            driver_path: Some(PathBuf::from(live_env("DBT_S2_DRIVER"))),
            statement_log: Arc::new(StatementLog::open(&log_path).unwrap()),
        };
        let warehouse = AdbcConnector
            .connect(&request)
            .unwrap_or_else(|error| panic!("connect: {error}"));
        let result = warehouse
            .query(
                &identify_statement(),
                Channel::Metadata,
                &QueryLimits::catalog(),
            )
            .unwrap();
        let identity = WarehouseIdentity::read(&result).unwrap();
        assert!(
            identity
                .current_user
                .starts_with(&live_env("SINGLESTORE_USER"))
        );
        warehouse.close().unwrap();

        let log = std::fs::read_to_string(&log_path).unwrap();
        assert!(log.contains("metadata · identify"), "{log}");
        assert!(
            !log.contains(&live_env("SINGLESTORE_PASS")),
            "the password is logged"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
