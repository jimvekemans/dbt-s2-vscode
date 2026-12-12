//! Scripted LSP sessions for runs of dbt, on a copy of `fixtures/edit/running/shop`
//! with the target folders beside it, against `fixtures/edit/goldens/running.md`; the
//! test plays the client.
//!
//! A plain `main`, as in `session.rs`: the offline placeholders must be in the
//! environment before any thread exists, and the sessions run one after another.

use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use lsp_server::{Message, Notification, Request, RequestId, Response};
use s2_engine::{EngineOptions, EnvPlaceholder, gather_offline_environment};
use serde_json::{Value, json};

static PLACEHOLDERS: OnceLock<Vec<EnvPlaceholder>> = OnceLock::new();

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
    (
        "a_run_end_puts_the_lens_and_the_problems_on_the_models",
        a_run_end_puts_the_lens_and_the_problems_on_the_models,
    ),
    (
        "a_save_adds_changed_since_and_clears_the_problems",
        a_save_adds_changed_since_and_clears_the_problems,
    ),
    (
        "a_change_that_is_no_save_adds_changed_since_and_clears_the_problems_too",
        a_change_that_is_no_save_adds_changed_since_and_clears_the_problems_too,
    ),
    (
        "a_newer_run_replaces_the_outcome_of_the_models_it_includes",
        a_newer_run_replaces_the_outcome_of_the_models_it_includes,
    ),
    ("runs_survive_a_restart", runs_survive_a_restart),
    (
        "lenses_and_problems_survive_a_restart",
        lenses_and_problems_survive_a_restart,
    ),
    (
        "the_command_line_comes_from_the_server",
        the_command_line_comes_from_the_server,
    ),
    (
        "the_modified_nodes_and_their_commands_come_from_the_server",
        the_modified_nodes_and_their_commands_come_from_the_server,
    ),
    (
        "a_modified_row_carries_the_last_run_without_its_file_being_open",
        a_modified_row_carries_the_last_run_without_its_file_being_open,
    ),
    (
        "a_refusal_in_a_macros_output_is_placed_on_the_macro_call",
        a_refusal_in_a_macros_output_is_placed_on_the_macro_call,
    ),
    (
        "a_file_that_is_no_model_is_refused",
        a_file_that_is_no_model_is_refused,
    ),
    (
        "a_model_named_like_a_selection_is_spelled_or_refused",
        a_model_named_like_a_selection_is_spelled_or_refused,
    ),
];

fn main() {
    let placeholders = gather_offline_environment(&EngineOptions::for_project(&shop()))
        .expect("fixture environment");
    for placeholder in &placeholders {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    PLACEHOLDERS.set(placeholders).unwrap();

    let filter = std::env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-'));
    let selected: Vec<&Test> = TESTS
        .iter()
        .filter(|(name, _)| {
            filter
                .as_ref()
                .is_none_or(|filter| name.contains(filter.as_str()))
        })
        .collect();
    println!("\nrunning {} tests", selected.len());
    let mut failed = Vec::new();
    for (name, test) in &selected {
        let outcome = catch_unwind(AssertUnwindSafe(test));
        println!(
            "test {name} ... {}",
            if outcome.is_ok() { "ok" } else { "FAILED" }
        );
        if outcome.is_err() {
            failed.push(*name);
        }
    }
    let _ = std::fs::remove_dir_all(scratch_root());
    let passed = selected.len() - failed.len();
    let verdict = if failed.is_empty() { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {verdict}. {passed} passed; {} failed\n",
        failed.len()
    );
    if !failed.is_empty() {
        println!("failures: {failed:?}");
        std::process::exit(101);
    }
}

struct NeverConnector;

impl s2_lsp::WarehouseConnector for NeverConnector {
    fn connect(
        &self,
        _request: &s2_lsp::ConnectRequest,
    ) -> Result<std::sync::Arc<dyn s2_warehouse::Warehouse>, s2_warehouse::WarehouseError>
    {
        panic!("a session about dbt runs connected");
    }
}

fn running() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/edit/running")
}

fn shop() -> PathBuf {
    running().join("shop")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-run-tests-{}", std::process::id()))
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

/// A fenced block of one section of `running.md`.
fn golden(section: &str, index: usize) -> String {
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
        .nth(index)
        .unwrap()
}

/// Started before every fixture was written.
const STARTED: &str = "2026-12-06T11:00:00Z";

/// `HH:MM` of a time sent as ended, as the server shows it.
fn clock(ended: &str) -> String {
    DateTime::parse_from_rfc3339(ended)
        .unwrap()
        .with_timezone(&Local)
        .format("%H:%M")
        .to_string()
}

struct Client {
    scratch: PathBuf,
    root: PathBuf,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
    notifications: Vec<Notification>,
    responses: Vec<Response>,
    server: Option<JoinHandle<()>>,
}

impl Client {
    /// A ready session on a fresh copy of the shop and its target folders.
    fn start(name: &str, settings: Value) -> Client {
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        copy_directory(&running(), &scratch.join("running"));
        Client::resume(scratch, settings)
    }

    /// A session on what an earlier session of `scratch` left: its project and cache.
    fn resume(scratch: PathBuf, settings: Value) -> Client {
        let project = scratch.join("running/shop");
        let socket = scratch.join("lsp.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let session = s2_lsp::connect_to_pipe(&socket).unwrap();
            let connector = std::sync::Arc::new(NeverConnector);
            session
                .serve(PLACEHOLDERS.get().unwrap(), connector)
                .unwrap();
        });
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(300)))
            .unwrap();
        let mut client = Client {
            scratch: scratch.clone(),
            root: project.canonicalize().unwrap(),
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next_id: 0,
            notifications: Vec::new(),
            responses: Vec::new(),
            server: Some(server),
        };
        let mut initialization = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": scratch.join("cache").display().to_string(),
            "debounceMs": 50,
        });
        for (key, value) in settings.as_object().unwrap() {
            initialization[key] = value.clone();
        }
        client.request(
            "initialize",
            json!({"processId": null, "rootUri": null,
                   "capabilities": {"workspace": {"codeLens": {"refreshSupport": true}}},
                   "initializationOptions": initialization}),
        );
        client.notify("initialized", json!({}));
        client.wait_for_status("ready");
        client
    }

    fn uri(&self, relative: &str) -> String {
        format!("file://{}/{relative}", self.root.display())
    }

    fn send(&mut self, message: Message) {
        message.write(&mut self.writer).unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(Notification::new(method.to_string(), params).into());
    }

    fn receive(&mut self) {
        let message = Message::read(&mut self.reader)
            .unwrap()
            .expect("the server hung up");
        match message {
            Message::Notification(note) => self.notifications.push(note),
            Message::Request(request) => {
                let response = Response::new_ok(request.id.clone(), Value::Null);
                self.send(response.into());
            }
            Message::Response(response) => self.responses.push(response),
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        loop {
            if let Some(position) =
                self.responses.iter().position(|found| found.id == id)
            {
                return match self.responses.remove(position).response_result {
                    Ok(result) => result,
                    Err(error) => panic!("{method} failed: {}", error.message),
                };
            }
            self.receive();
        }
    }

    fn wait_for_status(&mut self, phase: &str) {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            let found = self.notifications.iter().any(|note| {
                note.method == "dbtS2/status" && note.params["phase"] == phase
            });
            if found {
                self.notifications
                    .retain(|note| note.method != "dbtS2/status");
                return;
            }
            assert!(Instant::now() < deadline, "no `{phase}` status");
            self.receive();
        }
    }

    /// The target folder of a fixture case, in this session's copy.
    fn target_of(&self, case: &str) -> String {
        self.scratch
            .join("running")
            .join(case)
            .display()
            .to_string()
    }

    /// Tells the server that a run ended at `ended`, as the extension does.
    fn end_run(
        &mut self,
        command: &str,
        model: &str,
        case: &str,
        ended: &str,
    ) -> Value {
        let params = json!({
            "command": command,
            "model": model,
            "targetPath": self.target_of(case),
            "started": STARTED,
            "ended": ended,
            "exitCode": 1,
        });
        self.request("dbtS2/dbtRunEnded", params)
    }

    /// The message of the error a request is refused with.
    fn request_error(&mut self, method: &str, params: Value) -> String {
        self.writer
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        let message = loop {
            if let Some(position) =
                self.responses.iter().position(|found| found.id == id)
            {
                match self.responses.remove(position).response_result {
                    Ok(result) => panic!("{method} answered {result}"),
                    Err(error) => break error.message,
                }
            }
            self.receive();
        };
        self.writer
            .set_read_timeout(Some(Duration::from_secs(300)))
            .unwrap();
        message
    }

    /// The titles of the lenses of a file.
    fn lenses(&mut self, relative: &str) -> Vec<String> {
        let params = json!({"textDocument": {"uri": self.uri(relative)}});
        let lenses = self.request("textDocument/codeLens", params);
        lenses
            .as_array()
            .unwrap()
            .iter()
            .map(|lens| lens["command"]["title"].as_str().unwrap().to_string())
            .collect()
    }

    /// The last problems with `dbt` as their source published for a file:
    /// `line:character-line:character severity source code message`, from 0.
    fn problems(&self, relative: &str) -> Option<Vec<String>> {
        let uri = self.uri(relative);
        let note = self.notifications.iter().rev().find(|note| {
            note.method == "textDocument/publishDiagnostics"
                && note.params["uri"] == uri
        })?;
        let described = note.params["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|found| found["source"] == "dbt")
            .map(|found| {
                let range = &found["range"];
                format!(
                    "{}:{}-{}:{} {} {} {} {}",
                    range["start"]["line"],
                    range["start"]["character"],
                    range["end"]["line"],
                    range["end"]["character"],
                    found["severity"],
                    found["source"].as_str().unwrap_or_default(),
                    found["code"].as_str().unwrap_or_default(),
                    found["message"].as_str().unwrap_or_default()
                )
            })
            .collect();
        Some(described)
    }

    fn save(&mut self, relative: &str) {
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didSave",
            json!({"textDocument": {"uri": uri}}),
        );
        // Answered in order: once the lenses are, the save was read.
        self.lenses(relative);
    }

    fn shutdown(mut self) -> PathBuf {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
        self.scratch.clone()
    }
}

const BROKEN: &str = "models/marts/broken_orders.sql";
const AFTER: &str = "models/marts/after_broken.sql";
const STAGING: &str = "models/staging/stg_orders.sql";
const STAGING_YAML: &str = "models/staging/stg_orders.yml";

fn a_run_end_puts_the_lens_and_the_problems_on_the_models() {
    let mut client = Client::start("lens", json!({}));
    let ended = "2026-12-06T13:02:00Z";
    let answer = client.end_run("runModel", "broken_orders", "refused", ended);
    assert_eq!(answer["message"], golden("when a run ends", 0));
    assert_eq!(answer["showRuns"], true);
    assert_eq!(answer["severity"], "error");
    assert_eq!(
        client.problems(BROKEN).unwrap(),
        vec![format!(
            "0:17-0:31 1 dbt build-failed {}",
            golden("problems", 0)
        )]
    );
    let time = clock(ended);
    assert_eq!(
        client.lenses(BROKEN),
        vec!["Build".to_string(), format!("failed · {time}")]
    );
    assert_eq!(
        client.lenses(AFTER),
        vec![
            "Build".to_string(),
            format!("skipped: broken_orders failed · {time}")
        ]
    );
    assert_eq!(client.lenses(STAGING), vec!["Build".to_string()]);
    let warned = client.end_run("testModel", "stg_orders", "test_warned", ended);
    assert_eq!(
        warned["message"],
        "dbt test: 1 test failed, 1 warned. See Problems."
    );
    let messages = golden("problems", 2);
    let messages: Vec<&str> = messages.lines().collect();
    assert_eq!(
        client.problems(STAGING_YAML).unwrap(),
        vec![
            format!("15:12-15:18 1 dbt test-failed {}", messages[0]),
            format!("8:12-8:27 2 dbt test-failed {}", messages[1]),
        ]
    );
    let tested = golden("on the model", 3);
    let tested = tested.split(" · ").next().unwrap();
    assert_eq!(
        client.lenses(STAGING),
        vec!["Build".to_string(), format!("{tested} · {time}")]
    );
    client.shutdown();
}

fn a_save_adds_changed_since_and_clears_the_problems() {
    let mut client = Client::start("save", json!({}));
    let ended = "2026-12-06T13:02:00Z";
    client.end_run("runModel", "broken_orders", "refused", ended);
    assert_eq!(client.problems(BROKEN).unwrap().len(), 1);
    client.save(BROKEN);
    assert_eq!(client.problems(BROKEN).unwrap(), Vec::<String>::new());
    let time = clock(ended);
    assert_eq!(
        client.lenses(BROKEN),
        vec![
            "Build".to_string(),
            format!("failed · {time} · changed since")
        ]
    );
    assert_eq!(
        client.lenses(AFTER)[1],
        format!("skipped: broken_orders failed · {time}")
    );
    client.shutdown();
}

fn a_change_that_is_no_save_adds_changed_since_and_clears_the_problems_too() {
    let mut client = Client::start("watched", json!({}));
    let ended = "2026-12-06T13:02:00Z";
    client.end_run("runModel", "broken_orders", "refused", ended);
    assert_eq!(client.problems(BROKEN).unwrap().len(), 1);
    // A checkout, another editor or `dbt-s2 style --out`: the client only says the file
    // changed on disk.
    let uri = client.uri(BROKEN);
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": uri, "type": 2}]}),
    );
    // Answered in order: once the lenses are, the change was read.
    let time = clock(ended);
    assert_eq!(
        client.lenses(BROKEN),
        vec![
            "Build".to_string(),
            format!("failed · {time} · changed since")
        ]
    );
    assert_eq!(client.problems(BROKEN).unwrap(), Vec::<String>::new());
    client.shutdown();
}

fn a_newer_run_replaces_the_outcome_of_the_models_it_includes() {
    let mut client = Client::start("newer", json!({}));
    client.end_run(
        "runModel",
        "broken_orders",
        "refused",
        "2026-12-06T13:02:00Z",
    );
    let later = "2026-12-06T13:05:00Z";
    let answer = client.end_run(
        "buildWithDownstream",
        "stg_orders",
        "build_test_failed",
        later,
    );
    assert_eq!(
        answer["message"],
        "dbt build: 1 test failed, 2 models skipped. See Problems."
    );
    let time = clock(later);
    assert_eq!(client.problems(BROKEN).unwrap(), Vec::<String>::new());
    assert_eq!(
        client.lenses(BROKEN)[1],
        format!("skipped: a test of stg_orders failed · {time}")
    );
    assert_eq!(
        client.lenses(STAGING)[1],
        format!("built in under 0.1 s, 1 of 2 tests failed · {time}")
    );
    assert_eq!(client.problems(STAGING_YAML).unwrap().len(), 1);
    client.end_run("runModel", "stg_orders", "built", "2026-12-06T13:06:00Z");
    assert_eq!(
        client.problems(STAGING_YAML).unwrap(),
        Vec::<String>::new(),
        "a run of the model takes its test problems too"
    );
    assert_eq!(
        client.lenses(BROKEN)[1],
        format!("skipped: a test of stg_orders failed · {time}"),
        "a run without the model leaves its lens"
    );
    client.shutdown();
}

fn runs_survive_a_restart() {
    let mut client = Client::start("restart", json!({}));
    client.end_run("runModel", "stg_orders", "built", "2026-12-06T13:02:00Z");
    client.end_run(
        "testModel",
        "stg_orders",
        "test_warned",
        "2026-12-06T13:04:00Z",
    );
    let before = client.request("dbtS2/runs", Value::Null);
    let scratch = client.shutdown();
    let mut client = Client::resume(scratch, json!({}));
    let after = client.request("dbtS2/runs", Value::Null);
    assert_eq!(before, after);
    let rows: Vec<String> = after["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} | {}",
                row["label"].as_str().unwrap(),
                row["description"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            format!(
                "Test Model stg_orders | 1 of 3 tests passed, 1 failed, 1 warned · {}",
                clock("2026-12-06T13:04:00Z")
            ),
            format!(
                "Run Model stg_orders | built · {}",
                clock("2026-12-06T13:02:00Z")
            ),
        ]
    );
    assert_eq!(after["runs"][0]["command"], "testModel");
    assert_eq!(after["runs"][0]["model"], "stg_orders");
    let question =
        client.request("dbtS2/dbtCommand", json!({"command": "buildProject"}));
    assert_eq!(question["question"], golden("the command line", 2));
    assert_eq!(question["commandLine"], "dbt build");
    client.shutdown();
}

fn the_command_line_comes_from_the_server() {
    let scratch = scratch_root().join("command");
    let _ = std::fs::remove_dir_all(&scratch);
    copy_directory(&running(), &scratch.join("running"));
    let project = scratch.join("running/shop");
    std::fs::create_dir_all(project.join("profiles")).unwrap();
    std::fs::copy(
        project.join("profiles.yml"),
        project.join("profiles/profiles.yml"),
    )
    .unwrap();
    let settings = json!({
        "target": "run",
        "profilesDir": project.join("profiles").display().to_string(),
        "vars": "{run_date: 2024-01-01}",
    });
    let mut client = Client::resume(scratch, settings);
    let uri = client.uri(STAGING);
    let plain = client.request(
        "dbtS2/dbtCommand",
        json!({"command": "buildModel", "uri": uri}),
    );
    assert_eq!(plain["commandLine"], golden("the command line", 0));
    assert_eq!(plain["title"], "Build Model stg_orders");
    assert_eq!(plain["project"], "live_shop");
    assert_eq!(
        plain["targetPath"],
        client.root.join("target").display().to_string()
    );
    assert!(plain["question"].is_null());
    let build_args = json!(["--defer", "--state", "prod-artifacts", "--target", "dev"]);
    let with_args = client.request(
        "dbtS2/dbtCommand",
        json!({"command": "buildModel", "uri": uri, "buildArgs": build_args}),
    );
    assert_eq!(with_args["commandLine"], golden("the command line", 1));
    assert_eq!(
        with_args["arguments"],
        json!([
            "build",
            "--select",
            "stg_orders",
            "--profiles-dir",
            "profiles",
            "--vars",
            "{run_date: 2024-01-01}",
            "--defer",
            "--state",
            "prod-artifacts",
            "--target",
            "dev"
        ])
    );
    let project_build = client.request(
        "dbtS2/dbtCommand",
        json!({"command": "buildProject", "buildArgs": ["--target-path", "elsewhere"]}),
    );
    assert_eq!(
        project_build["question"],
        "Build every model of live_shop with target run?"
    );
    assert_eq!(
        project_build["targetPath"],
        client.root.join("elsewhere").display().to_string()
    );
    for (command, shown) in [
        ("buildWithUpstream", "+stg_orders"),
        ("buildWithDownstream", "stg_orders+"),
        ("buildWithBoth", "+stg_orders+"),
    ] {
        let line =
            client.request("dbtS2/dbtCommand", json!({"command": command, "uri": uri}));
        assert_eq!(line["arguments"][2], shown);
    }
    client.shutdown();
}

fn the_modified_nodes_and_their_commands_come_from_the_server() {
    let mut client = Client::start("modified", json!({}));
    let reply = client.request(
        "dbtS2/modifiedNodes",
        json!({"files": [
            {"path": "macros/count_shared_columns.sql", "status": "modified",
             "lines": [{"start": 3, "end": 3}]},
            {"path": STAGING_YAML, "status": "modified",
             "lines": [{"start": 5, "end": 5}]},
            {"path": "models/marts/gone.sql", "status": "deleted"},
            {"path": "dbt_project.yml", "status": "modified"},
            {"path": "README.md", "status": "modified"},
        ]}),
    );
    let rows: Vec<String> = reply["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {} [{}] {} {}",
                row["kind"].as_str().unwrap(),
                row["name"].as_str().unwrap(),
                row["reasons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|reason| reason.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(", "),
                row["file"].as_str().unwrap(),
                row["buildable"]
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            "model stg_orders [properties] models/staging/stg_orders.sql true",
            "model payment_columns [macro count_shared_columns] \
             models/marts/payment_columns.sql true",
            "model gone [deleted] models/marts/gone.sql false",
        ]
    );
    assert_eq!(reply["notes"][0]["file"], "dbt_project.yml");
    assert_eq!(reply["otherFiles"], json!(["README.md"]));
    assert_eq!(reply["inChain"], json!([]));

    // The sources file is every source table's file: only the table with a changed line.
    let sources = client.request(
        "dbtS2/modifiedNodes",
        json!({"files": [
            {"path": "models/sources.yml", "status": "modified",
             "lines": [{"start": 21, "end": 22}]},
        ]}),
    );
    let shown: Vec<String> = sources["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| format!("{} {}", row["name"].as_str().unwrap(), row["reasons"]))
        .collect();
    assert_eq!(shown, [r#"shop.raw_orders ["properties"]"#]);

    // A path of the request is a place of the project, not anywhere on the machine.
    for path in [
        "/etc/hostname",
        "macros/../../outside.sql",
        "../outside.yml",
    ] {
        let refused = client.request_error(
            "dbtS2/modifiedNodes",
            json!({"files": [{"path": path, "status": "modified",
                              "lines": [{"start": 1, "end": 1}]}]}),
        );
        assert!(
            refused.contains("not a place inside the project"),
            "{refused}"
        );
    }
    let refused = client.request_error(
        "dbtS2/modifiedNodes",
        json!({"files": [{"path": "models/new.sql", "status": "renamed",
                          "oldPath": "/etc/hostname"}]}),
    );
    assert!(
        refused.contains("not a place inside the project"),
        "{refused}"
    );

    let plain = client.request(
        "dbtS2/modifiedCommand",
        json!({"scope": "all", "mode": "none", "verb": "build",
               "selection": ["stg_orders", "payment_columns"]}),
    );
    assert_eq!(plain["project"], "live_shop");
    assert_eq!(
        plain["steps"][0]["commandLine"],
        "dbt build --select stg_orders payment_columns"
    );
    assert_eq!(plain["steps"][0]["command"], "modifiedBuild");
    assert_eq!(plain["steps"][0]["selection"], "stg_orders payment_columns");

    let refused = client.request_error(
        "dbtS2/modifiedCommand",
        json!({"scope": "chain", "mode": "none", "verb": "build", "statePath": "state"}),
    );
    assert!(refused.contains("no manifest.json in state"), "{refused}");
    let refused = client.request_error(
        "dbtS2/modifiedCommand",
        json!({"scope": "one", "mode": "clone", "verb": "run",
               "selection": ["stg_orders"], "statePath": "state"}),
    );
    assert!(refused.contains("no manifest.json in state"), "{refused}");

    std::fs::create_dir_all(client.root.join("state")).unwrap();
    std::fs::write(client.root.join("state/manifest.json"), "{}").unwrap();
    let cloned = client.request(
        "dbtS2/modifiedCommand",
        json!({"scope": "one", "mode": "clone", "verb": "run",
               "selection": ["stg_orders"], "statePath": "state",
               "buildArgs": ["--target", "dev"]}),
    );
    assert_eq!(
        cloned["steps"][0]["commandLine"],
        "dbt clone --select 1+stg_orders --exclude stg_orders --state state --target dev"
    );
    assert_eq!(
        cloned["steps"][1]["commandLine"],
        "dbt run --select stg_orders --target dev"
    );
    assert_eq!(
        cloned["steps"][0]["selection"],
        "1+stg_orders --exclude stg_orders"
    );
    let chain = client.request(
        "dbtS2/modifiedCommand",
        json!({"scope": "chain", "mode": "defer", "verb": "test", "statePath": "state"}),
    );
    assert_eq!(
        chain["steps"][0]["commandLine"],
        "dbt test --select state:modified+,+state:modified --defer --state state"
    );
    // A clone of the chain names its members, each with its direct parents.
    let cloned_chain = client.request(
        "dbtS2/modifiedCommand",
        json!({"scope": "chain", "mode": "clone", "verb": "build",
               "selection": ["stg_orders", "stg_customers"], "statePath": "state"}),
    );
    assert_eq!(
        cloned_chain["steps"][0]["commandLine"],
        "dbt clone --select 1+stg_orders 1+stg_customers --exclude state:modified+,+state:modified --state state"
    );
    assert_eq!(
        cloned_chain["steps"][1]["commandLine"],
        "dbt build --select state:modified+,+state:modified --state state"
    );
    client.shutdown();
}

/// The row of the Modified tab says what the lens of the model's file says, from the same
/// record of runs, and no document is open: the client never sent `didOpen`.
fn a_modified_row_carries_the_last_run_without_its_file_being_open() {
    let mut client = Client::start("modified-last-run", json!({}));
    let rows = |client: &mut Client| {
        client.request(
            "dbtS2/modifiedNodes",
            json!({"files": [
                {"path": BROKEN, "status": "modified", "lines": [{"start": 1, "end": 1}]},
                {"path": AFTER, "status": "modified", "lines": [{"start": 1, "end": 1}]},
                {"path": STAGING, "status": "modified", "lines": [{"start": 1, "end": 1}]},
            ]}),
        )
    };
    let before = rows(&mut client);
    let before = before["rows"].as_array().unwrap();
    assert_eq!(before.len(), 3);
    for row in before {
        assert!(
            row.get("lastRun").is_none(),
            "a node that never ran has no lastRun: {row}"
        );
    }

    let ended = "2026-12-06T13:02:00Z";
    client.end_run("runModel", "broken_orders", "refused", ended);
    let time = clock(ended);
    let after = rows(&mut client);
    let last_run = |name: &str| {
        after["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("no row {name}: {after}"))
            .get("lastRun")
            .map(|text| text.as_str().unwrap().to_string())
    };
    assert_eq!(last_run("broken_orders"), Some(format!("failed · {time}")));
    assert_eq!(
        last_run("after_broken"),
        Some(format!("skipped: broken_orders failed · {time}"))
    );
    assert_eq!(
        last_run("stg_orders"),
        None,
        "stg_orders was not in the run"
    );

    // The lens is the same text: the row cannot disagree with it.
    assert_eq!(client.lenses(BROKEN)[1], last_run("broken_orders").unwrap(),);
    assert_eq!(client.lenses(AFTER)[1], last_run("after_broken").unwrap());

    client.shutdown();
}

fn a_refusal_in_a_macros_output_is_placed_on_the_macro_call() {
    let scratch = scratch_root().join("macro");
    let _ = std::fs::remove_dir_all(&scratch);
    copy_directory(&running(), &scratch.join("running"));
    let project = scratch.join("running/shop");
    std::fs::write(
        project.join("macros/order_columns.sql"),
        "{% macro order_columns() %}order_id, no_such_column{% endmacro %}\n",
    )
    .unwrap();
    let model = "models/marts/macro_broken.sql";
    std::fs::write(
        project.join(model),
        "select\n    {{ order_columns() }}\nfrom {{ ref('stg_orders') }}\n",
    )
    .unwrap();
    let target = scratch.join("running/macro_refused");
    std::fs::create_dir_all(&target).unwrap();
    let message = "Database Error in model l4probe__macro_broken (x.sql)\n  failed: \
                   Error 1054 (42S22): Unknown column 'no_such_column' in 'field list'";
    let results = json!({
        "metadata": {"generated_at": "2026-12-06T12:00:00Z"},
        "results": [{"status": "error", "unique_id": "model.live_shop.macro_broken",
                     "execution_time": 0.2, "message": message}],
        "args": {"command": "run"},
    });
    let manifest = json!({"nodes": {"model.live_shop.macro_broken": {
        "name": "macro_broken", "original_file_path": model,
        "depends_on": {"nodes": ["model.live_shop.stg_orders"]}}}});
    std::fs::write(target.join("run_results.json"), results.to_string()).unwrap();
    std::fs::write(target.join("manifest.json"), manifest.to_string()).unwrap();
    let mut client = Client::resume(scratch, json!({}));
    let answer = client.end_run(
        "runModel",
        "macro_broken",
        "macro_refused",
        "2026-12-06T13:02:00Z",
    );
    assert_eq!(answer["message"], "dbt run: 1 model failed. See Problems.");
    assert_eq!(
        client.problems(model).unwrap(),
        vec![format!(
            "1:7-1:22 1 dbt build-failed {}",
            golden("problems", 0)
        )]
    );
    client.shutdown();
}

fn lenses_and_problems_survive_a_restart() {
    let mut client = Client::start("restart-lenses", json!({}));
    let ended = chrono::Utc::now().to_rfc3339();
    client.end_run("runModel", "broken_orders", "refused", &ended);
    client.end_run("testModel", "stg_orders", "test_warned", &ended);
    let before = (client.lenses(BROKEN), client.lenses(STAGING));
    let broken_problems = client.problems(BROKEN).unwrap();
    assert_eq!(client.problems(STAGING_YAML).unwrap().len(), 2);
    let scratch = client.shutdown();
    // Saved after the run, while dbt S2 was not running.
    std::thread::sleep(Duration::from_millis(1100));
    let project = scratch.join("running/shop");
    for file in [STAGING, STAGING_YAML] {
        let text = std::fs::read_to_string(project.join(file)).unwrap();
        std::fs::write(project.join(file), text).unwrap();
    }
    let mut client = Client::resume(scratch, json!({}));
    assert_eq!(client.lenses(BROKEN), before.0);
    assert_eq!(client.problems(BROKEN).unwrap(), broken_problems);
    assert_eq!(
        client.lenses(STAGING),
        vec![
            before.1[0].clone(),
            format!("{} · changed since", before.1[1])
        ]
    );
    assert!(
        client
            .problems(STAGING_YAML)
            .is_none_or(|problems| problems.is_empty()),
        "the problems of a file saved since the run are not read back"
    );
    client.shutdown();
}

fn a_file_that_is_no_model_is_refused() {
    let scratch = scratch_root().join("no-model");
    let _ = std::fs::remove_dir_all(&scratch);
    copy_directory(&running(), &scratch.join("running"));
    let project = scratch.join("running/shop");
    for (file, text) in [
        ("tests/singular.sql", "select 1 where false\n"),
        ("analyses/look.sql", "select 1\n"),
    ] {
        std::fs::create_dir_all(project.join(file).parent().unwrap()).unwrap();
        std::fs::write(project.join(file), text).unwrap();
    }
    let mut client = Client::resume(scratch, json!({}));
    for file in [
        "macros/generate_alias_name.sql",
        "tests/singular.sql",
        "analyses/look.sql",
        STAGING_YAML,
    ] {
        let uri = client.uri(file);
        let refused = client.request_error(
            "dbtS2/dbtCommand",
            json!({"command": "buildModel", "uri": uri}),
        );
        assert_eq!(
            refused, "dbt S2: open a model of the project first.",
            "{file}"
        );
    }
    // A model the project has not read yet is still the file's name.
    let new_model = "models/marts/new_model.sql";
    std::fs::write(client.root.join(new_model), "select 1\n").unwrap();
    let uri = client.uri(new_model);
    let line = client.request(
        "dbtS2/dbtCommand",
        json!({"command": "buildModel", "uri": uri}),
    );
    assert_eq!(line["arguments"], json!(["build", "--select", "new_model"]));
    let uri = client.uri(STAGING);
    let line = client.request(
        "dbtS2/dbtCommand",
        json!({"command": "buildModel", "uri": uri}),
    );
    assert_eq!(
        line["arguments"],
        json!(["build", "--select", "stg_orders"])
    );
    client.shutdown();
}

fn a_model_named_like_a_selection_is_spelled_or_refused() {
    let scratch = scratch_root().join("selection-names");
    let _ = std::fs::remove_dir_all(&scratch);
    copy_directory(&running(), &scratch.join("running"));
    let mut client = Client::resume(scratch, json!({}));
    let section = "a name dbt reads as a selection";
    for (name, selection, shown) in [
        ("stg_*", "+stg_[*]", "'+stg_[*]'"),
        ("tag:x", "+fqn:tag:x", "+fqn:tag:x"),
    ] {
        let file = format!("models/marts/{name}.sql");
        std::fs::write(client.root.join(&file), "select 1\n").unwrap();
        let line = client.request(
            "dbtS2/dbtCommand",
            json!({"command": "buildWithUpstream", "uri": client.uri(&file)}),
        );
        assert_eq!(line["arguments"], json!(["build", "--select", selection]));
        assert_eq!(line["commandLine"], format!("dbt build --select {shown}"));
    }
    for (name, index) in [("my model", 1), ("a,b", 2), ("+stg_orders", 3)] {
        let file = format!("models/marts/{name}.sql");
        std::fs::write(client.root.join(&file), "select 1\n").unwrap();
        let refused = client.request_error(
            "dbtS2/dbtCommand",
            json!({"command": "buildModel", "uri": client.uri(&file)}),
        );
        assert_eq!(refused, golden(section, index), "{name}");
    }
    client.shutdown();
}
