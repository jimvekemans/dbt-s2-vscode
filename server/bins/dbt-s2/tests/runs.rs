//! `dbt-s2 outcome` and `dbt-s2 runs` on `fixtures/edit/running`, against
//! `fixtures/edit/goldens/running.md`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn running() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/edit/running")
}

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("dbt-s2-runs-tests-{}", std::process::id()))
        .join(name)
}

/// A fenced block of one section of `running.md`.
fn golden(section: &str, index: usize) -> String {
    let text =
        std::fs::read_to_string(running().join("../goldens/running.md")).unwrap();
    let section = text.split(&format!("\n## {section}\n")).nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .nth(index)
        .unwrap()
}

fn run(arguments: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(arguments)
        .env("TZ", "Europe/Brussels")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    (output.status.code().unwrap_or(-1), stdout)
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn outcome_prints_the_lenses_problems_and_message_of_the_golden() {
    let cache = scratch("outcome");
    let (code, stdout) = run(&[
        "outcome",
        "--project",
        text(&running().join("shop")),
        "--target-path",
        text(&running().join("refused")),
        "--started",
        "2026-12-06T11:00:00Z",
        "--ended",
        "2026-12-06T13:02:00Z",
        "--exit",
        "1",
        "--cache-dir",
        text(&cache),
    ]);
    assert_eq!(code, 0, "{stdout}");
    let lenses: Vec<String> = golden("on the model", 1)
        .lines()
        .map(str::to_string)
        .collect();
    let expected = format!(
        "broken_orders  {}\nafter_broken   {}\n\
         models/marts/broken_orders.sql:1:18-1:32 error build-failed {}\n{}\n",
        lenses[0],
        lenses[1],
        golden("problems", 0),
        golden("when a run ends", 0)
    );
    assert_eq!(stdout, expected);
    let _ = std::fs::remove_dir_all(cache.parent().unwrap());
}

#[test]
fn outcome_of_a_stopped_run_is_its_message() {
    let (code, stdout) = run(&[
        "outcome",
        "--project",
        text(&running().join("shop")),
        "--target-path",
        text(&running().join("cancelled")),
        "--started",
        "2026-12-06T12:25:09.6Z",
        "--ended",
        "2026-12-06T12:25:13.7Z",
        "--exit",
        "130",
    ]);
    assert_eq!(code, 0);
    assert_eq!(stdout, format!("{}\n", golden("when a run ends", 2)));
}

#[test]
fn runs_without_a_list_prints_nothing() {
    let (code, stdout) = run(&[
        "runs",
        "--project",
        text(&running().join("shop")),
        "--cache-dir",
        text(&scratch("no-list")),
    ]);
    assert_eq!((code, stdout.as_str()), (0, ""));
}
