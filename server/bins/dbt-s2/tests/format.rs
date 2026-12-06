//! `dbt-s2 format` with a stand-in `sqlfmt`, on the golden pair of
//! `fixtures/edit/format`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn golden_pair() -> (String, String) {
    let read = |name: &str| {
        std::fs::read_to_string(fixtures().join("edit/format").join(name)).unwrap()
    };
    (read("before.sql"), read("after.sql"))
}

/// A project folder holding `before.sql`, and stand-ins for `sqlfmt` beside it.
fn prepare_folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir()
        .join(format!("dbt-s2-format-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("project")).unwrap();
    let (before, after) = golden_pair();
    std::fs::write(folder.join("project/before.sql"), before).unwrap();
    std::fs::write(folder.join("after.sql"), after).unwrap();
    let writes_after = format!(
        "cat > /dev/null\ncat '{}'\n",
        folder.join("after.sql").display()
    );
    std::fs::write(folder.join("writes_after.sh"), writes_after).unwrap();
    std::fs::write(folder.join("itself.sh"), "exec cat\n").unwrap();
    folder
}

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_format(folder: &Path, script: &str, more: &[&str]) -> Ran {
    let script = folder.join(script);
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .current_dir(folder.join("project"))
        .args(["format", "before.sql", "--project", "."])
        .args(["--sqlfmt", "/bin/sh", "--sqlfmt-arg"])
        .arg(&script)
        .args(more)
        .env_remove("DBT_S2_PROJECT")
        .env_remove("DBT_S2_SQLFMT")
        .env_remove("DBT_S2_FORMAT")
        .output()
        .unwrap();
    Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

#[test]
fn format_check_exits_one_when_a_file_would_change() {
    let folder = prepare_folder("check");
    let (before, after) = golden_pair();
    let ran = run_format(&folder, "writes_after.sh", &["--check"]);
    assert_eq!(ran.code, 1, "{}{}", ran.stdout, ran.stderr);
    assert_eq!(ran.stdout, "formatted before.sql\n");
    let on_disk = std::fs::read_to_string(folder.join("project/before.sql")).unwrap();
    assert_eq!(on_disk, before, "--check writes nothing");

    let ran = run_format(&folder, "itself.sh", &["--check"]);
    assert_eq!(
        (ran.code, ran.stdout.as_str()),
        (0, "unchanged before.sql\n")
    );

    let ran = run_format(&folder, "writes_after.sh", &["--diff"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stdout
            .starts_with("--- a/before.sql\n+++ b/before.sql\n"),
        "{}",
        ran.stdout
    );
    assert!(ran.stdout.contains("\n+with\n"), "{}", ran.stdout);
    assert_eq!(ran.stderr, "formatted before.sql\n");

    let ran = run_format(&folder, "writes_after.sh", &[]);
    assert_eq!(
        (ran.code, ran.stdout.as_str()),
        (0, "formatted before.sql\n")
    );
    let on_disk = std::fs::read_to_string(folder.join("project/before.sql")).unwrap();
    assert_eq!(on_disk, after);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_file_that_cannot_be_formatted_says_why_and_exits_one() {
    let folder = prepare_folder("refused");
    std::fs::write(
        folder.join("refuses.sh"),
        "cat > /dev/null\necho 'sqlfmt encountered an error: bad' >&2\nexit 1\n",
    )
    .unwrap();
    let ran = run_format(&folder, "refuses.sh", &[]);
    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.stdout,
        "before.sql: Not formatted: sqlfmt could not read this file: bad\n"
    );
    let _ = std::fs::remove_dir_all(&folder);
}
