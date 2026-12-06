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

static PLACEHOLDERS: OnceLock<Vec<EnvPlaceholder>> = OnceLock::new();

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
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
            .set_read_timeout(Some(Duration::from_secs(120)))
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
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "jinja-sql",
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

    /// The text of the lines, as the editor holds it.
    fn type_text(&mut self, lines: &[String]) -> String {
        self.version += 1;
        self.client
            .change(CUSTOMER_ORDERS, self.version, &self.saved.clone());
        self.client.text_analysed(CUSTOMER_ORDERS, self.version);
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
