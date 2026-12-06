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
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        copy_directory(&fixtures().join(fixture), &project);
        for (path, text) in extra_files {
            let path = project.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Client::start_in(&scratch, &project, json!({}))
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
        let (_, offset) = split_cursor(text_with_cursor);
        let (line, character) = position_of(&split_cursor(text_with_cursor).0, offset);
        let answer = self.request(
            "textDocument/completion",
            json!({"textDocument": {"uri": self.uri(relative)},
                   "position": {"line": line, "character": character},
                   "context": context}),
        );
        describe_items(&answer)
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
