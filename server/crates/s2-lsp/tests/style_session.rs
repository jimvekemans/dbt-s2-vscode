//! Scripted LSP sessions for the house style, against `fixtures/style_vault` and the
//! texts of `fixtures/edit/goldens/style.md`; the test plays the client.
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

use lsp_server::{Message, Notification, Request, RequestId, Response, ResponseError};
use s2_engine::{EngineOptions, EnvPlaceholder, gather_offline_environment};
use serde_json::{Value, json};

static PLACEHOLDERS: OnceLock<Vec<EnvPlaceholder>> = OnceLock::new();

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
    (
        "refactor_file_answers_with_the_golden_text_report_and_message",
        refactor_file_answers_with_the_golden_text_report_and_message,
    ),
    (
        "refactor_file_writes_the_golden_pair_in_the_macro_style",
        refactor_file_writes_the_golden_pair_in_the_macro_style,
    ),
    (
        "a_model_in_the_macro_style_gets_its_entries_added",
        a_model_in_the_macro_style_gets_its_entries_added,
    ),
    (
        "a_subquery_with_select_distinct_becomes_a_cte",
        a_subquery_with_select_distinct_becomes_a_cte,
    ),
    (
        "hand_written_import_ctes_become_entries_of_the_call",
        hand_written_import_ctes_become_entries_of_the_call,
    ),
    (
        "a_place_in_a_block_and_a_place_a_macro_writes_are_left_with_their_reasons",
        a_place_in_a_block_and_a_place_a_macro_writes_are_left_with_their_reasons,
    ),
    (
        "an_open_model_gets_hints_a_lens_and_the_fixes_of_the_light_bulb",
        an_open_model_gets_hints_a_lens_and_the_fixes_of_the_light_bulb,
    ),
    (
        "a_greyed_fix_stands_in_the_refactor_menu_with_its_reason",
        a_greyed_fix_stands_in_the_refactor_menu_with_its_reason,
    ),
    (
        "information_for_the_author_to_decide_is_published_with_its_fixes",
        information_for_the_author_to_decide_is_published_with_its_fixes,
    ),
    (
        "a_problem_in_dbt_s2_yml_is_on_its_line_and_a_change_of_the_file_applies_on_save",
        a_problem_in_dbt_s2_yml_is_on_its_line_and_a_change_of_the_file_applies_on_save,
    ),
    (
        "the_setting_turns_off_the_findings_and_the_lens_but_not_refactor_file",
        the_setting_turns_off_the_findings_and_the_lens_but_not_refactor_file,
    ),
    (
        "explain_answers_for_a_style_rule_and_names_both_kinds_of_rule_when_it_is_unknown",
        explain_answers_for_a_style_rule_and_names_both_kinds_of_rule_when_it_is_unknown,
    ),
    (
        "a_file_that_is_no_model_is_refused_in_the_golden_words",
        a_file_that_is_no_model_is_refused_in_the_golden_words,
    ),
    (
        "a_change_of_the_file_applies_on_save",
        a_change_of_the_file_applies_on_save,
    ),
    (
        "the_lens_is_asked_for_again_when_what_the_style_finds_moves",
        the_lens_is_asked_for_again_when_what_the_style_finds_moves,
    ),
    (
        "refactor_file_makes_a_cast_to_a_date_once_the_level_is_known_and_leaves_it_before",
        refactor_file_makes_a_cast_to_a_date_once_the_level_is_known_and_leaves_it_before,
    ),
    (
        "refactor_file_answers_a_thousand_lines_in_two_seconds_and_the_findings_do_not_wait_for_it",
        refactor_file_answers_a_thousand_lines_in_two_seconds_and_the_findings_do_not_wait_for_it,
    ),
    (
        "a_change_of_a_rule_setting_is_in_force_without_a_restart",
        a_change_of_a_rule_setting_is_in_force_without_a_restart,
    ),
    (
        "a_change_of_the_project_file_is_in_force_without_a_restart",
        a_change_of_the_project_file_is_in_force_without_a_restart,
    ),
    (
        "refactor_file_leaves_out_a_rule_that_is_off_where_it_counts",
        refactor_file_leaves_out_a_rule_that_is_off_where_it_counts,
    ),
    ("show_rules_matches_its_golden", show_rules_matches_its_golden),
    (
        "explain_ends_with_the_state_and_its_place",
        explain_ends_with_the_state_and_its_place,
    ),
    (
        "a_setting_that_a_more_specific_place_overrules_is_said_once",
        a_setting_that_a_more_specific_place_overrules_is_said_once,
    ),
    (
        "a_turn_off_is_refused_while_the_open_project_file_differs_from_the_saved_one",
        a_turn_off_is_refused_while_the_open_project_file_differs_from_the_saved_one,
    ),
    (
        "turn_off_for_this_project_writes_one_line_and_keeps_the_rest",
        turn_off_for_this_project_writes_one_line_and_keeps_the_rest,
    ),
    (
        "lsp_publishes_diagnostics_quick_fixes_and_explain_for_custom_rules",
        lsp_publishes_diagnostics_quick_fixes_and_explain_for_custom_rules,
    ),
    (
        "lsp_reloads_rules_when_an_extended_yaml_file_changes",
        lsp_reloads_rules_when_an_extended_yaml_file_changes,
    ),
];

fn main() {
    let placeholders =
        gather_offline_environment(&EngineOptions::for_project(&style_vault()))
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
        panic!("a session without live mode connected");
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn style_vault() -> PathBuf {
    fixtures().join("style_vault")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-style-tests-{}", std::process::id()))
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

// ---- the goldens ----------------------------------------------------------------------

fn golden(section: &str, index: usize) -> String {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/style.md")).unwrap();
    let part = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let part = part.split("\n## ").next().unwrap();
    part.split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .nth(index)
        .unwrap_or_else(|| panic!("no block {index} in {section}"))
}

/// The profile of the vault with the connection written out.
const LITERAL_PROFILE: &str = "style_vault:\n  target: dev\n  outputs:\n    dev:\n      type: singlestore\n      host: 127.0.0.1\n      port: 3306\n      user: dbt_s2_dev\n      password: not-used\n      database: analytics\n      schema: analytics\n      threads: 4\n";

/// What a sync of the connection of `LITERAL_PROFILE` keeps besides its columns.
fn keep_conversion_level(cache: &Path, level: &str) {
    let kept = cache.join("warehouse/dbt_s2_dev@127.0.0.1-3306-analytics.json");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    let text = format!(
        "{{\"version\": 1, \"host\": \"127.0.0.1\", \"port\": \"3306\", \"user\": \"dbt_s2_dev\", \"database\": \"analytics\", \"read_at\": 1796634720, \"conversion_level\": \"{level}\", \"relations\": []}}"
    );
    std::fs::write(kept, text).unwrap();
}

// ---- the client -----------------------------------------------------------------------

fn position_of(text: &str, offset: usize) -> (u32, u32) {
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |found| found + 1);
    (line, before[line_start..].encode_utf16().count() as u32)
}

fn offset_of(text: &str, line: u32, character: u32) -> usize {
    let line_start: usize = text
        .split_inclusive('\n')
        .take(line as usize)
        .map(str::len)
        .sum();
    let rest = &text[line_start..];
    let mut units = 0;
    for (index, found) in rest.char_indices() {
        if units >= character as usize {
            return line_start + index;
        }
        units += found.len_utf16();
    }
    text.len()
}

struct Client {
    root: PathBuf,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
    notifications: Vec<Notification>,
    responses: Vec<Response>,
    /// How many times the server asked for the lenses again.
    lens_refreshes: usize,
    /// What the server asked the client to watch, one entry for each registration.
    registrations: Vec<Value>,
    server: Option<JoinHandle<()>>,
}

impl Client {
    /// A ready session on a fresh copy of `style_vault`, its files changed by `files`.
    fn start(name: &str, files: &[(&str, &str)], editor: Value) -> Client {
        Client::start_with_profile(name, files, editor, false, None)
    }

    /// As `start`, with a profile whose connection is written out, so that warehouse
    /// columns kept for it can be told apart, and, with a `level`, kept before the start.
    fn start_with_profile(
        name: &str,
        files: &[(&str, &str)],
        editor: Value,
        literal_profile: bool,
        level: Option<&str>,
    ) -> Client {
        Client::start_session(
            name,
            files,
            json!({ "editor": editor }),
            literal_profile,
            level,
        )
    }

    /// `options` go into `initializationOptions` beside the project's.
    fn start_with_options(
        name: &str,
        files: &[(&str, &str)],
        options: Value,
    ) -> Client {
        Client::start_session(name, files, options, false, None)
    }

    fn start_session(
        name: &str,
        files: &[(&str, &str)],
        options: Value,
        literal_profile: bool,
        level: Option<&str>,
    ) -> Client {
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        copy_directory(&style_vault(), &project);
        if literal_profile {
            std::fs::write(project.join("profiles.yml"), LITERAL_PROFILE).unwrap();
        }
        if let Some(level) = level {
            keep_conversion_level(&scratch.join("cache"), level);
        }
        for (path, text) in files {
            let path = project.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let socket = scratch.join("lsp.sock");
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
            root: project.canonicalize().unwrap(),
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next_id: 0,
            notifications: Vec::new(),
            responses: Vec::new(),
            lens_refreshes: 0,
            registrations: Vec::new(),
            server: Some(server),
        };
        let mut initialization = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": scratch.join("cache").display().to_string(),
            "debounceMs": 50,
        });
        for (key, value) in options.as_object().into_iter().flatten() {
            initialization[key] = value.clone();
        }
        client.request(
            "initialize",
            json!({"processId": null, "rootUri": null,
                   "capabilities": {"workspace": {
                       "codeLens": {"refreshSupport": true},
                       "didChangeWatchedFiles": {"dynamicRegistration": true,
                                                 "relativePatternSupport": true}}},
                   "initializationOptions": initialization}),
        );
        client.notify("initialized", json!({}));
        client.wait_for_status("ready");
        client
    }

    fn uri(&self, relative: &str) -> String {
        format!("file://{}/{relative}", self.root.display())
    }

    fn text(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.join(relative)).unwrap()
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
                if request.method == "workspace/codeLens/refresh" {
                    self.lens_refreshes += 1;
                }
                if request.method == "client/registerCapability" {
                    self.registrations.push(request.params.clone());
                }
                let response = Response::new_ok(request.id.clone(), Value::Null);
                self.send(response.into());
            }
            Message::Response(response) => self.responses.push(response),
        }
    }

    fn send_request(&mut self, method: &str, params: Value) -> RequestId {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        id
    }

    fn response(&mut self, id: &RequestId) -> Result<Value, ResponseError> {
        loop {
            if let Some(position) =
                self.responses.iter().position(|found| found.id == *id)
            {
                return self.responses.remove(position).response_result;
            }
            self.receive();
        }
    }

    fn try_request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, ResponseError> {
        let id = self.send_request(method, params);
        self.response(&id)
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        match self.try_request(method, params) {
            Ok(result) => result,
            Err(error) => panic!("{method} failed: {}", error.message),
        }
    }

    /// The status of that phase, once the server has sent one.
    fn wait_for_status(&mut self, phase: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            let found = self.notifications.iter().find(|note| {
                note.method == "dbtS2/status" && note.params["phase"] == phase
            });
            if let Some(found) = found {
                let status = found.params.clone();
                self.notifications
                    .retain(|note| note.method != "dbtS2/status");
                return status;
            }
            assert!(Instant::now() < deadline, "no `{phase}` status");
            self.receive();
        }
    }

    fn open(&mut self, relative: &str) -> String {
        let text = self.text(relative);
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "jinja-sql",
                                    "version": 1, "text": text}}),
        );
        text
    }

    /// The newest diagnostics of a file once `ready` says they are what is wanted.
    fn wait_for_diagnostics(
        &mut self,
        relative: &str,
        ready: impl Fn(&[Value]) -> bool,
    ) -> Vec<Value> {
        let uri = self.uri(relative);
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let newest = self
                .notifications
                .iter()
                .rev()
                .find(|note| {
                    note.method == "textDocument/publishDiagnostics"
                        && note.params["uri"] == uri
                })
                .map(|note| {
                    note.params["diagnostics"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                });
            if let Some(found) = newest.filter(|found| ready(found)) {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "no such diagnostics for {relative}"
            );
            self.receive();
        }
    }

    /// The server has read the text on screen of the file.
    fn wait_for_analysis(&mut self, relative: &str) {
        let uri = self.uri(relative);
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let done = self.notifications.iter().any(|note| {
                note.method == "dbtS2/textAnalysed"
                    && note.params["uri"] == uri
                    && note.params["outcome"] == "current"
            });
            if done {
                // The diagnostics are published right after.
                let ping = self.send_request("dbtS2/statementLog", Value::Null);
                let _ = self.response(&ping);
                return;
            }
            assert!(Instant::now() < deadline, "no analysis of {relative}");
            self.receive();
        }
    }

    fn newest_diagnostics(&self, relative: &str) -> Vec<Value> {
        let uri = self.uri(relative);
        self.notifications
            .iter()
            .rev()
            .find(|note| {
                note.method == "textDocument/publishDiagnostics"
                    && note.params["uri"] == uri
            })
            .map(|note| {
                note.params["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }

    fn refactor_file(&mut self, relative: &str) -> Value {
        let uri = self.uri(relative);
        self.request("dbtS2/refactorFile", json!({"uri": uri}))
    }

    fn code_actions(
        &mut self,
        relative: &str,
        range: &Value,
        context: Value,
    ) -> Vec<Value> {
        let found = self.request(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": self.uri(relative)}, "range": range, "context": context}),
        );
        found.as_array().cloned().unwrap_or_default()
    }

    fn lenses(&mut self, relative: &str) -> Vec<String> {
        let found = self.request(
            "textDocument/codeLens",
            json!({"textDocument": {"uri": self.uri(relative)}}),
        );
        found
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|lens| lens["command"]["title"].as_str().map(str::to_string))
            .collect()
    }

    fn shutdown(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
    }
}

/// The text with the edits of a workspace edit made, for the one file.
fn apply_workspace_edit(text: &str, edit: &Value) -> String {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for change in edit["documentChanges"].as_array().into_iter().flatten() {
        for found in change["edits"].as_array().into_iter().flatten() {
            let range = &found["range"];
            let at = |end: &Value| {
                offset_of(
                    text,
                    end["line"].as_u64().unwrap() as u32,
                    end["character"].as_u64().unwrap() as u32,
                )
            };
            edits.push((
                at(&range["start"]),
                at(&range["end"]),
                found["newText"].as_str().unwrap().to_string(),
            ));
        }
    }
    edits.sort();
    let mut written = String::new();
    let mut copied = 0;
    for (start, end, new_text) in edits {
        written.push_str(&text[copied..start]);
        written.push_str(&new_text);
        copied = end;
    }
    written.push_str(&text[copied..]);
    written
}

fn titles(actions: &[Value]) -> Vec<String> {
    actions
        .iter()
        .map(|action| action["title"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn sorted(mut titles: Vec<String>) -> Vec<String> {
    titles.sort();
    titles
}

fn has_code(diagnostic: &Value, code: &str) -> bool {
    diagnostic["code"] == code
}

// ---- the tests ------------------------------------------------------------------------

fn refactor_file_answers_with_the_golden_text_report_and_message() {
    let mut client =
        Client::start_with_profile("golden", &[], json!({}), true, Some("8.0"));
    client.open("models/marts/customer_orders.sql");
    let answer = client.refactor_file("models/marts/customer_orders.sql");
    assert_eq!(answer["outcome"], "changes", "{answer}");
    assert_eq!(answer["message"], golden("messages", 0));
    assert_eq!(answer["report"], golden("report", 0));
    assert_eq!(
        (answer["places"].as_u64(), answer["rules"].as_u64()),
        (Some(18), Some(10))
    );
    let before = client.text("models/marts/customer_orders.sql");
    let after = apply_workspace_edit(&before, &answer["edit"]);
    let wanted = std::fs::read_to_string(
        fixtures().join("edit/style/customer_orders.after.sql"),
    )
    .unwrap();
    assert_eq!(after, wanted);
    // The preview: one group, which names the change and counts it.
    let annotations = answer["edit"]["changeAnnotations"].as_object().unwrap();
    assert_eq!(annotations.len(), 1);
    let group = annotations.values().next().unwrap();
    assert_eq!(
        group["label"],
        "Refactor File to the house style: 18 changes by 10 rules"
    );
    assert_eq!(group["description"], "18 changes by 10 rules");
    assert_eq!(group["needsConfirmation"], true);
    // Nothing was written.
    assert_eq!(client.text("models/marts/customer_orders.sql"), before);
    client.shutdown();
}

fn fixture_text(relative: &str) -> String {
    std::fs::read_to_string(fixtures().join(relative)).unwrap()
}

fn refactor_file_writes_the_golden_pair_in_the_macro_style() {
    let project_file = fixture_text("edit/style/dbt_s2_macro.yml");
    let mut client =
        Client::start("golden_macro", &[("dbt_s2.yml", &project_file)], json!({}));
    let model = "models/marts/customer_orders.sql";
    client.open(model);
    client.wait_for_analysis(model);
    let lenses = client.lenses(model);
    let answer = client.refactor_file(model);
    assert_eq!(answer["outcome"], "changes", "{answer}");
    let after = apply_workspace_edit(&client.text(model), &answer["edit"]);
    assert_eq!(
        after,
        fixture_text("edit/style/customer_orders.macro.after.sql")
    );
    assert_eq!(
        (answer["places"].as_u64(), answer["rules"].as_u64()),
        (Some(18), Some(10))
    );
    assert!(
        lenses.contains(&"House style · 18 changes".to_string()),
        "{lenses:?}"
    );
    client.shutdown();
}

fn a_model_in_the_macro_style_gets_its_entries_added() {
    let project_file = fixture_text("edit/style/dbt_s2_macro.yml");
    let model = "models/marts/macro_many_lines.sql";
    let before = fixture_text("edit/style/imports/macro_many_lines.before.sql");
    let mut client = Client::start(
        "entries",
        &[("dbt_s2.yml", &project_file), (model, &before)],
        json!({}),
    );
    client.open(model);
    let answer = client.refactor_file(model);
    assert_eq!(answer["outcome"], "changes", "{answer}");
    let after = apply_workspace_edit(&before, &answer["edit"]);
    assert_eq!(
        after,
        fixture_text("edit/style/imports/macro_many_lines.after.sql"),
        "{}",
        answer["report"]
    );
    assert!(
        answer["report"].as_str().unwrap().contains(
            "imports-first      2   `ref` and `source` are read in imports at the top"
        ),
        "{}",
        answer["report"]
    );
    client.shutdown();
}

fn a_subquery_with_select_distinct_becomes_a_cte() {
    let project_file = fixture_text("edit/style/dbt_s2_macro.yml");
    let model = "models/marts/call_join_probe.sql";
    let before = fixture_text("edit/style/subquery/distinct_in_a_join.before.sql");
    let mut client = Client::start(
        "distinct",
        &[("dbt_s2.yml", &project_file), (model, &before)],
        json!({}),
    );
    client.open(model);
    let answer = client.refactor_file(model);
    assert_eq!(answer["outcome"], "changes", "{answer}");
    let after = apply_workspace_edit(&before, &answer["edit"]);
    assert_eq!(
        after,
        fixture_text("edit/style/subquery/distinct_in_a_join.after.sql"),
        "{}",
        answer["report"]
    );
    client.shutdown();
}

fn hand_written_import_ctes_become_entries_of_the_call() {
    let project_file = fixture_text("edit/style/dbt_s2_macro.yml");
    let model = "models/marts/hand_another_name.sql";
    let before = fixture_text("edit/style/imports/hand_another_name.before.sql");
    let mut client = Client::start(
        "hand_imports",
        &[("dbt_s2.yml", &project_file), (model, &before)],
        json!({}),
    );
    client.open(model);
    let answer = client.refactor_file(model);
    assert_eq!(answer["outcome"], "changes", "{answer}");
    let after = apply_workspace_edit(&before, &answer["edit"]);
    assert_eq!(
        after,
        fixture_text("edit/style/imports/hand_another_name.after.sql"),
        "{}",
        answer["report"]
    );
    client.shutdown();
}

fn a_place_in_a_block_and_a_place_a_macro_writes_are_left_with_their_reasons() {
    let mut client = Client::start("left", &[], json!({}));
    client.open("models/marts/order_blocks.sql");
    let answer = client.refactor_file("models/marts/order_blocks.sql");
    assert_eq!(answer["outcome"], "changes", "{answer}");
    assert_eq!(answer["report"], golden("report", 2));
    let after = apply_workspace_edit(
        &client.text("models/marts/order_blocks.sql"),
        &answer["edit"],
    );
    // The block moved into the CTE `final` as it is, every line by one indent.
    assert!(
        after.contains(
            "        {% if target.name == 'dev' %}\n        nvl(o.amount, 0) as amount,"
        ),
        "{after}"
    );
    assert!(
        after.contains("{{ upper_status('o.status') }} as status_upper"),
        "{after}"
    );
    assert!(
        after.contains("coalesce(o.customer_id, 0) as customer_id")
            || after.contains("coalesce("),
        "{after}"
    );
    assert!(after.contains("o.status != 'cancelled'"), "{after}");
    client.shutdown();
}

fn an_open_model_gets_hints_a_lens_and_the_fixes_of_the_light_bulb() {
    let mut client = Client::start("lens", &[], json!({}));
    let text = client.open("models/marts/customer_orders.sql");
    let diagnostics =
        client.wait_for_diagnostics("models/marts/customer_orders.sql", |found| {
            found
                .iter()
                .any(|diagnostic| has_code(diagnostic, "alias-as"))
        });
    let style: Vec<&Value> = diagnostics
        .iter()
        .filter(|d| d["source"] == "dbt S2")
        .collect();
    // The cast to a date is for its author to decide: information, not a hint.
    let (hints, information): (Vec<&Value>, Vec<&Value>) =
        style.iter().partition(|d| d["severity"] == 4);
    assert_eq!(hints.len(), 18, "{style:?}");
    assert_eq!(information.len(), 1, "{style:?}");
    assert!(has_code(information[0], "cast-function"), "{information:?}");
    let lenses = client.lenses("models/marts/customer_orders.sql");
    assert!(
        lenses.contains(&"House style · 18 changes".to_string()),
        "{lenses:?}"
    );
    let coalesce = style.iter().find(|d| has_code(d, "coalesce")).unwrap();
    let fixes = client.code_actions(
        "models/marts/customer_orders.sql",
        &coalesce["range"],
        json!({"diagnostics": [coalesce]}),
    );
    assert_eq!(
        sorted(titles(&fixes)),
        [
            "Explain coalesce",
            "Fix all coalesce in this file",
            "Fix: write `coalesce`",
            "Turn off coalesce for this project (dbt_s2.yml)",
            "Turn off coalesce in this workspace's settings"
        ]
    );
    let fix = fixes
        .iter()
        .find(|action| action["title"] == "Fix: write `coalesce`")
        .unwrap();
    let all = fixes
        .iter()
        .find(|action| action["title"] == "Fix all coalesce in this file")
        .unwrap();
    let explain = fixes
        .iter()
        .find(|action| action["title"] == "Explain coalesce")
        .unwrap();
    assert_eq!(fix["kind"], "quickfix");
    let after = apply_workspace_edit(&text, &fix["edit"]);
    assert_eq!(after, text.replace("nvl(", "coalesce("));
    let everywhere = apply_workspace_edit(&text, &all["edit"]);
    assert_eq!(everywhere, text.replace("nvl(", "coalesce("));
    assert_eq!(explain["command"]["command"], "dbtS2.explainRule");
    assert_eq!(explain["command"]["arguments"], json!(["coalesce"]));
    let turn_offs: Vec<(&str, &Value)> = fixes
        .iter()
        .filter(|action| action["title"].as_str().unwrap().starts_with("Turn off"))
        .map(|action| {
            (
                action["command"]["command"].as_str().unwrap(),
                &action["command"]["arguments"],
            )
        })
        .collect();
    assert_eq!(
        turn_offs,
        [
            (
                "dbtS2.turnOffRule",
                &json!([
                    "coalesce",
                    "projectFile",
                    client.uri("models/marts/customer_orders.sql")
                ])
            ),
            (
                "dbtS2.turnOffRule",
                &json!([
                    "coalesce",
                    "workspace",
                    client.uri("models/marts/customer_orders.sql")
                ])
            ),
        ],
        "after the fixes and Explain, in this order"
    );
    let order = titles(&fixes);
    assert!(order[order.len() - 2].starts_with("Turn off"), "{order:?}");
    assert!(order[order.len() - 1].starts_with("Turn off"), "{order:?}");
    client.shutdown();
}

fn a_greyed_fix_stands_in_the_refactor_menu_with_its_reason() {
    let mut client = Client::start("greyed", &[], json!({}));
    let text = client.open("models/marts/order_blocks.sql");
    let diagnostics = client
        .wait_for_diagnostics("models/marts/order_blocks.sql", |found| {
            found.iter().filter(|d| d["source"] == "dbt S2").count() >= 3
        });
    let in_block = diagnostics
        .iter()
        .find(|d| has_code(d, "coalesce") && d["range"]["start"]["line"] == 3)
        .expect("a hint on line 4");
    let (line, character) = position_of(&text, text.find("nvl").unwrap());
    assert_eq!(
        (
            in_block["range"]["start"]["line"].as_u64(),
            in_block["range"]["start"]["character"].as_u64()
        ),
        (Some(line as u64), Some(character as u64))
    );
    let light_bulb = client.code_actions(
        "models/marts/order_blocks.sql",
        &in_block["range"],
        json!({"diagnostics": [in_block]}),
    );
    assert!(
        !titles(&light_bulb).contains(&"Fix: write `coalesce`".to_string()),
        "a fix that cannot be made is not on the light bulb: {light_bulb:?}"
    );
    let menu = client.code_actions(
        "models/marts/order_blocks.sql",
        &in_block["range"],
        json!({"diagnostics": [in_block], "only": ["refactor"]}),
    );
    let fix = menu
        .iter()
        .find(|action| action["title"] == "Fix: write `coalesce`")
        .expect("the fix in the menu");
    assert_eq!(
        fix["disabled"]["reason"],
        "`nvl` is inside a Jinja block (`{% if … %}`), which can render another text"
    );
    assert!(menu.iter().any(|action| action["title"]
        == "Refactor File to the house style"
        && action["command"]["command"] == "dbtS2.refactorFile"));
    client.shutdown();
}

fn information_for_the_author_to_decide_is_published_with_its_fixes() {
    let mut client = Client::start("decide", &[], json!({}));
    client.open("models/marts/order_checks.sql");
    let diagnostics =
        client.wait_for_diagnostics("models/marts/order_checks.sql", |found| {
            found
                .iter()
                .any(|diagnostic| has_code(diagnostic, "join-using"))
        });
    let information: Vec<&Value> = diagnostics
        .iter()
        .filter(|d| d["source"] == "dbt S2" && d["severity"] == 3)
        .collect();
    let codes: Vec<&str> = information
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        [
            "length-bytes",
            "pipes-concat",
            "avoid-function",
            "comma-join",
            "union-distinct",
            "join-using"
        ]
    );
    let union = information
        .iter()
        .find(|d| has_code(d, "union-distinct"))
        .unwrap();
    let fixes = client.code_actions(
        "models/marts/order_checks.sql",
        &union["range"],
        json!({"diagnostics": [union]}),
    );
    assert_eq!(
        sorted(titles(&fixes)),
        [
            "Explain union-distinct",
            "Turn off union-distinct for this project (dbt_s2.yml)",
            "Turn off union-distinct in this workspace's settings",
            "union all (keeps duplicate rows)",
            "union distinct (says what it does)"
        ]
    );
    client.shutdown();
}

fn a_problem_in_dbt_s2_yml_is_on_its_line_and_a_change_of_the_file_applies_on_save() {
    let mistakes =
        std::fs::read_to_string(fixtures().join("edit/style/dbt_s2_mistakes.yml"))
            .unwrap();
    let mut client =
        Client::start("project_file", &[("dbt_s2.yml", &mistakes)], json!({}));
    let problems = client.wait_for_diagnostics("dbt_s2.yml", |found| !found.is_empty());
    // Line 5's `off:` is one problem now, which says how it is written under `rules:`.
    assert_eq!(problems.len(), 14, "{problems:?}");
    let golden_text = golden("project file", 0);
    let lines: Vec<String> = problems
        .iter()
        .map(|p| {
            let (s, e) = (&p["range"]["start"], &p["range"]["end"]);
            format!(
                "{}:{}-{}:{}  {}",
                s["line"].as_u64().unwrap() + 1,
                s["character"].as_u64().unwrap() + 1,
                e["line"].as_u64().unwrap() + 1,
                e["character"].as_u64().unwrap() + 1,
                p["message"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(lines.join("\n"), golden_text);
    assert!(
        problems
            .iter()
            .all(|p| has_code(p, "style-file") && p["severity"] == 2)
    );
    // A saved file that is right: no problem, and `off` applies without a restart.
    client.open("models/marts/order_blocks.sql");
    client.wait_for_diagnostics("models/marts/order_blocks.sql", |found| {
        found.iter().any(|d| has_code(d, "coalesce"))
    });
    let right = "rules:\n  coalesce: off\n";
    std::fs::write(client.root.join("dbt_s2.yml"), right).unwrap();
    let uri = client.uri("dbt_s2.yml");
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": uri, "type": 2}]}),
    );
    client.wait_for_diagnostics("dbt_s2.yml", |found| found.is_empty());
    let now = client.wait_for_diagnostics("models/marts/order_blocks.sql", |found| {
        !found.iter().any(|d| has_code(d, "coalesce"))
    });
    assert!(now.iter().any(|d| has_code(d, "not-equal")), "{now:?}");
    client.shutdown();
}

fn the_setting_turns_off_the_findings_and_the_lens_but_not_refactor_file() {
    let mut client =
        Client::start("setting", &[], json!({"style": {"enabled": false}}));
    client.open("models/marts/customer_orders.sql");
    client.wait_for_analysis("models/marts/customer_orders.sql");
    let newest = client.newest_diagnostics("models/marts/customer_orders.sql");
    assert!(
        !newest
            .iter()
            .any(|d| d["source"] == "dbt S2" && d["code"] == "alias-as"),
        "{newest:?}"
    );
    let lenses = client.lenses("models/marts/customer_orders.sql");
    assert!(
        !lenses.iter().any(|title| title.starts_with("House style")),
        "{lenses:?}"
    );
    let answer = client.refactor_file("models/marts/customer_orders.sql");
    assert_eq!(answer["outcome"], "changes");
    client.shutdown();
}

fn explain_answers_for_a_style_rule_and_names_both_kinds_of_rule_when_it_is_unknown() {
    let mut client = Client::start("explain", &[], json!({}));
    let answer = client.request("dbtS2/explainRule", json!({"rule": "union-distinct"}));
    assert_eq!(answer["rule"], "union-distinct");
    assert!(
        answer["text"]
            .as_str()
            .unwrap()
            .starts_with("union-distinct (decide)\n\n")
    );
    let refused = client
        .try_request("dbtS2/explainRule", json!({"rule": "nothing-like-it"}))
        .unwrap_err();
    assert!(
        refused.message.contains("chunk-join") && refused.message.contains("not-equal"),
        "{}",
        refused.message
    );
    client.shutdown();
}

fn a_file_that_is_no_model_is_refused_in_the_golden_words() {
    let mut client = Client::start("not_a_model", &[], json!({}));
    let answer = client.refactor_file("macros/upper_status.sql");
    assert_eq!(answer["outcome"], "notAModel");
    assert_eq!(answer["message"], golden("messages", 5));
    assert!(answer["edit"].is_null());
    client.shutdown();
}

fn a_change_of_the_file_applies_on_save() {
    let mut client = Client::start("save", &[], json!({}));
    client.open("models/marts/customer_orders.sql");
    let before = client.refactor_file("models/marts/customer_orders.sql");
    assert!(
        before["report"]
            .as_str()
            .unwrap()
            .contains("comment-remove     1"),
        "{before}"
    );
    // The project stops asking for the comment to go, and the next answer follows at once.
    std::fs::write(client.root.join("dbt_s2.yml"), "rules:\n  alias-as: off\n")
        .unwrap();
    let uri = client.uri("dbt_s2.yml");
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": uri, "type": 2}]}),
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    let after = loop {
        let answer = client.refactor_file("models/marts/customer_orders.sql");
        if !answer["report"].as_str().unwrap().contains("alias-as") {
            break answer;
        }
        assert!(Instant::now() < deadline, "the saved file was not applied");
        std::thread::sleep(Duration::from_millis(100));
    };
    let report = after["report"].as_str().unwrap();
    assert!(!report.contains("comment-remove"), "{report}");
    assert!(!report.contains("alias-as"), "{report}");
    assert!(report.contains("Changed (9 places, 8 rules)"), "{report}");
    client.shutdown();
}

/// A model of a thousand lines, each with two places for the rules.
fn thousand_lines() -> String {
    let mut text = String::from("select\n    o.order_id,\n");
    for number in 0..995 {
        text.push_str(&format!("    nvl(o.amount, {number}) c{number:04},\n"));
    }
    text.push_str(
        "    o.status\nfrom {{ ref('stg_orders') }} o\nwhere o.status <> 'x'\n",
    );
    text
}

const DATED_MODEL: &str = "models/marts/dated.sql";

fn refactor_file_makes_a_cast_to_a_date_once_the_level_is_known_and_leaves_it_before() {
    let model =
        "select cast(o.ordered_at as date) as d\nfrom {{ ref('stg_orders') }} as o\n";
    let project_file = "rules:\n  imports-first: off\n  subquery-to-cte: off\n  final-cte: off\n  qualify-columns: off\n";
    let mut client = Client::start_with_profile(
        "dated",
        &[(DATED_MODEL, model), ("dbt_s2.yml", project_file)],
        json!({}),
        true,
        None,
    );
    client.open(DATED_MODEL);
    // No level is known yet: the cast stays, and the report says to go live once.
    let before = client.refactor_file(DATED_MODEL);
    assert_eq!(before["outcome"], "nothingToDo", "{before}");
    let report = before["report"].as_str().unwrap();
    assert!(report.contains("go live once"), "{report}");
    assert!(!report.contains("cast-operator"), "{report}");
    client.wait_for_analysis(DATED_MODEL);
    let diagnostics = client.wait_for_diagnostics(DATED_MODEL, |found| {
        found
            .iter()
            .any(|diagnostic| has_code(diagnostic, "cast-function"))
    });
    let said = diagnostics
        .iter()
        .find(|diagnostic| has_code(diagnostic, "cast-function"))
        .unwrap();
    assert!(
        said["message"].as_str().unwrap().ends_with("go live once"),
        "{said}"
    );
    // A sync keeps the level with the columns; the project is read again with it.
    keep_conversion_level(&client.root.parent().unwrap().join("cache"), "8.0");
    assert_eq!(client.request("dbtS2/reindex", Value::Null), Value::Null);
    client.wait_for_status("indexing");
    let ready = client.wait_for_status("ready");
    assert_eq!(ready["connection"]["conversionLevel"], "8.0", "{ready}");
    let after = client.refactor_file(DATED_MODEL);
    assert_eq!(after["outcome"], "changes", "{after}");
    let text = client.text(DATED_MODEL);
    assert_eq!(
        apply_workspace_edit(&text, &after["edit"]),
        "select o.ordered_at :> date as d\nfrom {{ ref('stg_orders') }} as o\n"
    );
    let report = after["report"].as_str().unwrap();
    assert!(report.contains("cast-operator"), "{report}");
    assert!(!report.contains("go live once"), "{report}");
    client.shutdown();
}

fn refactor_file_answers_a_thousand_lines_in_two_seconds_and_the_findings_do_not_wait_for_it()
 {
    let model = thousand_lines();
    assert_eq!(model.lines().count(), 1000);
    let mut client = Client::start(
        "thousand",
        &[("models/marts/thousand.sql", &model)],
        json!({}),
    );
    let opened = Instant::now();
    client.open("models/marts/thousand.sql");
    let found = client.wait_for_diagnostics("models/marts/thousand.sql", |found| {
        found
            .iter()
            .any(|diagnostic| has_code(diagnostic, "coalesce"))
    });
    let hints_after = opened.elapsed();
    let started = Instant::now();
    let answer = client.refactor_file("models/marts/thousand.sql");
    let answered = started.elapsed();
    println!(
        "1,000 lines: hints after {hints_after:?}, Refactor File answered in {answered:?}, {} findings",
        found.len()
    );
    assert_eq!(answer["outcome"], "changes", "{}", answer["report"]);
    assert_eq!(answer["places"], 1994);
    assert!(
        answered < Duration::from_secs(2),
        "Refactor File took {answered:?}"
    );
    client.shutdown();
}

fn the_lens_is_asked_for_again_when_what_the_style_finds_moves() {
    let mut client = Client::start("refresh", &[], json!({}));
    let text = client.open("models/marts/customer_orders.sql");
    client.wait_for_analysis("models/marts/customer_orders.sql");
    let after_open = client.lens_refreshes;
    assert!(
        after_open >= 1,
        "the first analysis gives the lens its count"
    );
    // The text on screen no longer has its `nvl`: one place fewer for the lens to count.
    let uri = client.uri("models/marts/customer_orders.sql");
    let changed = text.replacen("nvl(", "coalesce(", 1);
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2},
               "contentChanges": [{"text": changed}]}),
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    while client.lens_refreshes == after_open {
        assert!(
            Instant::now() < deadline,
            "the lens was not asked for again"
        );
        client.receive();
    }
    assert_eq!(
        client
            .lenses("models/marts/customer_orders.sql")
            .iter()
            .filter(|t| t.starts_with("House style"))
            .count(),
        1
    );
    client.shutdown();
}

// ---- the rules of a project: the settings and the project file as places ------------

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

/// A fenced block of a section of `fixtures/edit/goldens/rules.md`; a `## ` line inside a
/// fence is part of the block.
fn rules_golden(section: &str, index: usize) -> String {
    let text = fixture_text("edit/goldens/rules.md");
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

/// The scopes of the settings of shop, as the extension sends them.
fn shop_settings() -> Value {
    let user: Value =
        serde_json::from_str(&fixture_text("edit/rules/shop_user_settings.json"))
            .unwrap();
    let workspace = s2_refactor::read_settings_json(
        &fixtures().join("edit/rules/shop_workspace_settings.json"),
    )
    .unwrap();
    json!({"user": user, "workspace": workspace})
}

fn start_shop(name: &str) -> Client {
    let file = fixture_text("edit/rules/shop_dbt_s2.yml");
    Client::start_with_options(
        name,
        &[("dbt_s2.yml", &file)],
        json!({ "rules": shop_settings() }),
    )
}

fn has_style_lens(lenses: &[String], count: usize) -> bool {
    lenses.contains(&s2_refactor::describe_style_lens(count))
}

/// Refactor File's report, asked again until `wanted` holds or a minute passed.
fn wait_for_report(client: &mut Client, wanted: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let answer = client.refactor_file(CUSTOMER_ORDERS);
        let report = answer["report"].as_str().unwrap_or_default().to_string();
        if wanted(&report) {
            return report;
        }
        assert!(Instant::now() < deadline, "not in force: {report}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn was_read_again(client: &Client, after: usize) -> bool {
    client.notifications[after..]
        .iter()
        .any(|note| note.method == "dbtS2/status" && note.params["phase"] == "indexing")
}

fn a_change_of_a_rule_setting_is_in_force_without_a_restart() {
    let mut client = Client::start("rule_setting", &[], json!({}));
    client.open(CUSTOMER_ORDERS);
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        found.iter().any(|d| has_code(d, "alias-as"))
    });
    assert!(has_style_lens(&client.lenses(CUSTOMER_ORDERS), 18));
    let seen = client.notifications.len();
    let started = Instant::now();
    client.notify(
        "dbtS2/rulesOptions",
        json!({"user": {}, "workspace": {"dbtS2.rules": {"alias-as": "off"}}}),
    );
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        !found.iter().any(|d| has_code(d, "alias-as"))
            && found.iter().any(|d| has_code(d, "coalesce"))
    });
    let taken = started.elapsed();
    println!(
        "    the hints of alias-as went {} ms after the setting changed",
        taken.as_millis()
    );
    assert!(taken < Duration::from_secs(2), "{} ms", taken.as_millis());
    assert!(
        has_style_lens(&client.lenses(CUSTOMER_ORDERS), 10),
        "18 less 8"
    );
    let report = wait_for_report(&mut client, |report| !report.contains("alias-as"));
    assert!(report.contains("coalesce"), "{report}");
    assert!(!was_read_again(&client, seen), "nothing is compiled again");
    client.shutdown();
}

fn a_change_of_the_project_file_is_in_force_without_a_restart() {
    let mut client = Client::start("rule_file", &[], json!({}));
    client.open(CUSTOMER_ORDERS);
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        found.iter().any(|d| has_code(d, "join-type"))
    });
    let seen = client.notifications.len();
    let file = format!("{}rules:\n  join-type: off\n", client.text("dbt_s2.yml"));
    std::fs::write(client.root.join("dbt_s2.yml"), file).unwrap();
    let uri = client.uri("dbt_s2.yml");
    let started = Instant::now();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": uri, "type": 2}]}),
    );
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        !found.iter().any(|d| has_code(d, "join-type"))
            && found.iter().any(|d| has_code(d, "alias-as"))
    });
    let taken = started.elapsed();
    println!(
        "    the hint of join-type went {} ms after the file was saved",
        taken.as_millis()
    );
    assert!(taken < Duration::from_secs(2), "{} ms", taken.as_millis());
    assert!(has_style_lens(&client.lenses(CUSTOMER_ORDERS), 17));
    let report = wait_for_report(&mut client, |report| !report.contains("join-type"));
    assert!(
        report.contains("comment-remove"),
        "the rest of the file applies: {report}"
    );
    assert!(!was_read_again(&client, seen), "nothing is compiled again");
    client.shutdown();
}

fn refactor_file_leaves_out_a_rule_that_is_off_where_it_counts() {
    let file = "rules:\n  join-type: on\n";
    let user = json!({
        "dbtS2.rules": {"join-type": "off"},
        "dbtS2.lint.disabledRules": ["coalesce"]
    });
    let mut client = Client::start_with_options(
        "where_it_counts",
        &[("dbt_s2.yml", file)],
        json!({"rules": {"user": user, "workspace": {}}}),
    );
    let report = client.refactor_file(CUSTOMER_ORDERS)["report"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        report.contains("join-type"),
        "the file wins over the user: {report}"
    );
    assert!(
        !report.contains("coalesce"),
        "the user's deprecated list holds: {report}"
    );
    client.notify(
        "dbtS2/rulesOptions",
        json!({"user": user, "workspace": {"dbtS2.rules": {"join-type": "off"}}}),
    );
    let report = wait_for_report(&mut client, |report| !report.contains("join-type"));
    assert!(!report.contains("coalesce"), "{report}");
    let after = client.refactor_file(CUSTOMER_ORDERS);
    let text = apply_workspace_edit(&client.text(CUSTOMER_ORDERS), &after["edit"]);
    assert!(!text.contains("inner join"), "{text}");
    assert!(text.contains("nvl("), "{text}");
    client.shutdown();
}

fn show_rules_matches_its_golden() {
    let mut client = start_shop("show_rules");
    let shown = client.request("dbtS2/showRules", json!(null));
    assert_eq!(shown["title"], "Rules of style_vault");
    assert_eq!(
        shown["markdown"].as_str().unwrap().trim_end(),
        rules_golden("show rules", 0)
    );
    let starter = client.request("dbtS2/projectFileStarter", json!(null));
    let existing = starter["existing"].as_str().expect("the file is there");
    assert!(existing.ends_with("/dbt_s2.yml"), "{existing}");
    client.shutdown();
}

/// The edit `dbtS2/turnOffRule` answers, made on the saved file.
fn apply_turn_off(client: &mut Client, rule: &str) -> (String, String) {
    let answer = client.request("dbtS2/turnOffRule", json!({"rule": rule}));
    let edit = &answer["edit"];
    assert!(
        edit["uri"].as_str().unwrap().ends_with("/dbt_s2.yml"),
        "{edit}"
    );
    let created = answer["createsTheFile"].as_bool().unwrap();
    let before = match created {
        true => String::new(),
        false => client.text("dbt_s2.yml"),
    };
    let at = |end: &Value| {
        offset_of(
            &before,
            end["line"].as_u64().unwrap() as u32,
            end["character"].as_u64().unwrap() as u32,
        )
    };
    let (start, end) = (at(&edit["range"]["start"]), at(&edit["range"]["end"]));
    let after = format!(
        "{}{}{}",
        &before[..start],
        edit["newText"].as_str().unwrap(),
        &before[end..]
    );
    (before, after)
}

fn turn_off_for_this_project_writes_one_line_and_keeps_the_rest() {
    let mut client = Client::start("turn_off", &[], json!({}));
    client.open(CUSTOMER_ORDERS);
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        found.iter().any(|d| has_code(d, "join-type"))
    });
    // The file has no `rules:`: it gets them at its end, and every line stays.
    let (before, after) = apply_turn_off(&mut client, "join-type");
    assert_eq!(after, format!("{before}\nrules:\n  join-type: off\n"));
    std::fs::write(client.root.join("dbt_s2.yml"), &after).unwrap();
    let uri = client.uri("dbt_s2.yml");
    let seen = client.notifications.len();
    let started = Instant::now();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": uri, "type": 2}]}),
    );
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        !found.iter().any(|d| has_code(d, "join-type"))
            && found.iter().any(|d| has_code(d, "alias-as"))
    });
    println!(
        "    the hint of join-type went {} ms after the file was saved",
        started.elapsed().as_millis()
    );
    assert!(!was_read_again(&client, seen), "nothing is compiled again");
    // A second rule: one line under `rules:`, in the indent of the first.
    let (before, after) = apply_turn_off(&mut client, "coalesce");
    assert_eq!(
        after,
        before.replacen("rules:\n", "rules:\n  coalesce: off\n", 1)
    );
    assert_eq!(after.lines().count(), before.lines().count() + 1);
    // A rule the file names already changes its word.
    std::fs::write(
        client.root.join("dbt_s2.yml"),
        "rules:\n  alias-as: on # the team's\n",
    )
    .unwrap();
    let (_, after) = apply_turn_off(&mut client, "alias-as");
    assert_eq!(after, "rules:\n  alias-as: off # the team's\n");
    // Without the file, the edit is the file.
    std::fs::remove_file(client.root.join("dbt_s2.yml")).unwrap();
    let answer = client.request("dbtS2/turnOffRule", json!({"rule": "join-type"}));
    assert_eq!(answer["createsTheFile"], true);
    assert_eq!(
        answer["edit"]["newText"],
        "# dbt S2: the checks and the house style of this project.\nrules:\n  join-type: off\n"
    );
    let error = client
        .try_request("dbtS2/turnOffRule", json!({"rule": "join-typo"}))
        .unwrap_err();
    assert!(error.message.contains("unknown rule"), "{}", error.message);
    client.shutdown();
}

fn a_turn_off_is_refused_while_the_open_project_file_differs_from_the_saved_one() {
    let saved = "rules:\n  alias-as: on\n";
    let mut client = Client::start_with_options(
        "turn_off_unsaved",
        &[("dbt_s2.yml", saved)],
        json!({}),
    );
    let uri = client.uri("dbt_s2.yml");
    client.open("dbt_s2.yml");
    // Open and as saved: the edit is planned, and is made on this text.
    let (before, after) = apply_turn_off(&mut client, "coalesce");
    assert_eq!(after, "rules:\n  coalesce: off\n  alias-as: on\n");
    assert_eq!(before, saved);
    // The same file with a line typed above `rules:` and not saved: the lines of the
    // plan are those of the saved text, so nothing is planned.
    let typed = format!("# a line typed, not saved\n{saved}");
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2},
               "contentChanges": [{"text": typed}]}),
    );
    let error = client
        .try_request("dbtS2/turnOffRule", json!({"rule": "coalesce"}))
        .unwrap_err();
    assert!(error.message.contains("not saved"), "{}", error.message);
    assert_eq!(client.text("dbt_s2.yml"), saved, "the file was not touched");
    // Saved: the file and the text on screen are the same again.
    std::fs::write(client.root.join("dbt_s2.yml"), &typed).unwrap();
    let answer = client.request("dbtS2/turnOffRule", json!({"rule": "coalesce"}));
    assert_eq!(answer["edit"]["newText"], "  coalesce: off\n");
    // A byte order mark is no difference: the editor does not hold it.
    let with_mark = format!("\u{feff}{typed}");
    std::fs::write(client.root.join("dbt_s2.yml"), with_mark).unwrap();
    client.request("dbtS2/turnOffRule", json!({"rule": "coalesce"}));
    client.shutdown();
}

/// The sentences of `dbtS2/settingChangesNothing` told so far.
fn said_that_nothing_changes(client: &Client) -> Vec<String> {
    client
        .notifications
        .iter()
        .filter(|note| note.method == "dbtS2/settingChangesNothing")
        .map(|note| note.params["message"].as_str().unwrap().to_string())
        .collect()
}

fn a_setting_that_a_more_specific_place_overrules_is_said_once() {
    let mut client = Client::start_with_options(
        "changes_nothing",
        &[("dbt_s2.yml", "rules:\n  coalesce: on\n")],
        json!({}),
    );
    client.open(CUSTOMER_ORDERS);
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        found.iter().any(|d| has_code(d, "coalesce"))
    });
    assert_eq!(
        said_that_nothing_changes(&client),
        Vec::<String>::new(),
        "reading the project is nobody's change"
    );
    let user = json!({"dbtS2.rules": {"coalesce": "off"}});
    client.notify("dbtS2/rulesOptions", json!({"user": user, "workspace": {}}));
    let deadline = Instant::now() + Duration::from_secs(30);
    while said_that_nothing_changes(&client).is_empty() {
        assert!(Instant::now() < deadline, "nothing was said");
        client.receive();
    }
    let said = said_that_nothing_changes(&client);
    assert_eq!(
        said,
        [
            "`coalesce` stays on in style_vault: dbt_s2.yml names it, and the project file wins over your user settings."
        ]
    );
    // The same settings again are no change.
    client.notify("dbtS2/rulesOptions", json!({"user": user, "workspace": {}}));
    // A change of the winner's own place changes something: nothing is said of it.
    client.notify(
        "dbtS2/rulesOptions",
        json!({"user": user, "workspace": {"dbtS2.rules": {"coalesce": "off"}}}),
    );
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        !found.iter().any(|d| has_code(d, "coalesce"))
    });
    assert_eq!(said_that_nothing_changes(&client), said);
    client.shutdown();
}

fn explain_ends_with_the_state_and_its_place() {
    let mut client = start_shop("explain_state");
    for (rule, index) in [("select-star", 0), ("alias-as", 1), ("not-equal", 2)] {
        let answer = client.request("dbtS2/explainRule", json!({"rule": rule}));
        let text = answer["text"].as_str().unwrap();
        let ending = rules_golden("explain", index);
        assert!(text.ends_with(&format!("\n\n{ending}")), "{rule}: {text}");
    }
    client.shutdown();
}

/// A model with a call that one rule of the project rewrites, one that another only
/// finds, and one that a rule of the project would find but the model allows.
const PROBE_MODEL: &str = "models/marts/probe.sql";
const PROBE_TEXT: &str = "select o.order_id, ifnull(o.amount, 0) as amount, now() as loaded_at\nfrom {{ ref('stg_orders') }} as o\n";
const PROBE_RULES: &str = "style:
  custom_rules:
    - id: prefer-coalesce
      summary: \"write `coalesce` for `ifnull`\"
      match: \"ifnull($a, $b)\"
      replace: \"coalesce($a, $b)\"
      because: \"one spelling of the null default\"
    - id: no-now
      summary: \"models do not read the clock\"
      match: \"now()\"
      because: \"a model that reads the clock is not repeatable\"
";

fn lsp_publishes_diagnostics_quick_fixes_and_explain_for_custom_rules() {
    let mut client = Client::start(
        "custom_rules",
        &[("dbt_s2.yml", PROBE_RULES), (PROBE_MODEL, PROBE_TEXT)],
        json!({}),
    );
    client.open(PROBE_MODEL);
    let found = client.wait_for_diagnostics(PROBE_MODEL, |found| {
        found.iter().any(|d| has_code(d, "no-now"))
    });
    // A rule that rewrites is a hint where it applies; one that only finds is for the
    // author to decide.
    let rewrites = found
        .iter()
        .find(|d| has_code(d, "prefer-coalesce"))
        .expect("the rule that rewrites");
    let finds = found
        .iter()
        .find(|d| has_code(d, "no-now"))
        .expect("the rule that finds");
    assert_eq!(rewrites["severity"], 4, "{rewrites}");
    assert_eq!(finds["severity"], 3, "{finds}");
    assert_eq!(rewrites["source"], "dbt S2");
    assert!(
        finds["message"].as_str().unwrap().contains("clock"),
        "{finds}"
    );
    // The light bulb: the fix, then the explanation, then the two ways to turn it off.
    let actions = client.code_actions(
        PROBE_MODEL,
        &rewrites["range"],
        json!({"diagnostics": [rewrites]}),
    );
    let shown = titles(&actions);
    assert!(
        shown.iter().any(|title| title.starts_with("Fix: ")),
        "{shown:?}"
    );
    for wanted in [
        "Explain prefer-coalesce",
        "Turn off prefer-coalesce for this project (dbt_s2.yml)",
        "Turn off prefer-coalesce in this workspace's settings",
    ] {
        assert!(shown.iter().any(|title| title == wanted), "{shown:?}");
    }
    // The rule that only finds offers its own proven rewrite or nothing, never a
    // fix of the whole file; it can still be explained and turned off.
    let actions = client.code_actions(
        PROBE_MODEL,
        &finds["range"],
        json!({"diagnostics": [finds]}),
    );
    let shown = titles(&actions);
    assert!(
        shown.iter().any(|title| title == "Explain no-now"),
        "{shown:?}"
    );
    // What the project file says about a rule that is its own.
    let explained =
        client.request("dbtS2/explainRule", json!({"rule": "prefer-coalesce"}));
    assert_eq!(explained["rule"], "prefer-coalesce");
    let text = explained["text"].as_str().unwrap();
    assert!(
        text.starts_with("prefer-coalesce (rule of this project)"),
        "{text}"
    );
    assert!(
        text.ends_with("`prefer-coalesce` is on, as the project defines it: no place names its state."),
        "{text}"
    );
    let refused = client
        .try_request("dbtS2/explainRule", json!({"rule": "no-such-rule"}))
        .unwrap_err();
    assert!(
        refused.message.contains("prefer-coalesce")
            && refused.message.contains("no-now"),
        "the rules of the project are named: {}",
        refused.message
    );
    // Turn off writes `off` under `rules:` for it, and the finding goes.
    let (before, after) = apply_turn_off(&mut client, "no-now");
    assert_eq!(after, format!("{before}\nrules:\n  no-now: off\n"));
    std::fs::write(client.root.join("dbt_s2.yml"), &after).unwrap();
    let uri = client.uri("dbt_s2.yml");
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": uri, "type": 2}]}),
    );
    client.wait_for_diagnostics(PROBE_MODEL, |found| {
        !found.iter().any(|d| has_code(d, "no-now"))
            && found.iter().any(|d| has_code(d, "prefer-coalesce"))
    });
    // Refactor File applies the rule that rewrites, and reports it apart.
    let answer = client.refactor_file(PROBE_MODEL);
    assert_eq!(answer["outcome"], "changes", "{answer}");
    let report = answer["report"].as_str().unwrap();
    assert!(report.contains("By project-defined rules"), "{report}");
    assert!(report.contains("prefer-coalesce"), "{report}");
    // A model that allows a rule is left alone by it.
    let allowing = format!(
        "{{{{ config(meta={{'dbt_s2': {{'allow': ['prefer-coalesce']}}}}) }}}}\n{PROBE_TEXT}"
    );
    client.shutdown();
    let mut client = Client::start(
        "custom_rules_allowed",
        &[("dbt_s2.yml", PROBE_RULES), (PROBE_MODEL, &allowing)],
        json!({}),
    );
    client.open(PROBE_MODEL);
    let found = client.wait_for_diagnostics(PROBE_MODEL, |found| {
        found.iter().any(|d| has_code(d, "no-now"))
    });
    assert!(
        !found.iter().any(|d| has_code(d, "prefer-coalesce")),
        "{found:?}"
    );
    client.shutdown();
}

fn lsp_reloads_rules_when_an_extended_yaml_file_changes() {
    // The repository holds the project and a folder beside it: `.git` makes the
    // boundary, and the extended file stands outside the project's own folder.
    let mut client = Client::start(
        "extends_reload",
        &[
            ("../.git/HEAD", "ref: refs/heads/main\n"),
            ("../shared/team.yml", "rules:\n  join-type: off\n"),
            ("dbt_s2.yml", "extends:\n  - ../shared/team.yml\n"),
        ],
        json!({}),
    );
    let shared = client.root.parent().unwrap().join("shared");
    let team = shared.join("team.yml");
    let team_uri = format!("file://{}", team.display());
    // The client is asked to watch the file, which the project's own watcher cannot see.
    let watched = client.registrations.concat_registered_watchers();
    assert!(
        watched.iter().any(|watcher| {
            watcher["globPattern"]["pattern"] == "team.yml"
                && watcher["globPattern"]["baseUri"]
                    == format!("file://{}", shared.canonicalize().unwrap().display())
        }),
        "{:?}",
        client.registrations
    );
    client.open(CUSTOMER_ORDERS);
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        !found.iter().any(|d| has_code(d, "join-type"))
            && found.iter().any(|d| has_code(d, "alias-as"))
    });
    let change = |client: &mut Client, kind: u32| {
        client.notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes": [{"uri": team_uri, "type": kind}]}),
        );
    };
    let seen = client.notifications.len();
    // A change of the extended file applies without a restart.
    std::fs::write(&team, "rules:\n  alias-as: off\n").unwrap();
    change(&mut client, 2);
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        found.iter().any(|d| has_code(d, "join-type"))
            && !found.iter().any(|d| has_code(d, "alias-as"))
    });
    assert!(!was_read_again(&client, seen), "nothing is compiled again");
    // A file that is gone is a problem on the `extends` line of the file that names it,
    // and the rules are those of the rest.
    std::fs::remove_file(&team).unwrap();
    change(&mut client, 3);
    let problems = client.wait_for_diagnostics("dbt_s2.yml", |found| !found.is_empty());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(has_code(&problems[0], "style-file"), "{problems:?}");
    assert_eq!(problems[0]["range"]["start"]["line"], 1, "{problems:?}");
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        found.iter().any(|d| has_code(d, "join-type"))
            && found.iter().any(|d| has_code(d, "alias-as"))
    });
    // Created again, it is in force again, and the problem is gone.
    std::fs::write(&team, "rules:\n  join-type: off\n").unwrap();
    change(&mut client, 1);
    client.wait_for_diagnostics("dbt_s2.yml", |found| found.is_empty());
    client.wait_for_diagnostics(CUSTOMER_ORDERS, |found| {
        !found.iter().any(|d| has_code(d, "join-type"))
            && found.iter().any(|d| has_code(d, "alias-as"))
    });
    // A mistake inside it is shown on the line that extends it, with the file's name.
    std::fs::write(&team, "rules:\n  join-type: maybe\n").unwrap();
    change(&mut client, 2);
    let problems = client.wait_for_diagnostics("dbt_s2.yml", |found| !found.is_empty());
    assert_eq!(problems[0]["range"]["start"]["line"], 1, "{problems:?}");
    assert!(
        problems[0]["message"]
            .as_str()
            .unwrap()
            .contains("team.yml"),
        "{problems:?}"
    );
    client.shutdown();
}

trait Registered {
    fn concat_registered_watchers(&self) -> Vec<Value>;
}

impl Registered for Vec<Value> {
    /// The watchers of every registration of `workspace/didChangeWatchedFiles`.
    fn concat_registered_watchers(&self) -> Vec<Value> {
        self.iter()
            .flat_map(|params| {
                params["registrations"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .filter(|registration| {
                registration["method"] == "workspace/didChangeWatchedFiles"
            })
            .flat_map(|registration| {
                registration["registerOptions"]["watchers"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }
}
