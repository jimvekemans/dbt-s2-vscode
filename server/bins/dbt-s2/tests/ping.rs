//! `dbt-s2 ping` on `fixtures/live_shop`. The tests marked ignored need the local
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

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-ping-tests-{}", std::process::id()))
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
fn ping(
    name: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> (Run, PathBuf) {
    let (project, cache) = prepare_copy(name);
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .args(["ping", "--project"])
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
        stdout: without_debug_lines(&String::from_utf8(output.stdout).unwrap()),
        stderr: String::from_utf8(output.stderr).unwrap(),
    };
    (run, cache)
}

/// Debug builds of the fork print a `debug:warning=` line to stdout.
fn without_debug_lines(text: &str) -> String {
    text.lines()
        .filter(|line| !line.starts_with("debug:warning="))
        .map(|line| format!("{line}\n"))
        .collect()
}

fn golden(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/messages.md");
    let text = std::fs::read_to_string(path).unwrap();
    let section = text.split(&format!("## {name}\n")).nth(1).unwrap();
    section.split("```\n").nth(1).unwrap().to_string()
}

const OFFLINE_PROFILE: [(&str, &str); 5] = [
    ("SINGLESTORE_HOST", "127.0.0.1"),
    ("SINGLESTORE_USER", "dbt_s2_dev"),
    ("SINGLESTORE_PASS", "not-used-7d2f"),
    ("SINGLESTORE_DB", "dbt_s2_fixture"),
    (
        "DBT_S2_DRIVER",
        "/nonexistent/libadbc_driver_singlestore.so",
    ),
];

#[test]
fn print_sql_opens_no_connection() {
    let (run, cache) = ping("print-sql", &["--print-sql"], &OFFLINE_PROFILE);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, golden("ping-print-sql"));
    assert!(
        !cache.join("live/statements.sql").exists(),
        "nothing was sent"
    );

    let (run, _) = ping(
        "print-sql-run",
        &["--print-sql", "--target", "run"],
        &OFFLINE_PROFILE,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, golden("ping-print-sql"));

    let (run, _) = ping(
        "print-sql-verbose",
        &["--print-sql", "--verbose"],
        &OFFLINE_PROFILE,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let sent: Vec<&str> = run
        .stdout
        .lines()
        .filter(|line| !line.starts_with("-- "))
        .collect();
    let golden_sent: Vec<String> = golden("ping-print-sql")
        .lines()
        .skip(1)
        .map(str::to_string)
        .collect();
    assert_eq!(
        sent[..golden_sent.len()],
        golden_sent,
        "identify, reading check"
    );
    assert_eq!(
        sent[golden_sent.len()..],
        ["select connection_id(), aggregator_id(), @@session.time_zone;"]
    );
    assert!(
        run.stdout
            .contains("-- profile     keys database, host, password, port")
    );
    assert!(
        !run.stdout.contains("not-used-7d2f") && !run.stderr.contains("not-used-7d2f")
    );
}

#[test]
fn missing_variables_are_named_and_nothing_is_sent() {
    let environment = [
        ("SINGLESTORE_USER", "dbt_s2_dev"),
        ("SINGLESTORE_DB", "dbt_s2_fixture"),
    ];
    let (run, cache) = ping("missing", &[], &environment);
    assert_eq!(run.code, 1);
    let expected = golden("missing-variables-cli");
    assert!(run.stderr.contains(expected.trim_end()), "{}", run.stderr);
    assert!(!cache.join("live/statements.sql").exists());
}

#[test]
fn missing_driver_names_every_path_it_tried() {
    let (run, cache) = ping("no-driver", &[], &OFFLINE_PROFILE);
    assert_eq!(run.code, 1, "{}", run.stderr);
    for expected in [
        "Cannot go live: the SingleStore driver was not found. Tried:",
        "/nonexistent/libadbc_driver_singlestore.so",
        "/lib/dbt/libadbc_driver_singlestore.so",
        "Set dbtS2.live.driverPath to the file, then restart the dbt S2 server.",
    ] {
        assert!(run.stderr.contains(expected), "{expected}: {}", run.stderr);
    }
    assert!(!run.stderr.contains("/usr/local/lib/dbt"), "{}", run.stderr);
    assert!(!cache.join("live/statements.sql").exists());
}

#[test]
fn an_unsafe_profile_value_is_refused_before_the_driver_loads() {
    let mut environment = OFFLINE_PROFILE.to_vec();
    environment[0] = ("SINGLESTORE_HOST", "db.test/x?multiStatements=true");
    let (run, _) = ping("unsafe-host", &[], &environment);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr
            .contains("the dbt profile's host is not a plain host"),
        "{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("driver was not found"),
        "{}",
        run.stderr
    );
}

// ----------------------------------------------------------------------------------
// Live
// ----------------------------------------------------------------------------------

fn live_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is not set: run through server/scripts/fixture-warehouse.sh run")
    })
}

fn live_profile() -> Vec<(&'static str, String)> {
    assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1");
    let mut environment: Vec<(&'static str, String)> = VARIABLES
        .iter()
        .map(|name| (*name, live_env(name)))
        .collect();
    environment.push(("DBT_S2_DRIVER", live_env("DBT_S2_DRIVER")));
    environment
}

fn ping_live(
    name: &str,
    arguments: &[&str],
    changes: &[(&str, &str)],
) -> (Run, PathBuf) {
    let mut environment = live_profile();
    for (name, value) in changes {
        environment.retain(|(kept, _)| kept != name);
        environment.push((name, value.to_string()));
    }
    let borrowed: Vec<(&str, &str)> = environment
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    ping(name, arguments, &borrowed)
}

fn assert_no_password(run: &Run, cache: &Path) {
    let password = live_env("SINGLESTORE_PASS");
    let log =
        std::fs::read_to_string(cache.join("live/statements.sql")).unwrap_or_default();
    for (what, text) in [
        ("stdout", &run.stdout),
        ("stderr", &run.stderr),
        ("log", &log),
    ] {
        assert!(!text.contains(&password), "the password is in {what}");
        for address in text.split("mysql://").skip(1) {
            let address = address.split([',', ' ', '\n']).next().unwrap_or_default();
            assert!(!address.contains('@'), "userinfo in {what}");
        }
    }
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn ping_reports_the_golden_lines() {
    let (run, cache) = ping_live("live", &[], &[]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let user = live_env("SINGLESTORE_USER");
    let normalized: String = run
        .stdout
        .lines()
        .map(|line| {
            let line = line.replace(&format!(" as {user} "), " as dbt_s2_dev ");
            match line.split_once("  driver      ") {
                Some(_) => "  driver      <driver>".to_string(),
                None if line.starts_with("  timing      ") => {
                    "  timing      driver 4 ms, connect 1 ms, first query 1 ms"
                        .to_string()
                }
                None => line,
            }
        })
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(normalized, golden("ping"));
    let timing = run
        .stdout
        .lines()
        .find(|line| line.contains("timing"))
        .unwrap();
    assert!(
        timing.contains("driver ") && timing.ends_with(" ms"),
        "{timing}"
    );
    let log = std::fs::read_to_string(cache.join("live/statements.sql")).unwrap();
    assert!(
        log.contains("select current_user(), @@memsql_version, @@sql_mode, @@data_conversion_compatibility_level;"),
        "{log}"
    );
    assert_no_password(&run, &cache);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn ping_verbose_never_shows_the_password() {
    let (run, cache) = ping_live("live-verbose", &["--verbose"], &[]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    for expected in [
        "  profile     keys database, host, password, port, schema, threads, user",
        "password set (not shown)",
        "  ssl_mode    not set, so no tls= parameter",
        "  tried       ",
        " bytes, sha256 ",
        "  session     connection ",
    ] {
        assert!(run.stdout.contains(expected), "{expected}: {}", run.stdout);
    }
    assert_no_password(&run, &cache);
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn ping_exits_3_when_the_server_cannot_be_reached_or_refuses_the_login() {
    let (run, cache) = ping_live("unreachable", &[], &[("SINGLESTORE_PORT", "3399")]);
    assert_eq!(run.code, 3, "{}", run.stderr);
    let host = live_env("SINGLESTORE_HOST");
    assert!(
        run.stderr.contains(&format!(
            "Cannot reach {host}:3399 (connection refused). dbt S2 stays offline."
        )),
        "{}",
        run.stderr
    );
    assert_no_password(&run, &cache);

    let wrong = format!("wrong-{}", std::process::id());
    let (run, cache) = ping_live(
        "denied",
        &["--verbose"],
        &[("SINGLESTORE_PASS", wrong.as_str())],
    );
    assert_eq!(run.code, 3, "{}", run.stderr);
    let expected = golden("access-denied")
        .replace("dbt_s2_dev", &live_env("SINGLESTORE_USER"))
        .replace(
            "127.0.0.1:3306",
            &format!("{host}:{}", live_env("SINGLESTORE_PORT")),
        );
    assert!(run.stderr.contains(expected.trim_end()), "{}", run.stderr);
    assert!(!run.stderr.contains(&wrong) && !run.stdout.contains(&wrong));
    assert_no_password(&run, &cache);
}

/// A folder holding a copy of the fixture under `project/`, as an editor workspace.
fn prepare_workspace(name: &str) -> PathBuf {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-ping-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop");
    copy_directory(&fixture, &root.join("project"));
    root
}

/// `ping` from `workspace` with every SINGLESTORE_* removed but `shell`.
fn ping_from(workspace: &Path, arguments: &[&str], shell: &[(&str, &str)]) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .current_dir(workspace)
        .args(arguments)
        .env_remove("DBT_S2_ENV_FILE");
    for name in VARIABLES {
        command.env_remove(name);
    }
    for (name, value) in shell {
        command.env(name, value);
    }
    let output = command.output().unwrap();
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: without_debug_lines(&String::from_utf8(output.stdout).unwrap()),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

#[test]
fn ping_reads_the_env_files_the_editor_reads_and_says_where_each_came_from() {
    let workspace = prepare_workspace("env-files");
    std::fs::write(
        workspace.join(".env"),
        "SINGLESTORE_HOST=127.0.0.1\nSINGLESTORE_USER=dbt_s2_dev\n",
    )
    .unwrap();
    std::fs::create_dir_all(workspace.join("project/.devcontainer")).unwrap();
    std::fs::write(
        workspace.join("project/.devcontainer/.env"),
        "SINGLESTORE_DB=dbt_s2_fixture\n",
    )
    .unwrap();
    std::fs::write(
        workspace.join("local.env"),
        "SINGLESTORE_PASS=not-used-e4b1\n",
    )
    .unwrap();
    let run = ping_from(
        &workspace,
        &[
            "--verbose",
            "ping",
            "--project",
            "project",
            "--cache-dir",
            "cache",
            "--env-file",
            "local.env",
            "--print-sql",
        ],
        &[("SINGLESTORE_USER", "someone_else")],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.starts_with(
            "-- dbt-s2 ping: what would be sent to 127.0.0.1:3306 as dbt_s2_dev."
        ),
        "a file's value wins over the shell's: {}",
        run.stdout
    );
    for expected in [
        "-- variable    SINGLESTORE_HOST from .env",
        "-- variable    SINGLESTORE_USER from .env",
        "-- variable    SINGLESTORE_PASS from local.env",
        "-- variable    SINGLESTORE_DB from project/.devcontainer/.env",
    ] {
        assert!(run.stdout.contains(expected), "{expected}: {}", run.stdout);
    }
    assert!(
        !run.stdout.contains("not-used-e4b1") && !run.stderr.contains("not-used-e4b1")
    );

    let missing = ping_from(
        &workspace,
        &[
            "--verbose",
            "ping",
            "--project",
            "project",
            "--cache-dir",
            "cache",
        ],
        &[],
    );
    assert_eq!(missing.code, 1);
    assert!(
        missing.stderr.contains(
            "variable    SINGLESTORE_PASS not set (an offline placeholder stands in)"
        ),
        "{}",
        missing.stderr
    );
    assert!(
        missing
            .stderr
            .contains(golden("missing-variable-cli").trim_end()),
        "{}",
        missing.stderr
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn ping_connects_with_the_variables_of_a_workspace_env_file() {
    assert_eq!(std::env::var("DBT_S2_LIVE_TESTS").as_deref(), Ok("1"));
    let parent =
        std::env::temp_dir().join(format!("dbt-s2-ping-tests-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let workspace = parent.join("workspace");
    let _ = std::fs::remove_dir_all(&workspace);
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fixture-warehouse.sh");
    let made = Command::new(script)
        .arg("workspace")
        .arg(&workspace)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let driver = std::env::var("DBT_S2_DRIVER").unwrap();
    let run = ping_from(
        &workspace,
        &[
            "--verbose",
            "ping",
            "--project",
            ".",
            "--cache-dir",
            "../cache",
            "--driver",
            &driver,
        ],
        &[],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.starts_with("Connected to "), "{}", run.stdout);
    assert!(run.stdout.contains("as dbt_s2_ro"), "{}", run.stdout);
    assert!(
        run.stdout
            .contains("variable    SINGLESTORE_PASS from .env"),
        "{}",
        run.stdout
    );
    let password = std::fs::read_to_string(workspace.join(".env"))
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("SINGLESTORE_PASS=").map(str::to_string))
        .unwrap();
    assert!(!run.stdout.contains(&password) && !run.stderr.contains(&password));
    let _ = std::fs::remove_dir_all(&workspace);
}

#[test]
fn ping_leaves_path_and_ld_names_of_env_files_to_the_shell_and_names_them() {
    let workspace = prepare_workspace("env-files-shell-only");
    std::fs::write(
        workspace.join(".env"),
        "SINGLESTORE_HOST=127.0.0.1\nSINGLESTORE_USER=dbt_s2_dev\n\
         SINGLESTORE_DB=dbt_s2_fixture\nPATH=/not-used-bin-e4b1\n\
         LD_PRELOAD=/not-used-lib-e4b1.so\n",
    )
    .unwrap();
    std::fs::write(
        workspace.join("local.env"),
        "SINGLESTORE_PASS=not-used\nLD_LIBRARY_PATH=/not-used-lib-e4b1\n",
    )
    .unwrap();
    let run = ping_from(
        &workspace,
        &[
            "--verbose",
            "ping",
            "--project",
            "project",
            "--cache-dir",
            "cache",
            "--env-file",
            "local.env",
            "--print-sql",
        ],
        &[],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let reason = "env file variables ignored: only your shell sets PATH and names that start with LD_";
    for expected in [
        format!("[warn] {reason}  file=.env variables=LD_PRELOAD,PATH\n"),
        format!("[warn] {reason}  file=local.env variables=LD_LIBRARY_PATH\n"),
    ] {
        assert!(run.stderr.contains(&expected), "{expected}: {}", run.stderr);
    }
    assert!(
        run.stdout
            .contains("-- variable    SINGLESTORE_HOST from .env"),
        "the other variables are still read: {}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("e4b1") && !run.stderr.contains("e4b1"),
        "no value is shown: {}{}",
        run.stdout,
        run.stderr
    );
}
