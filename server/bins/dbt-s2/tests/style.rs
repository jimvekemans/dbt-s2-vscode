//! `dbt-s2 style` on `fixtures/style_vault`, against the goldens in
//! `fixtures/edit/goldens/style-terminal.md`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture (the engine's loader adds a line to `.gitignore`) and a
/// cache directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-style-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(&fixtures().join("style_vault"), &root.join("project"));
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

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(arguments: &[&str], environment: &[(&str, &str)]) -> Ran {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(arguments)
        .env_remove("S2_HOST")
        .env_remove("S2_USER")
        .env_remove("S2_PASSWORD")
        .env_remove("DBT_S2_PROJECT")
        .env_remove("DBT_S2_FORMAT")
        .env_remove("DBT_S2_THREADS")
        .envs(environment.iter().copied())
        .output()
        .unwrap();
    Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// `dbt-s2 style --project <copy> --cache-dir <cache> --threads 2 <more>`, the copy
/// changed first by `prepare`.
fn run_style_on_copy(
    name: &str,
    prepare: impl FnOnce(&Path),
    more: &[&str],
) -> (Ran, PathBuf) {
    let (project, cache) = prepare_copy(name);
    prepare(&project);
    let mut arguments = vec![
        "style",
        "--project",
        project.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
    ];
    if !more.contains(&"--threads") {
        arguments.extend(["--threads", "2"]);
    }
    arguments.extend(more);
    (run(&arguments, &[]), project)
}

fn run_style(name: &str, more: &[&str]) -> Ran {
    run_style_on_copy(name, |_| {}, more).0
}

/// The fenced blocks of one section, in order.
fn golden_blocks(name: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/style-terminal.md"))
            .unwrap();
    let section = text.split(&format!("\n## {name}\n")).nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```")
        .skip(1)
        .step_by(2)
        .map(|block| {
            let (_, body) = block.split_once('\n').unwrap();
            body.trim_end().to_string()
        })
        .collect()
}

fn golden(name: &str) -> String {
    golden_blocks(name).remove(0)
}

/// The two times of the `Time:` line are put as `<ms>`.
fn hide_times(text: &str) -> String {
    let mut lines: Vec<String> = text.trim_end().lines().map(str::to_string).collect();
    let time = lines
        .iter_mut()
        .find(|line| line.starts_with("Time: "))
        .expect("a Time line");
    *time = "Time: <ms> ms (<ms> ms to read the project)".to_string();
    lines.join("\n")
}

/// Every `ms` and `load_ms` of the JSON is 0.
fn hide_times_in(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, field) in fields.iter_mut() {
                match name.as_str() {
                    "ms" | "load_ms" => *field = Value::from(0),
                    _ => hide_times_in(field),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(hide_times_in),
        _ => {}
    }
}

#[test]
fn style_text_matches_the_golden() {
    let ran = run_style("text", &[]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(hide_times(&ran.stdout), golden("text"));
}

#[test]
fn style_json_matches_the_golden() {
    let ran = run_style("json", &["--format", "json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let mut output: Value = serde_json::from_str(&ran.stdout).unwrap();
    hide_times_in(&mut output);
    let expected: Value = serde_json::from_str(&golden("json")).unwrap();
    assert_eq!(output, expected, "{}", ran.stdout);
}

#[test]
fn style_check_exits_1_when_a_model_would_change_and_0_when_none_would() {
    let would_change = run_style("check-changes", &["--check"]);
    assert_eq!(would_change.code, 1, "{}", would_change.stderr);
    let (nothing, _) = run_style_on_copy(
        "check-nothing",
        |project| {
            let followed = fixtures().join("edit/style/followed.sql");
            std::fs::copy(followed, project.join("models/marts/followed.sql")).unwrap();
        },
        &["--check", "followed"],
    );
    assert_eq!(nothing.code, 0, "{}", nothing.stderr);
    assert!(
        hide_times(&nothing.stdout).starts_with(
            "Rules: built in, dbt_s2.yml\n\n1 model: 1 nothing to change."
        ),
        "{}",
        nothing.stdout
    );
    let without = run_style("check-without", &[]);
    assert_eq!(without.code, 0, "{}", without.stderr);
}

#[test]
fn style_reads_only_the_models_it_is_given() {
    let ran = run_style("named", &["order_checks"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(ran.stdout.starts_with(
        "Rules: built in, dbt_s2.yml\n\nmodels/marts/order_checks.sql  6 changes by 3 rules"
    ));
    assert!(
        ran.stdout.contains("\n1 model: 1 changed.\n"),
        "{}",
        ran.stdout
    );
    assert!(!ran.stdout.contains("customer_orders"), "{}", ran.stdout);
}

#[test]
fn a_model_that_is_not_in_the_project_is_an_error_that_names_it() {
    let ran = run_style("unknown", &["no_such_model"]);
    assert_eq!(ran.code, 1);
    assert!(
        ran.stderr
            .contains("model \"no_such_model\" is not in the project (or is disabled)"),
        "{}",
        ran.stderr
    );
    assert_eq!(ran.stdout, "");
}

/// Every file of the folder with its text, but `.gitignore`, which the engine's loader
/// adds a line to.
fn read_files(folder: &Path) -> BTreeMap<PathBuf, String> {
    let mut files = BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.file_name().is_some_and(|name| name != ".gitignore") {
                files.insert(path.clone(), std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    files
}

#[test]
fn style_writes_nothing() {
    let (project, _) = prepare_copy("writes-nothing-before");
    let before = read_files(&project);
    let (ran, after_project) = run_style_on_copy("writes-nothing", |_| {}, &[]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let after: BTreeMap<String, String> = read_files(&after_project)
        .into_iter()
        .map(|(path, text)| {
            let relative = path.strip_prefix(&after_project).unwrap();
            (relative.display().to_string(), text)
        })
        .collect();
    let before: BTreeMap<String, String> = before
        .into_iter()
        .map(|(path, text)| {
            let relative = path.strip_prefix(&project).unwrap();
            (relative.display().to_string(), text)
        })
        .collect();
    assert_eq!(after, before);
}

#[test]
fn style_prints_no_value_from_the_environment() {
    let (project, cache) = prepare_copy("environment");
    let secret = "sentinel-host-that-must-not-be-printed";
    let arguments = [
        "style",
        "--project",
        project.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
        "--threads",
        "2",
        "--verbose",
    ];
    let ran = run(
        &arguments,
        &[
            ("S2_HOST", secret),
            ("S2_USER", "sentinel-user-that-must-not-be-printed"),
            ("S2_PASSWORD", "sentinel-password-that-must-not-be-printed"),
        ],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    for printed in [&ran.stdout, &ran.stderr] {
        assert!(!printed.contains("sentinel-"), "{printed}");
    }
    assert!(ran.stdout.contains("6 models"), "{}", ran.stdout);
}

#[test]
fn the_models_read_on_one_thread_or_four_are_the_same() {
    let one = run_style("threads-1", &["--threads", "1", "--format", "json"]);
    let four = run_style("threads-4", &["--threads", "4", "--format", "json"]);
    let (mut one, mut four): (Value, Value) = (
        serde_json::from_str(&one.stdout).unwrap(),
        serde_json::from_str(&four.stdout).unwrap(),
    );
    hide_times_in(&mut one);
    hide_times_in(&mut four);
    assert_eq!(one, four);
}

#[test]
fn a_problem_in_dbt_s2_yml_is_printed_first_and_the_run_goes_on() {
    let (ran, _) = run_style_on_copy(
        "bad-file",
        |project| {
            let file = project.join("dbt_s2.yml");
            let text = std::fs::read_to_string(&file).unwrap();
            let text = text.replacen("style:\n", "style:\n  final_cte_name: x\n", 1);
            std::fs::write(&file, text).unwrap();
        },
        &[],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let first: Vec<&str> = ran.stdout.lines().take(8).collect();
    assert_eq!(
        first.join("\n"),
        golden("text with a problem in dbt_s2.yml")
    );
    assert!(
        ran.stdout
            .contains("6 models: 5 changed, 1 nothing to change."),
        "{}",
        ran.stdout
    );
}

#[test]
fn a_model_that_does_not_compile_is_listed_with_its_reason_and_the_run_goes_on() {
    let (ran, _) = run_style_on_copy(
        "broken",
        |project| {
            std::fs::write(
                project.join("models/marts/broken.sql"),
                "select nvl(o.nothing_like_it, 0) x from {{ ref(\"stg_orders\") }} o\n",
            )
            .unwrap();
        },
        &[],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let first: Vec<&str> = ran.stdout.lines().skip(2).take(2).collect();
    assert_eq!(
        first.join("\n"),
        golden("text with a model that does not compile")
    );
    assert!(
        ran.stdout
            .contains("7 models: 5 changed, 1 nothing to change, 1 do not compile."),
        "{}",
        ran.stdout
    );
}

#[test]
fn a_file_that_does_not_load_is_a_problem_of_the_project_and_the_exit_code_is_1() {
    let (ran, _) = run_style_on_copy(
        "lost",
        |project| {
            std::fs::write(
                project.join("models/marts/lost.sql"),
                "select * from {{ ref(\"no_such_model\") }}\n",
            )
            .unwrap();
        },
        &["--format", "json"],
    );
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(output["load_problems"][0]["file"], "models/marts/lost.sql");
    assert_eq!(output["totals"]["load_problems"], 1);
    let lost = output["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["path"] == "models/marts/lost.sql")
        .expect("the model is listed");
    assert_eq!(lost["outcome"], "does_not_compile");
    assert_eq!(output["totals"]["models"]["changed"], 5);
}

#[test]
fn style_out_writes_the_text_refactor_file_leaves_for_each_model_that_changes_and_nothing_else()
 {
    let (project, cache) = prepare_copy("out");
    let before = read_files(&project);
    let out = project.parent().unwrap().join("refactored/nested");
    let arguments = [
        "style",
        "--project",
        project.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
        "--threads",
        "2",
        "--out",
        out.to_str().unwrap(),
    ];
    let ran = run(&arguments, &[]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let written: BTreeMap<String, String> = read_files(&out)
        .into_iter()
        .map(|(path, text)| {
            let relative = path.strip_prefix(&out).unwrap();
            (relative.display().to_string(), text)
        })
        .collect();
    let names: Vec<&str> = written.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "models/marts/customer_orders.sql",
            "models/marts/order_blocks.sql",
            "models/marts/order_checks.sql",
            "models/staging/stg_customers.sql",
            "models/staging/stg_orders.sql"
        ]
    );
    let golden = std::fs::read_to_string(
        fixtures().join("edit/style/customer_orders.after.sql"),
    )
    .unwrap();
    assert_eq!(written["models/marts/customer_orders.sql"], golden);
    assert_eq!(read_files(&project), before, "the project is not written");
}

#[test]
fn a_model_that_cannot_be_written_under_out_is_reported_and_the_others_are_written() {
    let (project, cache) = prepare_copy("out-fails");
    let out = project.parent().unwrap().join("refactored");
    // A file where the folder of the three marts models belongs: they cannot be written.
    std::fs::create_dir_all(out.join("models")).unwrap();
    std::fs::write(out.join("models/marts"), "in the way").unwrap();
    let ran = run(
        &[
            "style",
            "--project",
            project.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "--threads",
            "2",
            "--format",
            "json",
            "--out",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout)
        .unwrap_or_else(|error| panic!("stdout is no JSON ({error}): {}", ran.stdout));
    let failed: Vec<&str> = output["write_failures"]
        .as_array()
        .expect("the failures are listed")
        .iter()
        .map(|failure| failure["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        failed,
        [
            "models/marts/customer_orders.sql",
            "models/marts/order_blocks.sql",
            "models/marts/order_checks.sql"
        ]
    );
    assert!(
        output["write_failures"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("cannot make"),
        "{}",
        output["write_failures"][0]
    );
    for line in failed {
        assert!(ran.stderr.contains(line), "{}", ran.stderr);
    }
    // The staging models were written, whole, and nothing else is left in the folder.
    let kept: Vec<String> = read_files(&out)
        .into_keys()
        .map(|path| path.strip_prefix(&out).unwrap().display().to_string())
        .collect();
    assert_eq!(
        kept,
        [
            "models/marts",
            "models/staging/stg_customers.sql",
            "models/staging/stg_orders.sql"
        ]
    );
}

#[test]
fn style_out_refuses_a_folder_inside_the_project() {
    let (project, cache) = prepare_copy("out-inside");
    let inside = project.join("target/refactored");
    let ran = run(
        &[
            "style",
            "--project",
            project.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "--out",
            inside.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(ran.code, 2, "{}", ran.stderr);
    assert!(
        ran.stderr.contains(
            "--out names a folder inside the project; the refactored models would be read \
             as models of the project. Give a folder outside it."
        ),
        "{}",
        ran.stderr
    );
    assert!(!inside.exists());
}

/// What `case-over-if` made of the one model `name` of `edit/style/<name>.sql`, run
/// through the binary on a copy of the vault in its cte style or in its macro style.
fn run_case_over_if_of(name: &str, macro_style: bool) -> Vec<(String, Value)> {
    let (ran, _) = run_style_on_copy(
        name,
        |project| {
            let model = fixtures().join(format!("edit/style/{name}.sql"));
            std::fs::copy(model, project.join(format!("models/marts/{name}.sql")))
                .unwrap();
            if macro_style {
                let style = fixtures().join("edit/style/dbt_s2_macro.yml");
                std::fs::copy(style, project.join("dbt_s2.yml")).unwrap();
            }
        },
        &["--format", "json", name],
    );
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let models = output["models"].as_array().unwrap();
    assert_eq!(models.len(), 1, "{}", ran.stdout);
    models[0]["left"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|place| place["rule"] == "case-over-if")
        .map(|place| (place["rule"].to_string(), place["reason"].clone()))
        .collect()
}

#[test]
fn a_star_cte_that_reads_a_star_cte_gets_an_answer_and_not_a_crash() {
    let named = run_case_over_if_of("star_named_probe", false);
    assert_eq!(named.len(), 1, "{named:?}");
    assert_eq!(run_case_over_if_of("star_plain_probe", false), named);
    assert_eq!(run_case_over_if_of("star_call_probe", true), named);
}

#[test]
fn a_model_of_one_expression_of_five_thousand_parts_ends_with_a_result_within_a_minute()
{
    let many_ors = (0..5000)
        .map(|at| format!("o.status = 's{at}'"))
        .collect::<Vec<_>>()
        .join(" or ");
    let many_plusses = vec!["o.order_id"; 5000].join(" + ");
    let models = [
        (
            "five_thousand_ors",
            format!(
                "select o.order_id\nfrom {{{{ ref('stg_orders') }}}} as o\nwhere {many_ors}\n"
            ),
        ),
        (
            "five_thousand_plusses",
            format!(
                "select {many_plusses} as total\nfrom {{{{ ref('stg_orders') }}}} as o\n"
            ),
        ),
    ];
    for (name, text) in models {
        let started = std::time::Instant::now();
        let (ran, _) = run_style_on_copy(
            name,
            |project| {
                std::fs::write(project.join(format!("models/marts/{name}.sql")), &text)
                    .unwrap();
            },
            &["--format", "json", name],
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "{name}: {:?}",
            started.elapsed()
        );
        assert!(
            ran.code == 0 || ran.code == 1,
            "{name}: {}{}",
            ran.stdout,
            ran.stderr
        );
        let output: Value = serde_json::from_str(&ran.stdout).unwrap();
        let models = output["models"].as_array().unwrap();
        assert_eq!(models.len(), 1, "{name}: {}", ran.stdout);
        assert!(models[0]["outcome"].is_string(), "{name}: {}", ran.stdout);
    }
}

// ---- --out through `..` and links ---------------------------------------------------------

/// `--out <out>` on a copy of the vault; `out` is made from the folder that holds the
/// project and a folder `outside` beside it.
fn run_with_out(name: &str, out: impl Fn(&Path) -> PathBuf) -> (Ran, PathBuf) {
    let (project, cache) = prepare_copy(name);
    let root = project.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    let out = out(&root);
    let ran = run(
        &[
            "style",
            "--project",
            project.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "--threads",
            "2",
            "--out",
            out.to_str().unwrap(),
        ],
        &[],
    );
    (ran, project)
}

/// The run was refused with exit 2, and no folder was made at `made`.
fn assert_refused(ran: &Ran, made: &[PathBuf]) {
    assert_eq!(ran.code, 2, "{}{}", ran.stdout, ran.stderr);
    assert!(
        ran.stderr
            .contains("--out names a folder inside the project"),
        "{}",
        ran.stderr
    );
    for path in made {
        assert!(!path.exists(), "{} was made", path.display());
    }
}

#[test]
fn out_through_dot_dot_after_a_missing_folder_is_refused_and_nothing_is_made() {
    let name = "out-dot-dot";
    let before = {
        let (project, _) = prepare_copy(name);
        read_files(&project)
    };
    let (ran, project) =
        run_with_out(name, |root| root.join("outside/missing/../../project/out3"));
    let root = project.parent().unwrap();
    assert_refused(&ran, &[root.join("outside/missing"), project.join("out3")]);
    assert_eq!(
        read_files(&project),
        before,
        "no file of the project changed"
    );
    // The project itself, written so.
    let (ran, project) =
        run_with_out(name, |root| root.join("outside/missing/../../project"));
    assert_refused(&ran, &[project.parent().unwrap().join("outside/missing")]);
    assert_eq!(
        read_files(&project),
        before,
        "the models were not written over"
    );
}

#[test]
fn out_through_a_link_into_the_project_is_refused() {
    let name = "out-link";
    let before = {
        let (project, _) = prepare_copy(name);
        read_files(&project)
    };
    let (ran, project) = run_with_out(name, |root| {
        std::os::unix::fs::symlink(root.join("project"), root.join("outside/link"))
            .unwrap();
        root.join("outside/link/out4")
    });
    assert_refused(&ran, &[project.join("out4")]);
    assert_eq!(read_files(&project), before);
    let (ran, project) = run_with_out(name, |root| {
        std::os::unix::fs::symlink(root.join("project"), root.join("outside/link"))
            .unwrap();
        root.join("outside/link/../project/models")
    });
    assert_refused(&ran, &[]);
    assert_eq!(read_files(&project), before, "no model was written over");
}

#[test]
fn out_naming_the_project_itself_another_way_is_refused() {
    let name = "out-itself";
    let before = {
        let (project, _) = prepare_copy(name);
        read_files(&project)
    };
    for way in [
        "project/.",
        "project/../project",
        "outside/../project/",
        "project//",
    ] {
        let (ran, project) = run_with_out(name, |root| root.join(way));
        assert_refused(&ran, &[]);
        assert_eq!(
            read_files(&project),
            before,
            "{way}: no model was written over"
        );
    }
    let (ran, project) = run_with_out(name, |root| {
        std::os::unix::fs::symlink(root.join("project"), root.join("outside/itself"))
            .unwrap();
        root.join("outside/itself")
    });
    assert_refused(&ran, &[]);
    assert_eq!(read_files(&project), before);
}

#[test]
fn out_outside_the_project_is_made_and_written() {
    let (ran, project) = run_with_out("out-outside", |root| root.join("outside/a/b"));
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let root = project.parent().unwrap();
    assert!(
        root.join("outside/a/b/models/marts/customer_orders.sql")
            .is_file()
    );
    // Through `..` the folder is the one the path leads to, and no part that is taken
    // back is made.
    let (ran, project) = run_with_out("out-outside-dot-dot", |root| {
        root.join("outside/gone/../kept")
    });
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let root = project.parent().unwrap();
    assert!(
        root.join("outside/kept/models/staging/stg_orders.sql")
            .is_file()
    );
    assert!(!root.join("outside/gone").exists());
    // Through a link that leads outside.
    let (ran, project) = run_with_out("out-outside-link", |root| {
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("outside/link"))
            .unwrap();
        root.join("outside/link/written")
    });
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let root = project.parent().unwrap();
    assert!(
        root.join("elsewhere/written/models/marts/order_checks.sql")
            .is_file()
    );
}

#[test]
fn the_terminal_output_says_which_text_its_lines_belong_to() {
    let note =
        "Lines are those of each model after its changes: the text --out writes.";
    let ran = run_style("lines-note", &[]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(
        ran.stdout.trim_end().lines().last(),
        Some(note),
        "{}",
        ran.stdout
    );
    assert_eq!(ran.stdout.matches(note).count(), 1);
    let none = run_style("lines-no-note", &["stg_orders"]);
    assert_eq!(none.code, 0, "{}", none.stderr);
    assert!(!none.stdout.contains("Lines are those"), "{}", none.stdout);
    let json = run_style("lines-json", &["--format", "json"]);
    assert!(!json.stdout.contains("Lines are those"), "{}", json.stdout);
    let help = run(&["style", "--help"], &[]);
    let help = help.stdout.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        help.contains(
            "is a line of the model after its changes (the text --out writes)"
        ),
        "{help}"
    );
    assert!(help.contains("also through `..` or a link"), "{help}");
    assert!(
        help.contains("what --out asks for. The rules are the editor's"),
        "{help}"
    );
}

// ---- a cast to a date and what is kept of the warehouse -----------------------------------

const DATED: &str =
    "select cast(o.ordered_at as date) as d\nfrom {{ ref('stg_orders') }} as o\n";

fn style_dated(name: &str, level: Option<&str>, more: &[&str]) -> Value {
    let (project, cache) = prepare_copy(name);
    std::fs::write(project.join("models/marts/dated.sql"), DATED).unwrap();
    if let Some(level) = level {
        let kept = cache.join("warehouse/dbt_s2_dev@127.0.0.1-3306-analytics.json");
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        let text = format!(
            "{{\"version\": 1, \"host\": \"127.0.0.1\", \"port\": \"3306\", \"user\": \
             \"dbt_s2_dev\", \"database\": \"analytics\", \"read_at\": 1796634720, \
             \"conversion_level\": \"{level}\", \"relations\": []}}"
        );
        std::fs::write(kept, text).unwrap();
    }
    let mut arguments = vec![
        "style",
        "--project",
        project.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
        "--threads",
        "2",
        "--format",
        "json",
    ];
    arguments.extend(more);
    arguments.push("dated");
    let environment = [
        ("S2_HOST", "127.0.0.1"),
        ("S2_USER", "dbt_s2_dev"),
        ("S2_PASSWORD", "not-used"),
    ];
    let ran = run(&arguments, &environment);
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    output["models"][0].clone()
}

#[test]
fn style_leaves_a_cast_to_a_date_without_kept_warehouse_facts_and_says_go_live_once() {
    let model = style_dated("dated-unknown", None, &[]);
    assert_eq!(model["changed"].get("cast-operator"), None, "{model}");
    let decide = model["decide"].as_array().unwrap();
    assert_eq!(decide.len(), 1, "{model}");
    assert_eq!(decide[0]["rule"], "cast-function");
    assert_eq!(
        decide[0]["what"],
        "whether `cast(… as date)` and `… :> date` are the same thing depends on how the warehouse converts a value that is no date, and dbt S2 has not read that from the warehouse yet: go live once"
    );
}

#[test]
fn style_uses_the_conversion_level_kept_for_the_connection() {
    let model = style_dated("dated-kept", Some("8.0"), &[]);
    assert_eq!(model["changed"]["cast-operator"], 1, "{model}");
    assert_eq!(model["decide"], serde_json::json!([]));
    let older = style_dated("dated-kept-65", Some("6.5"), &[]);
    assert_eq!(older["changed"].get("cast-operator"), None, "{older}");
    assert_eq!(
        older["decide"][0]["what"],
        "at this warehouse's conversion level (6.5) `cast(… as date)` gives NULL for a value that is no date, and `… :> date` gives the zero date"
    );
    // Not read: the other value of --warehouse-columns.
    let ignored = style_dated(
        "dated-ignored",
        Some("8.0"),
        &["--warehouse-columns", "ignore"],
    );
    assert_eq!(ignored["changed"].get("cast-operator"), None, "{ignored}");
    assert!(
        ignored["decide"][0]["what"]
            .as_str()
            .unwrap()
            .ends_with("go live once"),
        "{ignored}"
    );
}

// ---- imports through a macro that writes `with (materialize = off)` -----------------------

#[test]
fn style_converts_imports_through_a_macro_that_writes_materialize_off() {
    let (project, cache) = prepare_copy("materialize-off");
    let styles = fixtures().join("edit/style");
    std::fs::copy(
        styles.join("import_inputs_materialize_off.sql"),
        project.join("macros/import_inputs.sql"),
    )
    .unwrap();
    std::fs::copy(styles.join("dbt_s2_macro.yml"), project.join("dbt_s2.yml")).unwrap();
    let hand = "with o as (\n    select * from {{ ref('stg_orders') }}\n)\n\nselect o.order_id from o\n";
    let models = [
        (
            "read",
            "select * from {{ ref(\"stg_orders\") }}\n".to_string(),
        ),
        ("hand_plain", hand.to_string()),
        (
            "hand_off",
            hand.replace("select *", "select with (materialize = off) *"),
        ),
    ];
    for (name, text) in &models {
        let path = project.join(format!("models/marts/materialize_{name}.sql"));
        std::fs::write(path, text).unwrap();
    }
    let out = project.parent().unwrap().join("refactored");
    let ran = run(
        &[
            "style",
            "--project",
            project.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "--threads",
            "2",
            "--format",
            "json",
            "--out",
            out.to_str().unwrap(),
            "materialize_read",
            "materialize_hand_plain",
            "materialize_hand_off",
        ],
        &[],
    );
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let reported = output["models"].as_array().unwrap();
    assert_eq!(reported.len(), 3, "{}", ran.stdout);
    for model in reported {
        assert_eq!(model["changed"]["imports-first"], 1, "{model}");
        let left: Vec<&Value> = model["left"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|place| place["rule"] == "imports-first")
            .collect();
        assert!(left.is_empty(), "{model}");
    }
    for (name, _) in &models {
        let written = std::fs::read_to_string(
            out.join(format!("models/marts/materialize_{name}.sql")),
        )
        .unwrap();
        assert!(
            written.contains("{\"input\": \"stg_orders\"}"),
            "{name}: {written}"
        );
        assert!(!written.contains("ref("), "{name}: {written}");
    }
}
