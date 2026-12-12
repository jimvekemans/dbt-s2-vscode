//! The exit codes of `dbt-s2` as a script sees them. Cannot-connect (3) is in `ping.rs`.

use std::os::unix::net::UnixListener;
use std::process::{Child, Command, ExitStatus, Output};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(30);

fn dbt_s2() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .env_remove("DBT_S2_FORMAT")
        .env_remove("DBT_S2_PROJECT");
    command
}

fn wait_for_end(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + LIMIT;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    panic!("dbt-s2 did not end within {LIMIT:?}");
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn ctrl_c_ends_a_running_command_with_code_130() {
    let folder =
        std::env::temp_dir().join(format!("dbt-s2-exit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let socket = folder.join("editor.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut server = dbt_s2()
        .arg("lsp")
        .arg("--pipe")
        .arg(&socket)
        .spawn()
        .unwrap();

    // The server waits for the editor's first message once it has connected.
    let deadline = Instant::now() + LIMIT;
    let editor = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(_) if Instant::now() < deadline => {
                assert!(
                    server.try_wait().unwrap().is_none(),
                    "the server ended early"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("the server did not connect: {error}"),
        }
    };
    let interrupted = Command::new("kill")
        .args(["-INT", &server.id().to_string()])
        .status()
        .unwrap();
    assert!(interrupted.success());

    let status = wait_for_end(&mut server);
    drop(editor);
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(status.code(), Some(130), "{status:?}");
}

#[test]
fn a_missing_source_is_a_usage_error_with_code_2() {
    let output = dbt_s2().arg("lint").output().unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", stderr_of(&output));
    assert!(
        stderr_of(&output).contains("give --project <dir> or --artifacts <dir>"),
        "{}",
        stderr_of(&output)
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn an_unknown_flag_is_a_usage_error_with_code_2() {
    let output = dbt_s2()
        .args(["functions", "--no-such-flag"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", stderr_of(&output));
    assert!(
        stderr_of(&output).contains("--no-such-flag"),
        "{}",
        stderr_of(&output)
    );
}

#[test]
fn help_and_version_end_with_code_0_on_standard_output() {
    for flag in ["--help", "--version"] {
        let output = dbt_s2().arg(flag).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{flag}: {}",
            stderr_of(&output)
        );
        assert!(!output.stdout.is_empty(), "{flag}");
        assert!(output.stderr.is_empty(), "{flag}: {}", stderr_of(&output));
    }
}

#[test]
fn a_project_that_cannot_be_read_ends_with_code_1_and_says_why() {
    let output = dbt_s2()
        .args(["lineage", "--artifacts", "/nonexistent/dbt-s2-target"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", stderr_of(&output));
    assert!(
        stderr_of(&output).contains("/nonexistent/dbt-s2-target"),
        "{}",
        stderr_of(&output)
    );
}

#[test]
fn with_format_json_a_run_that_has_no_report_leaves_standard_output_empty_and_says_why_on_standard_error()
 {
    for (arguments, code) in [
        (vec!["lint", "--project", "/nonexistent/dbt-s2-project"], 1),
        (vec!["lint"], 2),
        (vec!["rules", "--project", "/nonexistent/dbt-s2-project"], 1),
        (vec!["style", "--project", "/nonexistent/dbt-s2-project"], 1),
    ] {
        let output = dbt_s2()
            .args(&arguments)
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{arguments:?}");
        assert!(
            output.stdout.is_empty(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(!stderr_of(&output).is_empty(), "{arguments:?}");
    }
    let help = dbt_s2().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        help.contains(
            "With --format json, standard output is one JSON object when the command has a \
             report, and empty when it has none; the reason is on standard error, with exit code 1 or 2"
        ),
        "{help}"
    );
}
