//! Against `fixtures/edit/goldens/running.md` and the real target folders beside the
//! project `fixtures/edit/running/shop`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, FixedOffset};

use crate::*;

fn running() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/edit/running")
}

fn shop() -> PathBuf {
    running().join("shop")
}

/// The fenced blocks of one section of `running.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(running().join("../goldens/running.md")).unwrap();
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
        .collect()
}

fn golden(section: &str, index: usize) -> String {
    golden_blocks(section).remove(index)
}

fn time(text: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(text).unwrap()
}

/// Ends at 14:02 local, started before every fixture was written.
fn finished(exit_code: i32) -> RunEnd {
    RunEnd {
        started: time("2026-12-06T11:00:00Z"),
        ended: time("2026-12-06T14:02:00+01:00"),
        exit_code,
    }
}

/// Finds the name as a word in the saved template, as the server finds it through the
/// compiled SQL.
struct TemplateLocator;

impl NameLocator for TemplateLocator {
    fn locate_name(&self, model_file: &str, name: &str) -> Option<Place> {
        let text = std::fs::read_to_string(shop().join(model_file)).ok()?;
        for (line, content) in text.lines().enumerate() {
            if let Some(found) = content.find(name) {
                let start = content[..found].encode_utf16().count() as u32;
                let end = start + name.encode_utf16().count() as u32;
                return Some(Place {
                    start: Point {
                        line: line as u32,
                        character: start,
                    },
                    end: Point {
                        line: line as u32,
                        character: end,
                    },
                });
            }
        }
        None
    }
}

struct NoLocator;

impl NameLocator for NoLocator {
    fn locate_name(&self, _model_file: &str, _name: &str) -> Option<Place> {
        None
    }
}

fn read_case(case: &str, end: &RunEnd, verb: &str) -> DbtRun {
    read_run(
        &running().join(case),
        &shop(),
        end,
        Some(verb),
        &TemplateLocator,
    )
}

fn lens_of(run: &DbtRun, model: &str, since: Since) -> String {
    let outcome = run
        .models
        .iter()
        .find(|outcome| outcome.name == model)
        .unwrap_or_else(|| panic!("no outcome for {model}: {:?}", run.models));
    write_lens(outcome, &run.ended, since)
}

/// `file place severity code: message`, one per problem.
fn describe_problems(run: &DbtRun) -> Vec<String> {
    run.problems
        .iter()
        .map(|problem| {
            format!(
                "{} {} {:?} {}: {}",
                problem.file,
                write_place(&problem.place),
                problem.severity,
                problem.code.as_str(),
                problem.message
            )
        })
        .collect()
}

fn settings() -> ProjectSettings {
    ProjectSettings {
        target: Some("run".to_string()),
        profiles_dir: Some("profiles".to_string()),
        vars: Some("{run_date: 2024-01-01}".to_string()),
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn every_command_line_is_the_golden() {
    let golden_lines = golden("commands", 0);
    let lines: Vec<&str> = golden_lines.lines().collect();
    assert_eq!(lines.len(), DbtCommand::ALL.len());
    for (command, line) in DbtCommand::ALL.into_iter().zip(lines) {
        let (title, shown) = line.split_once("  ").unwrap();
        assert_eq!(command.title(), title);
        let arguments = compose_arguments(
            command,
            Some("stg_orders"),
            &ProjectSettings::default(),
            &[],
        )
        .unwrap();
        assert_eq!(show_command_line("dbt", &arguments), shown.trim());
    }
    let arguments =
        compose_arguments(DbtCommand::BuildModel, Some("stg_orders"), &settings(), &[])
            .unwrap();
    assert_eq!(
        show_command_line("dbt", &arguments),
        golden("the command line", 0)
    );
    assert_eq!(
        write_build_project_question("live_shop", Some("default")),
        golden("the command line", 2)
    );
}

#[test]
fn build_args_come_last_and_win() {
    let build_args =
        strings(&["--defer", "--state", "prod-artifacts", "--target", "dev"]);
    let arguments = compose_arguments(
        DbtCommand::BuildModel,
        Some("stg_orders"),
        &settings(),
        &build_args,
    )
    .unwrap();
    assert_eq!(
        show_command_line("dbt", &arguments),
        golden("the command line", 1)
    );
    let short = compose_arguments(
        DbtCommand::RunModel,
        Some("stg_orders"),
        &settings(),
        &strings(&["-t", "dev", "--vars={a: 1}"]),
    )
    .unwrap();
    assert_eq!(
        short,
        strings(&[
            "run",
            "--select",
            "stg_orders",
            "--profiles-dir",
            "profiles",
            "-t",
            "dev",
            "--vars={a: 1}"
        ])
    );
    let selecting = compose_arguments(
        DbtCommand::TestModel,
        Some("stg_orders"),
        &ProjectSettings::default(),
        &strings(&["--select", "a", "b", "--fail-fast", "-s=c"]),
    )
    .unwrap();
    assert_eq!(
        selecting,
        strings(&["test", "--select", "stg_orders", "--fail-fast"])
    );
}

#[test]
fn an_argument_with_a_space_is_quoted_when_shown() {
    assert_eq!(
        quote_shown("{run_date: 2024-01-01}"),
        "'{run_date: 2024-01-01}'"
    );
    assert_eq!(quote_shown("+stg_orders+"), "+stg_orders+");
    assert_eq!(quote_shown("a@b,c=d:e"), "a@b,c=d:e");
    assert_eq!(quote_shown("it's"), r"'it'\''s'");
    assert_eq!(quote_shown(""), "''");
    let arguments = compose_arguments(
        DbtCommand::BuildWithUpstream,
        Some("stg_*"),
        &ProjectSettings::default(),
        &[],
    )
    .unwrap();
    assert_eq!(arguments, strings(&["build", "--select", "+stg_[*]"]));
    assert_eq!(
        show_command_line("dbt", &arguments),
        "dbt build --select '+stg_[*]'"
    );
    assert_eq!(
        show_profiles_dir(Path::new("/p/shop"), Path::new("/p/shop/profiles")),
        "profiles"
    );
    assert_eq!(
        show_profiles_dir(Path::new("/p/shop"), Path::new("/p/shop")),
        "."
    );
    assert_eq!(
        show_profiles_dir(Path::new("/p/shop"), Path::new("/home/me/.dbt")),
        "/home/me/.dbt"
    );
}

#[test]
fn each_case_gives_the_golden_lenses() {
    let built = read_case("built", &finished(0), "run");
    assert_eq!(built.stop, RunStop::Finished);
    assert_eq!(
        lens_of(&built, "stg_orders", Since::Unchanged),
        golden("on the model", 0)
    );
    let again = RunEnd {
        ended: time("2026-12-06T14:03:00+01:00"),
        ..finished(0)
    };
    let built_again = read_case("built_again", &again, "run");
    assert_eq!(
        lens_of(&built_again, "stg_orders", Since::Unchanged),
        "built in under 0.1 s · 14:03"
    );
    let refused = read_case("refused", &finished(1), "run");
    let lenses = ["broken_orders", "after_broken"]
        .map(|model| lens_of(&refused, model, Since::Unchanged))
        .join("\n");
    assert_eq!(lenses, golden("on the model", 1));
    let test_failed = read_case("build_test_failed", &finished(1), "build");
    let lenses = ["stg_orders", "broken_orders", "after_broken"]
        .map(|model| lens_of(&test_failed, model, Since::Unchanged))
        .join("\n");
    assert_eq!(lenses, golden("on the model", 2));
    let warned = read_case("test_warned", &finished(1), "test");
    assert_eq!(
        lens_of(&warned, "stg_orders", Since::Unchanged),
        golden("on the model", 3)
    );
    let render_error = read_case("render_error", &finished(1), "build");
    assert_eq!(
        lens_of(&render_error, "jinja_broken", Since::Unchanged),
        "failed · 14:02"
    );
    assert_eq!(
        lens_of(&render_error, "stg_orders", Since::Unchanged),
        "built in under 0.1 s, 1 of 2 tests failed · 14:02"
    );
    assert_eq!(
        lens_of(&built, "stg_orders", Since::Changed),
        golden("on the model", 4)
    );
}

#[test]
fn the_other_states_and_times_read_as_the_golden_says() {
    let outcome = |state: ModelState, tests: TestCounts| ModelOutcome {
        unique_id: "model.live_shop.m".to_string(),
        name: "m".to_string(),
        file: None,
        state,
        tests,
    };
    let ended = time("2026-12-06T14:02:00+01:00");
    let lens =
        |state, tests| write_lens(&outcome(state, tests), &ended, Since::Unchanged);
    let none = TestCounts::default();
    assert_eq!(
        lens(ModelState::Failed { seconds: 2.08 }, none),
        "failed after 2.1 s · 14:02"
    );
    assert_eq!(
        lens(ModelState::Failed { seconds: 0.05 }, none),
        "failed · 14:02"
    );
    assert_eq!(
        lens(ModelState::BuiltWithWarning, none),
        "built with a warning · 14:02"
    );
    assert_eq!(
        lens(ModelState::Reused, none),
        "not rebuilt: nothing changed · 14:02"
    );
    let passed = TestCounts {
        passed: 3,
        ..TestCounts::default()
    };
    assert_eq!(lens(ModelState::Tested, passed), "3 tests passed · 14:02");
    assert_eq!(
        lens(ModelState::Built { seconds: 12.44 }, none),
        "built in 12.4 s · 14:02"
    );
    assert_eq!(write_duration(64.2), "1 min 4 s");
    assert_eq!(write_duration(0.099), "under 0.1 s");
    assert_eq!(write_duration(59.97), "1 min 0 s");
}

#[test]
fn a_run_without_results_stopped_before_any_model() {
    let expected = golden("when a run ends", 1);
    let empty =
        std::env::temp_dir().join(format!("s2-dbt-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).unwrap();
    let no_file = read_run(&empty, &shop(), &finished(1), Some("build"), &NoLocator);
    std::fs::remove_dir_all(&empty).unwrap();
    let older = RunEnd {
        started: time("2026-12-06T13:00:00Z"),
        ended: time("2026-12-06T14:02:00+01:00"),
        exit_code: 1,
    };
    let older_file = read_case("built", &older, "run");
    let yaml = read_case("stopped_at_yaml", &finished(1), "build");
    for run in [no_file, older_file, yaml] {
        assert_eq!(run.stop, RunStop::BeforeAnyModel);
        assert!(run.models.is_empty() && run.problems.is_empty());
        let message = write_end_message(&run).unwrap();
        assert_eq!(message.text, expected);
        assert!(!message.show_runs);
        assert_eq!(write_run_summary(&run), "stopped before any model ran");
    }
}

#[test]
fn exit_130_is_a_cancel() {
    let ended = time("2026-12-06T14:03:00+01:00");
    let end = RunEnd {
        started: ended - chrono::Duration::milliseconds(4100),
        ended,
        exit_code: 130,
    };
    let run = read_case("cancelled", &end, "build");
    assert_eq!(
        run.stop,
        RunStop::Cancelled {
            after: Duration::from_millis(4100)
        }
    );
    assert_eq!(
        write_end_message(&run).unwrap().text,
        golden("when a run ends", 2)
    );
    assert_eq!(write_run_summary(&run), "stopped after 4.1 s");
}

#[test]
fn a_failed_test_is_placed_on_its_yaml_line() {
    let run = read_case("test_warned", &finished(1), "test");
    let golden = golden("problems", 2);
    let messages: Vec<&str> = golden.lines().collect();
    assert_eq!(
        describe_problems(&run),
        vec![
            format!(
                "models/staging/stg_orders.yml 16:13-16:19 Error test-failed: {}",
                messages[0]
            ),
            format!(
                "models/staging/stg_orders.yml 9:13-9:28 Warning test-failed: {}",
                messages[1]
            ),
        ]
    );
    assert!(
        run.problems
            .iter()
            .all(|problem| problem.model == "model.live_shop.stg_orders")
    );
}

#[test]
fn an_engine_error_is_reduced_to_its_sentence() {
    let run = read_case("refused", &finished(1), "run");
    assert_eq!(
        describe_problems(&run),
        vec![format!(
            "models/marts/broken_orders.sql 1:18-1:32 Error build-failed: {}",
            golden("problems", 0)
        )]
    );
    let unplaced = read_run(
        &running().join("refused"),
        &shop(),
        &finished(1),
        Some("run"),
        &NoLocator,
    );
    assert_eq!(write_place(&unplaced.problems[0].place), "1:1-1:1");
}

#[test]
fn dbt_names_the_place_of_a_render_error() {
    let run = read_case("render_error", &finished(1), "build");
    let problems = describe_problems(&run);
    assert_eq!(
        problems[0],
        format!(
            "models/marts/jinja_broken.sql 1:8-1:8 Error build-failed: {}",
            golden("problems", 1)
        )
    );
    assert_eq!(problems.len(), 2, "{problems:?}");
}

#[test]
fn a_skip_names_what_failed_before_it() {
    let state_of = |run: &DbtRun, model: &str| {
        run.models
            .iter()
            .find(|outcome| outcome.name == model)
            .map(|outcome| outcome.state.clone())
            .unwrap()
    };
    let refused = read_case("refused", &finished(1), "run");
    assert_eq!(
        state_of(&refused, "after_broken"),
        ModelState::Skipped(SkipCause::ModelFailed("broken_orders".to_string()))
    );
    let test_failed = read_case("build_test_failed", &finished(1), "build");
    for model in ["broken_orders", "after_broken"] {
        assert_eq!(
            state_of(&test_failed, model),
            ModelState::Skipped(SkipCause::TestFailed("stg_orders".to_string()))
        );
    }
}

#[test]
fn the_end_message_is_the_golden() {
    let refused = read_case("refused", &finished(1), "run");
    let message = write_end_message(&refused).unwrap();
    assert_eq!(message.text, golden("when a run ends", 0));
    assert!(message.show_runs);
    let test_failed = read_case("build_test_failed", &finished(1), "build");
    assert_eq!(
        write_end_message(&test_failed).unwrap().text,
        "dbt build: 1 test failed, 2 models skipped. See Problems."
    );
    let warned = read_case("test_warned", &finished(1), "test");
    assert_eq!(
        write_end_message(&warned).unwrap().text,
        "dbt test: 1 test failed, 1 warned. See Problems."
    );
    let built = read_case("built", &finished(0), "run");
    assert_eq!(write_end_message(&built), None);
    let not_found = read_case("built", &finished(127), "run");
    assert_eq!(not_found.stop, RunStop::NotFound);
    assert_eq!(
        write_end_message(&not_found).unwrap().text,
        golden("when a run ends", 3)
    );
}

#[test]
fn show_runs_rows_are_the_golden() {
    let entry = |command, model: &str, run: &DbtRun| RunEntry {
        command,
        model: Some(model.to_string()),
        selection: None,
        command_line: String::new(),
        summary: write_run_summary(run),
        ended: run.ended,
    };
    let at = |clock: &str| RunEnd {
        ended: time(&format!("2026-12-06T{clock}:00+01:00")),
        ..finished(1)
    };
    let refused = read_case("refused", &at("14:05"), "run");
    let warned = read_case("test_warned", &at("14:04"), "test");
    let cancelled_end = RunEnd {
        started: time("2026-12-06T14:02:55.9+01:00"),
        exit_code: 130,
        ..at("14:03")
    };
    let cancelled = read_case("cancelled", &cancelled_end, "build");
    let built = read_case(
        "built",
        &RunEnd {
            exit_code: 0,
            ..at("14:02")
        },
        "run",
    );
    let mut runs = Vec::new();
    runs = keep_run(runs, entry(DbtCommand::RunModel, "stg_orders", &built));
    runs = keep_run(
        runs,
        entry(DbtCommand::BuildModel, "slow_table", &cancelled),
    );
    runs = keep_run(runs, entry(DbtCommand::TestModel, "stg_orders", &warned));
    runs = keep_run(
        runs,
        entry(DbtCommand::BuildWithDownstream, "broken_orders", &refused),
    );
    assert_eq!(write_runs_rows(&runs).trim_end(), golden("Show Runs", 0));
}

#[test]
fn the_list_keeps_the_last_twenty_runs_and_survives_a_rewrite() {
    let entry = |minute: u32| RunEntry {
        command: DbtCommand::BuildProject,
        model: None,
        selection: None,
        command_line: "dbt build".to_string(),
        summary: "built".to_string(),
        ended: time(&format!("2026-12-06T14:{minute:02}:00+01:00")),
    };
    let runs = (0..25).fold(Vec::new(), |runs, minute| keep_run(runs, entry(minute)));
    assert_eq!(runs.len(), KEPT_RUNS);
    assert_eq!(runs[0].description(), "built · 14:24");
    assert_eq!(runs[0].label(), "Build Project");
    let folder =
        std::env::temp_dir().join(format!("s2-dbt-runs-{}", std::process::id()));
    let path = folder.join("dbt-runs.json");
    write_runs(&path, &runs).unwrap();
    assert_eq!(read_runs(&path), runs);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(read_runs(&path), Vec::new());
}

#[test]
fn a_run_that_selected_nothing_is_no_failure() {
    let end = |exit_code| RunEnd {
        ended: time("2026-12-06T22:00:00Z"),
        ..finished(exit_code)
    };
    let tested = read_case("nothing_to_test", &end(0), "test");
    let built = read_case("nothing_selected", &end(0), "build");
    for run in [&tested, &built] {
        assert_eq!(run.stop, RunStop::NothingToDo);
        assert!(run.models.is_empty() && run.problems.is_empty());
        assert_eq!(write_run_summary(run), "nothing to do");
    }
    let message = write_end_message(&tested).unwrap();
    assert_eq!(
        message.text,
        "dbt test: nothing to do. This model has no tests."
    );
    assert_eq!(message.severity, EndSeverity::Warning);
    assert!(!message.show_runs);
    assert_eq!(
        write_end_message(&built).unwrap().text,
        "dbt build: nothing to do. No model was selected."
    );
    let failed = read_case("nothing_selected", &end(1), "build");
    assert_eq!(failed.stop, RunStop::BeforeAnyModel);
}

/// A run folder under the temp folder, removed when dropped.
struct RunFolder(PathBuf);

impl RunFolder {
    fn write(
        name: &str,
        manifest: &serde_json::Value,
        results: &[serde_json::Value],
    ) -> Self {
        let args = serde_json::json!({"command": "build"});
        RunFolder::write_as(name, manifest, results, "2026-12-06T12:00:00Z", &args)
    }

    /// With the time the results file says it was written, and its `args`.
    fn write_as(
        name: &str,
        manifest: &serde_json::Value,
        results: &[serde_json::Value],
        generated_at: &str,
        args: &serde_json::Value,
    ) -> Self {
        let folder =
            std::env::temp_dir().join(format!("s2-dbt-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let results = serde_json::json!({
            "metadata": {"generated_at": generated_at},
            "results": results,
            "args": args,
        });
        std::fs::write(folder.join("run_results.json"), results.to_string()).unwrap();
        std::fs::write(folder.join("manifest.json"), manifest.to_string()).unwrap();
        RunFolder(folder)
    }
}

impl Drop for RunFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn model_node(id: &str, parents: &[String]) -> serde_json::Value {
    serde_json::json!({
        "name": id.rsplit('.').next().unwrap(),
        "original_file_path": format!("models/{id}.sql"),
        "depends_on": {"nodes": parents},
    })
}

fn result_of(id: &str, status: &str) -> serde_json::Value {
    serde_json::json!({"status": status, "unique_id": id, "execution_time": 0.5, "message": "x"})
}

#[test]
fn a_failed_build_of_a_large_project_is_read_at_once() {
    const LAYERS: usize = 60;
    const WIDTH: usize = 100;
    let id = |layer: usize, column: usize| format!("model.p.m_{layer}_{column}");
    let mut nodes = serde_json::Map::new();
    let mut results = Vec::new();
    for layer in 0..LAYERS {
        for column in 0..WIDTH {
            let parents: Vec<String> = match layer {
                0 => Vec::new(),
                _ => (0..3)
                    .map(|step| id(layer - 1, (column + step) % WIDTH))
                    .collect(),
            };
            nodes.insert(id(layer, column), model_node(&id(layer, column), &parents));
            let status = if layer == 0 { "error" } else { "skipped" };
            results.push(result_of(&id(layer, column), status));
        }
    }
    let folder =
        RunFolder::write("large", &serde_json::json!({"nodes": nodes}), &results);
    let started = std::time::Instant::now();
    let run = read_run(
        &folder.0,
        &folder.0,
        &finished(1),
        Some("build"),
        &NoLocator,
    );
    let took = started.elapsed();
    assert!(took < Duration::from_millis(500), "read in {took:?}");
    assert_eq!(run.models.len(), LAYERS * WIDTH);
    let deep = run
        .models
        .iter()
        .find(|outcome| outcome.unique_id == id(LAYERS - 1, 7))
        .unwrap();
    assert_eq!(
        deep.state,
        ModelState::Skipped(SkipCause::ModelFailed("m_0_7".to_string()))
    );
}

#[test]
fn a_skip_names_the_nearest_failure_in_any_graph() {
    const COUNT: usize = 300;
    let mut seed = 7_u64;
    let mut draw = move |bound: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % bound
    };
    let id = |index: usize| format!("model.p.m_{index}");
    let mut nodes = serde_json::Map::new();
    let mut results = Vec::new();
    let mut parents_of: Vec<Vec<usize>> = Vec::new();
    let mut failed_of: Vec<bool> = Vec::new();
    let mut tested_of: Vec<bool> = Vec::new();
    for index in 0..COUNT {
        let parents: Vec<usize> = match index {
            0 => Vec::new(),
            _ => (0..draw(4)).map(|_| draw(index)).collect(),
        };
        let status = match draw(10) {
            0 => "error",
            1..=3 => "success",
            _ => "skipped",
        };
        let ids: Vec<String> = parents.iter().map(|parent| id(*parent)).collect();
        nodes.insert(id(index), model_node(&id(index), &ids));
        results.push(result_of(&id(index), status));
        let tested = index % 13 == 5;
        if tested {
            let test = format!("test.p.t_{index}");
            let mut node = model_node(&test, &[id(index)]);
            node["attached_node"] = id(index).into();
            nodes.insert(test.clone(), node);
            results.push(result_of(&test, "fail"));
        }
        parents_of.push(parents);
        failed_of.push(status == "error");
        tested_of.push(tested);
    }
    let folder =
        RunFolder::write("graph", &serde_json::json!({"nodes": nodes}), &results);
    let run = read_run(
        &folder.0,
        &folder.0,
        &finished(1),
        Some("build"),
        &NoLocator,
    );
    let search = |start: usize| {
        let mut queue: std::collections::VecDeque<usize> =
            parents_of[start].iter().copied().collect();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(parent) = queue.pop_front() {
            if !seen.insert(parent) {
                continue;
            }
            let name = format!("m_{parent}");
            if failed_of[parent] {
                return SkipCause::ModelFailed(name);
            }
            if tested_of[parent] {
                return SkipCause::TestFailed(name);
            }
            queue.extend(parents_of[parent].iter().copied());
        }
        SkipCause::Unknown
    };
    let mut seen_causes = [0_usize; 3];
    for outcome in &run.models {
        let ModelState::Skipped(found) = &outcome.state else {
            continue;
        };
        let index: usize = outcome.name[2..].parse().unwrap();
        assert_eq!(found, &search(index), "{}", outcome.name);
        seen_causes[match found {
            SkipCause::ModelFailed(_) => 0,
            SkipCause::TestFailed(_) => 1,
            SkipCause::Unknown => 2,
        }] += 1;
    }
    assert!(
        seen_causes.iter().all(|count| *count >= 3),
        "{seen_causes:?}"
    );
}

#[test]
fn a_short_flag_with_its_value_attached_is_that_flag() {
    let attached = compose_arguments(
        DbtCommand::RunModel,
        Some("m"),
        &settings(),
        &strings(&["-tdev"]),
    )
    .unwrap();
    assert_eq!(
        attached,
        strings(&[
            "run",
            "--select",
            "m",
            "--profiles-dir",
            "profiles",
            "--vars",
            "{run_date: 2024-01-01}",
            "-tdev"
        ])
    );
    let selecting = compose_arguments(
        DbtCommand::TestModel,
        Some("m"),
        &ProjectSettings::default(),
        &strings(&["-sa", "-mb", "--selector", "daily", "--fail-fast"]),
    )
    .unwrap();
    assert_eq!(
        selecting,
        strings(&["test", "--select", "m", "--fail-fast"])
    );
    let equals = compose_arguments(
        DbtCommand::TestModel,
        Some("m"),
        &ProjectSettings::default(),
        &strings(&["--selector=daily", "--fail-fast"]),
    )
    .unwrap();
    assert_eq!(equals, strings(&["test", "--select", "m", "--fail-fast"]));
}

#[test]
fn a_model_named_like_a_flag_is_refused() {
    for name in ["-x", "--vars"] {
        for command in DbtCommand::ALL
            .into_iter()
            .filter(|command| *command != DbtCommand::BuildProject)
        {
            let refused =
                compose_arguments(command, Some(name), &settings(), &[]).unwrap_err();
            assert_eq!(
                refused,
                format!(
                    "dbt S2 cannot run dbt on a model named {name}: dbt would read the name as a flag."
                )
            );
        }
    }
    let plain = compose_arguments(DbtCommand::RunModel, Some("x-y"), &settings(), &[]);
    assert!(plain.is_ok());
}

const MODEL_COMMANDS: [DbtCommand; 6] = [
    DbtCommand::BuildModel,
    DbtCommand::BuildWithUpstream,
    DbtCommand::BuildWithDownstream,
    DbtCommand::BuildWithBoth,
    DbtCommand::RunModel,
    DbtCommand::TestModel,
];

fn selected_by(command: DbtCommand, model: &str) -> String {
    let arguments =
        compose_arguments(command, Some(model), &ProjectSettings::default(), &[])
            .unwrap();
    assert_eq!(arguments[1], "--select");
    arguments[2].clone()
}

#[test]
fn a_name_dbt_reads_as_a_selection_is_selected_as_the_golden_spells_it() {
    let golden_lines = golden("a name dbt reads as a selection", 0);
    assert_eq!(golden_lines.lines().count(), 8);
    for line in golden_lines.lines() {
        let (model, spelled) = line.split_once("  ->  ").unwrap();
        let (model, spelled) = (model.trim(), spelled.trim());
        for (command, before, after) in [
            (DbtCommand::BuildModel, "", ""),
            (DbtCommand::RunModel, "", ""),
            (DbtCommand::TestModel, "", ""),
            (DbtCommand::BuildWithUpstream, "+", ""),
            (DbtCommand::BuildWithDownstream, "", "+"),
            (DbtCommand::BuildWithBoth, "+", "+"),
        ] {
            assert_eq!(
                selected_by(command, model),
                format!("{before}{spelled}{after}"),
                "{} of {model}",
                command.title()
            );
        }
    }
}

#[test]
fn a_name_no_selector_names_alone_is_refused_with_the_golden_sentence() {
    let space = golden("a name dbt reads as a selection", 1);
    let comma = golden("a name dbt reads as a selection", 2);
    let plus = golden("a name dbt reads as a selection", 3);
    for (golden_name, sentence, others) in [
        ("my model", space, &["a b", " x", "x "][..]),
        ("a,b", comma, &["a,", ",a", "a,b,c"][..]),
        (
            "+stg_orders",
            plus,
            &["stg_orders+", "a+b", "2+a", "a+2"][..],
        ),
    ] {
        for name in std::iter::once(golden_name).chain(others.iter().copied()) {
            for command in MODEL_COMMANDS {
                let refused = compose_arguments(command, Some(name), &settings(), &[])
                    .unwrap_err();
                assert_eq!(
                    refused,
                    sentence.replace(golden_name, name),
                    "{} of {name:?}",
                    command.title()
                );
            }
        }
    }
    for name in ["a@b", "a:", "a-b", "a_b.c", "a]b", "a!b", "über"] {
        for command in MODEL_COMMANDS {
            assert!(
                compose_arguments(command, Some(name), &settings(), &[]).is_ok(),
                "{name}"
            );
        }
    }
    let project = compose_arguments(DbtCommand::BuildProject, None, &settings(), &[]);
    assert!(project.is_ok());
}

#[test]
fn a_failed_test_without_a_manifest_is_counted_and_placed_on_the_project_file() {
    let folder =
        std::env::temp_dir().join(format!("s2-dbt-nomanifest-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(
        running().join("build_test_failed/run_results.json"),
        folder.join("run_results.json"),
    )
    .unwrap();
    let run = read_run(&folder, &shop(), &finished(1), Some("build"), &NoLocator);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(
        describe_problems(&run),
        vec![
            "dbt_project.yml 1:1-1:1 Error test-failed: unique_stg_orders_customer_id failed: 50000 rows, configured to fail if != 0."
        ]
    );
    assert_eq!(
        write_end_message(&run).unwrap().text,
        "dbt build: 1 test failed, 2 models skipped. See Problems."
    );
}

#[test]
fn a_failed_unit_test_is_counted_and_placed_like_a_failed_test() {
    let manifest = serde_json::json!({
        "nodes": {
            "model.p.input": model_node("model.p.input", &[]),
            "model.p.stg": model_node("model.p.stg", &[]),
            "model.p.after": model_node("model.p.after", &["model.p.stg".to_string()]),
        },
        "unit_tests": {
            "unit_test.p.stg.totals_add_up": {
                "name": "totals_add_up",
                "original_file_path": "models/unit.yml",
                "tested_node_unique_id": "model.p.stg",
                "depends_on": {"nodes": ["model.p.input", "model.p.stg"]},
            },
            "unit_test.p.stg.not_what_dbt_writes": {"original_file_path": 3},
        },
    });
    let mut failed = result_of("unit_test.p.stg.totals_add_up", "fail");
    failed["message"] = "expected 1, got 2".into();
    let results = [
        failed,
        result_of("model.p.stg", "skipped"),
        result_of("model.p.after", "skipped"),
    ];
    let folder = RunFolder::write("unit", &manifest, &results);
    std::fs::create_dir_all(folder.0.join("models")).unwrap();
    std::fs::write(
        folder.0.join("models/unit.yml"),
        "unit_tests:\n  - name: totals_add_up\n    model: stg\n",
    )
    .unwrap();
    let run = read_run(
        &folder.0,
        &folder.0,
        &finished(1),
        Some("build"),
        &NoLocator,
    );
    assert_eq!(
        describe_problems(&run),
        vec![
            "models/unit.yml 2:11-2:24 Error test-failed: totals_add_up failed: Expected 1, got 2."
        ]
    );
    assert_eq!(
        write_end_message(&run).unwrap().text,
        "dbt build: 1 test failed, 2 models skipped. See Problems."
    );
    let stg = run.models.iter().find(|model| model.name == "stg").unwrap();
    assert_eq!(stg.tests.failed, 1);
    assert!(
        run.problems
            .iter()
            .all(|problem| problem.model == "model.p.stg")
    );
}

#[test]
fn a_results_file_of_another_time_or_another_command_is_not_this_runs() {
    let manifest =
        serde_json::json!({"nodes": {"model.p.a": model_node("model.p.a", &[])}});
    let ran = [result_of("model.p.a", "success")];
    // The run started at 11:00:00 and ended at 13:02:00.
    let read =
        |results: &[serde_json::Value], generated_at: &str, args: serde_json::Value| {
            let folder =
                RunFolder::write_as("another", &manifest, results, generated_at, &args);
            read_run(
                &folder.0,
                &folder.0,
                &finished(0),
                Some("build"),
                &NoLocator,
            )
        };
    let build = serde_json::json!({"which": "build", "command": "build"});
    let stops = |generated_at: &str, args: &serde_json::Value| {
        read(&ran, generated_at, args.clone()).stop
    };
    assert_eq!(stops("2026-12-06T12:00:00Z", &build), RunStop::Finished);
    assert_eq!(stops("2026-12-06T13:02:01Z", &build), RunStop::Finished);
    assert_eq!(
        stops("2026-12-06T10:59:59Z", &build),
        RunStop::BeforeAnyModel
    );
    assert_eq!(
        stops("2026-12-06T13:02:03Z", &build),
        RunStop::BeforeAnyModel
    );
    let test = serde_json::json!({"which": "test", "command": "test"});
    assert_eq!(
        stops("2026-12-06T12:00:00Z", &test),
        RunStop::BeforeAnyModel
    );
    let both = serde_json::json!({"which": "test", "command": "build"});
    assert_eq!(
        stops("2026-12-06T12:00:00Z", &both),
        RunStop::BeforeAnyModel
    );
    let only_command = serde_json::json!({"command": "build"});
    assert_eq!(
        stops("2026-12-06T12:00:00Z", &only_command),
        RunStop::Finished
    );
    let mismatch = read(&ran, "2026-12-06T12:00:00Z", test.clone());
    assert!(mismatch.models.is_empty() && mismatch.problems.is_empty());
    // Nothing selected is told only of a file that is this run's.
    let nothing = |generated_at: &str, args: &serde_json::Value| {
        read(&[], generated_at, args.clone()).stop
    };
    assert_eq!(
        nothing("2026-12-06T12:00:00Z", &build),
        RunStop::NothingToDo
    );
    assert_eq!(
        nothing("2026-12-06T12:00:00Z", &test),
        RunStop::BeforeAnyModel
    );
    assert_eq!(
        nothing("2026-12-06T14:00:00Z", &build),
        RunStop::BeforeAnyModel
    );
}

#[test]
fn an_older_list_with_full_command_lines_is_read_and_written_reduced() {
    let folder =
        std::env::temp_dir().join(format!("s2-dbt-old-runs-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(RUNS_FILE);
    let older = r#"[
      {"command": "buildWithUpstream", "model": "my model",
       "commandLine": "dbt build --select '+my model' --vars '{\"token\": \"s3cret\"}' --target prod",
       "summary": "built", "ended": "2026-12-06T13:02:00+00:00"},
      {"command": "buildProject",
       "commandLine": "dbt build --profiles-dir /home/me/secret",
       "summary": "built", "ended": "2026-12-06T13:01:00+00:00"}
    ]"#;
    std::fs::write(&path, older).unwrap();
    let runs = read_runs(&path);
    let lines: Vec<&str> = runs.iter().map(|run| run.command_line.as_str()).collect();
    assert_eq!(lines, ["dbt build --select '+my model'", "dbt build"]);
    write_runs(&path, &runs).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    for kept in ["s3cret", "--vars", "--target", "secret", "--profiles-dir"] {
        assert!(!written.contains(kept), "{kept} in {written}");
    }
}

#[test]
fn the_kept_line_of_each_command_is_the_golden_line_without_settings() {
    let golden_lines = golden("commands", 0);
    for (command, line) in DbtCommand::ALL.into_iter().zip(golden_lines.lines()) {
        let (_, shown) = line.split_once("  ").unwrap();
        let model = (command != DbtCommand::BuildProject).then_some("stg_orders");
        assert_eq!(write_kept_command_line(command, model), shown.trim());
    }
    assert_eq!(
        write_kept_command_line(DbtCommand::BuildWithUpstream, Some("stg_*")),
        "dbt build --select '+stg_[*]'"
    );
}

/// The command lines of a plan, as the user reads them.
fn plan_lines(
    scope: ModifiedScope,
    mode: StateMode,
    selection: &[&str],
    state: Option<&str>,
) -> Result<Vec<String>, String> {
    let selection = strings(selection);
    let steps =
        plan_modified_steps(scope, mode, ModifiedVerb::Build, &selection, state)?;
    Ok(steps
        .iter()
        .map(|step| {
            let arguments = step.compose(&ProjectSettings::default(), &[]);
            show_command_line("dbt", &arguments)
        })
        .collect())
}

#[test]
fn the_nine_plans_of_the_modified_nodes_are_the_table() {
    use ModifiedScope::{All, Chain, One};
    use StateMode::{Clone, Defer, None};
    let table = [
        (All, None, vec!["dbt build --select a b c"]),
        (
            All,
            Defer,
            vec!["dbt build --select a b c --defer --state P"],
        ),
        (
            All,
            Clone,
            vec![
                "dbt clone --select 1+a 1+b 1+c --exclude a b c --state P",
                "dbt build --select a b c",
            ],
        ),
        (One, None, vec!["dbt build --select a"]),
        (One, Defer, vec!["dbt build --select a --defer --state P"]),
        (
            One,
            Clone,
            vec![
                "dbt clone --select 1+a --exclude a --state P",
                "dbt build --select a",
            ],
        ),
        (
            Chain,
            None,
            vec!["dbt build --select state:modified+,+state:modified --state P"],
        ),
        (
            Chain,
            Defer,
            vec![
                "dbt build --select state:modified+,+state:modified --defer --state P",
            ],
        ),
        (
            Chain,
            Clone,
            vec![
                "dbt clone --select 1+a 1+k 1+b --exclude state:modified+,+state:modified --state P",
                "dbt build --select state:modified+,+state:modified --state P",
            ],
        ),
    ];
    for (scope, mode, expected) in table {
        let names: &[&str] = match scope {
            All => &["a", "b", "c"],
            One => &["a"],
            // The members of the chain: the modified nodes and what lies between them.
            Chain => &["a", "k", "b"],
        };
        let lines = plan_lines(scope, mode, names, Some("P")).unwrap();
        assert_eq!(lines, expected, "{scope:?} {mode:?}");
    }
}

#[test]
fn a_plan_names_its_command_per_verb_and_keeps_the_selection_without_state() {
    let names = strings(&["a", "b"]);
    let verbs = [
        (ModifiedVerb::Build, DbtCommand::ModifiedBuild, "build"),
        (ModifiedVerb::Run, DbtCommand::ModifiedRun, "run"),
        (ModifiedVerb::Test, DbtCommand::ModifiedTest, "test"),
        (ModifiedVerb::Seed, DbtCommand::ModifiedSeed, "seed"),
        (
            ModifiedVerb::Snapshot,
            DbtCommand::ModifiedSnapshot,
            "snapshot",
        ),
        (
            ModifiedVerb::Compile,
            DbtCommand::ModifiedCompile,
            "compile",
        ),
    ];
    for (verb, command, word) in verbs {
        let steps = plan_modified_steps(
            ModifiedScope::All,
            StateMode::Clone,
            verb,
            &names,
            Some("prod"),
        )
        .unwrap();
        assert_eq!(steps[0].command, DbtCommand::ModifiedClone);
        assert_eq!(steps[1].command, command);
        assert_eq!(steps[1].command.verb(), word);
        assert_eq!(steps[0].write_selection(), "1+a 1+b --exclude a b");
        assert_eq!(steps[1].write_selection(), "a b");
    }
    let kept = write_modified_command_line(DbtCommand::ModifiedClone, "+a --exclude a");
    assert_eq!(kept, "dbt clone --select +a --exclude a");
    assert!(!kept.contains("--state"));
}

#[test]
fn state_and_defer_of_the_users_arguments_win() {
    let names = strings(&["a"]);
    let plan = |mode, build_args: &[&str]| {
        let steps = plan_modified_steps(
            ModifiedScope::One,
            mode,
            ModifiedVerb::Run,
            &names,
            Some("P"),
        )
        .unwrap();
        let step = steps.last().unwrap();
        step.compose(&settings(), &strings(build_args))
    };
    let own = plan(StateMode::Defer, &["--state", "mine", "--defer"]);
    assert_eq!(
        own,
        strings(&[
            "run",
            "--select",
            "a",
            "--target",
            "run",
            "--profiles-dir",
            "profiles",
            "--vars",
            "{run_date: 2024-01-01}",
            "--state",
            "mine",
            "--defer"
        ])
    );
    let state_only = plan(StateMode::Defer, &["--state=mine"]);
    assert!(state_only.contains(&"--defer".to_string()));
    assert_eq!(
        state_only.iter().filter(|word| *word == "--state").count(),
        0
    );
    let no_defer = plan(StateMode::Defer, &["--no-defer"]);
    assert!(!no_defer.contains(&"--defer".to_string()));
    assert!(no_defer.windows(2).any(|pair| pair == ["--state", "P"]));
    let target = plan(StateMode::None, &["-t", "dev"]);
    assert_eq!(target.iter().filter(|word| *word == "--target").count(), 0);
}

#[test]
fn a_plan_that_reads_state_needs_its_folder_and_names_dbt_can_select() {
    let names = strings(&["a"]);
    let plan = |scope, mode, names: &[String], state| {
        plan_modified_steps(scope, mode, ModifiedVerb::Build, names, state)
    };
    for mode in [StateMode::Defer, StateMode::Clone] {
        assert!(plan(ModifiedScope::All, mode, &names, None).is_err());
        assert!(plan(ModifiedScope::All, mode, &names, Some("")).is_err());
    }
    assert!(plan(ModifiedScope::Chain, StateMode::None, &[], None).is_err());
    assert!(plan(ModifiedScope::All, StateMode::None, &names, None).is_ok());
    assert!(plan(ModifiedScope::All, StateMode::None, &[], None).is_err());
    let two = strings(&["a", "b"]);
    assert!(plan(ModifiedScope::One, StateMode::None, &two, None).is_err());
    let bad = strings(&["a", "b c"]);
    let refused = plan(ModifiedScope::All, StateMode::None, &bad, None).unwrap_err();
    assert!(refused.contains("b c"), "{refused}");
    let odd = strings(&["stg_*", "x.sql"]);
    let steps = plan(ModifiedScope::All, StateMode::Clone, &odd, Some("P")).unwrap();
    assert_eq!(
        steps[0].write_selection(),
        "'1+stg_[*]' 1+fqn:x.sql --exclude 'stg_[*]' fqn:x.sql"
    );
    assert!(
        compose_arguments(DbtCommand::ModifiedBuild, None, &settings(), &[]).is_err()
    );
}

#[test]
fn a_plan_that_names_more_nodes_than_a_command_line_takes_is_refused_and_offers_the_chain()
 {
    let names = |count: usize| -> Vec<String> {
        (0..count).map(|index| format!("model_{index}")).collect()
    };
    let plan = |scope, count: usize, state| {
        plan_modified_steps(
            scope,
            StateMode::None,
            ModifiedVerb::Build,
            &names(count),
            state,
        )
    };
    assert!(plan(ModifiedScope::All, MOST_NAMED_NODES, None).is_ok());
    let refused = plan(ModifiedScope::All, MOST_NAMED_NODES + 1, None).unwrap_err();
    assert!(
        refused.contains("501 modified nodes are too many"),
        "{refused}"
    );
    assert!(refused.contains("chain scope"), "{refused}");
    // Without a clone the chain names none, whatever the list holds.
    assert!(plan(ModifiedScope::Chain, MOST_NAMED_NODES + 1, Some("P")).is_ok());
    // A clone of the chain names its members, so the cap holds there.
    let clone = |count: usize| {
        plan_modified_steps(
            ModifiedScope::Chain,
            StateMode::Clone,
            ModifiedVerb::Build,
            &names(count),
            Some("P"),
        )
    };
    assert!(clone(MOST_NAMED_NODES).is_ok());
    let refused = clone(MOST_NAMED_NODES + 1).unwrap_err();
    assert!(refused.contains("501 nodes in the chain"), "{refused}");
    assert!(refused.contains("None or Defer"), "{refused}");
}

#[test]
fn a_clone_reads_the_direct_parents_and_the_chain_names_its_members() {
    let lines = |scope, names: &[&str]| {
        plan_lines(scope, StateMode::Clone, names, Some("P")).unwrap()
    };
    // No names for a chain: dbt's own selector, the parents of the modified nodes.
    assert_eq!(
        lines(ModifiedScope::Chain, &[]),
        [
            "dbt clone --select 1+state:modified --exclude state:modified+,+state:modified --state P",
            "dbt build --select state:modified+,+state:modified --state P",
        ]
    );
    // A name of the chain is spelled and refused as any other.
    let steps = plan_modified_steps(
        ModifiedScope::Chain,
        StateMode::Clone,
        ModifiedVerb::Build,
        &strings(&["stg_*", "x.sql"]),
        Some("P"),
    )
    .unwrap();
    assert_eq!(
        steps[0].write_selection(),
        "'1+stg_[*]' 1+fqn:x.sql --exclude state:modified+,+state:modified"
    );
    let refused = plan_modified_steps(
        ModifiedScope::Chain,
        StateMode::Clone,
        ModifiedVerb::Build,
        &strings(&["a", "b c"]),
        Some("P"),
    )
    .unwrap_err();
    assert!(refused.contains("b c"), "{refused}");
    // Another mode never reads the names of a chain: its plan is what it was.
    for mode in [StateMode::None, StateMode::Defer] {
        let with =
            plan_lines(ModifiedScope::Chain, mode, &["a", "k"], Some("P")).unwrap();
        let without = plan_lines(ModifiedScope::Chain, mode, &[], Some("P")).unwrap();
        assert_eq!(with, without, "{mode:?}");
    }
}

#[test]
fn an_old_run_list_without_a_selection_still_reads() {
    let folder = std::env::temp_dir()
        .join(format!("s2-dbt-no-selection-runs-{}", std::process::id()));
    let path = folder.join("dbt-runs.json");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        &path,
        r#"[{"command":"buildModel","model":"stg_orders","commandLine":"dbt build --select stg_orders --target x","summary":"built","ended":"2026-12-06T14:02:00+01:00"}]"#,
    )
    .unwrap();
    let runs = read_runs(&path);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].selection, None);
    assert_eq!(runs[0].command_line, "dbt build --select stg_orders");
    assert!(!serde_json::to_string(&runs).unwrap().contains("selection"));
}

fn compose_task(task: ProjectTask, settings: &ProjectSettings) -> String {
    let request = TaskRequest {
        task,
        settings,
        docs_port: DocsPort::default(),
    };
    show_command_line("dbt", &compose_task_arguments(&request))
}

#[test]
fn every_project_command_line_is_the_golden() {
    let golden_lines = golden("project commands", 0);
    let lines: Vec<&str> = golden_lines.lines().collect();
    assert_eq!(lines.len(), ProjectTask::ALL.len());
    for (task, line) in ProjectTask::ALL.into_iter().zip(lines) {
        let (title, shown) = line.split_once("  ").unwrap();
        assert_eq!(task.title(), title);
        assert_eq!(
            compose_task(task, &ProjectSettings::default()),
            shown.trim()
        );
    }
}

#[test]
fn a_project_command_takes_the_settings_after_its_words() {
    assert_eq!(
        compose_task(ProjectTask::DocsGenerate, &settings()),
        golden("project commands", 1)
    );
}

#[test]
fn the_docs_server_listens_on_the_port_asked_on_this_machine_only() {
    let request = TaskRequest {
        task: ProjectTask::DocsServe,
        settings: &ProjectSettings::default(),
        docs_port: DocsPort(9001),
    };
    assert_eq!(
        compose_task_arguments(&request),
        strings(&[
            "docs",
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            "9001",
            "--no-open"
        ])
    );
    assert_eq!(write_docs_url(DocsPort(9001)), "http://127.0.0.1:9001/");
}

#[test]
fn clean_targets_are_read_as_a_block_and_in_brackets() {
    let named = |names: &[&str]| CleanTargets::Named(strings(names));
    let block = "name: shop\nclean-targets:\n  - \"target\"\n  - dbt_packages # ours\n\nmodel-paths: [models]\n";
    assert_eq!(
        read_clean_targets(block),
        named(&["target", "dbt_packages"])
    );
    let brackets = "clean-targets: ['target', \"dbt_packages\"]  # both\n";
    assert_eq!(
        read_clean_targets(brackets),
        named(&["target", "dbt_packages"])
    );
    let dash_at_the_key = "clean-targets:\n- target\nname: shop\n";
    assert_eq!(read_clean_targets(dash_at_the_key), named(&["target"]));
}

#[test]
fn clean_targets_dbt_alone_can_read_are_not_guessed() {
    for text in [
        "name: shop\n",
        "clean-targets: []\n",
        "clean-targets:\nname: shop\n",
        "clean-targets:\n  - \"{{ env_var('OUT') }}\"\n",
        "clean-targets: \"{{ var('folders') }}\"\n",
        "models:\n  clean-targets:\n    - target\n",
        "clean-targets:\n  - \"tar\u{1b}[31mget\"\n",
    ] {
        assert_eq!(read_clean_targets(text), CleanTargets::Unread, "{text:?}");
    }
}

#[test]
fn the_clean_question_names_what_goes() {
    let named = |names: &[&str]| CleanTargets::Named(strings(names));
    let two = write_clean_question("shop", &named(&["target", "dbt_packages"]));
    assert_eq!(two, golden("project commands", 2));
    let counted = golden("project commands", 3);
    let mut counted = counted.lines();
    assert_eq!(
        write_clean_question("shop", &named(&["target"])),
        counted.next().unwrap()
    );
    assert_eq!(
        write_clean_question("shop", &named(&["a", "b", "c", "d", "e", "f"])),
        counted.next().unwrap()
    );
    for unread in [CleanTargets::Unread, named(&[])] {
        assert_eq!(
            write_clean_question("shop", &unread),
            golden("project commands", 4)
        );
    }
}
