//! Scripted LSP sessions for the files that create procedures, functions and pipelines,
//! against `fixtures/lint_vault` and the goldens `fixtures/edit/goldens/procedures.md`;
//! the test plays the client. The files are the ones the golden shows.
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
        "the_outline_of_a_procedure_file_is_the_golden",
        the_outline_of_a_procedure_file_is_the_golden,
    ),
    (
        "a_second_procedure_shows_when_the_body_of_the_first_is_broken",
        a_second_procedure_shows_when_the_body_of_the_first_is_broken,
    ),
];

fn main() {
    let placeholders =
        gather_offline_environment(&EngineOptions::for_project(&lint_vault()))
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

fn lint_vault() -> PathBuf {
    fixtures().join("lint_vault")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-procedure-tests-{}", std::process::id()))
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

fn golden() -> String {
    std::fs::read_to_string(fixtures().join("edit/goldens/procedures.md")).unwrap()
}

/// The file `path` of the golden: the SQL block after its heading.
fn golden_file(path: &str) -> String {
    let text = golden();
    let after = text
        .split(&format!("### `{path}`\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no file {path}"));
    let block = after.split("```sql\n").nth(1).unwrap();
    block.split("\n```\n").next().unwrap().to_string() + "\n"
}

/// The block after the text that holds `sentence`, in a section of the golden.
fn golden_block(section: &str, sentence: &str) -> String {
    let text = golden();
    let section_text = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section_text = section_text.split("\n## ").next().unwrap();
    section_text
        .split("```\n")
        .collect::<Vec<_>>()
        .chunks(2)
        .filter(|pair| pair.len() == 2)
        .find(|pair| pair[0].contains(sentence))
        .map(|pair| pair[1].trim_end().to_string())
        .unwrap_or_else(|| panic!("no block after `{sentence}` in {section}"))
}

const LOAD_ORDERS: &str = "procedures/load_orders.sql";
const RELOAD_ORDERS: &str = "procedures/reload_orders.sql";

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
    /// A ready session on a fresh copy of `lint_vault` with `extra_files`.
    fn start(name: &str, extra_files: &[(&str, &str)]) -> Client {
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        copy_directory(&lint_vault(), &project);
        for (path, text) in extra_files {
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
        let options = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": scratch.join("cache").display().to_string(),
            "debounceMs": 50,
        });
        client.request(
            "initialize",
            json!({"processId": null, "rootUri": null, "capabilities": {},
                   "initializationOptions": options}),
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

    /// Reads one message, keeping what it is not waiting for.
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

    /// The problems last published for the file, waiting for the first.
    fn published(&mut self, relative: &str) -> Vec<Value> {
        let uri = self.uri(relative);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let found = self.notifications.iter().rev().find(|note| {
                note.method == "textDocument/publishDiagnostics"
                    && note.params["uri"] == uri.as_str()
            });
            if let Some(note) = found {
                return note.params["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
            }
            assert!(
                Instant::now() < deadline,
                "nothing published for {relative}"
            );
            self.receive();
        }
    }

    /// The outline of the file, as the golden prints it.
    fn outline(&mut self, relative: &str) -> Vec<String> {
        let found = self.request(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": self.uri(relative)}}),
        );
        let mut lines = Vec::new();
        describe_symbols(found.as_array().unwrap(), 0, &mut lines);
        lines
    }

    fn shutdown(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
    }
}

/// `name | grey text | range`, nested by two spaces.
fn describe_symbols(symbols: &[Value], depth: usize, lines: &mut Vec<String>) {
    for symbol in symbols {
        let place = |at: &Value| {
            format!(
                "{}:{}",
                at["line"].as_u64().unwrap() + 1,
                at["character"].as_u64().unwrap() + 1
            )
        };
        let range = &symbol["range"];
        let selection = &symbol["selectionRange"];
        let at = |value: &Value| {
            (
                value["line"].as_u64().unwrap(),
                value["character"].as_u64().unwrap(),
            )
        };
        let inside = at(&range["start"]) <= at(&selection["start"])
            && at(&selection["end"]) <= at(&range["end"]);
        assert!(inside, "the selection lies in the range: {symbol}");
        let mut parts = vec![symbol["name"].as_str().unwrap().to_string()];
        if let Some(detail) = symbol["detail"].as_str() {
            parts.push(detail.to_string());
        }
        parts.push(format!(
            "{}-{}",
            place(&range["start"]),
            place(&range["end"])
        ));
        lines.push(format!("{}{}", "  ".repeat(depth), parts.join(" | ")));
        describe_symbols(
            symbol["children"].as_array().map_or(&[], Vec::as_slice),
            depth + 1,
            lines,
        );
    }
}

/// The two files of the golden's outline, in a project of their own.
fn start_with_files(name: &str) -> Client {
    let load = golden_file(LOAD_ORDERS);
    let reload = golden_file(RELOAD_ORDERS);
    let extra = [
        (LOAD_ORDERS, load.as_str()),
        (RELOAD_ORDERS, reload.as_str()),
    ];
    Client::start(name, &extra)
}

fn lines_of(block: &str) -> Vec<String> {
    block.lines().map(str::to_string).collect()
}

fn the_outline_of_a_procedure_file_is_the_golden() {
    let mut client = start_with_files("outline");
    let golden = golden_block("outline", "`procedures/load_orders.sql`:");
    assert_eq!(client.outline(LOAD_ORDERS), lines_of(&golden), "saved");
    let text = golden_file(LOAD_ORDERS);
    client.open(LOAD_ORDERS, &text);
    assert_eq!(client.outline(LOAD_ORDERS), lines_of(&golden), "open");
    client.shutdown();
}

fn a_second_procedure_shows_when_the_body_of_the_first_is_broken() {
    let mut client = start_with_files("outline-broken");
    let golden = golden_block("outline", "`procedures/reload_orders.sql`");
    assert_eq!(client.outline(RELOAD_ORDERS), lines_of(&golden), "saved");
    let text = golden_file(RELOAD_ORDERS);
    client.open(RELOAD_ORDERS, &text);
    let problems = client.published(RELOAD_ORDERS);
    let lines: Vec<(u64, &str)> = problems
        .iter()
        .map(|problem| {
            (
                problem["range"]["start"]["line"].as_u64().unwrap() + 1,
                problem["code"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(lines.len(), 1, "{problems:?}");
    assert!(
        (3..=11).contains(&lines[0].0),
        "in the first procedure: {lines:?}"
    );
    assert_eq!(client.outline(RELOAD_ORDERS), lines_of(&golden), "open");
    client.shutdown();
}
