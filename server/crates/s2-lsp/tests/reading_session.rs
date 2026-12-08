//! Scripted LSP sessions for the reading aids and Format Document, against
//! `fixtures/lint_vault` and the goldens `fixtures/edit/goldens/reading.md` and
//! `format.md`; the test plays the client.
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
        "colours_of_the_model_are_the_goldens",
        colours_of_the_model_are_the_goldens,
    ),
    (
        "colours_of_a_macro_file_are_the_goldens",
        colours_of_a_macro_file_are_the_goldens,
    ),
    (
        "macros_of_the_project_are_no_library_before_the_project_is_read",
        macros_of_the_project_are_no_library_before_the_project_is_read,
    ),
    (
        "colours_of_a_large_model_are_cached_by_version",
        colours_of_a_large_model_are_cached_by_version,
    ),
    (
        "names_keep_their_colour_while_typing",
        names_keep_their_colour_while_typing,
    ),
    (
        "a_new_analysis_asks_the_editor_to_fetch_colours_again",
        a_new_analysis_asks_the_editor_to_fetch_colours_again,
    ),
    ("folds_are_the_goldens", folds_are_the_goldens),
    ("selection_grows_by_meaning", selection_grows_by_meaning),
    (
        "selection_goes_by_brackets_in_text_not_analysed",
        selection_goes_by_brackets_in_text_not_analysed,
    ),
    ("links_are_the_goldens", links_are_the_goldens),
    (
        "a_ref_that_names_nothing_has_no_link",
        a_ref_that_names_nothing_has_no_link,
    ),
    (
        "workspace_symbols_are_the_goldens",
        workspace_symbols_are_the_goldens,
    ),
    (
        "a_model_without_ctes_has_its_columns_in_the_outline",
        a_model_without_ctes_has_its_columns_in_the_outline,
    ),
    (
        "a_macro_file_has_its_macros_in_the_outline",
        a_macro_file_has_its_macros_in_the_outline,
    ),
    ("highlights_are_the_goldens", highlights_are_the_goldens),
    ("star_hints_are_the_goldens", star_hints_are_the_goldens),
    (
        "a_star_over_unknown_columns_has_no_hint",
        a_star_over_unknown_columns_has_no_hint,
    ),
    ("star_hints_follow_the_option", star_hints_follow_the_option),
    (
        "the_model_graph_is_the_golden",
        the_model_graph_is_the_golden,
    ),
    (
        "editor_options_change_without_a_restart",
        editor_options_change_without_a_restart,
    ),
    (
        "format_answers_formatted_unchanged_and_not_formatted",
        format_answers_formatted_unchanged_and_not_formatted,
    ),
    (
        "format_on_save_gives_up_sooner_and_says_so",
        format_on_save_gives_up_sooner_and_says_so,
    ),
    (
        "a_slow_formatter_does_not_delay_a_hover",
        a_slow_formatter_does_not_delay_a_hover,
    ),
    (
        "a_text_changed_while_formatting_gets_no_edits",
        a_text_changed_while_formatting_gets_no_edits,
    ),
    (
        "a_second_format_of_the_same_text_shares_the_run",
        a_second_format_of_the_same_text_shares_the_run,
    ),
    (
        "a_cancelled_format_kills_sqlfmt",
        a_cancelled_format_kills_sqlfmt,
    ),
    (
        "no_sqlfmt_says_what_was_tried",
        no_sqlfmt_says_what_was_tried,
    ),
    (
        "every_advertised_capability_answers_on_every_file_kind",
        every_advertised_capability_answers_on_every_file_kind,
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
    std::env::temp_dir().join(format!("dbt-s2-reading-tests-{}", std::process::id()))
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

/// The fenced blocks of a section of a golden file, each with the text before it.
fn golden_section(file: &str, section: &str) -> Vec<(String, String)> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens").join(file)).unwrap();
    let section = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section = section.split("\n## ").next().unwrap();
    let parts: Vec<&str> = section.split("```\n").collect();
    parts
        .chunks(2)
        .filter(|pair| pair.len() == 2)
        .map(|pair| (pair[0].to_string(), pair[1].trim_end().to_string()))
        .collect()
}

/// The block after the text that holds `sentence`.
fn golden_block(file: &str, section: &str, sentence: &str) -> String {
    golden_section(file, section)
        .into_iter()
        .find(|(before, _)| before.contains(sentence))
        .map(|(_, block)| block)
        .unwrap_or_else(|| panic!("no block after `{sentence}` in {file} {section}"))
}

/// The blocks after the text that holds `sentence`, up to the next text.
fn golden_blocks_after(file: &str, section: &str, sentence: &str) -> Vec<String> {
    let blocks = golden_section(file, section);
    let first = blocks
        .iter()
        .position(|(before, _)| before.contains(sentence))
        .unwrap_or_else(|| panic!("no block after `{sentence}`"));
    let mut found = vec![blocks[first].1.clone()];
    found.extend(
        blocks[first + 1..]
            .iter()
            .take_while(|(before, _)| before.trim().is_empty())
            .map(|(_, block)| block.clone()),
    );
    found
}

/// Each line with its runs of spaces made one.
fn squeeze(block: &str) -> Vec<String> {
    block
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect()
}

struct Client {
    root: PathBuf,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
    notifications: Vec<Notification>,
    /// Requests the server sent us.
    server_requests: Vec<Request>,
    /// Responses read while waiting for another.
    responses: Vec<Response>,
    capabilities: Value,
    server: Option<JoinHandle<()>>,
}

impl Client {
    /// A ready session on a fresh copy of `lint_vault` with `extra_files`.
    fn start(name: &str, extra_files: &[(&str, &str)], editor: Value) -> Client {
        Client::start_with(name, extra_files, editor, json!({}))
    }

    fn start_with(
        name: &str,
        extra_files: &[(&str, &str)],
        editor: Value,
        client_capabilities: Value,
    ) -> Client {
        let mut client =
            Client::start_unready(name, extra_files, editor, client_capabilities);
        client.wait_for_status("ready");
        client
    }

    fn start_unready(
        name: &str,
        extra_files: &[(&str, &str)],
        editor: Value,
        client_capabilities: Value,
    ) -> Client {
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
            server_requests: Vec::new(),
            responses: Vec::new(),
            capabilities: Value::Null,
            server: Some(server),
        };
        let options = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": scratch.join("cache").display().to_string(),
            "debounceMs": 50,
            "editor": editor,
        });
        let initialized = client.request(
            "initialize",
            json!({"processId": null, "rootUri": null,
                   "capabilities": client_capabilities,
                   "initializationOptions": options}),
        );
        client.capabilities = initialized["capabilities"].clone();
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
                self.server_requests.push(request);
            }
            Message::Response(response) => self.responses.push(response),
        }
    }

    /// Sends a request and returns its id without waiting.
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

    /// The outcome of the attempt to read this version of the open file.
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

    fn document(&self, relative: &str) -> Value {
        json!({"textDocument": {"uri": self.uri(relative)}})
    }

    /// `{textDocument, position}` at a 1-based `line:column`.
    fn at(&self, relative: &str, line: u32, column: u32) -> Value {
        json!({"textDocument": {"uri": self.uri(relative)},
               "position": {"line": line - 1, "character": column - 1}})
    }

    fn colours(&mut self, relative: &str) -> Vec<String> {
        let document = self.document(relative);
        let found = self.request("textDocument/semanticTokens/full", document);
        describe_tokens(&self.capabilities, &found["data"])
    }

    fn formatting_editor(&self, script: &str, name: &str) -> Value {
        stand_in_editor(&self.root, name, script, None)
    }

    fn set_editor(&mut self, editor: Value) {
        self.notify("dbtS2/editorOptions", editor);
    }

    fn shutdown(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
    }
}

/// Editor options whose `sqlfmt` is the shell script `name.sh` in the scratch folder
/// beside the project, run by `/bin/sh`.
fn stand_in_editor(
    root: &Path,
    name: &str,
    script: &str,
    limits: Option<Value>,
) -> Value {
    let folder = root.parent().unwrap().join("sqlfmt");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.sh"));
    std::fs::write(&path, script).unwrap();
    let mut format = json!({"sqlfmtPath": "/bin/sh",
                            "sqlfmtArgs": [path.display().to_string()]});
    if let Some(limits) = limits {
        format["timeLimitsMs"] = limits;
    }
    json!({"format": format})
}

fn stand_in_folder(client: &Client) -> PathBuf {
    client.root.parent().unwrap().join("sqlfmt")
}

/// `line:column-line:column kind marks`, 1-based, from the relative encoding.
fn describe_tokens(capabilities: &Value, data: &Value) -> Vec<String> {
    let legend = &capabilities["semanticTokensProvider"]["legend"];
    let kinds: Vec<&str> = legend["tokenTypes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| kind.as_str().unwrap())
        .collect();
    let marks: Vec<&str> = legend["tokenModifiers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|mark| mark.as_str().unwrap())
        .collect();
    let numbers: Vec<u64> = data
        .as_array()
        .unwrap()
        .iter()
        .map(|number| number.as_u64().unwrap())
        .collect();
    let (mut line, mut start) = (0, 0);
    numbers
        .chunks(5)
        .map(|token| {
            if token[0] > 0 {
                start = 0;
            }
            line += token[0];
            start += token[1];
            let set: Vec<&str> = marks
                .iter()
                .enumerate()
                .filter(|(bit, _)| token[4] & (1 << bit) != 0)
                .map(|(_, mark)| *mark)
                .collect();
            let described = format!(
                "{}:{}-{}:{} {} {}",
                line + 1,
                start + 1,
                line + 1,
                start + token[2] + 1,
                kinds[token[3] as usize],
                set.join(" ")
            );
            described.trim_end().to_string()
        })
        .collect()
}

/// The tokens of the golden block's lines.
fn tokens_on_lines_of(tokens: &[String], block: &[String]) -> Vec<String> {
    let line_of = |described: &str| described.split(':').next().unwrap().to_string();
    let lines: Vec<String> = block.iter().map(|entry| line_of(entry)).collect();
    tokens
        .iter()
        .filter(|token| lines.contains(&line_of(token)))
        .cloned()
        .collect()
}

/// `line:column-line:column`, 1-based.
fn place_of(range: &Value) -> String {
    let at = |position: &Value| {
        format!(
            "{}:{}",
            position["line"].as_u64().unwrap() + 1,
            position["character"].as_u64().unwrap() + 1
        )
    };
    format!("{}-{}", at(&range["start"]), at(&range["end"]))
}

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";
const DIM: &str = "models/marts/dim_customer.sql";
const MACRO_FILE: &str = "macros/import_chunked.sql";
const HUB: &str = "models/raw_vault/hub_customer.sql";
const SCRATCH: &str = "scratch.sql";

fn colours_of_the_model_are_the_goldens() {
    let mut client = Client::start("colours-model", &[], json!({}));
    let model = client.colours(CUSTOMER_ORDERS);
    for sentence in [
        "Line 1,", "Line 2,", "Line 3,", "Line 22,", "Line 28,", "Line 45,",
    ] {
        let block = squeeze(&golden_block("reading.md", "colours", sentence));
        assert_eq!(tokens_on_lines_of(&model, &block), block, "{sentence}");
    }
    let dim = client.colours(DIM);
    let block = squeeze(&golden_block("reading.md", "colours", "dim_customer.sql"));
    assert_eq!(tokens_on_lines_of(&dim, &block), block);
    assert!(
        client.server_requests.is_empty(),
        "no refresh without the client's support: {:?}",
        client.server_requests
    );
    client.shutdown();
}

fn colours_of_a_macro_file_are_the_goldens() {
    let mut client = Client::start("colours-macro", &[], json!({}));
    let found = client.colours(MACRO_FILE);
    let block = golden_block("reading.md", "colours", MACRO_FILE);
    assert_eq!(found, squeeze(&block));
    let calling =
        "select {{ import_chunked('a', 'b') }}, {{ adapter.dispatch('x')() }}\n";
    client.open(SCRATCH, calling);
    let found = client.colours(SCRATCH);
    assert_eq!(
        found,
        [
            "1:11-1:25 macro",
            "1:43-1:50 variable",
            "1:51-1:59 macro defaultLibrary",
        ],
        "a macro of the project has no defaultLibrary"
    );
    client.shutdown();
}

/// Asked at once, before the project is read; the answer is the same after it.
fn macros_of_the_project_are_no_library_before_the_project_is_read() {
    let mut client = Client::start_unready("colours-early", &[], json!({}), json!({}));
    let calling = "select {{ import_chunked('a', 'b') }}, {{ chunk_where('c') }}\n";
    client.open(SCRATCH, calling);
    let found = client.colours(SCRATCH);
    assert_eq!(found, ["1:11-1:25 macro", "1:43-1:54 macro defaultLibrary"]);
    client.wait_for_status("ready");
    assert_eq!(client.colours(SCRATCH), found);
    client.shutdown();
}

/// A model of `ctes` CTEs, each a few lines, reading the one before.
fn generate_large_model(ctes: usize) -> String {
    let mut text = String::from(
        "with c0 as (\n    select hub_customer_hkey, customer_bk, dv_load_ts\n    from {{ ref('hub_customer') }}\n)",
    );
    for index in 1..=ctes {
        text.push_str(&format!(
            ",\nc{index} as (\n    select\n        hub_customer_hkey,\n        customer_bk,\n        dv_load_ts,\n        upper(customer_bk) as upper_bk,\n        count(*) over (partition by hub_customer_hkey) as n,\n        cast(dv_load_ts as date) as day\n    from c{}\n)",
            index - 1
        ));
    }
    text.push_str(&format!("\nselect * from c{ctes}\n"));
    text
}

/// Parsing the compiled SQL of every request costs milliseconds per thousand lines
/// (debug build, 6,000 lines: about 100 ms); a repeated request is answered from
/// what the version of the text and of its analysis made.
fn colours_of_a_large_model_are_cached_by_version() {
    const LARGE: &str = "models/marts/large_model.sql";
    let large = generate_large_model(600);
    let extra = [(LARGE, large.as_str())];
    let mut client = Client::start("colours-cached", &extra, json!({}));
    client.open(LARGE, &large);
    client.text_analysed(LARGE, 1);
    let timed = |client: &mut Client, relative: &str| {
        let document = client.document(relative);
        let started = Instant::now();
        let found = client.request("textDocument/semanticTokens/full", document);
        (started.elapsed(), found)
    };
    let (first, tokens) = timed(&mut client, LARGE);
    let (second, again) = timed(&mut client, LARGE);
    println!(
        "{} lines: {first:?}, then {second:?}; the largest fixture model: {:?}",
        large.lines().count(),
        timed(&mut client, CUSTOMER_ORDERS).0
    );
    assert_eq!(tokens, again);
    assert!(second < Duration::from_millis(20), "{second:?}");
    client.change(LARGE, 2, &format!("-- a note\n{large}"));
    let (_, moved) = timed(&mut client, LARGE);
    assert_ne!(
        tokens, moved,
        "a newer version is not answered from the cache"
    );
    client.shutdown();
}

fn names_keep_their_colour_while_typing() {
    let mut client = Client::start("colours-typing", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let before = client.colours(CUSTOMER_ORDERS);
    let broken = saved.replacen("    customer_name,\n", "    customer_name +,\n", 1);
    assert_ne!(broken, saved);
    client.change(CUSTOMER_ORDERS, 2, &broken);
    client.text_analysed(CUSTOMER_ORDERS, 2);
    let typing = client.colours(CUSTOMER_ORDERS);
    for sentence in ["Line 1,", "Line 22,", "Line 45,"] {
        let block = squeeze(&golden_block("reading.md", "colours", sentence));
        assert_eq!(tokens_on_lines_of(&typing, &block), block, "{sentence}");
    }
    let lines_before = |tokens: &[String]| -> Vec<String> {
        tokens
            .iter()
            .filter(|token| {
                token.split(':').next().unwrap().parse::<u32>().unwrap() < 41
            })
            .cloned()
            .collect()
    };
    assert_eq!(lines_before(&typing), lines_before(&before));
    let shifted = format!("    -- a note\n{saved}");
    client.change(CUSTOMER_ORDERS, 3, &shifted);
    let moved = client.colours(CUSTOMER_ORDERS);
    let one_line_down: Vec<String> = before
        .iter()
        .map(|token| {
            let (place, rest) = token.split_once(' ').unwrap();
            let (start, end) = place.split_once('-').unwrap();
            let down = |at: &str| {
                let (line, column) = at.split_once(':').unwrap();
                format!("{}:{column}", line.parse::<u32>().unwrap() + 1)
            };
            format!("{}-{} {rest}", down(start), down(end))
        })
        .collect();
    assert_eq!(
        moved, one_line_down,
        "every name keeps its colour, a line down"
    );
    client.shutdown();
}

fn a_new_analysis_asks_the_editor_to_fetch_colours_again() {
    let capabilities = json!({"workspace": {"semanticTokens": {"refreshSupport": true},
                                            "inlayHint": {"refreshSupport": true}}});
    let mut client =
        Client::start_with("colours-refresh", &[], json!({}), capabilities);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.text_analysed(DIM, 1);
    client.server_requests.clear();
    let typed = saved.replace(
        "details.country_code\n",
        "details.country_code,\n    1 as one\n",
    );
    client.change(DIM, 2, &typed);
    assert_eq!(client.text_analysed(DIM, 2), "current");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !client
        .server_requests
        .iter()
        .any(|request| request.method == "workspace/semanticTokens/refresh")
    {
        assert!(Instant::now() < deadline, "no refresh");
        client.receive();
    }
    assert!(
        client
            .server_requests
            .iter()
            .any(|request| request.method == "workspace/inlayHint/refresh")
    );
    let found = client.colours(DIM);
    assert!(
        found.contains(&"6:10-6:13 property declaration".to_string()),
        "{found:?}"
    );
    client.shutdown();
}

/// `1-3` and the like, 1-based, from the first line to the last it hides.
fn describe_folds(found: &Value) -> Vec<String> {
    found
        .as_array()
        .unwrap()
        .iter()
        .map(|fold| {
            format!(
                "{}-{}",
                fold["startLine"].as_u64().unwrap() + 1,
                fold["endLine"].as_u64().unwrap() + 1
            )
        })
        .collect()
}

fn fold_lines(block: &str) -> Vec<String> {
    block
        .lines()
        .map(|line| line.split_whitespace().next().unwrap().to_string())
        .collect()
}

fn folds_are_the_goldens() {
    let before =
        std::fs::read_to_string(fixtures().join("edit/format/before.sql")).unwrap();
    let mut client = Client::start("folds", &[("before.sql", &before)], json!({}));
    let document = client.document(CUSTOMER_ORDERS);
    let found = client.request("textDocument/foldingRange", document);
    let golden =
        golden_block("reading.md", "folding", "customer_orders.sql`, in order");
    assert_eq!(describe_folds(&found), fold_lines(&golden));
    let document = client.document("before.sql");
    let found = client.request("textDocument/foldingRange", document);
    let golden = golden_block("reading.md", "folding", "before.sql");
    assert_eq!(describe_folds(&found), fold_lines(&golden));
    let document = client.document("models/sources.yml");
    let found = client.request("textDocument/foldingRange", document);
    assert_eq!(found, json!([]), "a YAML file is not folded as SQL");
    client.shutdown();
}

fn describe_selection(found: &Value) -> Vec<String> {
    let mut steps = Vec::new();
    let mut current = &found[0];
    while current.is_object() {
        steps.push(place_of(&current["range"]));
        current = &current["parent"];
    }
    steps
}

fn selection_grows_by_meaning() {
    let mut client = Client::start("selection-meaning", &[], json!({}));
    let text = client.text(CUSTOMER_ORDERS);
    let line = text.lines().nth(33).unwrap();
    let column = line.find("hub_customer_hkey").unwrap() as u32 + 2;
    let golden = golden_block("reading.md", "selection", "Expand Selection");
    let expected: Vec<String> = golden
        .lines()
        .map(|line| line.split_whitespace().next().unwrap().to_string())
        .collect();
    let mut params = client.document(CUSTOMER_ORDERS);
    params["positions"] = json!([{"line": 33, "character": column - 1}]);
    let found = client.request("textDocument/selectionRange", params.clone());
    assert_eq!(describe_selection(&found), expected);
    client.open(CUSTOMER_ORDERS, &text);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let found = client.request("textDocument/selectionRange", params);
    assert_eq!(describe_selection(&found), expected, "open, as saved");
    client.shutdown();
}

fn selection_goes_by_brackets_in_text_not_analysed() {
    let mut client = Client::start("selection-brackets", &[], json!({}));
    let text = "select coalesce(a, (b + c)) from\n";
    client.open(SCRATCH, text);
    let mut params = client.document(SCRATCH);
    params["positions"] = json!([{"line": 0, "character": 21}]);
    let found = client.request("textDocument/selectionRange", params);
    assert_eq!(
        describe_selection(&found),
        ["1:21-1:22", "1:20-1:27", "1:16-1:28", "1:1-1:33"],
        "the word, each pair of brackets in turn, the statement"
    );
    client.shutdown();
}

fn describe_links(found: &Value) -> Vec<(String, String, String)> {
    found
        .as_array()
        .unwrap()
        .iter()
        .map(|link| {
            (
                place_of(&link["range"]),
                link["tooltip"].as_str().unwrap().to_string(),
                link["target"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn links_are_the_goldens() {
    let docs = "{% docs customer %}\nA customer.\n{% enddocs %}\n";
    let mut client = Client::start("links", &[("models/docs.md", docs)], json!({}));
    let document = client.document(CUSTOMER_ORDERS);
    let found = describe_links(&client.request("textDocument/documentLink", document));
    let first = &found[0];
    assert_eq!(first.0, "2:27-2:39");
    assert_eq!(first.1, golden_block("reading.md", "links", "on line 2"));
    assert_eq!(first.2, client.uri(HUB));
    let document = client.document(HUB);
    let found = describe_links(&client.request("textDocument/documentLink", document));
    let tooltips = golden_blocks_after("reading.md", "links", "two links");
    assert_eq!(
        found
            .iter()
            .map(|(place, tooltip, _)| (place.as_str(), tooltip.as_str()))
            .collect::<Vec<_>>(),
        [
            ("1:67-1:70", tooltips[0].as_str()),
            ("1:74-1:86", tooltips[1].as_str())
        ]
    );
    let line = tooltips[1].rsplit(' ').next().unwrap();
    assert_eq!(
        found[1].2,
        format!("{}#L{line}", client.uri("models/sources.yml"))
    );
    client.open(SCRATCH, "select '{{ doc(\"customer\") }}' as d\n");
    let found = describe_links(
        &client.request("textDocument/documentLink", client.document(SCRATCH)),
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].1, "Open models/docs.md, line 1");
    assert_eq!(found[0].2, format!("{}#L1", client.uri("models/docs.md")));
    client.shutdown();
}

fn a_ref_that_names_nothing_has_no_link() {
    let mut client = Client::start("links-nothing", &[], json!({}));
    let text = "select * from {{ ref('no_such_model') }}\njoin {{ source('raw', 'nothing') }}\njoin {{ ref('hub_customer') }}\n";
    client.open(SCRATCH, text);
    let document = client.document(SCRATCH);
    let found = describe_links(&client.request("textDocument/documentLink", document));
    let places: Vec<&str> = found.iter().map(|(place, _, _)| place.as_str()).collect();
    assert_eq!(
        places,
        ["2:17-2:20", "3:14-3:26"],
        "the source `raw` exists, its table does not"
    );
    client.shutdown();
}

/// `name  kind  file[:line]`, as the golden lists them; the kind is the word the picker
/// shows, and the icon has to agree with it.
fn describe_symbols(client: &Client, found: &Value) -> Vec<String> {
    let root = format!("{}/", client.uri(""));
    let root = root.trim_end_matches('/').to_string() + "/";
    found
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| {
            let kind = symbol["containerName"].as_str().unwrap();
            let icon = match symbol["kind"].as_u64().unwrap() {
                5 => "model",
                23 => "source",
                1 => "seed",
                19 => "snapshot",
                12 => "macro",
                8 => "column",
                other => panic!("kind {other}"),
            };
            assert_eq!(icon, kind, "{symbol}");
            let uri = symbol["location"]["uri"].as_str().unwrap();
            let file = uri.strip_prefix(root.as_str()).unwrap_or(uri);
            let line = symbol["location"]["range"]["start"]["line"]
                .as_u64()
                .unwrap();
            let place = match line {
                0 => file.to_string(),
                line => format!("{file}:{}", line + 1),
            };
            format!("{} {kind} {place}", symbol["name"].as_str().unwrap())
        })
        .collect()
}

fn workspace_symbols_are_the_goldens() {
    let mut client = Client::start("symbols", &[], json!({}));
    for query in ["hub_cust", "chunk", "sat_c.seg"] {
        let found = client.request("workspace/symbol", json!({"query": query}));
        let golden = golden_block("reading.md", "symbols", &format!("`{query}`"));
        assert_eq!(
            describe_symbols(&client, &found),
            squeeze(&golden),
            "{query}"
        );
    }
    client.shutdown();
}

fn symbol_names(found: &Value) -> Vec<(String, u64)> {
    found
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| {
            (
                symbol["name"].as_str().unwrap().to_string(),
                symbol["selectionRange"]["start"]["line"].as_u64().unwrap() + 1,
            )
        })
        .collect()
}

fn a_model_without_ctes_has_its_columns_in_the_outline() {
    let mut client = Client::start("outline-columns", &[], json!({}));
    let expected = [
        ("hub_customer_hkey".to_string(), 2),
        ("customer_bk".to_string(), 3),
        ("customer_name".to_string(), 4),
        ("country_code".to_string(), 5),
    ];
    let found = client.request("textDocument/documentSymbol", client.document(DIM));
    assert_eq!(symbol_names(&found), expected, "saved");
    let text = client.text(DIM);
    client.open(DIM, &text);
    client.text_analysed(DIM, 1);
    let found = client.request("textDocument/documentSymbol", client.document(DIM));
    assert_eq!(symbol_names(&found), expected, "open");
    let typed = text.replace(
        "details.country_code\n",
        "details.country_code,\n    1 as one\n",
    );
    client.change(DIM, 2, &typed);
    client.text_analysed(DIM, 2);
    let found = client.request("textDocument/documentSymbol", client.document(DIM));
    assert_eq!(
        symbol_names(&found).last(),
        Some(&("one".to_string(), 6)),
        "typed"
    );
    client.shutdown();
}

const MORE_DEFINITIONS: &str = "{% test is_even(model, column_name) %}
select * from {{ model }} where mod({{ column_name }}, 2) = 1
{% endtest %}

{%- materialization quick, adapter='singlestore' -%}
{{ return({'relations': []}) }}
{%- endmaterialization %}
";

fn a_macro_file_has_its_macros_in_the_outline() {
    let extra = [("macros/more.sql", MORE_DEFINITIONS)];
    let mut client = Client::start("outline-macros", &extra, json!({}));
    let found =
        client.request("textDocument/documentSymbol", client.document(MACRO_FILE));
    assert_eq!(symbol_names(&found), [("import_chunked".to_string(), 2)]);
    assert_eq!(place_of(&found[0]["range"]), "2:1-7:16");
    let found = client.request(
        "textDocument/documentSymbol",
        client.document("macros/more.sql"),
    );
    assert_eq!(
        symbol_names(&found),
        [("is_even".to_string(), 1), ("quick".to_string(), 5)]
    );
    client.shutdown();
}

fn describe_highlights(found: &Value) -> Vec<String> {
    found
        .as_array()
        .unwrap()
        .iter()
        .map(|highlight| {
            let kind = match highlight["kind"].as_u64() {
                Some(3) => "write",
                _ => "read",
            };
            format!("{} {kind}", place_of(&highlight["range"]))
        })
        .collect()
}

fn highlights_are_the_goldens() {
    let mut client = Client::start("highlights", &[], json!({}));
    for (sentence, line, column) in
        [("On `customers`", 1, 7), ("On `order_rank`", 45, 20)]
    {
        let at = client.at(CUSTOMER_ORDERS, line, column);
        let found = client.request("textDocument/documentHighlight", at);
        let golden = golden_block("reading.md", "highlights", sentence);
        let mut found = describe_highlights(&found);
        found.sort_by_key(|place| {
            let (line, rest) = place.split_once(':').unwrap();
            let column: u32 = rest.split('-').next().unwrap().parse().unwrap();
            (line.parse::<u32>().unwrap(), column)
        });
        assert_eq!(found, squeeze(&golden), "{sentence}");
    }
    let at = client.at(CUSTOMER_ORDERS, 3, 10);
    let found = client.request("textDocument/documentHighlight", at);
    assert_eq!(
        describe_highlights(&found),
        ["3:8-3:19 read", "7:8-7:19 read"],
        "every call of the macro"
    );
    let text = "select * from {{ ref('hub_customer') }}\njoin {{ ref('sat_customer') }}\njoin {{ ref(\"hub_customer\") }}\n";
    client.open(SCRATCH, text);
    let found =
        client.request("textDocument/documentHighlight", client.at(SCRATCH, 1, 24));
    assert_eq!(
        describe_highlights(&found),
        ["1:23-1:35 read", "3:14-3:26 read"],
        "every ref of the model"
    );
    client.shutdown();
}

fn whole_file(client: &Client, relative: &str) -> Value {
    json!({"textDocument": {"uri": client.uri(relative)},
           "range": {"start": {"line": 0, "character": 0},
                     "end": {"line": 10000, "character": 0}}})
}

/// `line:column label` per hint, 1-based.
fn describe_hints(found: &Value) -> Vec<(String, String)> {
    found
        .as_array()
        .unwrap()
        .iter()
        .map(|hint| {
            let at = &hint["position"];
            (
                format!(
                    "{}:{} {}",
                    at["line"].as_u64().unwrap() + 1,
                    at["character"].as_u64().unwrap() + 1,
                    hint["label"].as_str().unwrap()
                ),
                hint["tooltip"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// `(line, label)` of the stars the golden lists after the first one: `Line 6
/// (`sat_customer`): `5 columns`.`
fn golden_star_counts() -> Vec<(u32, String)> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/reading.md")).unwrap();
    let section = text.split("\n## hints\n").nth(1).expect("section hints");
    let section = section.split("\n## ").next().unwrap().replace('\n', " ");
    section
        .split("Line ")
        .skip(1)
        .filter_map(|piece| {
            let line: u32 = piece.split(' ').next()?.parse().ok()?;
            let (_, label) = piece.split_once("): `")?;
            Some((line, label.split('`').next()?.to_string()))
        })
        .collect()
}

fn star_hints_are_the_goldens() {
    let mut client = Client::start("hints", &[], json!({}));
    let found = describe_hints(&client.request(
        "textDocument/inlayHint",
        whole_file(&client, CUSTOMER_ORDERS),
    ));
    let label = golden_block("reading.md", "hints", "after `2:13`");
    let tooltip = golden_block("reading.md", "hints", "Its tooltip");
    let first = found
        .iter()
        .find(|(hint, _)| hint.starts_with("2:"))
        .unwrap();
    assert_eq!(first.0, format!("2:13 {label}"));
    assert_eq!(first.1, tooltip);
    let counts = golden_star_counts();
    assert_eq!(
        counts.len(),
        4,
        "the golden names four more stars: {counts:?}"
    );
    for (line, label) in &counts {
        assert!(
            found
                .iter()
                .any(|(hint, _)| hint == &format!("{line}:13 {label}")),
            "line {line}: {found:?}"
        );
    }
    assert_eq!(found.len(), counts.len() + 1, "no other star has a hint");
    client.shutdown();
}

fn a_star_over_unknown_columns_has_no_hint() {
    let mut client = Client::start("hints-unknown", &[], json!({}));
    let stream = "models/staging/stg_orders_stream.sql";
    let found = client.request("textDocument/inlayHint", whole_file(&client, stream));
    assert_eq!(found, json!([]));
    client.shutdown();
}

fn star_hints_follow_the_option() {
    let capabilities = json!({"workspace": {"inlayHint": {"refreshSupport": true}}});
    let off = json!({"inlayHints": {"starColumns": false}});
    let mut client = Client::start_with("hints-option", &[], off, capabilities);
    let found = client.request(
        "textDocument/inlayHint",
        whole_file(&client, CUSTOMER_ORDERS),
    );
    assert_eq!(found, json!([]));
    client.server_requests.clear();
    client.set_editor(json!({"inlayHints": {"starColumns": true}}));
    let found = client.request(
        "textDocument/inlayHint",
        whole_file(&client, CUSTOMER_ORDERS),
    );
    assert!(!describe_hints(&found).is_empty());
    assert!(
        client
            .server_requests
            .iter()
            .any(|request| request.method == "workspace/inlayHint/refresh"),
        "{:?}",
        client.server_requests
    );
    client.shutdown();
}

fn describe_item(item: &Value) -> String {
    format!(
        "{} {}",
        item["name"].as_str().unwrap(),
        item["detail"].as_str().unwrap()
    )
}

fn the_model_graph_is_the_golden() {
    let mut client = Client::start("model-graph", &[], json!({}));
    let item =
        client.request("textDocument/prepareCallHierarchy", client.at(HUB, 1, 3));
    let golden = golden_block("reading.md", "model graph", "The item for");
    assert_eq!(squeeze(&describe_item(&item[0])), squeeze(&golden));
    let on_ref = client.request(
        "textDocument/prepareCallHierarchy",
        client.at(CUSTOMER_ORDERS, 2, 30),
    );
    assert_eq!(on_ref, item, "on a ref of the model");
    let incoming =
        client.request("callHierarchy/incomingCalls", json!({"item": item[0]}));
    let found: Vec<String> = incoming
        .as_array()
        .unwrap()
        .iter()
        .map(|call| {
            let line = call["fromRanges"][0]["start"]["line"].as_u64().unwrap() + 1;
            format!("{}:{line}", describe_item(&call["from"]))
        })
        .collect();
    let golden = golden_block("reading.md", "model graph", "Incoming");
    assert_eq!(squeeze(&found.join("\n")), squeeze(&golden));
    let outgoing =
        client.request("callHierarchy/outgoingCalls", json!({"item": item[0]}));
    let found: Vec<String> = outgoing
        .as_array()
        .unwrap()
        .iter()
        .map(|call| {
            let line = call["to"]["range"]["start"]["line"].as_u64().unwrap() + 1;
            assert_eq!(place_of(&call["fromRanges"][0]), "1:74-1:86");
            format!("{}:{line}", describe_item(&call["to"]))
        })
        .collect();
    let golden = golden_block("reading.md", "model graph", "Outgoing");
    assert_eq!(squeeze(&found.join("\n")), squeeze(&golden));
    client.shutdown();
}

fn golden_pair() -> (String, String) {
    let read = |name: &str| {
        std::fs::read_to_string(fixtures().join("edit/format").join(name)).unwrap()
    };
    (read("before.sql"), read("after.sql"))
}

fn format_document(client: &mut Client, relative: &str, on_save: bool) -> Value {
    let params = json!({"uri": client.uri(relative), "onSave": on_save});
    client.request("dbtS2/formatDocument", params)
}

fn editor_options_change_without_a_restart() {
    let (before, after) = golden_pair();
    let start = json!({"format": {"sqlfmtPath": "/no/such/sqlfmt"},
                       "inlayHints": {"starColumns": false},
                       "completion": {"modelsAsRef": false}});
    let capabilities = json!({"workspace": {"inlayHint": {"refreshSupport": true}}});
    let mut client = Client::start_with(
        "editor-options",
        &[("before.sql", &before)],
        start,
        capabilities,
    );
    let found = format_document(&mut client, "before.sql", false);
    assert_eq!(found["outcome"], "notFormatted", "{found}");
    let folder = stand_in_folder(&client);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("after.sql"), &after).unwrap();
    let script = format!(
        "cat > /dev/null\ncat '{}'\n",
        folder.join("after.sql").display()
    );
    let editor = client.formatting_editor(&script, "writes-after");
    client.set_editor(editor);
    let found = format_document(&mut client, "before.sql", false);
    assert_eq!(found["outcome"], "formatted", "{found}");
    assert_eq!(found["edits"][0]["newText"], after.as_str());
    let found = client.request(
        "textDocument/inlayHint",
        whole_file(&client, CUSTOMER_ORDERS),
    );
    assert!(
        !describe_hints(&found).is_empty(),
        "a missing part means its default"
    );
    client.shutdown();
}

fn format_answers_formatted_unchanged_and_not_formatted() {
    let (before, after) = golden_pair();
    let mut client =
        Client::start("format-outcomes", &[("before.sql", &before)], json!({}));
    let folder = stand_in_folder(&client);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("after.sql"), &after).unwrap();
    let wrong = after.replacen("sum(orders.amount)", "sum(orders.amont)", 1);
    std::fs::write(folder.join("wrong.sql"), &wrong).unwrap();
    let writes = |name: &str| {
        format!("cat > /dev/null\ncat '{}'\n", folder.join(name).display())
    };
    client.open("before.sql", &before);

    let editor = client.formatting_editor(&writes("after.sql"), "after");
    client.set_editor(editor);
    let found = format_document(&mut client, "before.sql", false);
    assert_eq!(found["outcome"], "formatted", "{found}");
    let edits = found["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["newText"], after.as_str());
    let last_line = before.lines().count() as u64;
    assert_eq!(
        edits[0]["range"]["start"],
        json!({"line": 0, "character": 0})
    );
    assert_eq!(
        edits[0]["range"]["end"],
        json!({"line": last_line, "character": 0})
    );
    let standard = client.request(
        "textDocument/formatting",
        json!({"textDocument": {"uri": client.uri("before.sql")},
               "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    assert_eq!(
        standard, found["edits"],
        "the standard request gives the same edits"
    );

    let editor = client.formatting_editor("exec cat\n", "itself");
    client.set_editor(editor);
    let found = format_document(&mut client, "before.sql", false);
    assert_eq!(found, json!({"outcome": "unchanged"}));

    let editor = client.formatting_editor(&writes("wrong.sql"), "wrong");
    client.set_editor(editor);
    let found = format_document(&mut client, "before.sql", false);
    let golden = golden_block(
        "format.md",
        "Refused, with what the user reads",
        "has another word",
    );
    assert_eq!(found, json!({"outcome": "notFormatted", "message": golden}));
    let standard = client.request(
        "textDocument/formatting",
        json!({"textDocument": {"uri": client.uri("before.sql")},
               "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    assert_eq!(standard, json!([]));

    let found = format_document(&mut client, "models/sources.yml", false);
    assert_eq!(
        found,
        json!({"outcome": "unchanged"}),
        "only SQL is formatted"
    );
    client.shutdown();
}

fn format_on_save_gives_up_sooner_and_says_so() {
    let (before, _) = golden_pair();
    let mut client =
        Client::start("format-on-save", &[("before.sql", &before)], json!({}));
    let limits = json!({"byHand": 10000, "onSave": 300});
    let editor =
        stand_in_editor(&client.root, "slow", "sleep 2\nexec cat\n", Some(limits));
    client.set_editor(editor);
    let started = Instant::now();
    let found = format_document(&mut client, "before.sql", true);
    assert!(
        started.elapsed() < Duration::from_millis(1800),
        "{:?}",
        started.elapsed()
    );
    let golden = golden_blocks_after(
        "format.md",
        "Refused, with what the user reads",
        "did not finish",
    )
    .into_iter()
    .find(|block| block.contains("Format Document gives it"))
    .unwrap();
    let expected = golden.replace("3 seconds", "300 milliseconds");
    assert_eq!(
        found,
        json!({"outcome": "notFormatted", "message": expected})
    );
    let found = format_document(&mut client, "before.sql", false);
    assert_eq!(found, json!({"outcome": "unchanged"}), "by hand it waits");
    client.shutdown();
}

fn a_slow_formatter_does_not_delay_a_hover() {
    let (before, _) = golden_pair();
    let mut client =
        Client::start("format-slow-hover", &[("before.sql", &before)], json!({}));
    let editor = client.formatting_editor("sleep 3\nexec cat\n", "slow");
    client.set_editor(editor);
    let format = client.send_request(
        "dbtS2/formatDocument",
        json!({"uri": client.uri("before.sql"), "onSave": false}),
    );
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    client.request("textDocument/hover", client.at(CUSTOMER_ORDERS, 22, 20));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    assert!(
        !client
            .responses
            .iter()
            .any(|response| response.id == format),
        "the hover came first"
    );
    let answer = client.response(&format);
    assert_eq!(
        answer.response_result.unwrap(),
        json!({"outcome": "unchanged"})
    );
    client.shutdown();
}

fn a_text_changed_while_formatting_gets_no_edits() {
    let (before, after) = golden_pair();
    let mut client =
        Client::start("format-changed", &[("before.sql", &before)], json!({}));
    let folder = stand_in_folder(&client);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("after.sql"), &after).unwrap();
    let script = format!(
        "cat > /dev/null\nsleep 1\ncat '{}'\n",
        folder.join("after.sql").display()
    );
    let editor = client.formatting_editor(&script, "late");
    client.set_editor(editor);
    client.open("before.sql", &before);
    let format = client.send_request(
        "dbtS2/formatDocument",
        json!({"uri": client.uri("before.sql"), "onSave": false}),
    );
    std::thread::sleep(Duration::from_millis(200));
    client.change("before.sql", 2, &format!("{before}-- typed\n"));
    let answer = client.response(&format);
    let error = answer.response_result.unwrap_err();
    assert_eq!(error.code, -32801, "ContentModified: {}", error.message);
    client.shutdown();
}

fn a_second_format_of_the_same_text_shares_the_run() {
    let (before, _) = golden_pair();
    let mut client =
        Client::start("format-twice", &[("before.sql", &before)], json!({}));
    let folder = stand_in_folder(&client);
    std::fs::create_dir_all(&folder).unwrap();
    let runs = folder.join("runs");
    let script = format!("echo run >> '{}'\nsleep 1\nexec cat\n", runs.display());
    let editor = client.formatting_editor(&script, "counted");
    client.set_editor(editor);
    let params = json!({"uri": client.uri("before.sql"), "onSave": false});
    let first = client.send_request("dbtS2/formatDocument", params.clone());
    let second = client.send_request("dbtS2/formatDocument", params);
    let first = client.response(&first).response_result.unwrap();
    let second = client.response(&second).response_result.unwrap();
    assert_eq!(first, json!({"outcome": "unchanged"}));
    assert_eq!(second, first);
    let count = std::fs::read_to_string(&runs).unwrap().lines().count();
    assert_eq!(count, 1, "one sqlfmt for both");
    client.shutdown();
}

fn a_cancelled_format_kills_sqlfmt() {
    let (before, _) = golden_pair();
    let mut client =
        Client::start("format-cancel", &[("before.sql", &before)], json!({}));
    let folder = stand_in_folder(&client);
    std::fs::create_dir_all(&folder).unwrap();
    let pid = folder.join("pid");
    let script = format!("echo $$ > '{}'\nexec sleep 30\n", pid.display());
    let editor = client.formatting_editor(&script, "endless");
    client.set_editor(editor);
    let format = client.send_request(
        "dbtS2/formatDocument",
        json!({"uri": client.uri("before.sql"), "onSave": false}),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read_to_string(&pid).map_or(true, |text| text.trim().is_empty()) {
        assert!(Instant::now() < deadline, "sqlfmt never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let started = Instant::now();
    client.notify("$/cancelRequest", json!({"id": format}));
    let answer = client.response(&format);
    assert_eq!(
        answer.response_result.unwrap_err().code,
        -32800,
        "RequestCancelled"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    let process = PathBuf::from(format!(
        "/proc/{}",
        std::fs::read_to_string(&pid).unwrap().trim()
    ));
    let deadline = Instant::now() + Duration::from_secs(2);
    while process.exists() {
        assert!(Instant::now() < deadline, "sqlfmt still runs");
        std::thread::sleep(Duration::from_millis(20));
    }
    client.shutdown();
}

fn no_sqlfmt_says_what_was_tried() {
    let (before, _) = golden_pair();
    let mut client =
        Client::start("format-none", &[("before.sql", &before)], json!({}));
    let found = format_document(&mut client, "before.sql", false);
    let golden = golden_block(
        "format.md",
        "Refused, with what the user reads",
        "was not found",
    );
    assert_eq!(found, json!({"outcome": "notFormatted", "message": golden}));
    client.set_editor(json!({"format": {"sqlfmtPath": "/no/such/sqlfmt"}}));
    let found = format_document(&mut client, "before.sql", false);
    assert_eq!(
        found["message"],
        "Not formatted: dbt S2 formats with sqlfmt and found none (tried: `/no/such/sqlfmt` from dbtS2.format.sqlfmtPath, sqlfmt on your PATH). Install it, or correct dbtS2.format.sqlfmtPath."
    );
    client.shutdown();
}

const DISABLED_MODEL: &str = "{{ config(enabled=false) }}\nselect 1 as one\n";
const SINGULAR_TEST: &str =
    "select * from {{ ref('hub_customer') }} where customer_bk is null\n";
const SNAPSHOT: &str = "{% snapshot customer_snapshot %}\n{{ config(unique_key='hub_customer_hkey', strategy='check', check_cols='all', target_schema='snapshots') }}\nselect * from {{ ref('hub_customer') }}\n{% endsnapshot %}\n";
const ANALYSIS: &str = "select count(*) from {{ ref('hub_customer') }}\n";

/// The request each capability is advertised for; one the table does not know fails.
fn requests_of(capability: &str, uri: &str) -> Vec<(&'static str, Value)> {
    let document = json!({"textDocument": {"uri": uri}});
    let at =
        json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 2}});
    let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 3, "character": 0}});
    match capability {
        "textDocumentSync" => Vec::new(),
        "definitionProvider" => vec![("textDocument/definition", at)],
        "referencesProvider" => {
            let mut params = at;
            params["context"] = json!({"includeDeclaration": true});
            vec![("textDocument/references", params)]
        }
        "hoverProvider" => vec![("textDocument/hover", at)],
        "completionProvider" => {
            let mut params = at;
            params["context"] = json!({"triggerKind": 1});
            vec![("textDocument/completion", params)]
        }
        "signatureHelpProvider" => vec![("textDocument/signatureHelp", at)],
        "documentSymbolProvider" => vec![("textDocument/documentSymbol", document)],
        "codeLensProvider" => vec![("textDocument/codeLens", document)],
        "codeActionProvider" => {
            let mut params = document;
            params["range"] = range;
            params["context"] = json!({"diagnostics": []});
            vec![("textDocument/codeAction", params)]
        }
        "semanticTokensProvider" => {
            vec![("textDocument/semanticTokens/full", document)]
        }
        "foldingRangeProvider" => vec![("textDocument/foldingRange", document)],
        "selectionRangeProvider" => {
            let mut params = document;
            params["positions"] = json!([{"line": 0, "character": 2}]);
            vec![("textDocument/selectionRange", params)]
        }
        "documentLinkProvider" => vec![("textDocument/documentLink", document)],
        "workspaceSymbolProvider" => {
            vec![("workspace/symbol", json!({"query": "hub"}))]
        }
        "documentHighlightProvider" => vec![("textDocument/documentHighlight", at)],
        "inlayHintProvider" => {
            let mut params = document;
            params["range"] = range;
            vec![("textDocument/inlayHint", params)]
        }
        "callHierarchyProvider" => vec![("textDocument/prepareCallHierarchy", at)],
        "documentFormattingProvider" => {
            let mut params = document;
            params["options"] = json!({"tabSize": 4, "insertSpaces": true});
            vec![("textDocument/formatting", params)]
        }
        "renameProvider" => {
            let mut rename = at.clone();
            rename["newName"] = json!("renamed_name");
            vec![
                ("textDocument/prepareRename", at),
                ("textDocument/rename", rename),
            ]
        }
        "workspace" => {
            let renamed = uri.replace(".sql", "_renamed.sql");
            let files = json!({"files": [{"oldUri": uri, "newUri": renamed}]});
            vec![("workspace/willRenameFiles", files)]
        }
        other => panic!("`{other}` is advertised; add its requests to this test"),
    }
}

/// A rename that cannot be made answers with its sentence, which the editor shows.
fn is_refusal_of_a_rename(method: &str, error: &lsp_server::ResponseError) -> bool {
    let rename =
        ["textDocument/prepareRename", "textDocument/rename"].contains(&method);
    let failed = error.code == lsp_server::ErrorCode::RequestFailed as i32;
    rename && failed && error.message.ends_with('.')
}

fn ask_everything(client: &mut Client, files: &[&str]) {
    let capabilities: Vec<String> = client
        .capabilities
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    for relative in files {
        let uri = client.uri(relative);
        for capability in &capabilities {
            for (method, params) in requests_of(capability, &uri) {
                let id = client.send_request(method, params);
                let answer = client.response(&id);
                if let Err(error) = &answer.response_result
                    && !is_refusal_of_a_rename(method, error)
                {
                    panic!("{method} on {relative}: {}", error.message);
                }
                let Ok(items) = answer.response_result else {
                    continue;
                };
                if method == "textDocument/completion" {
                    for item in items["items"].as_array().into_iter().flatten().take(5)
                    {
                        let id =
                            client.send_request("completionItem/resolve", item.clone());
                        let answer = client.response(&id);
                        assert!(
                            answer.response_result.is_ok(),
                            "completionItem/resolve on {relative}"
                        );
                    }
                }
                if method == "textDocument/prepareCallHierarchy" && items.is_array() {
                    for direction in
                        ["callHierarchy/incomingCalls", "callHierarchy/outgoingCalls"]
                    {
                        let item = json!({"item": items[0]});
                        let id = client.send_request(direction, item);
                        let answer = client.response(&id);
                        assert!(
                            answer.response_result.is_ok(),
                            "{direction} on {relative}"
                        );
                    }
                }
            }
        }
    }
}

/// A file of `procedures.md`: the SQL block after its heading.
fn procedures_golden_file(path: &str) -> String {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/procedures.md")).unwrap();
    let after = text.split(&format!("### `{path}`\n")).nth(1).unwrap();
    let block = after.split("```sql\n").nth(1).unwrap();
    block.split("\n```\n").next().unwrap().to_string() + "\n"
}

fn every_advertised_capability_answers_on_every_file_kind() {
    let procedures = procedures_golden_file("procedures/load_orders.sql");
    let pipeline = procedures_golden_file("pipelines/orders_feed.sql");
    let extra = [
        ("models/marts/turned_off.sql", DISABLED_MODEL),
        ("tests/no_empty_keys.sql", SINGULAR_TEST),
        ("snapshots/customer_snapshot.sql", SNAPSHOT),
        ("analyses/customer_count.sql", ANALYSIS),
        ("scratch.sql", "select 1 as one\n"),
        ("procedures/load_orders.sql", procedures.as_str()),
        ("pipelines/orders_feed.sql", pipeline.as_str()),
        ("models/notes.txt", "Notes on the models.\n"),
        (
            "notes/broken.yml",
            "models:\n  - name: customer_orders\n    config: [shard_key: \n",
        ),
    ];
    let files = [
        CUSTOMER_ORDERS,
        "models/marts/turned_off.sql",
        MACRO_FILE,
        "tests/no_empty_keys.sql",
        "snapshots/customer_snapshot.sql",
        "analyses/customer_count.sql",
        "scratch.sql",
        "procedures/load_orders.sql",
        "pipelines/orders_feed.sql",
        "models/notes.txt",
        "models/sources.yml",
        "models/marts/_marts.yml",
        "notes/broken.yml",
    ];
    let tools = scratch_root().join("capabilities-tools").join("project");
    let editor = stand_in_editor(&tools, "itself", "exec cat\n", None);
    let mut client = Client::start_unready("capabilities", &extra, editor, json!({}));
    ask_everything(&mut client, &files);
    client.wait_for_status("ready");
    ask_everything(&mut client, &files);
    for relative in files {
        let text = client.text(relative);
        client.open(relative, &text);
    }
    ask_everything(&mut client, &files);
    client.shutdown();
}
