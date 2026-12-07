//! What every printing command does when its standard output cannot take the answer:
//! a reader that went away ends it quietly, any other failure is named.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-stdout-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(&fixtures().join("lint_vault"), &root.join("project"));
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

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

/// Every command that prints an answer, with the text it reads from standard input.
fn printing_commands(
    project: &Path,
    cache: &Path,
) -> Vec<(&'static str, Vec<String>, &'static str)> {
    let project = project.to_str().unwrap().to_string();
    let cache = cache.to_str().unwrap().to_string();
    let with_project = |command: &str, more: &[&str]| -> Vec<String> {
        let mut arguments = vec![
            command.to_string(),
            "--project".to_string(),
            project.clone(),
            "--cache-dir".to_string(),
            cache.clone(),
        ];
        arguments.extend(more.iter().map(|argument| argument.to_string()));
        arguments
    };
    vec![
        ("functions", vec!["functions".to_string()], ""),
        ("diagnose", with_project("diagnose", &[CUSTOMER_ORDERS]), ""),
        (
            "hover",
            with_project("hover", &[CUSTOMER_ORDERS, "--at", "44:24"]),
            "",
        ),
        (
            "complete",
            with_project("complete", &[CUSTOMER_ORDERS, "--at", "1:12", "--stdin"]),
            "select 1 fr",
        ),
        (
            "format",
            vec![
                "format".to_string(),
                "--project".to_string(),
                project.clone(),
                CUSTOMER_ORDERS.to_string(),
                "--check".to_string(),
                "--sqlfmt".to_string(),
                "/bin/cat".to_string(),
            ],
            "",
        ),
        ("corpus", with_project("corpus", &[]), ""),
        (
            "rename",
            with_project(
                "rename",
                &["customer_orders.total_amount", "total", "--dry-run"],
            ),
            "",
        ),
    ]
}

fn start(arguments: &[String], stdout: Stdio) -> std::process::Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .args(arguments)
        .env_remove("S2_HOST")
        .env_remove("S2_USER")
        .env_remove("S2_PASSWORD")
        .env_remove("DBT_S2_PROJECT")
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(Stdio::piped());
    command.spawn().unwrap()
}

#[test]
fn a_reader_that_went_away_ends_every_command_quietly() {
    use std::io::Write;
    for (name, arguments, stdin) in {
        let (project, cache) = prepare_copy("closed-pipe");
        printing_commands(&project, &cache)
    } {
        let mut child = start(&arguments, Stdio::piped());
        drop(child.stdout.take());
        let mut input = child.stdin.take().unwrap();
        let _ = input.write_all(stdin.as_bytes());
        drop(input);
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        for told in ["cannot write", "panicked", "Broken pipe"] {
            assert!(!stderr.contains(told), "{name}: {stderr}");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_named_by_every_command() {
    use std::io::Write;
    for (name, arguments, stdin) in {
        let (project, cache) = prepare_copy("full-device");
        printing_commands(&project, &cache)
    } {
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let mut child = start(&arguments, Stdio::from(full));
        let mut input = child.stdin.take().unwrap();
        let _ = input.write_all(stdin.as_bytes());
        drop(input);
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(
            stderr.contains(
                "dbt-s2 cannot write to standard output: No space left on device"
            ),
            "{name}: {stderr}"
        );
        assert!(!stderr.contains("panicked"), "{name}: {stderr}");
    }
}
