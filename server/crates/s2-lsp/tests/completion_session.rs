//! Scripted LSP sessions for completion and signature help, against
//! `fixtures/lint_vault` and `live_shop` and the lists of
//! `fixtures/edit/goldens/completions.md`; the test plays the client.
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

use lsp_server::{Message, Notification, Request, RequestId, Response};
use s2_engine::{EngineOptions, EnvPlaceholder, gather_offline_environment};
use serde_json::{Value, json};

#[path = "support/generated.rs"]
mod generated;

static PLACEHOLDERS: OnceLock<Vec<EnvPlaceholder>> = OnceLock::new();

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
    (
        "every_place_of_a_text_with_wide_characters_gets_an_answer",
        every_place_of_a_text_with_wide_characters_gets_an_answer,
    ),
    (
        "a_card_has_no_stale_line_while_the_file_is_mid_typing",
        a_card_has_no_stale_line_while_the_file_is_mid_typing,
    ),
    (
        "scratch_sql_gets_completion_and_errors",
        scratch_sql_gets_completion_and_errors,
    ),
    (
        "signature_help_marks_the_argument_under_the_cursor",
        signature_help_marks_the_argument_under_the_cursor,
    ),
    ("signature_help_of_a_macro", signature_help_of_a_macro),
    (
        "yaml_columns_are_offered_under_columns",
        yaml_columns_are_offered_under_columns,
    ),
    (
        "the_list_before_an_analysis_equals_the_list_after_it",
        the_list_before_an_analysis_equals_the_list_after_it,
    ),
    (
        "a_list_is_answered_while_a_file_is_being_analysed",
        a_list_is_answered_while_a_file_is_being_analysed,
    ),
    (
        "completion_is_answered_while_an_index_runs",
        completion_is_answered_while_an_index_runs,
    ),
    (
        "a_model_saved_a_moment_ago_is_offered",
        a_model_saved_a_moment_ago_is_offered,
    ),
    (
        "a_new_model_file_is_offered_after_its_first_save",
        a_new_model_file_is_offered_after_its_first_save,
    ),
    (
        "completion_answers_in_time_on_a_large_model",
        completion_answers_in_time_on_a_large_model,
    ),
    (
        "an_item_replaces_what_was_typed",
        an_item_replaces_what_was_typed,
    ),
    (
        "choosing_a_model_opens_nothing_more_and_ref_opens_its_names",
        choosing_a_model_opens_nothing_more_and_ref_opens_its_names,
    ),
    ("a_keyword_has_no_card", a_keyword_has_no_card),
    (
        "the_card_of_an_item_is_the_card_of_its_hover",
        the_card_of_an_item_is_the_card_of_its_hover,
    ),
    (
        "models_are_table_names_in_scratch_sql_and_when_the_option_is_off",
        models_are_table_names_in_scratch_sql_and_when_the_option_is_off,
    ),
    (
        "a_space_after_a_column_opens_nothing",
        a_space_after_a_column_opens_nothing,
    ),
    ("ctrl_space_always_answers", ctrl_space_always_answers),
    (
        "nothing_is_offered_inside_a_string_or_a_comment",
        nothing_is_offered_inside_a_string_or_a_comment,
    ),
    (
        "an_item_keeps_the_order_of_the_list",
        an_item_keeps_the_order_of_the_list,
    ),
    (
        "the_card_of_an_item_shows_no_value_of_the_environment",
        the_card_of_an_item_shows_no_value_of_the_environment,
    ),
    (
        "a_column_with_a_dollar_and_a_digit_is_plain_text",
        a_column_with_a_dollar_and_a_digit_is_plain_text,
    ),
    (
        "every_golden_list_is_the_editors_list",
        every_golden_list_is_the_editors_list,
    ),
    (
        "every_golden_list_of_live_shop_is_the_editors_list",
        every_golden_list_of_live_shop_is_the_editors_list,
    ),
];

fn main() {
    let mut placeholders = Vec::new();
    for fixture in ["lint_vault", "live_shop"] {
        let found = gather_offline_environment(&EngineOptions::for_project(
            &fixtures().join(fixture),
        ))
        .expect("fixture environment");
        placeholders.extend(found);
    }
    for placeholder in &placeholders {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    PLACEHOLDERS.set(placeholders).unwrap();
    // SAFETY: no other thread exists yet.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("DBT_S2_ITEM_TOKEN", ITEM_TOKEN)
    };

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

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-completion-tests-{}", std::process::id()))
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

/// The fenced blocks of one section of `completions.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text = std::fs::read_to_string(fixtures().join("edit/goldens/completions.md"))
        .unwrap();
    let section_text = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section_text = section_text.split("\n## ").next().unwrap();
    section_text
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

/// A column in UTF-16 units, as the editor counts.
fn position_of(text: &str, offset: usize) -> (u32, u32) {
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |found| found + 1);
    (line, before[line_start..].encode_utf16().count() as u32)
}

/// `▮` marks the cursor in a text; the text without it and the offset.
fn split_cursor(text: &str) -> (String, usize) {
    let offset = text.find('▮').expect("a cursor");
    (text.replacen('▮', "", 1), offset)
}

struct Client {
    root: PathBuf,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
    notifications: Vec<Notification>,
    responses: Vec<Response>,
    server: Option<JoinHandle<()>>,
}

impl Client {
    /// A ready session on a fresh copy of the fixture.
    fn start(name: &str, fixture: &str, extra_files: &[(&str, &str)]) -> Client {
        Client::start_with(name, fixture, extra_files, json!({}))
    }

    fn start_with(
        name: &str,
        fixture: &str,
        extra_files: &[(&str, &str)],
        options: Value,
    ) -> Client {
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        copy_directory(&fixtures().join(fixture), &project);
        for (path, text) in extra_files {
            let path = project.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Client::start_in(&scratch, &project, options)
    }

    fn start_in(scratch: &Path, project: &Path, options: Value) -> Client {
        let mut client = Client::connect_in(scratch, project, options);
        client.wait_for_status("ready");
        client
    }

    /// Initialised, the project not read yet.
    fn connect_in(scratch: &Path, project: &Path, options: Value) -> Client {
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
            .set_read_timeout(Some(Duration::from_secs(240)))
            .unwrap();
        let mut client = Client {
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
        for (key, value) in options.as_object().into_iter().flatten() {
            initialization[key] = value.clone();
        }
        client.request(
            "initialize",
            json!({"processId": null, "rootUri": null, "capabilities": {},
                   "initializationOptions": initialization}),
        );
        client.notify("initialized", json!({}));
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

    fn response(&mut self, id: &RequestId) -> Response {
        loop {
            if let Some(position) =
                self.responses.iter().position(|found| found.id == *id)
            {
                return self.responses.remove(position);
            }
            self.receive();
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params);
        match self.response(&id).response_result {
            Ok(result) => result,
            Err(error) => panic!("{method} failed: {}", error.message),
        }
    }

    fn wait_for_status(&mut self, phase: &str) {
        let deadline = Instant::now() + Duration::from_secs(120);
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

    fn open(&mut self, relative: &str, text: &str) {
        self.open_as(relative, "jinja-sql", text);
    }

    fn open_as(&mut self, relative: &str, language: &str, text: &str) {
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": language,
                                    "version": 1, "text": text}}),
        );
    }

    fn change(&mut self, relative: &str, version: i32, text: &str) {
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": version},
                   "contentChanges": [{"text": text}]}),
        );
    }

    fn text_analysed(&mut self, relative: &str, version: i32) -> String {
        let uri = self.uri(relative);
        loop {
            let found = self.notifications.iter().find(|note| {
                note.method == "dbtS2/textAnalysed"
                    && note.params["uri"] == uri.as_str()
                    && note.params["version"] == version
            });
            if let Some(note) = found {
                return note.params["outcome"].as_str().unwrap().to_string();
            }
            self.receive();
        }
    }

    /// The items of `textDocument/completion` at `▮` in `text_with_cursor`, as the
    /// golden prints them, in the order the editor keeps (`sortText`).
    fn complete(&mut self, relative: &str, text_with_cursor: &str) -> Vec<String> {
        self.complete_by(relative, text_with_cursor, json!({"triggerKind": 1}))
    }

    fn complete_by(
        &mut self,
        relative: &str,
        text_with_cursor: &str,
        context: Value,
    ) -> Vec<String> {
        let answer = self.ask_completion(relative, text_with_cursor, context);
        describe_items(&answer)
    }

    /// The answer of `textDocument/completion` as the editor receives it.
    fn ask_completion(
        &mut self,
        relative: &str,
        text_with_cursor: &str,
        context: Value,
    ) -> Value {
        let (text, offset) = split_cursor(text_with_cursor);
        let (line, character) = position_of(&text, offset);
        self.request(
            "textDocument/completion",
            json!({"textDocument": {"uri": self.uri(relative)},
                   "position": {"line": line, "character": character},
                   "context": context}),
        )
    }

    /// The items in the order the server sent them.
    fn items_at(&mut self, relative: &str, text_with_cursor: &str) -> Vec<Value> {
        let answer =
            self.ask_completion(relative, text_with_cursor, json!({"triggerKind": 1}));
        answer["items"].as_array().unwrap().clone()
    }

    /// The diagnostics published for the file once one of them has `code`.
    fn diagnostics_with(&mut self, relative: &str, code: &str) -> Vec<Value> {
        let uri = self.uri(relative);
        loop {
            let found = self
                .notifications
                .iter()
                .rev()
                .filter(|note| {
                    note.method == "textDocument/publishDiagnostics"
                        && note.params["uri"] == uri.as_str()
                })
                .find_map(|note| {
                    let all = note.params["diagnostics"].as_array()?;
                    all.iter()
                        .any(|diagnostic| diagnostic["code"] == code)
                        .then(|| all.clone())
                });
            if let Some(found) = found {
                return found;
            }
            self.receive();
        }
    }

    /// The documentation `completionItem/resolve` adds to an item.
    fn resolve_card(&mut self, item: &Value) -> Option<String> {
        let resolved = self.request("completionItem/resolve", item.clone());
        resolved["documentation"]["value"]
            .as_str()
            .map(str::to_string)
    }

    fn hover_in(
        &mut self,
        relative: &str,
        text: &str,
        needle: &str,
        shift: usize,
    ) -> Option<String> {
        let offset = text
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} in {relative}"))
            + shift;
        let (line, character) = position_of(text, offset);
        let found = self.request(
            "textDocument/hover",
            json!({"textDocument": {"uri": self.uri(relative)},
                   "position": {"line": line, "character": character}}),
        );
        found["contents"]["value"].as_str().map(str::to_string)
    }

    /// The label and documentation lines, and the parameter marked, of the signature
    /// help at `▮`.
    fn signature(
        &mut self,
        relative: &str,
        text_with_cursor: &str,
    ) -> Option<(String, String)> {
        let (text, offset) = split_cursor(text_with_cursor);
        let (line, character) = position_of(&text, offset);
        let answer = self.request(
            "textDocument/signatureHelp",
            json!({"textDocument": {"uri": self.uri(relative)},
                   "position": {"line": line, "character": character}}),
        );
        let signature = answer["signatures"].get(0)?;
        let label = signature["label"].as_str().unwrap();
        let mut shown = label.to_string();
        if let Some(documentation) = signature["documentation"].as_str() {
            shown = format!("{shown}\n{documentation}");
        }
        let active = signature["activeParameter"].as_u64()? as usize;
        let marked = signature["parameters"][active]["label"].as_array()?;
        let units: Vec<u16> = label.encode_utf16().collect();
        let (from, to) = (marked[0].as_u64()? as usize, marked[1].as_u64()? as usize);
        Some((shown, String::from_utf16(&units[from..to]).unwrap()))
    }

    /// Opens (or changes) the file to the typed text, then asks.
    fn type_and_complete(
        &mut self,
        relative: &str,
        version: i32,
        text_with_cursor: &str,
    ) -> Vec<String> {
        let (text, _) = split_cursor(text_with_cursor);
        match version {
            1 => self.open(relative, &text),
            _ => self.change(relative, version, &text),
        }
        self.complete(relative, text_with_cursor)
    }

    fn shutdown(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
    }
}

/// `label | grey | inserted` per item, in the order of `sortText`.
fn describe_items(answer: &Value) -> Vec<String> {
    let mut items: Vec<&Value> = answer["items"]
        .as_array()
        .unwrap_or_else(|| panic!("no items in {answer}"))
        .iter()
        .collect();
    items.sort_by_key(|item| item["sortText"].as_str().unwrap_or_default().to_string());
    items
        .iter()
        .map(|item| {
            let label = item["label"].as_str().unwrap();
            let mut parts = vec![label];
            if let Some(grey) = item["labelDetails"]["description"].as_str() {
                parts.push(grey);
            }
            let inserted = item["textEdit"]["newText"].as_str().unwrap_or(label);
            if inserted != label {
                parts.push(inserted);
            }
            parts.join(" | ")
        })
        .collect()
}

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";
/// A variable the project reads with `env_var`: no card shows its value.
const ITEM_TOKEN: &str = "tok-item-27182818";
const SCRATCH: &str = "scratch.sql";

fn template_lines(client: &Client, relative: &str) -> Vec<String> {
    client.text(relative).lines().map(str::to_string).collect()
}

/// Line numbers count from 1, as the golden does.
fn insert_after(mut lines: Vec<String>, line: usize, new: &[&str]) -> Vec<String> {
    for (offset, text) in new.iter().enumerate() {
        lines.insert(line + offset, text.to_string());
    }
    lines
}

fn replace_line(mut lines: Vec<String>, line: usize, text: &str) -> Vec<String> {
    lines[line - 1] = text.to_string();
    lines
}

#[derive(Clone, Copy)]
enum Compare {
    Whole,
    StartsWith,
    EndsWith,
}

fn assert_golden(section: &str, block: usize, how: Compare, actual: &[String]) {
    let golden = &golden_blocks(section)[block];
    let count = golden.lines().count();
    let shown = match how {
        Compare::Whole => actual,
        Compare::StartsWith => &actual[..count.min(actual.len())],
        Compare::EndsWith => &actual[actual.len().saturating_sub(count)..],
    };
    assert_eq!(shown.join("\n"), *golden, "{section}, block {block}");
}

/// The file as it was saved is analysed; then the typed text is asked about right
/// after the key, and again once it is analysed: both are the golden's list.
fn assert_before_and_after(
    client: &mut Client,
    version: &mut i32,
    relative: &str,
    saved: &str,
    lines: &[String],
    checks: &[(&str, usize, Compare)],
) {
    *version += 1;
    client.change(relative, *version, saved);
    client.text_analysed(relative, *version);
    let text = format!("{}\n", lines.join("\n"));
    *version += 1;
    let before = client.type_and_complete(relative, *version, &text);
    for (section, block, how) in checks {
        assert_golden(section, *block, *how, &before);
    }
    client.text_analysed(relative, *version);
    let after = client.complete(relative, &text);
    assert_eq!(before, after, "the list before its analysis, and after it");
}

fn every_golden_list_is_the_editors_list() {
    let mut client = Client::start("golden-lists", "lint_vault", &[]);
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let base = template_lines(&client, CUSTOMER_ORDERS);
    let mut version = 1;
    let mut check = |lines: Vec<String>, checks: &[(&str, usize, Compare)]| {
        assert_before_and_after(
            &mut client,
            &mut version,
            CUSTOMER_ORDERS,
            &saved,
            &lines,
            checks,
        );
    };

    check(
        insert_after(
            base.clone(),
            19,
            &["recent as (", "    select * from ▮", "),"],
        ),
        &[("from", 0, Compare::Whole)],
    );
    check(
        insert_after(
            base.clone(),
            19,
            &["link_customer_order as (", "    select * from ▮", "),"],
        ),
        &[("from", 1, Compare::StartsWith)],
    );
    check(
        insert_after(
            base.clone(),
            19,
            &[
                "pairs as (",
                "    select customers.customer_bk",
                "    from customers",
                "    join ▮",
                "),",
            ],
        ),
        &[("from", 3, Compare::StartsWith)],
    );
    check(
        insert_after(
            base.clone(),
            19,
            &[
                "pairs as (",
                "    select customers.customer_bk, links.hub_order_hkey",
                "    from customers",
                "    join links on ▮",
                "),",
            ],
        ),
        &[("join-condition", 0, Compare::Whole)],
    );
    check(
        replace_line(base.clone(), 26, "        links.▮,"),
        &[("column-of-input", 0, Compare::Whole)],
    );
    check(
        insert_after(base.clone(), 27, &["        ▮"]),
        &[
            ("select-item", 0, Compare::StartsWith),
            ("select-item", 1, Compare::EndsWith),
        ],
    );
    let mut after_from = base.clone();
    after_from.truncate(45);
    after_from.push("from joined ▮".into());
    check(after_from, &[("after-from", 0, Compare::Whole)]);
    check(
        replace_line(base.clone(), 47, "group by ▮"),
        &[("group-by", 0, Compare::Whole)],
    );
    check(
        replace_line(
            base.clone(),
            2,
            "    select ▮ from {{ ref('hub_customer') }}",
        ),
        &[("all-columns", 0, Compare::StartsWith)],
    );
    check(
        replace_line(base.clone(), 2, "    select * from {{ ref('▮') }}"),
        &[("ref", 0, Compare::Whole)],
    );
    check(
        replace_line(base.clone(), 2, "    select * from {{ source('▮') }}"),
        &[("source", 0, Compare::Whole)],
    );
    check(
        replace_line(
            base.clone(),
            2,
            "    select * from {{ source('raw', '▮') }}",
        ),
        &[("source", 1, Compare::Whole)],
    );
    check(
        replace_line(base.clone(), 3, "    {{ ▮ }}"),
        &[("jinja", 0, Compare::StartsWith)],
    );
    check(
        insert_after(
            base.clone(),
            11,
            &["    {% if is_incremental() %}", "    {% ▮ %}"],
        ),
        &[("jinja-tag", 0, Compare::Whole)],
    );
    check(
        insert_after(base.clone(), 0, &["{{ config(▮) }}"]),
        &[("config", 0, Compare::StartsWith)],
    );
    check(
        insert_after(base.clone(), 0, &["{{ config(shard_key=[▮]) }}"]),
        &[("config", 1, Compare::Whole)],
    );
    check(
        insert_after(base, 0, &["{{ config(materialized='▮') }}"]),
        &[("config", 2, Compare::Whole)],
    );
    client.shutdown();
}

/// A session on `customer_orders` with the saved file analysed; each question first
/// puts the saved file back and waits for its analysis, so the text typed is the only
/// change since the last analysis.
struct Editing {
    client: Client,
    version: i32,
    saved: String,
    base: Vec<String>,
}

impl Editing {
    fn start(name: &str, options: Value) -> Editing {
        let mut client = Client::start_with(name, "lint_vault", &[], options);
        let saved = client.text(CUSTOMER_ORDERS);
        client.open(CUSTOMER_ORDERS, &saved);
        client.text_analysed(CUSTOMER_ORDERS, 1);
        let base = template_lines(&client, CUSTOMER_ORDERS);
        Editing {
            client,
            version: 1,
            saved,
            base,
        }
    }

    fn base(&self) -> Vec<String> {
        self.base.clone()
    }

    /// The text of the lines, as the editor holds it, typed over the saved file.
    fn type_text(&mut self, lines: &[String]) -> String {
        self.version += 1;
        self.client
            .change(CUSTOMER_ORDERS, self.version, &self.saved.clone());
        self.client.text_analysed(CUSTOMER_ORDERS, self.version);
        self.type_on(lines)
    }

    /// The text of the lines, typed over whatever the editor holds now.
    fn type_on(&mut self, lines: &[String]) -> String {
        self.version += 1;
        let text = format!("{}\n", lines.join("\n"));
        let shown = text.replacen('▮', "", 1);
        self.client.change(CUSTOMER_ORDERS, self.version, &shown);
        text
    }

    /// The answer right after the key, before the text is analysed.
    fn answer(&mut self, lines: &[String], context: Value) -> Value {
        let text = self.type_text(lines);
        self.client.ask_completion(CUSTOMER_ORDERS, &text, context)
    }

    fn items(&mut self, lines: &[String]) -> Vec<Value> {
        self.answer(lines, json!({"triggerKind": 1}))["items"]
            .as_array()
            .unwrap()
            .clone()
    }
}

const SPACE: fn() -> Value = || json!({"triggerKind": 2, "triggerCharacter": " "});

fn count_items(answer: &Value) -> usize {
    answer["items"].as_array().unwrap().len()
}

fn a_space_after_a_column_opens_nothing() {
    let mut editing = Editing::start("space", json!({}));
    let base = editing.base();
    let after_column =
        insert_after(base.clone(), 27, &["        customers.customer_bk ▮"]);
    let answer = editing.answer(&after_column, SPACE());
    assert_eq!(count_items(&answer), 0, "{answer}");
    let after_select = replace_line(base.clone(), 21, "    select ▮");
    let answer = editing.answer(&after_select, SPACE());
    assert_eq!(count_items(&answer), 0, "{answer}");
    let after_as =
        insert_after(base.clone(), 27, &["        customers.customer_bk as ▮"]);
    let answer = editing.answer(&after_as, SPACE());
    assert_eq!(count_items(&answer), 0, "{answer}");

    let opens = [
        (
            "from",
            insert_after(
                base.clone(),
                19,
                &["recent as (", "    select * from ▮", "),"],
            ),
        ),
        (
            "join",
            insert_after(
                base.clone(),
                19,
                &[
                    "pairs as (",
                    "    select customers.customer_bk",
                    "    from customers",
                    "    join ▮",
                    "),",
                ],
            ),
        ),
        (
            "on",
            insert_after(
                base.clone(),
                19,
                &[
                    "pairs as (",
                    "    select customers.customer_bk, links.hub_order_hkey",
                    "    from customers",
                    "    join links on ▮",
                    "),",
                ],
            ),
        ),
        ("by", replace_line(base.clone(), 47, "group by ▮")),
        ("{{", replace_line(base.clone(), 3, "    {{ ▮ }}")),
    ];
    for (word, lines) in opens {
        let answer = editing.answer(&lines, SPACE());
        assert!(
            count_items(&answer) > 0,
            "a space after `{word}` opens a list"
        );
    }
    editing.client.shutdown();
}

fn ctrl_space_always_answers() {
    let mut editing = Editing::start("ctrl-space", json!({}));
    let base = editing.base();
    let places = [
        (
            "after a column",
            insert_after(base.clone(), 27, &["        customers.customer_bk ▮"]),
        ),
        (
            "after select",
            replace_line(base.clone(), 21, "    select ▮"),
        ),
        (
            "in a word",
            insert_after(base.clone(), 27, &["        custo▮"]),
        ),
        ("after from joined", {
            let mut lines = base.clone();
            lines.truncate(45);
            lines.push("from joined ▮".into());
            lines
        }),
    ];
    for (place, lines) in places {
        let answer = editing.answer(&lines, json!({"triggerKind": 1}));
        assert!(count_items(&answer) > 0, "Ctrl+Space answers {place}");
    }
    editing.client.shutdown();
}

fn nothing_is_offered_inside_a_string_or_a_comment() {
    let mut editing = Editing::start("nothing", json!({}));
    let base = editing.base();
    let places = [
        (
            "a string",
            insert_after(base.clone(), 27, &["        'abc▮',"]),
        ),
        (
            "a line comment",
            insert_after(base.clone(), 27, &["        -- the cu▮"]),
        ),
        (
            "a block comment",
            insert_after(base.clone(), 27, &["        /* the cu▮ */"]),
        ),
        (
            "a number",
            insert_after(base.clone(), 27, &["        12▮3,"]),
        ),
        (
            "a Jinja comment",
            replace_line(base.clone(), 3, "    {# the ▮ #}"),
        ),
        (
            "the string of a filter",
            replace_line(base.clone(), 11, "    where dv_load_ts >= '2020-▮01-01'"),
        ),
    ];
    for (place, lines) in places {
        let answer = editing.answer(&lines, json!({"triggerKind": 1}));
        assert_eq!(count_items(&answer), 0, "nothing inside {place}: {answer}");
    }
    editing.client.shutdown();
}

fn an_item_keeps_the_order_of_the_list() {
    let mut editing = Editing::start("order", json!({}));
    let base = editing.base();
    let lines = insert_after(base, 19, &["recent as (", "    select * from ▮", "),"]);
    let items = editing.items(&lines);
    let golden = golden_blocks("from")[0].clone();
    let sent: Vec<String> = describe_items(&json!({"items": items}));
    assert_eq!(sent.join("\n"), golden);
    let keys: Vec<&str> = items
        .iter()
        .map(|item| item["sortText"].as_str().expect("a sortText"))
        .collect();
    assert!(
        keys.windows(2).all(|pair| pair[0] < pair[1]),
        "sortText rises with the list: {keys:?}"
    );
    let labels: Vec<&str> = items
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels[0], "customers",
        "the server sends the list in its order"
    );
    editing.client.shutdown();
}

fn range_of(item: &Value) -> (u64, u64, u64, u64) {
    let range = &item["textEdit"]["range"];
    (
        range["start"]["line"].as_u64().unwrap(),
        range["start"]["character"].as_u64().unwrap(),
        range["end"]["line"].as_u64().unwrap(),
        range["end"]["character"].as_u64().unwrap(),
    )
}

fn find_item<'a>(items: &'a [Value], label: &str) -> &'a Value {
    items
        .iter()
        .find(|item| item["label"] == label)
        .unwrap_or_else(|| panic!("no item `{label}`"))
}

fn find_keyword<'a>(items: &'a [Value], label: &str) -> &'a Value {
    items
        .iter()
        .find(|item| {
            item["label"] == label && item["labelDetails"]["description"] == "keyword"
        })
        .unwrap_or_else(|| panic!("no keyword `{label}`"))
}

fn an_item_replaces_what_was_typed() {
    let mut editing = Editing::start("replaces", json!({}));
    let base = editing.base();
    let in_from = insert_after(
        base.clone(),
        19,
        &["recent as (", "    select * from cust▮", "),"],
    );
    let items = editing.items(&in_from);
    assert!(!items.is_empty());
    for item in &items {
        assert_eq!(range_of(item), (20, 18, 20, 22), "{}", item["label"]);
        assert!(item["filterText"].as_str().is_some(), "{}", item["label"]);
    }
    let customers = find_item(&items, "customers");
    assert_eq!(customers["textEdit"]["newText"], "customers");

    let after_dot = replace_line(base.clone(), 26, "        links.hub▮,");
    let items = editing.items(&after_dot);
    for item in &items {
        assert_eq!(range_of(item), (25, 14, 25, 17), "{}", item["label"]);
    }
    assert!(
        items
            .iter()
            .any(|item| item["label"] == "hub_customer_hkey")
    );

    let in_ref = replace_line(base.clone(), 2, "    select * from {{ ref('hub_c▮') }}");
    let items = editing.items(&in_ref);
    assert_eq!(range_of(find_item(&items, "hub_customer")), (1, 26, 1, 31));

    let empty = replace_line(base.clone(), 3, "    {{ ▮ }}");
    let items = editing.items(&empty);
    assert_eq!(range_of(find_item(&items, "ref")), (2, 7, 2, 7));

    let in_brackets = insert_after(base.clone(), 0, &["{{ config(shard_key=[▮]) }}"]);
    let items = editing.items(&in_brackets);
    assert_eq!(
        find_item(&items, "customer_bk")["textEdit"]["newText"],
        "'customer_bk'"
    );
    let in_quotes = insert_after(base, 0, &["{{ config(shard_key=['▮']) }}"]);
    let items = editing.items(&in_quotes);
    assert_eq!(
        find_item(&items, "customer_bk")["textEdit"]["newText"],
        "customer_bk"
    );
    editing.client.shutdown();
}

fn choosing_a_model_opens_nothing_more_and_ref_opens_its_names() {
    let mut editing = Editing::start("opens-more", json!({}));
    let base = editing.base();
    let from = insert_after(
        base.clone(),
        19,
        &["recent as (", "    select * from ▮", "),"],
    );
    let items = editing.items(&from);
    for label in ["hub_customer", "raw.hub_customer", "customers"] {
        let item = find_item(&items, label);
        assert!(
            item["command"].is_null(),
            "choosing {label} opens nothing more"
        );
        assert_eq!(item["insertTextFormat"], 1, "{label} is plain text");
    }

    let jinja = replace_line(base.clone(), 3, "    {{ ▮ }}");
    let items = editing.items(&jinja);
    for label in ["ref", "source"] {
        let item = find_item(&items, label);
        assert_eq!(
            item["command"]["command"], "editor.action.triggerSuggest",
            "{label}"
        );
        assert_eq!(item["insertTextFormat"], 2, "{label} is a snippet");
    }
    assert_eq!(find_item(&items, "ref")["textEdit"]["newText"], "ref('$1')");

    let config = insert_after(base, 0, &["{{ config(▮) }}"]);
    let items = editing.items(&config);
    let materialized = find_item(&items, "materialized");
    assert_eq!(materialized["textEdit"]["newText"], "materialized='$1'");
    assert_eq!(
        materialized["command"]["command"],
        "editor.action.triggerSuggest"
    );
    editing.client.shutdown();
}

fn a_keyword_has_no_card() {
    let mut editing = Editing::start("keyword-card", json!({}));
    let mut lines = editing.base();
    lines.truncate(45);
    lines.push("from joined ▮".into());
    let items = editing.items(&lines);
    let item = find_keyword(&items, "where");
    assert_eq!(editing.client.resolve_card(item), None);
    let select = insert_after(editing.base(), 27, &["        ▮"]);
    let items = editing.items(&select);
    for label in ["case", "cast", "null", "true"] {
        assert_eq!(
            editing.client.resolve_card(find_keyword(&items, label)),
            None,
            "{label}"
        );
    }
    assert!(
        editing
            .client
            .resolve_card(find_item(&items, "count"))
            .is_some()
    );
    editing.client.shutdown();
}

/// A hover at a call says what the call returns or renders to here; an item is not
/// called yet.
fn without_the_call_site(card: &str) -> String {
    let before = card.split("\nRenders to\n").next().unwrap();
    before
        .lines()
        .filter(|line| !line.starts_with("Here it returns"))
        .map(|line| format!("{line}\n"))
        .collect()
}

fn the_card_of_an_item_is_the_card_of_its_hover() {
    let mut editing = Editing::start("cards", json!({}));
    let base = editing.base();
    let recent = insert_after(
        base.clone(),
        19,
        &["recent as (", "    select * from ▮", "),"],
    );
    let source_probe = insert_after(
        base.clone(),
        19,
        &[
            "src as (",
            "    select * from {{ source('raw', 'hub_customer') }}",
            "),",
            "recent as (",
            "    select * from ▮",
            "),",
        ],
    );
    let select = insert_after(base.clone(), 27, &["        ▮"]);
    let jinja = replace_line(base.clone(), 3, "    {{ ▮ }}");
    // The hover reads a text that analyses, the completion one that is being typed.
    let with_source = insert_after(
        base.clone(),
        19,
        &[
            "src as (",
            "    select * from {{ source('raw', 'hub_customer') }}",
            "),",
        ],
    );
    // (kind, text with the cursor, label, text of the hover, what it reads, shift into it)
    let cases = [
        (
            "model",
            recent.clone(),
            "hub_customer",
            base.clone(),
            "hub_customer')",
            2,
        ),
        (
            "source",
            source_probe,
            "raw.hub_customer",
            with_source,
            "source('raw', 'hub_customer')",
            17,
        ),
        (
            "cte",
            recent,
            "customers",
            base.clone(),
            "from customers\n",
            6,
        ),
        (
            "column",
            select.clone(),
            "customers.hub_customer_hkey",
            base.clone(),
            "customers.hub_customer_hkey,",
            12,
        ),
        ("function", select, "count", base.clone(), "count(*)", 2),
        (
            "macro",
            jinja,
            "chunk_where(column)",
            base.clone(),
            "chunk_where(",
            3,
        ),
    ];
    for (kind, lines, label, hovered, needle, shift) in cases {
        let items = editing.items(&lines);
        let card = editing
            .client
            .resolve_card(find_item(&items, label))
            .unwrap_or_else(|| panic!("a card for the {kind} `{label}`"));
        let text = editing.type_text(&hovered);
        editing
            .client
            .text_analysed(CUSTOMER_ORDERS, editing.version);
        let hover = editing
            .client
            .hover_in(CUSTOMER_ORDERS, &text, needle, shift)
            .unwrap_or_else(|| panic!("a hover for the {kind} `{label}`"));
        assert_eq!(
            card,
            without_the_call_site(&hover),
            "the card of the {kind} `{label}`"
        );
    }

    let config = insert_after(base.clone(), 0, &["{{ config(▮) }}"]);
    let items = editing.items(&config);
    let card = editing
        .client
        .resolve_card(find_item(&items, "materialized"))
        .expect("a card for a setting");
    let typed = insert_after(base, 0, &["{{ config(materialized='table') }}"]);
    let text = editing.type_text(&typed);
    editing
        .client
        .text_analysed(CUSTOMER_ORDERS, editing.version);
    let hover = editing
        .client
        .hover_in(CUSTOMER_ORDERS, &text, "materialized", 3)
        .expect("a hover for a setting");
    assert_eq!(card, hover, "the card of the setting");
    editing.client.shutdown();
}

/// The text is analysed while it is incomplete, as it is almost always while typing: the
/// hover of the text says so, the card of an item is about the item and does not.
fn a_card_has_no_stale_line_while_the_file_is_mid_typing() {
    const STALE: &str =
        "_From before your last change: the SQL of this file is not complete._";
    let mut editing = Editing::start("card-mid-typing", json!({}));
    let base = editing.base();
    let cases = [
        (
            "model",
            insert_after(
                base.clone(),
                19,
                &["recent as (", "    select * from ▮", "),"],
            ),
            "sat_order",
            "sat_order') }}",
            2,
        ),
        (
            "cte",
            insert_after(
                base.clone(),
                19,
                &["recent as (", "    select * from ▮", "),"],
            ),
            "customers",
            "from customers\n",
            6,
        ),
        (
            "column after a dot",
            replace_line(base.clone(), 26, "        links.▮,"),
            "hub_customer_hkey",
            "links.hub_customer_hkey =",
            8,
        ),
    ];
    for (kind, lines, label, needle, shift) in cases {
        let text = editing.type_text(&lines);
        editing
            .client
            .text_analysed(CUSTOMER_ORDERS, editing.version);
        let typed = text.replacen('▮', "", 1);
        let hover = editing.client.hover_in(
            CUSTOMER_ORDERS,
            &typed,
            needle.trim_end_matches('\n'),
            shift,
        );
        if kind == "cte" {
            // The hover keeps its rule: it says the text is not complete.
            assert!(
                hover.as_deref().is_some_and(|card| card.contains(STALE)),
                "the hover of the typed text: {hover:?}"
            );
        }
        let items = editing.client.items_at(CUSTOMER_ORDERS, &text);
        let card = editing
            .client
            .resolve_card(find_item(&items, label))
            .unwrap_or_else(|| panic!("a card for the {kind} `{label}`"));
        assert!(!card.contains(STALE), "the card of the {kind}: {card}");

        let saved = editing.type_text(&base);
        editing
            .client
            .text_analysed(CUSTOMER_ORDERS, editing.version);
        let settled = editing
            .client
            .hover_in(CUSTOMER_ORDERS, &saved, needle, shift)
            .unwrap_or_else(|| panic!("a hover for the {kind} `{label}`"));
        assert_eq!(
            card,
            without_the_call_site(&settled),
            "the card of the {kind} `{label}` is the hover card in the saved file"
        );
    }
    editing.client.shutdown();
}

fn models_are_table_names_in_scratch_sql_and_when_the_option_is_off() {
    let mut client = Client::start("scratch-names", "lint_vault", &[]);
    let typed = "select * from ▮\n";
    let (text, _) = split_cursor(typed);
    client.open(SCRATCH, &text);
    let found = client.complete(SCRATCH, typed);
    let golden = golden_blocks("from")[2].clone();
    assert!(found.contains(&golden), "{golden} in {found:?}");
    assert!(
        !found.iter().any(|line| line.contains("{{")),
        "no Jinja in scratch SQL"
    );
    client.shutdown();

    let off = json!({"editor": {"completion": {"modelsAsRef": false}}});
    let mut editing = Editing::start("names-off", off);
    let lines = insert_after(
        editing.base(),
        19,
        &["recent as (", "    select * from ▮", "),"],
    );
    let items = editing.items(&lines);
    let described = describe_items(&json!({"items": items}));
    assert!(described.contains(&golden), "{golden} in {described:?}");
    assert!(
        described
            .iter()
            .filter(|line| line.contains("| model |"))
            .all(|line| !line.contains("ref(")),
        "no ref when the option is off"
    );
    assert!(
        described.iter().any(|line| line
            == "raw.hub_customer | source | {{ source('raw', 'hub_customer') }}"),
        "a source is still written as a source"
    );
    editing.client.shutdown();
}

fn check_signature(
    editing: &mut Editing,
    lines: &[String],
    expected: &str,
    marked: &str,
) {
    let text = editing.type_text(lines);
    let before = editing.client.signature(CUSTOMER_ORDERS, &text);
    editing
        .client
        .text_analysed(CUSTOMER_ORDERS, editing.version);
    let after = editing.client.signature(CUSTOMER_ORDERS, &text);
    assert_eq!(before, after, "the help before the analysis, and after it");
    let (shown, active) = before.unwrap_or_else(|| panic!("a help for {expected}"));
    assert_eq!(shown, expected);
    assert_eq!(active, marked, "the parameter marked in {expected}");
}

fn signature_help_marks_the_argument_under_the_cursor() {
    let mut editing = Editing::start("signature-function", json!({}));
    let base = editing.base();
    let blocks = golden_blocks("signature-function");
    check_signature(
        &mut editing,
        &replace_line(base.clone(), 45, "    max(date_format(order_ts, ▮"),
        &blocks[0],
        "format",
    );
    check_signature(
        &mut editing,
        &replace_line(base.clone(), 45, "    max(date_format(▮"),
        &blocks[0],
        "date",
    );
    check_signature(
        &mut editing,
        &replace_line(base.clone(), 45, "    nullif(order_ts, ▮"),
        &blocks[1],
        "value 2",
    );
    check_signature(
        &mut editing,
        &replace_line(base.clone(), 45, "    coalesce(order_ts, ▮"),
        &blocks[2],
        "…",
    );
    check_signature(
        &mut editing,
        &replace_line(
            base.clone(),
            45,
            "    coalesce(order_ts, amount, order_ts, ▮",
        ),
        &blocks[2],
        "…",
    );
    check_signature(
        &mut editing,
        &replace_line(base.clone(), 45, "    max(date_format(order_ts, '%Y'), ▮"),
        "max(value)\nThe largest value of each group, NULLs left out.",
        "value",
    );

    let text =
        editing.type_text(&replace_line(base.clone(), 45, "    max(order_ts) ▮"));
    assert_eq!(editing.client.signature(CUSTOMER_ORDERS, &text), None);
    let text = editing.type_text(&replace_line(base, 45, "    max(order_ts), ▮"));
    assert_eq!(editing.client.signature(CUSTOMER_ORDERS, &text), None);
    editing.client.shutdown();
}

fn signature_help_of_a_macro() {
    let mut editing = Editing::start("signature-macro", json!({}));
    let base = editing.base();
    let blocks = golden_blocks("signature-macro");
    check_signature(
        &mut editing,
        &replace_line(base.clone(), 3, "    {{ import_chunked('sat_order', ▮"),
        &blocks[0],
        "chunk_key",
    );
    check_signature(
        &mut editing,
        &replace_line(base.clone(), 3, "    {{ import_chunked(▮"),
        &blocks[0],
        "model_name",
    );
    check_signature(
        &mut editing,
        &replace_line(base, 3, "    {{ chunk_where(▮"),
        "chunk_where(column)\ndbt",
        "column",
    );
    editing.client.shutdown();
}

fn yaml_columns_are_offered_under_columns() {
    let mut client = Client::start("yaml", "lint_vault", &[]);
    let model = CUSTOMER_ORDERS;
    let saved = client.text(model);
    client.open(model, &saved);
    client.text_analysed(model, 1);
    let yaml = "models/marts/_marts.yml";
    let yaml_saved = client.text(yaml);
    let mut lines: Vec<String> = yaml_saved.lines().map(str::to_string).collect();
    lines.splice(
        9..9,
        ["    columns:".to_string(), "      - name: ▮".to_string()],
    );
    let typed = format!("{}\n", lines.join("\n"));
    client.open_as(yaml, "yaml", &typed.replacen('▮', "", 1));
    let listed = client.complete(yaml, &typed);
    assert_eq!(listed.join("\n"), golden_blocks("yaml-columns")[0]);

    let mut version = 1;
    let mut ask = |client: &mut Client, lines: &[String]| {
        version += 1;
        let text = format!("{}\n", lines.join("\n"));
        client.change(yaml, version, &text.replacen('▮', "", 1));
        client.items_at(yaml, &text)
    };
    // Typing the name: what is typed is replaced.
    let mut typing = lines.clone();
    typing[10] = "      - name: cou▮".to_string();
    let items = ask(&mut client, &typing);
    assert_eq!(
        range_of(find_item(&items, "country_name")),
        (10, 14, 10, 17)
    );

    // A column the YAML lists is not offered again.
    let mut listed_one = lines.clone();
    listed_one.splice(
        10..11,
        [
            "      - name: customer_bk".to_string(),
            "      - name: ▮".to_string(),
        ],
    );
    let items = ask(&mut client, &listed_one);
    let labels: Vec<&str> = items
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert!(!labels.contains(&"customer_bk"), "{labels:?}");
    assert!(labels.contains(&"hub_customer_hkey"), "{labels:?}");

    // Every column listed: nothing.
    let mut all = lines.clone();
    let names = [
        "hub_customer_hkey",
        "customer_bk",
        "customer_name",
        "country_name",
        "order_count",
        "total_amount",
        "last_order_ts",
    ];
    all.splice(
        10..11,
        names
            .iter()
            .map(|name| format!("      - name: {name}"))
            .chain(["      - name: ▮".to_string()]),
    );
    assert!(ask(&mut client, &all).is_empty());

    // Not under `columns:`: nothing, and no fallback of words.
    let mut elsewhere = lines.clone();
    elsewhere[9] = "    description: ▮".to_string();
    assert!(ask(&mut client, &elsewhere).is_empty());
    let mut a_model_name = lines.clone();
    a_model_name[3] = "  - name: ▮".to_string();
    assert!(ask(&mut client, &a_model_name).is_empty());
    client.shutdown();
}

/// Each key is typed over the text the last analysis read, and asked about before and
/// after its analysis.
fn type_keys_and_compare(
    editing: &mut Editing,
    make: &dyn Fn(&str) -> Vec<String>,
    typed: &str,
) {
    let ends: Vec<usize> = typed
        .char_indices()
        .map(|(at, character)| at + character.len_utf8())
        .collect();
    let invoked = json!({"triggerKind": 1});
    for (step, end) in ends.into_iter().enumerate() {
        let lines = make(&typed[..end]);
        let text = match step {
            0 => editing.type_text(&lines),
            _ => editing.type_on(&lines),
        };
        let before = describe_items(&editing.client.ask_completion(
            CUSTOMER_ORDERS,
            &text,
            invoked.clone(),
        ));
        editing
            .client
            .text_analysed(CUSTOMER_ORDERS, editing.version);
        let after = describe_items(&editing.client.ask_completion(
            CUSTOMER_ORDERS,
            &text,
            invoked.clone(),
        ));
        assert_eq!(before, after, "after typing `{}`", &typed[..end]);
    }
}

fn the_list_before_an_analysis_equals_the_list_after_it() {
    let mut editing = Editing::start("before-after", json!({}));
    let base = editing.base();
    // The analysis keeps up with every key.
    let select =
        |typed: &str| insert_after(base.clone(), 27, &[&format!("        {typed}▮")]);
    type_keys_and_compare(&mut editing, &select, "hub_customer_hkey, count(*), cust");
    let from = |typed: &str| {
        insert_after(
            base.clone(),
            19,
            &["recent as (", &format!("    select * from {typed}▮"), "),"],
        )
    };
    type_keys_and_compare(&mut editing, &from, "link_customer_order");
    let dotted =
        |typed: &str| replace_line(base.clone(), 26, &format!("        {typed}▮,"));
    type_keys_and_compare(&mut editing, &dotted, "links.hub_o");
    let jinja = |typed: &str| {
        replace_line(base.clone(), 2, &format!("    select * from {typed}▮"))
    };
    type_keys_and_compare(&mut editing, &jinja, "{{ ref('hub_c");
    let after_from = |typed: &str| {
        let mut lines = base.clone();
        lines.truncate(45);
        lines.push(format!("from joined {typed}▮"));
        lines
    };
    type_keys_and_compare(&mut editing, &after_from, "group by hub_customer_hkey");

    // The analysis does not keep up: six keys, one question, then the analysis.
    let invoked = json!({"triggerKind": 1});
    editing.version += 1;
    let saved = editing.saved.clone();
    editing
        .client
        .change(CUSTOMER_ORDERS, editing.version, &saved);
    editing
        .client
        .text_analysed(CUSTOMER_ORDERS, editing.version);
    let typed = "hub_customer_hkey, cust";
    let mut text = String::new();
    for end in typed.len() - 5..=typed.len() {
        text = editing.type_on(&select(&typed[..end]));
    }
    let before = describe_items(&editing.client.ask_completion(
        CUSTOMER_ORDERS,
        &text,
        invoked.clone(),
    ));
    editing
        .client
        .text_analysed(CUSTOMER_ORDERS, editing.version);
    let after = describe_items(&editing.client.ask_completion(
        CUSTOMER_ORDERS,
        &text,
        invoked,
    ));
    assert_eq!(before, after, "six keys before the analysis");

    // Two edits far apart since the last analysis: the changed part holds macro tags.
    let far = replace_line(base.clone(), 47, "group by hub_customer_hkey");
    let text = editing.type_text(&far);
    editing
        .client
        .text_analysed(CUSTOMER_ORDERS, editing.version);
    let _ = text;
    let two = replace_line(
        base.clone(),
        2,
        "    select ▮ from {{ ref('hub_customer') }}",
    );
    let text = editing.type_on(&two);
    let before = editing.client.complete(CUSTOMER_ORDERS, &text);
    assert_golden("all-columns", 0, Compare::StartsWith, &before);
    editing
        .client
        .text_analysed(CUSTOMER_ORDERS, editing.version);
    let after = editing.client.complete(CUSTOMER_ORDERS, &text);
    assert_eq!(before, after, "two edits far apart before the analysis");
    editing.client.shutdown();
}

fn a_list_is_answered_while_a_file_is_being_analysed() {
    // The analysis starts a second and a half after the key: the list does not wait.
    let mut editing = Editing::start("analysing", json!({"debounceMs": 1500}));
    let base = editing.base();
    let lines = insert_after(base, 19, &["recent as (", "    select * from ▮", "),"]);
    let asked = Instant::now();
    let text = editing.type_text(&lines);
    let before = editing.client.ask_completion(
        CUSTOMER_ORDERS,
        &text,
        json!({"triggerKind": 1}),
    );
    let uri = editing.client.uri(CUSTOMER_ORDERS);
    let version = editing.version;
    let analysed = editing.client.notifications.iter().any(|note| {
        note.method == "dbtS2/textAnalysed"
            && note.params["uri"] == uri.as_str()
            && note.params["version"] == version
    });
    assert!(!analysed, "answered before the text was analysed");
    assert!(asked.elapsed() < Duration::from_millis(1400) + Duration::from_secs(2));
    assert_eq!(
        describe_items(&before).join("\n"),
        golden_blocks("from")[0],
        "the golden list before its analysis"
    );
    editing
        .client
        .text_analysed(CUSTOMER_ORDERS, editing.version);
    let after = editing.client.ask_completion(
        CUSTOMER_ORDERS,
        &text,
        json!({"triggerKind": 1}),
    );
    assert_eq!(describe_items(&before), describe_items(&after));
    editing.client.shutdown();
}

fn completion_is_answered_while_an_index_runs() {
    let scratch = scratch_root().join("index-runs");
    let _ = std::fs::remove_dir_all(&scratch);
    let project = scratch.join("project");
    generated::generate_project(
        &project,
        &generated::Size {
            models: 600,
            source_tables: 60,
            columns_per_table: 20,
        },
    );
    let mut client = Client::connect_in(&scratch, &project, json!({}));
    let model = "models/marts/m_1.sql";
    let saved = client.text(model);
    let typed = format!("{saved}\n-- \nselect * from ▮\n");
    client.open(model, &typed.replacen('▮', "", 1));
    let asked = Instant::now();
    let early = client.ask_completion(model, &typed, json!({"triggerKind": 1}));
    let took = asked.elapsed();
    let ready = client
        .notifications
        .iter()
        .any(|note| note.method == "dbtS2/status" && note.params["phase"] == "ready");
    assert!(
        !ready,
        "the project was still being read when the list came"
    );
    assert!(took < Duration::from_secs(2), "answered in {took:?}");
    assert!(early["items"].is_array(), "{early}");
    client.wait_for_status("ready");
    client.text_analysed(model, 1);
    let late = describe_items(&client.ask_completion(
        model,
        &typed,
        json!({"triggerKind": 1}),
    ));
    assert!(
        late.iter().any(|line| line.starts_with("hub_0 | model")),
        "the project's models once it is read"
    );
    client.shutdown();
}

fn a_model_saved_a_moment_ago_is_offered() {
    let mut editing = Editing::start("fresh-model", json!({}));
    let base = editing.base();
    let lines = insert_after(base, 19, &["recent as (", "    select * from ▮", "),"]);
    let fresh = "models/marts/fresh_one.sql";
    let path = editing.client.root.join(fresh);
    std::fs::write(&path, "select 1 as one\n").unwrap();
    editing
        .client
        .notifications
        .retain(|note| note.method != "dbtS2/status");
    let uri = editing.client.uri(fresh);
    editing.client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": uri}}),
    );
    // Asked at once, before the project is read again.
    let items = editing.items(&lines);
    let described = describe_items(&json!({"items": items}));
    assert!(
        described.contains(&"fresh_one | model | {{ ref('fresh_one') }}".to_string()),
        "{described:?}"
    );
    editing.client.wait_for_status("ready");
    let items = editing.items(&lines);
    let described = describe_items(&json!({"items": items}));
    assert!(
        described.contains(&"fresh_one | model | {{ ref('fresh_one') }}".to_string()),
        "after the project was read: {described:?}"
    );
    editing.client.shutdown();
}

fn a_new_model_file_is_offered_after_its_first_save() {
    let mut editing = Editing::start("new-model-file", json!({}));
    let base = editing.base();
    let lines = insert_after(base, 19, &["recent as (", "    select * from ▮", "),"]);
    let fresh = "models/marts/brand_new.sql";
    let uri = editing.client.uri(fresh);
    // Opened and typed, not saved: the project does not have it yet.
    editing
        .client
        .open_as(fresh, "jinja-sql", "select 1 as one\n");
    let items = editing.items(&lines);
    let described = describe_items(&json!({"items": items}));
    assert!(
        !described.iter().any(|line| line.starts_with("brand_new |")),
        "not before its first save"
    );
    std::fs::write(editing.client.root.join(fresh), "select 1 as one\n").unwrap();
    editing.client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": uri}}),
    );
    let items = editing.items(&lines);
    let described = describe_items(&json!({"items": items}));
    assert!(
        described.contains(&"brand_new | model | {{ ref('brand_new') }}".to_string()),
        "{described:?}"
    );
    editing.client.shutdown();
}

fn percentile(sorted: &[Duration], share: f64) -> Duration {
    sorted[((sorted.len() as f64 * share).ceil() as usize).saturating_sub(1)]
}

/// An 800-line model in a project of 2,000 models: what the request costs from the
/// request to the answer, while the typed text is being analysed behind it.
fn completion_answers_in_time_on_a_large_model() {
    let scratch = scratch_root().join("large-model");
    let _ = std::fs::remove_dir_all(&scratch);
    let project = scratch.join("project");
    generated::generate_project(
        &project,
        &generated::Size {
            models: 2_000,
            source_tables: 300,
            columns_per_table: 40,
        },
    );
    let model = "models/marts/big_model.sql";
    let text = generated::generate_large_model();
    std::fs::write(project.join(model), &text).unwrap();
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    assert!(lines.len() >= 800, "{} lines", lines.len());
    let mut client = Client::start_in(&scratch, &project, json!({}));
    client.open(model, &text);
    client.text_analysed(model, 1);

    let mut version = 1;
    let mut times = Vec::new();
    let mut by_place: Vec<Vec<(Duration, usize)>> = vec![Vec::new(); 4];
    let mut changes = Vec::new();
    let mut sizes = Vec::new();
    let find_line = |needle: &str, nth: usize| {
        lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains(needle))
            .nth(nth)
            .map(|(index, _)| index)
            .unwrap()
    };
    for round in 0..14 {
        let places = [
            // A table after `join`: every CTE, model and source.
            (
                find_line("    join hub_", round * 6 + 2),
                "    join ▮".to_string(),
            ),
            // A column of an input.
            (
                find_line("        hub_", round * 25 + 3),
                format!("        hub_{}.▮", round * 5),
            ),
            // A select item: the columns of ninety inputs, the functions, the words.
            (
                find_line("        hub_", round * 25 + 8),
                "        ▮".to_string(),
            ),
            // The word being typed.
            (
                find_line("        hub_", round * 25 + 12),
                format!("        hub_{}", round * 3 + 1) + "▮",
            ),
        ];
        for (place, (index, typed)) in places.into_iter().enumerate() {
            let mut edited = lines.clone();
            edited[index] = typed;
            let with_cursor = format!("{}\n", edited.join("\n"));
            version += 1;
            let changed = Instant::now();
            client.change(model, version, &with_cursor.replacen('▮', "", 1));
            // A request nobody answers but with an error: the change has been read.
            let nothing = client.send_request("dbtS2/nothing", Value::Null);
            let _ = client.response(&nothing);
            changes.push(changed.elapsed());
            let asked = Instant::now();
            let answer =
                client.ask_completion(model, &with_cursor, json!({"triggerKind": 1}));
            times.push(asked.elapsed());
            sizes.push(answer["items"].as_array().unwrap().len());
            by_place[place].push((*times.last().unwrap(), *sizes.last().unwrap()));
        }
    }
    for (place, found) in by_place.iter().enumerate() {
        let mean = found
            .iter()
            .map(|(time, _)| time.as_secs_f64())
            .sum::<f64>()
            / found.len() as f64;
        println!(
            "    place {place}: mean {:.1} ms, {} items",
            mean * 1e3,
            found[0].1
        );
    }
    changes.sort();
    println!(
        "    the change before it: p50 {:.1} ms, p95 {:.1} ms",
        percentile(&changes, 0.5).as_secs_f64() * 1e3,
        percentile(&changes, 0.95).as_secs_f64() * 1e3,
    );
    times.sort();
    let (p50, p95, worst) = (
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        *times.last().unwrap(),
    );
    println!(
        "    {} requests on {} lines, {} items at most: p50 {:.1} ms, p95 {:.1} ms, worst {:.1} ms",
        times.len(),
        lines.len(),
        sizes.iter().max().unwrap(),
        p50.as_secs_f64() * 1e3,
        p95.as_secs_f64() * 1e3,
        worst.as_secs_f64() * 1e3,
    );
    assert!(
        p95 < Duration::from_millis(LARGE_MODEL_P95_MS),
        "p95 {p95:?} of {} requests",
        times.len()
    );
    client.shutdown();
}

/// 50 ms is the budget of a release build; a debug build is allowed ten times that.
const LARGE_MODEL_P95_MS: u64 = if cfg!(debug_assertions) { 500 } else { 50 };

fn scratch_sql_gets_completion_and_errors() {
    let mut client = Client::start("scratch-both", "lint_vault", &[]);
    let typed = "select nullif(amount) from analytics.sat_order;\nselect ▮ from analytics.sat_order;\n";
    let (text, _) = split_cursor(typed);
    client.open(SCRATCH, &text);
    // The columns of the table the scratch file reads.
    let columns = client.complete(SCRATCH, typed);
    for line in [
        "amount | decimal(18,2) · sat_order",
        "order_ts | datetime(6) · sat_order",
    ] {
        assert!(columns.contains(&line.to_string()), "{line} in {columns:?}");
    }
    // The error the catalogue knows, at the name of the call, in the same file.
    let found = client.diagnostics_with(SCRATCH, "argument-count");
    let problem = found
        .iter()
        .find(|diagnostic| diagnostic["code"] == "argument-count")
        .unwrap();
    assert_eq!(problem["message"], golden_errors("argument-count")[1]);
    assert_eq!(problem["severity"], 1);
    assert_eq!(
        problem["range"],
        json!({"start": {"line": 0, "character": 7}, "end": {"line": 0, "character": 13}})
    );
    // And the list after a table name still reads the project.
    client.change(SCRATCH, 2, "select * from \n");
    let tables = client.complete(SCRATCH, "select * from ▮\n");
    assert!(tables.contains(&"sat_order | model | analytics.sat_order".to_string()));
    client.shutdown();
}

fn the_card_of_an_item_shows_no_value_of_the_environment() {
    const MODEL: &str = "models/marts/env_values.sql";
    let model = "select '{{ env_var(\"DBT_S2_ITEM_TOKEN\") }}' as token from {{ ref('hub_customer') }}\n";
    let mut client = Client::start("item-env", "lint_vault", &[(MODEL, model)]);
    let typed = "select ▮ from analytics.env_values\n";
    let (text, _) = split_cursor(typed);
    client.open(SCRATCH, &text);
    let items = client.items_at(SCRATCH, typed);
    let column = items
        .iter()
        .find(|item| item["label"] == "token" && item["data"].is_object())
        .expect("the column");
    let card = client.resolve_card(column).expect("a card for the column");
    assert!(!card.contains(ITEM_TOKEN), "{card}");
    assert!(
        card.contains("'{{ env_var(\"DBT_S2_ITEM_TOKEN\") }}'"),
        "{card}"
    );
    client.shutdown();
}

fn a_column_with_a_dollar_and_a_digit_is_plain_text() {
    const MODEL: &str = "models/marts/dollar_columns.sql";
    let model = "select hub_customer_hkey as `price$1`, customer_bk as plain from {{ ref('hub_customer') }}\n";
    let mut client = Client::start("dollar-column", "lint_vault", &[(MODEL, model)]);
    let typed = "select ▮ from analytics.dollar_columns\n";
    let (text, _) = split_cursor(typed);
    client.open(SCRATCH, &text);
    let items = client.items_at(SCRATCH, typed);
    let column = items
        .iter()
        .find(|item| item["label"] == "price$1" && item["data"].is_object())
        .expect("the column");
    assert_eq!(column["textEdit"]["newText"], "price$1");
    assert_eq!(column["insertTextFormat"], 1);
    let count = find_item(&items, "count");
    assert_eq!(count["insertTextFormat"], 2);
    client.shutdown();
}

/// The fenced blocks of one section of `errors.md`.
fn golden_errors(section: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/errors.md")).unwrap();
    let section_text = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section_text = section_text.split("\n## ").next().unwrap();
    section_text
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

fn every_golden_list_of_live_shop_is_the_editors_list() {
    let mut client = Client::start("golden-live-shop", "live_shop", &[]);
    let payments = "models/marts/order_payments.sql";
    let saved = client.text(payments);
    client.open(payments, &saved);
    client.text_analysed(payments, 1);
    let base = template_lines(&client, payments);
    let mut version = 1;
    assert_before_and_after(
        &mut client,
        &mut version,
        payments,
        &saved,
        &replace_line(base, 7, "    select ▮"),
        &[("not-all-columns-known", 0, Compare::StartsWith)],
    );
    let orders = "models/staging/stg_orders.sql";
    let saved = client.text(orders);
    client.open(orders, &saved);
    client.text_analysed(orders, 1);
    let mut lines = template_lines(&client, orders);
    lines.splice(1..6, ["    ▮".to_string()]);
    let mut version = 1;
    assert_before_and_after(
        &mut client,
        &mut version,
        orders,
        &saved,
        &lines,
        &[("not-all-columns-known", 1, Compare::StartsWith)],
    );
    client.shutdown();
}

/// Every column of every line in UTF-16 units, the middle of a surrogate pair, past
/// the end of each line, and lines past the end of the text.
fn all_places(text: &str) -> Vec<(u32, u32)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut places = Vec::new();
    for (line, content) in lines.iter().enumerate() {
        let units = content.encode_utf16().count() as u32;
        places.extend((0..=units + 2).map(|character| (line as u32, character)));
    }
    places.push((lines.len() as u32 + 3, 5));
    places
}

/// Completion (invoked, and by each character the editor triggers on), its resolve,
/// and signature help, asked at every place of texts with `{%-`, CRLF, tabs and
/// characters of two, three and four bytes, in a model with an analysis, a model
/// without, a macro file, a scratch file and YAML. None may fail unexpectedly.
fn every_place_of_a_text_with_wide_characters_gets_an_answer() {
    let sql_texts = [
        "{%- set cols = ['é', '€'] -%}\r\n{%+ for c in cols %}\r\n\tselect {{- c }} as \"ë\"\r\n{%- endfor -%}\r\n",
        "select '😀' as e, ref_é from {{ ref('hub_customer') }} h -- één\n{%- if is_incremental() -%} where a > 1 {%- endif %}\n",
        "{# één #}{{- config(materialized='table') -}}\nselect date_format(a, 'é'), coalesce(b, '€', c) from {{- ref('sat_order') -}}\n",
        "{%- macro m(é, b='日本') -%}\n  {{- é }} {{ b -}}\n{%- endmacro %}\nselect {{ m(1, '😀') }} from {{ source('raw', 'orders_stream') }}\n",
    ];
    let yaml_texts = [
        "version: 2\r\nmodels:\r\n  - name: customer_orders\r\n    description: '{{ doc(\"é\") }}'\r\n    columns:\r\n      - name: \r\n\t- name: 😀\r\n",
        "models:\n- name: hub_customer\n  columns:\n  - name: \"é\" # één\n  - name: €\n",
    ];
    let mut client = Client::start("every-place", "lint_vault", &[]);
    let triggers = [".", " ", "'", "\"", "{", "(", ","];
    let mut failed = Vec::new();
    let mut asked = 0;
    let cases = [
        (CUSTOMER_ORDERS, "jinja-sql", &sql_texts[..]),
        (
            "models/staging/not_saved_yet.sql",
            "jinja-sql",
            &sql_texts[..],
        ),
        ("macros/import_chunked.sql", "jinja-sql", &sql_texts[..]),
        (SCRATCH, "jinja-sql", &sql_texts[..]),
        ("models/marts/_marts.yml", "yaml", &yaml_texts[..]),
    ];
    for (relative, language, texts) in cases {
        for text in texts {
            client.open_as(relative, language, text);
            for (index, (line, character)) in all_places(text).into_iter().enumerate() {
                let at = json!({"line": line, "character": character});
                let document = json!({"uri": client.uri(relative)});
                let trigger = match index % 3 {
                    0 => json!({"triggerKind": 2,
                                "triggerCharacter": triggers[index / 3 % triggers.len()]}),
                    _ => json!({"triggerKind": 1}),
                };
                let requests = [
                    (
                        "textDocument/completion",
                        json!({"textDocument": document, "position": at,
                               "context": trigger}),
                    ),
                    (
                        "textDocument/signatureHelp",
                        json!({"textDocument": document, "position": at,
                               "context": {"triggerKind": 1, "isRetrigger": false}}),
                    ),
                ];
                for (method, params) in requests {
                    let id = client.send_request(method, params);
                    let answer = client.response(&id).response_result;
                    asked += 1;
                    match answer {
                        Err(error) => {
                            failed.push(format!(
                                "{relative} {line}:{character} {method}: {}",
                                error.message
                            ));
                        }
                        Ok(list) if method == "textDocument/completion" => {
                            let first = list["items"].get(index % 5).cloned();
                            if let Some(item) = first {
                                let id =
                                    client.send_request("completionItem/resolve", item);
                                if let Err(error) = client.response(&id).response_result
                                {
                                    failed.push(format!(
                                        "{relative} {line}:{character} resolve: {}",
                                        error.message
                                    ));
                                }
                            }
                        }
                        Ok(_) => {}
                    }
                }
            }
            let uri = client.uri(relative);
            client.notify(
                "textDocument/didClose",
                json!({"textDocument": {"uri": uri}}),
            );
        }
    }
    client.shutdown();
    assert!(asked > 3000, "{asked}");
    assert!(
        failed.is_empty(),
        "{} of {asked} failed, first: {:#?}",
        failed.len(),
        &failed[..failed.len().min(5)]
    );
}
