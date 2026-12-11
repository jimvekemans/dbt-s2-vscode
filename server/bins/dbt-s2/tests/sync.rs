//! `dbt-s2 sync` on `fixtures/live_shop`. The tests marked ignored need the local
//! warehouse: run them through `server/scripts/fixture-warehouse.sh run`.

use std::path::{Path, PathBuf};
use std::process::Command;

const VARIABLES: [&str; 5] = [
    "SINGLESTORE_HOST",
    "SINGLESTORE_PORT",
    "SINGLESTORE_USER",
    "SINGLESTORE_PASS",
    "SINGLESTORE_DB",
];

const OFFLINE_PROFILE: [(&str, &str); 5] = [
    ("SINGLESTORE_HOST", "127.0.0.1"),
    ("SINGLESTORE_USER", "dbt_s2_dev"),
    ("SINGLESTORE_PASS", "not-used-5b1e"),
    ("SINGLESTORE_DB", "dbt_s2_fixture"),
    (
        "DBT_S2_DRIVER",
        "/nonexistent/libadbc_driver_singlestore.so",
    ),
];

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-sync-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop");
    copy_directory(&fixture, &root.join("project"));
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

/// `environment`: the variables to set; every other SINGLESTORE_* is removed.
fn sync(
    name: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> (Run, PathBuf, PathBuf) {
    let (project, cache) = prepare_copy(name);
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .args(["sync", "--project"])
        .arg(&project)
        .arg("--cache-dir")
        .arg(&cache)
        .args(arguments)
        .env_remove("DBT_S2_DRIVER");
    for name in VARIABLES {
        command.env_remove(name);
    }
    for (name, value) in environment {
        command.env(name, value);
    }
    let output = command.output().unwrap();
    let run = Run {
        code: output.status.code().unwrap_or(-1),
        stdout: without_engine_lines(&String::from_utf8(output.stdout).unwrap()),
        stderr: String::from_utf8(output.stderr).unwrap(),
    };
    let scratch = cache.parent().unwrap().to_path_buf();
    (run, cache, scratch)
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

#[test]
fn sync_print_sql_opens_no_connection() {
    let (run, cache, _) = sync("print-sql", &["--print-sql"], &OFFLINE_PROFILE);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let mut lines = run.stdout.lines();
    assert_eq!(
        lines.next().unwrap(),
        "-- dbt-s2 sync: what would be sent to 127.0.0.1:3306 as dbt_s2_dev. No \
         connection was opened."
    );
    assert_eq!(
        lines.next().unwrap(),
        "select current_user(), @@memsql_version, @@sql_mode, @@data_conversion_compatibility_level;"
    );
    let reading = s2_warehouse::reading_check_statement();
    let reading_lines = reading.as_str().lines().count();
    let printed: Vec<&str> = lines.by_ref().take(reading_lines).collect();
    assert_eq!(printed.join("\n"), format!("{};", reading.as_str()));
    let rest: Vec<&str> = lines.collect();
    assert!(rest.last().unwrap().ends_with(';'), "{}", run.stdout);
    let columns = rest.join("\n");
    assert!(
        columns.starts_with("select table_schema, table_name"),
        "{columns}"
    );
    assert!(
        columns.contains(
            "where table_schema = 'dbt_s2_fixture' and lower(table_name) in ('raw_customers', \
             'raw_orders', 'raw_payments', 'raw_payments_archive', 'raw_regions')"
        ),
        "{columns}"
    );
    assert!(
        !cache.join("live/statements.sql").exists(),
        "nothing was sent"
    );
    assert!(!cache.join("warehouse").exists(), "nothing was read");
    assert!(
        !run.stdout.contains("not-used-5b1e") && !run.stderr.contains("not-used-5b1e")
    );
}

#[test]
fn sync_names_missing_variables_and_sends_nothing() {
    let environment = [("SINGLESTORE_USER", "dbt_s2_dev")];
    let (run, cache, _) = sync("missing", &[], &environment);
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.contains(
            "Cannot go live: the dbt profile needs SINGLESTORE_HOST, SINGLESTORE_PASS and \
             SINGLESTORE_DB, which are not set."
        ),
        "{}",
        run.stderr
    );
    assert!(!cache.join("live/statements.sql").exists());
}

#[test]
fn sync_without_a_driver_names_every_path_it_tried() {
    let (run, cache, _) = sync("no-driver", &[], &OFFLINE_PROFILE);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr
            .contains("Cannot go live: the SingleStore driver was not found. Tried:"),
        "{}",
        run.stderr
    );
    assert!(!cache.join("live/statements.sql").exists());
    assert!(!cache.join("warehouse").exists());
}

// ----------------------------------------------------------------------------------
// Live
// ----------------------------------------------------------------------------------

fn live_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is not set: run through server/scripts/fixture-warehouse.sh run")
    })
}

fn live_profile(changes: &[(&str, &str)]) -> Vec<(String, String)> {
    assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1");
    let mut environment: Vec<(String, String)> = VARIABLES
        .iter()
        .chain(["DBT_S2_DRIVER"].iter())
        .map(|name| (name.to_string(), live_env(name)))
        .collect();
    for (name, value) in changes {
        environment.retain(|(kept, _)| kept != name);
        environment.push((name.to_string(), value.to_string()));
    }
    environment
}

fn sync_live(
    name: &str,
    arguments: &[&str],
    changes: &[(&str, &str)],
) -> (Run, PathBuf, PathBuf) {
    let environment = live_profile(changes);
    let borrowed: Vec<(&str, &str)> = environment
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    sync(name, arguments, &borrowed)
}

/// Every file under `folder`, as text where it is text.
fn read_every_file(folder: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(read_every_file(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            found.push((path, String::from_utf8_lossy(&bytes).to_string()));
        }
    }
    found
}

fn assert_no_password(run: &Run, scratch: &Path) {
    let password = live_env("SINGLESTORE_PASS");
    assert!(!run.stdout.contains(&password), "the password is in stdout");
    assert!(!run.stderr.contains(&password), "the password is in stderr");
    let holding: Vec<PathBuf> = read_every_file(scratch)
        .into_iter()
        .filter(|(_, text)| text.contains(&password))
        .map(|(path, _)| path)
        .collect();
    assert!(
        holding.is_empty(),
        "{} files hold the password",
        holding.len()
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn sync_report_matches_the_golden_apart_from_the_time() {
    let report_name = "warehouse-columns.md";
    let (project, _) = prepare_copy("report-target");
    let report_path = project.parent().unwrap().join(report_name);
    let report_argument = report_path.display().to_string();
    let (run, cache, scratch) =
        sync_live("report", &["--report", &report_argument], &[]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .starts_with("5 tables asked for, 4 found, 1 not found. Report: "),
        "{}",
        run.stdout
    );
    let report = std::fs::read_to_string(&report_path).unwrap();
    let user = live_env("SINGLESTORE_USER");
    let host = format!(
        "{}:{}",
        live_env("SINGLESTORE_HOST"),
        live_env("SINGLESTORE_PORT")
    );
    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/sync_report.md");
    let golden = std::fs::read_to_string(golden_path)
        .unwrap()
        .replace("127.0.0.1:3306", &host)
        .replace("dbt_s2_dev", &user);
    let header = |text: &str| -> String {
        let line = text.lines().nth(2).unwrap().to_string();
        line.rsplit_once(" on ").unwrap().0.to_string()
    };
    assert_eq!(header(&report), header(&golden));
    let without_header = |text: &str| -> Vec<String> {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines.remove(2);
        lines
    };
    assert_eq!(without_header(&report), without_header(&golden));
    let kept = std::fs::read_dir(cache.join("warehouse")).unwrap().count();
    assert_eq!(kept, 1);
    let log = std::fs::read_to_string(cache.join("live/statements.sql")).unwrap();
    assert!(log.contains("from information_schema.columns"), "{log}");
    assert_no_password(&run, &scratch);
    assert_no_password(&run, report_path.parent().unwrap());
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn sync_exits_3_when_the_server_cannot_be_reached() {
    let (run, cache, scratch) =
        sync_live("unreachable", &[], &[("SINGLESTORE_PORT", "3399")]);
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert!(
        run.stderr
            .contains(":3399 (connection refused). dbt S2 stays offline."),
        "{}",
        run.stderr
    );
    assert!(!cache.join("warehouse").exists());
    assert_no_password(&run, &scratch);
}
