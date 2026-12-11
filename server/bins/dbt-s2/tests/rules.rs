//! The rules of a project on the command line: `dbt-s2 rules`, and `lint` and `style`
//! reading `dbt_s2.yml` and `.vscode/settings.json`, against the goldens in
//! `fixtures/edit/goldens/rules.md`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of a fixture project, and a cache folder beside it.
fn prepare_copy(vault: &str, name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-rules-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(&fixtures().join(vault), &root.join("project"));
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

fn run(arguments: &[&str]) -> Ran {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(arguments)
        .env_remove("S2_HOST")
        .env_remove("S2_USER")
        .env_remove("S2_PASSWORD")
        .env_remove("DBT_S2_PROJECT")
        .env_remove("DBT_S2_FORMAT")
        .output()
        .unwrap();
    Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// `dbt-s2 <command> --project <project> --cache-dir <cache> <more>`.
fn run_in(command: &str, project: &Path, cache: &Path, more: &[&str]) -> Ran {
    let mut arguments = vec![command, "--project", project.to_str().unwrap()];
    if command != "rules" {
        arguments.extend(["--cache-dir", cache.to_str().unwrap()]);
    }
    arguments.extend(more);
    run(&arguments)
}

/// A fenced block of a section of `rules.md`; a `## ` line inside a fence belongs to it.
fn golden(section: &str, index: usize) -> String {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/rules.md")).unwrap();
    let heading = format!("## {section}");
    let mut blocks: Vec<String> = Vec::new();
    let mut in_section = false;
    let mut block: Option<String> = None;
    for line in text.lines() {
        match (&mut block, line.starts_with("```")) {
            (Some(lines), false) => {
                lines.push_str(line);
                lines.push('\n');
            }
            (Some(_), true) => blocks.extend(block.take()),
            (None, true) if in_section => block = Some(String::new()),
            (None, _) if line.starts_with("## ") => in_section = line == heading,
            (None, _) => {}
        }
    }
    blocks.remove(index).trim_end().to_string()
}

/// `style_vault` with the project file and the workspace's settings of shop.
fn prepare_shop(name: &str) -> (PathBuf, PathBuf) {
    let (project, cache) = prepare_copy("style_vault", name);
    let shop = fixtures().join("edit/rules");
    std::fs::copy(shop.join("shop_dbt_s2.yml"), project.join("dbt_s2.yml")).unwrap();
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    std::fs::copy(
        shop.join("shop_workspace_settings.json"),
        project.join(".vscode/settings.json"),
    )
    .unwrap();
    (project, cache)
}

fn first_lines(text: &str, count: usize) -> String {
    text.lines().take(count).collect::<Vec<_>>().join("\n")
}

#[test]
fn rules_lists_every_rule_with_its_state_and_place() {
    let (project, cache) = prepare_shop("rules-text");
    let ran = run_in("rules", &project, &cache, &[]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout.trim_end(), golden("dbt-s2 rules", 0));
}

#[test]
fn rules_in_json_match_the_golden() {
    let (project, cache) = prepare_shop("rules-json");
    let ran = run_in("rules", &project, &cache, &["--format", "json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let expected: Value =
        serde_json::from_str(&golden("dbt-s2 rules json", 0)).unwrap();
    assert_eq!(output, expected, "{}", ran.stdout);
}

#[test]
fn rules_without_a_file_or_settings_says_that_everything_is_built_in() {
    let (project, cache) = prepare_copy("lint_vault", "rules-built-in");
    let ran = run_in("rules", &project, &cache, &["--settings", "none"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stdout.starts_with("Rules: built in\n\n"),
        "{}",
        ran.stdout
    );
    assert!(!ran.stdout.contains("Problems"), "{}", ran.stdout);
    let not_equal = golden("dbt-s2 rules", 0)
        .lines()
        .find(|line| line.starts_with("  not-equal"))
        .unwrap()
        .to_string();
    assert!(ran.stdout.contains(&not_equal), "{}", ran.stdout);
}

#[test]
fn lint_reads_the_project_file() {
    let (project, cache) = prepare_copy("lint_vault", "lint-reads-the-file");
    let before = run_in("lint", &project, &cache, &["--settings", "none"]);
    assert!(
        before.stdout.contains("  warning  chunk-join\n"),
        "{}",
        before.stdout
    );
    assert!(
        before.stdout.contains("  hint  shard-key\n"),
        "{}",
        before.stdout
    );
    std::fs::write(
        project.join("dbt_s2.yml"),
        "rules:\n  chunk-join: off\n  shard-key: false\n",
    )
    .unwrap();
    let after = run_in("lint", &project, &cache, &["--settings", "none"]);
    assert_eq!(first_lines(&after.stdout, 1), "Rules: built in, dbt_s2.yml");
    assert!(!after.stdout.contains("  chunk-join\n"), "{}", after.stdout);
    assert!(!after.stdout.contains("  shard-key\n"), "{}", after.stdout);
    assert!(
        after.stdout.contains("  error  chunk-no-key\n"),
        "{}",
        after.stdout
    );
}

#[test]
fn lint_prints_the_problems_of_the_project_file_and_goes_on() {
    let (project, cache) = prepare_copy("lint_vault", "lint-problems");
    std::fs::write(
        project.join("dbt_s2.yml"),
        "rules:\n  chunk-join: off\n  chunk-jion: off\n",
    )
    .unwrap();
    let ran = run_in("lint", &project, &cache, &["--settings", "none"]);
    assert_eq!(
        first_lines(&ran.stdout, 5),
        "Rules: built in, dbt_s2.yml\n\n\
         dbt_s2.yml:3:3  warning  style-file\n    \
         no rule is named `chunk-jion`. Did you mean `chunk-join`?\n"
    );
    assert!(!ran.stdout.contains("  chunk-join\n"), "{}", ran.stdout);
}

#[test]
fn lint_and_style_say_which_places_they_read() {
    let first = golden("the first lines of lint and style", 0);
    let last = golden("the first lines of lint and style", 1);
    let (lint, cache) = prepare_copy("lint_vault", "places-lint");
    let ran = run_in("lint", &lint, &cache, &["--settings", "none"]);
    assert_eq!(first_lines(&ran.stdout, 1), first);
    let json = run_in(
        "lint",
        &lint,
        &cache,
        &["--settings", "none", "--format", "json"],
    );
    let output: Value = serde_json::from_str(&json.stdout).unwrap();
    assert_eq!(output["rules_from"], serde_json::json!(["built in"]));

    let (style, cache) = prepare_copy("style_vault", "places-style");
    std::fs::create_dir_all(style.join(".vscode")).unwrap();
    std::fs::write(style.join(".vscode/settings.json"), "{}\n").unwrap();
    let ran = run_in("style", &style, &cache, &["--threads", "2"]);
    assert_eq!(
        first_lines(&ran.stdout, 1),
        "Rules: built in, dbt_s2.yml, .vscode/settings.json"
    );
    let json = run_in(
        "style",
        &style,
        &cache,
        &["--threads", "2", "--format", "json"],
    );
    let output: Value = serde_json::from_str(&json.stdout).unwrap();
    assert_eq!(
        output["rules_from"],
        serde_json::json!(["built in", "dbt_s2.yml", ".vscode/settings.json"])
    );

    let (shop, cache) = prepare_shop("places-shop");
    let skipped = run_in("lint", &shop, &cache, &["--skip", "select-star"]);
    assert_eq!(first_lines(&skipped.stdout, 1), last);
}

#[test]
fn the_command_line_is_the_last_place_and_only_names_what_it_checks() {
    let (project, cache) = prepare_copy("lint_vault", "command-line-place");
    std::fs::write(project.join("dbt_s2.yml"), "rules:\n  chunk-join: off\n").unwrap();
    let only = run_in(
        "lint",
        &project,
        &cache,
        &[
            "--settings",
            "none",
            "--only",
            "chunk-join",
            "--only",
            "key-column",
        ],
    );
    assert_eq!(
        first_lines(&only.stdout, 1),
        "Rules: built in, dbt_s2.yml, the command line"
    );
    assert!(
        only.stdout.contains("  warning  chunk-join\n"),
        "{}",
        only.stdout
    );
    assert!(
        only.stdout.contains("  error  key-column\n"),
        "{}",
        only.stdout
    );
    assert!(!only.stdout.contains("chunk-no-key"), "{}", only.stdout);
    let both = run_in(
        "lint",
        &project,
        &cache,
        &[
            "--settings",
            "none",
            "--only",
            "chunk-join",
            "--skip",
            "chunk-join",
        ],
    );
    assert!(!both.stdout.contains("  chunk-join\n"), "{}", both.stdout);
}

#[test]
fn the_workspace_settings_win_over_the_project_file_on_the_command_line() {
    let (project, cache) = prepare_copy("lint_vault", "settings-win");
    std::fs::write(project.join("dbt_s2.yml"), "rules:\n  chunk-join: off\n").unwrap();
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    std::fs::write(
        project.join(".vscode/settings.json"),
        "{\n  // the team wants it back\n  \"dbtS2.rules\": { \"chunk-join\": \"on\", \"shard-key\": \"off\", },\n}\n",
    )
    .unwrap();
    let ran = run_in("lint", &project, &cache, &["--format", "json"]);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let rules: Vec<&str> = output["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["rule"].as_str().unwrap())
        .collect();
    assert!(rules.contains(&"chunk-join"), "{rules:?}");
    assert!(!rules.contains(&"shard-key"), "{rules:?}");
    assert_eq!(
        output["rules_from"],
        serde_json::json!(["built in", "dbt_s2.yml", ".vscode/settings.json"])
    );
}

#[test]
fn only_the_six_settings_are_taken_from_the_settings_file() {
    let (project, cache) = prepare_copy("lint_vault", "six-settings");
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    std::fs::write(
        project.join(".vscode/settings.json"),
        "{\"dbtS2.profilesDir\": \"/no/such/folder\", \"dbtS2.target\": \"nowhere\",\n \
         \"dbtS2.server.path\": \"/bin/false\", \"dbtS2.rules\": {\"shard-key\": \"off\"}}\n",
    )
    .unwrap();
    let ran = run_in("lint", &project, &cache, &["--format", "json"]);
    assert_eq!(ran.code, 1, "{}", ran.stderr);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    assert!(output["summary"]["findings"].as_u64().unwrap() > 0);
    let rules: Vec<&str> = output["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["rule"].as_str().unwrap())
        .collect();
    assert!(!rules.contains(&"shard-key"), "{rules:?}");
}

#[test]
fn a_settings_file_that_cannot_be_read_stops_the_command_with_file_and_line() {
    let (project, cache) = prepare_copy("lint_vault", "bad-settings");
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    let file = project.join(".vscode/settings.json");
    std::fs::write(
        &file,
        "{\n  \"dbtS2.rules\": {\n    \"join-type\" \"off\"\n  }\n}\n",
    )
    .unwrap();
    for command in ["lint", "style", "rules"] {
        let ran = run_in(command, &project, &cache, &[]);
        assert_eq!(ran.code, 1, "{command}: {}", ran.stderr);
        assert_eq!(ran.stdout, "", "{command} prints nothing");
        assert!(
            ran.stderr.contains(&format!(
                "{}, line 3",
                file.canonicalize().unwrap().display()
            )),
            "{command}: {}",
            ran.stderr
        );
    }
    let skipped = run_in("rules", &project, &cache, &["--settings", "none"]);
    assert_eq!(skipped.code, 0, "{}", skipped.stderr);
    let other = run_in(
        "rules",
        &project,
        &cache,
        &["--settings", project.join("missing.json").to_str().unwrap()],
    );
    assert_eq!(other.code, 1, "{}", other.stderr);
    assert!(other.stderr.contains("missing.json"), "{}", other.stderr);
}

#[test]
fn a_settings_file_names_its_problems_and_the_run_goes_on() {
    let (project, cache) = prepare_copy("lint_vault", "settings-problems");
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    std::fs::write(
        project.join(".vscode/settings.json"),
        "{\"dbtS2.rules\": {\"select-star\": \"fix\", \"shard-key\": \"off\"}}\n",
    )
    .unwrap();
    let ran = run_in("lint", &project, &cache, &[]);
    assert_eq!(
        first_lines(&ran.stdout, 5),
        "Rules: built in, .vscode/settings.json\n\n\
         .vscode/settings.json  warning  settings-file\n    \
         `select-star` has no fix to decide: write `on` or `off`.\n"
    );
    assert!(
        !ran.stdout.contains("  hint  shard-key\n"),
        "{}",
        ran.stdout
    );
}

#[test]
fn a_settings_file_above_the_project_is_found_and_named_by_where_it_is() {
    let (project, cache) = prepare_copy("lint_vault", "settings-above");
    let repository = project.parent().unwrap().join("repository");
    let nested = repository.join("dbt/project");
    std::fs::create_dir_all(&nested).unwrap();
    copy_directory(&project, &nested);
    std::fs::create_dir_all(repository.join(".git")).unwrap();
    std::fs::create_dir_all(repository.join(".vscode")).unwrap();
    std::fs::write(
        repository.join(".vscode/settings.json"),
        "{\"dbtS2.rules\": {\"shard-key\": \"off\"}}\n",
    )
    .unwrap();
    let ran = run_in("rules", &nested, &cache, &[]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(
        first_lines(&ran.stdout, 1),
        "Rules: built in, ../../.vscode/settings.json"
    );
}

#[test]
fn diagnose_leaves_out_the_checks_the_project_turns_off() {
    let (project, cache) = prepare_copy("lint_vault", "diagnose-rules");
    let file = "models/marts/orders_per_country.sql";
    let with = run_in("diagnose", &project, &cache, &["--settings", "none", file]);
    assert!(
        with.stdout.contains(" warning chunk-limit "),
        "{}",
        with.stdout
    );
    assert!(
        with.stdout.contains(" warning chunk-window "),
        "{}",
        with.stdout
    );
    std::fs::write(project.join("dbt_s2.yml"), "rules:\n  chunk-limit: off\n").unwrap();
    let without = run_in("diagnose", &project, &cache, &["--settings", "none", file]);
    assert!(
        !without.stdout.contains(" chunk-limit "),
        "{}",
        without.stdout
    );
    assert!(
        without.stdout.contains(" warning chunk-window "),
        "{}",
        without.stdout
    );
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    std::fs::write(
        project.join(".vscode/settings.json"),
        "{\"dbtS2.rules\": {\"chunk-limit\": \"on\", \"chunk-window\": \"off\"}}\n",
    )
    .unwrap();
    let settings = run_in("diagnose", &project, &cache, &[file]);
    assert!(
        settings.stdout.contains(" warning chunk-limit "),
        "{}",
        settings.stdout
    );
    assert!(
        !settings.stdout.contains(" chunk-window "),
        "{}",
        settings.stdout
    );
}

/// The place as texts name it: `built in`, `dbt_s2.yml, line 3`, `the workspace's settings`.
fn name_place(named_by: &Value) -> String {
    match (
        named_by["place"].as_str().unwrap(),
        named_by["line"].as_u64(),
    ) {
        ("built_in", _) => "built in".to_string(),
        ("project_file", Some(line)) => format!("dbt_s2.yml, line {line}"),
        ("workspace_settings", _) => "the workspace's settings".to_string(),
        (place, _) => panic!("a place the command line cannot read: {place}"),
    }
}

#[test]
fn the_editor_and_the_command_line_name_the_same_state_and_place_for_every_rule() {
    // *Show Rules* of the editor for shop, as the golden has it, and `dbt-s2 rules` on the same
    // project file and workspace settings: the user's settings (the command line reads none)
    // are less specific than the file here, so they change no state and no place.
    let shown = golden("show rules", 0);
    let in_the_editor: Vec<(String, String, String)> = shown
        .lines()
        .filter(|line| {
            line.starts_with("| ")
                && !line.starts_with("| Rule ")
                && !line.starts_with("| Value ")
        })
        .filter_map(|line| {
            let cells: Vec<&str> =
                line.trim_matches('|').split(" | ").map(str::trim).collect();
            (cells.len() == 4).then(|| {
                (
                    cells[0].to_string(),
                    cells[1].to_string(),
                    cells[2].to_string(),
                )
            })
        })
        .collect();
    assert_eq!(in_the_editor.len(), 34, "{shown}");
    let (project, cache) = prepare_shop("agree");
    let ran = run_in("rules", &project, &cache, &["--format", "json"]);
    let output: Value = serde_json::from_str(&ran.stdout).unwrap();
    let on_the_command_line: Vec<(String, String, String)> = output["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| {
            (
                rule["rule"].as_str().unwrap().to_string(),
                rule["state"].as_str().unwrap().to_string(),
                name_place(&rule["named_by"]),
            )
        })
        .collect();
    let mut in_the_editor = in_the_editor;
    in_the_editor.sort();
    let mut on_the_command_line = on_the_command_line;
    on_the_command_line.sort();
    assert_eq!(in_the_editor, on_the_command_line);
}
