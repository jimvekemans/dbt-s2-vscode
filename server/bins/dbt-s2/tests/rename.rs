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

const STAR_SECTION: &str = "a column that a model passes on with `*`";

#[test]
fn rename_prints_the_golden_reports_of_where_the_new_name_begins() {
    let (project, cache) = prepare_copy("begins");
    let before = read_files(&project);
    let reports: [(&[&str], String); 6] = [
        (
            &["customer_keys.hub_customer_hkey", "customer_hkey"],
            golden("a column of a model", 1),
        ),
        (
            &["country_names.country_name", "title"],
            golden(STAR_SECTION, 0),
        ),
        (
            &["country_ranked.label", "caption"],
            golden(STAR_SECTION, 1),
        ),
        (
            &["models/marts/country_ranked.sql", "--at", "2:42", "caption"],
            golden(STAR_SECTION, 2),
        ),
        (
            &["customers_current.hub_customer_hkey", "customer_hkey"],
            golden(STAR_SECTION, 3),
        ),
        (
            &[
                "models/marts/customer_orders.sql",
                "--at",
                "34:55",
                "customer_hkey",
            ],
            golden("a column that a CTE returns", 0),
        ),
    ];
    for (arguments, report) in reports {
        let mut asked = arguments.to_vec();
        asked.push("--dry-run");
        let ran = rename(&project, &cache, &asked);
        assert_eq!(ran.code, 0, "{asked:?}: {}", ran.stderr);
        assert_eq!(ran.stdout.trim_end(), report, "{asked:?}");
    }
    assert_eq!(read_files(&project), before);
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

/// Renames `sat_order` from its `ref` on line 15 of `customer_orders.sql`.
fn rename_sat_order(project: &Path, cache: &Path, new: &str) -> Ran {
    rename(
        project,
        cache,
        &["models/marts/customer_orders.sql", "--at", "15:27", new],
    )
}

#[test]
fn a_model_rename_onto_a_name_that_is_taken_writes_nothing() {
    let (project, cache) = prepare_copy("taken");
    let disabled = "{{ config(enabled=false) }}\nselect 1 as kept\n";
    std::fs::write(project.join("models/raw_vault/sat_order_v2.sql"), disabled)
        .unwrap();
    std::fs::create_dir_all(project.join("seeds")).unwrap();
    std::fs::write(project.join("seeds/cities.csv"), "city\nGhent\n").unwrap();
    let before = read_files(&project);

    let ran = rename_sat_order(&project, &cache, "sat_order_v2");
    assert_eq!(ran.code, 1, "{}", ran.stdout);
    assert_eq!(
        ran.stderr.lines().last().unwrap(),
        "There is a model sat_order_v2 already."
    );
    let ran = rename_sat_order(&project, &cache, "cities");
    assert_eq!(ran.code, 1, "{}", ran.stdout);
    assert_eq!(
        ran.stderr.lines().last().unwrap(),
        "There is a seed cities already."
    );
    assert_eq!(read_files(&project), before);
    let kept =
        std::fs::read_to_string(project.join("models/raw_vault/sat_order_v2.sql"));
    assert_eq!(kept.unwrap(), disabled);
}

#[test]
fn a_file_that_cannot_be_written_is_found_before_anything_is_written() {
    let (project, cache) = prepare_copy("read-only");
    let locked = project.join("models/marts/dim_customer.sql");
    let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&locked, permissions).unwrap();
    // A user who may write a read-only file has nothing to find.
    if std::fs::OpenOptions::new()
        .append(true)
        .open(&locked)
        .is_ok()
    {
        return;
    }
    let before = read_files(&project);
    let ran = rename(&project, &cache, &HUB_KEY);
    assert_eq!(ran.code, 1, "{}", ran.stdout);
    let said = one_line(&ran.stderr);
    assert!(
        said.contains("cannot write models/marts/dim_customer.sql: ")
            && said.contains("Nothing was written."),
        "{}",
        ran.stderr
    );
    assert_eq!(read_files(&project), before);
}

#[cfg(unix)]
#[test]
fn a_model_that_links_outside_the_project_is_left_to_change_by_hand() {
    let (project, cache) = prepare_copy("link");
    let outside = project.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let model = project.join("models/marts/dim_customer.sql");
    let target = outside.join("dim_customer.sql");
    std::fs::rename(&model, &target).unwrap();
    std::os::unix::fs::symlink(&target, &model).unwrap();
    let text = std::fs::read_to_string(&target).unwrap();

    let ran = rename(&project, &cache, &HUB_KEY);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), text);
    assert!(
        one_line(&ran.stdout).contains(
            "models/marts/dim_customer.sql:2:15 models/marts/dim_customer.sql is a link to \
             a file outside the project, and a rename does not write there: change \
             hub_customer_hkey to customer_hkey here."
        ),
        "{}",
        ran.stdout
    );
}

#[test]
fn a_snapshot_a_set_list_and_a_macro_list_argument_are_places_to_change_by_hand() {
    let (project, cache) = prepare_copy("by-hand");
    let files = [
        (
            "snapshots/snap1.sql",
            "{% snapshot snap1 %}\n{{ config(target_schema='snapshots', \
             unique_key='customer_bk', strategy='check', check_cols='all') }}\nselect \
             customer_bk, dv_load_ts from {{ ref('hub_customer') }}\n{% endsnapshot %}\n",
        ),
        (
            "models/marts/m_set.sql",
            "{% set keys = ['hub_customer_hkey', 'customer_bk'] %}\nselect {{ keys | \
             join(', ') }} from {{ ref('hub_customer') }}\n",
        ),
        (
            "models/marts/m_list.sql",
            "select {{ cols_csv(['hub_customer_hkey', 'customer_bk']) }} from {{ \
             ref('hub_customer') }}\n",
        ),
        (
            "macros/cols_csv.sql",
            "{% macro cols_csv(cols) %}{{ cols | join(', ') }}{% endmacro %}\n",
        ),
    ];
    for (path, text) in files {
        std::fs::create_dir_all(project.join(path).parent().unwrap()).unwrap();
        std::fs::write(project.join(path), text).unwrap();
    }
    let ran = rename(
        &project,
        &cache,
        &["hub_customer.dv_load_ts", "loaded_at", "--dry-run"],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        one_line(&ran.stdout).contains(
            "snapshots/snap1.sql:3:21 snap1 is a snapshot and reads dv_load_ts here: dbt \
             S2 does not change the select of a snapshot. The snapshot has an error at \
             this place until it is changed."
        ),
        "{}",
        ran.stdout
    );
    let ran = rename(&project, &cache, &[HUB_KEY[0], HUB_KEY[1], "--dry-run"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let report = one_line(&ran.stdout);
    for expected in [
        "models/marts/m_list.sql:1:8 {{ cols_csv(['hub_customer_hkey', 'customer_bk']) }} \
         writes hub_customer_hkey here, and the name is in its arguments, where dbt S2 \
         does not change it. The model has an error at this place until it is changed.",
        "models/marts/m_set.sql:2:8 {{ keys | join(', ') }} writes hub_customer_hkey \
         here, and the name stands in the {% set %} at models/marts/m_set.sql:1:17. The \
         model has an error at this place until it is changed.",
        "20 other places spell hub_customer_hkey",
    ] {
        assert!(report.contains(expected), "{expected}\n{}", ran.stdout);
    }
}

#[test]
fn the_place_to_change_by_hand_is_a_problem_the_editor_shows() {
    let (project, cache) = prepare_copy("shown");
    let ran = rename(&project, &cache, &HUB_KEY);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(["diagnose", "--project", project.to_str().unwrap()])
        .args(["--cache-dir", cache.to_str().unwrap()])
        .arg(project.join("models/marts/customers_with_orders.sql"))
        .env_remove("DBT_S2_PROJECT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let shown = String::from_utf8(output.stdout).unwrap();
    assert!(
        shown.contains(
            "models/marts/customers_with_orders.sql:3:5-3:35 warning unknown-column \
             `hub_customer` has no column `hub_customer_hkey`."
        ),
        "{shown}"
    );
}
