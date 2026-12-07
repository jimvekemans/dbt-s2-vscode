//! `dbt-s2 rename` on `fixtures/rename_vault`, offline, against the reports of
//! `fixtures/edit/goldens/changes.md`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture and a cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-rename-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(&fixtures().join("rename_vault"), &root.join("project"));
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

/// Every `.sql` and `.yml` file under `root`, by relative path.
fn read_files(root: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with("target") && !path.ends_with("logs") {
                    folders.push(path);
                }
                continue;
            }
            let wanted = path
                .extension()
                .is_some_and(|ext| ext == "sql" || ext == "yml");
            if wanted {
                let text = std::fs::read_to_string(&path).unwrap();
                files.push((path.strip_prefix(root).unwrap().to_path_buf(), text));
            }
        }
    }
    files.sort();
    files
}

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

fn rename(project: &Path, cache: &Path, arguments: &[&str]) -> Ran {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(["rename", "--project", project.to_str().unwrap()])
        .args(["--cache-dir", cache.to_str().unwrap()])
        .args(arguments)
        .env_remove("DBT_S2_PROJECT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// The fenced blocks of one section of `changes.md`, in order.
fn golden(section: &str, index: usize) -> String {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/changes.md")).unwrap();
    let section = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .nth(index)
        .unwrap()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const HUB_KEY: [&str; 2] = ["hub_customer.hub_customer_hkey", "customer_hkey"];

#[test]
fn rename_prints_the_golden_report() {
    let (project, cache) = prepare_copy("golden");
    let before = read_files(&project);
    let ran = rename(&project, &cache, &HUB_KEY);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("a column of a model", 0));
    let after = read_files(&project);
    assert_ne!(before, after, "the files are written");
    let hub =
        std::fs::read_to_string(project.join("models/raw_vault/hub_customer.sql"))
            .unwrap();
    assert!(
        hub.starts_with("select hub_customer_hkey as customer_hkey,"),
        "{hub}"
    );

    let back = rename(
        &project,
        &cache,
        &["hub_customer.customer_hkey", "hub_customer_hkey"],
    );
    assert_eq!(back.code, 1, "the place to change by hand is an error now");
    assert_eq!(
        back.stderr.lines().last().unwrap(),
        "models/marts/customers_with_orders.sql has an error on line 3. Fix it first: a \
         rename is only proven on models that are read without one."
    );
}

#[test]
fn renaming_back_restores_the_files() {
    let (project, cache) = prepare_copy("back");
    let before = read_files(&project);
    let ran = rename(&project, &cache, &["sat_customer.dv_load_ts", "loaded_at"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_ne!(read_files(&project), before);
    let back = rename(&project, &cache, &["sat_customer.loaded_at", "dv_load_ts"]);
    assert_eq!(back.code, 0, "{}", back.stderr);
    assert_eq!(
        read_files(&project),
        before,
        "renaming back restores the files"
    );

    let ran = rename(&project, &cache, &["sat_order.amount", "order_amount"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let back = rename(&project, &cache, &["sat_order.order_amount", "amount"]);
    assert_eq!(back.code, 0, "{}", back.stderr);
    assert_eq!(
        read_files(&project),
        before,
        "renaming back restores the files"
    );
}

#[test]
fn rename_prints_the_other_golden_reports() {
    let (project, cache) = prepare_copy("other-reports");
    let ran = rename(
        &project,
        &cache,
        &[
            "models/marts/customer_orders.sql",
            "--at",
            "1:6",
            "hubs",
            "--dry-run",
        ],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("a name inside one file", 0));

    let ran = rename(
        &project,
        &cache,
        &["sat_customer.dv_load_ts", "loaded_at", "--dry-run"],
    );
    assert_eq!(ran.stdout.trim_end(), golden("a column in YAML only", 0));
}

#[test]
fn rename_dry_run_writes_nothing() {
    let (project, cache) = prepare_copy("dry-run");
    let before = read_files(&project);
    let ran = rename(&project, &cache, &[HUB_KEY[0], HUB_KEY[1], "--dry-run"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("a column of a model", 0));
    assert_eq!(read_files(&project), before);
}

#[test]
fn a_refused_rename_exits_one_with_its_sentence() {
    let (project, cache) = prepare_copy("refused");
    let before = read_files(&project);
    let ran = rename(
        &project,
        &cache,
        &["hub_customer.hub_customer_hkey", "customer_bk"],
    );
    assert_eq!(ran.code, 1);
    assert_eq!(ran.stdout, "");
    assert_eq!(ran.stderr.lines().last().unwrap(), golden("refused", 0));
    let ran = rename(
        &project,
        &cache,
        &["sat_customer.customer_name", "country_name"],
    );
    assert_eq!(ran.code, 1);
    assert_eq!(
        one_line(ran.stderr.lines().last().unwrap()),
        one_line(&golden("refused", 1))
    );
    assert_eq!(read_files(&project), before);
}
