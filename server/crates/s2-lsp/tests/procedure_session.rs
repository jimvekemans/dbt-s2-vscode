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
    (
        "a_byte_order_mark_leaves_a_procedure_file_as_it_reads_without_it",
        a_byte_order_mark_leaves_a_procedure_file_as_it_reads_without_it,
    ),
    (
        "a_parameter_or_variable_has_its_type_and_where_it_is_declared",
        a_parameter_or_variable_has_its_type_and_where_it_is_declared,
    ),
    (
        "what_is_no_name_of_the_routine_has_no_card_of_it",
        what_is_no_name_of_the_routine_has_no_card_of_it,
    ),
    (
        "a_table_in_a_body_has_the_card_a_model_shows",
        a_table_in_a_body_has_the_card_a_model_shows,
    ),
    (
        "a_call_of_a_routine_a_file_creates_has_its_signature_and_file",
        a_call_of_a_routine_a_file_creates_has_its_signature_and_file,
    ),
    (
        "a_routine_of_a_file_being_typed_is_read_as_typed",
        a_routine_of_a_file_being_typed_is_read_as_typed,
    ),
    (
        "completion_in_a_body_offers_the_names_in_scope",
        completion_in_a_body_offers_the_names_in_scope,
    ),
    (
        "inside_a_query_a_body_gets_the_list_a_model_query_gets",
        inside_a_query_a_body_gets_the_list_a_model_query_gets,
    ),
    (
        "completion_in_a_body_offers_nothing_where_no_name_can_be_written",
        completion_in_a_body_offers_nothing_where_no_name_can_be_written,
    ),
    (
        "the_head_of_an_if_or_while_offers_names_only_where_a_value_can_be_written",
        the_head_of_an_if_or_while_offers_names_only_where_a_value_can_be_written,
    ),
    (
        "the_card_beside_a_name_of_the_routine_is_its_hover",
        the_card_beside_a_name_of_the_routine_is_its_hover,
    ),
    (
        "signature_help_works_in_a_query_of_a_body",
        signature_help_works_in_a_query_of_a_body,
    ),
    (
        "the_outline_of_a_pipeline_is_the_golden",
        the_outline_of_a_pipeline_is_the_golden,
    ),
    (
        "the_target_table_of_a_pipeline_has_the_card_of_a_model",
        the_target_table_of_a_pipeline_has_the_card_of_a_model,
    ),
    (
        "completion_in_a_pipeline_offers_the_words_that_fit_and_the_columns",
        completion_in_a_pipeline_offers_the_words_that_fit_and_the_columns,
    ),
    (
        "no_answer_about_a_pipeline_shows_a_secret",
        no_answer_about_a_pipeline_shows_a_secret,
    ),
    (
        "no_answer_about_a_broken_pipeline_shows_a_secret",
        no_answer_about_a_broken_pipeline_shows_a_secret,
    ),
    (
        "definition_goes_to_where_a_name_is_declared_or_created",
        definition_goes_to_where_a_name_is_declared_or_created,
    ),
    (
        "no_definition_for_what_is_no_name_of_the_routine",
        no_definition_for_what_is_no_name_of_the_routine,
    ),
    (
        "references_are_every_place_that_reads_the_name",
        references_are_every_place_that_reads_the_name,
    ),
    (
        "references_without_the_declaration_leave_out_the_definitions",
        references_without_the_declaration_leave_out_the_definitions,
    ),
    (
        "a_call_typed_into_an_open_file_is_a_reference_and_a_deleted_one_is_not",
        a_call_typed_into_an_open_file_is_a_reference_and_a_deleted_one_is_not,
    ),
    (
        "a_call_in_a_model_is_a_reference_and_goes_to_the_definition",
        a_call_in_a_model_is_a_reference_and_goes_to_the_definition,
    ),
    (
        "prepare_rename_gives_the_name_and_where_it_stands",
        prepare_rename_gives_the_name_and_where_it_stands,
    ),
    (
        "renaming_a_name_of_a_routine_is_applied_at_once_with_the_golden_edits",
        renaming_a_name_of_a_routine_is_applied_at_once_with_the_golden_edits,
    ),
    (
        "renaming_a_routine_opens_the_preview_under_the_first_line_of_the_report",
        renaming_a_routine_opens_the_preview_under_the_first_line_of_the_report,
    ),
    (
        "a_rename_reads_the_files_as_they_are_typed",
        a_rename_reads_the_files_as_they_are_typed,
    ),
    (
        "a_rename_that_cannot_be_proven_says_why_in_the_editor",
        a_rename_that_cannot_be_proven_says_why_in_the_editor,
    ),
    (
        "a_word_that_names_an_object_has_no_card_of_the_parameter",
        a_word_that_names_an_object_has_no_card_of_the_parameter,
    ),
    (
        "renaming_a_parameter_leaves_the_objects_it_spells",
        renaming_a_parameter_leaves_the_objects_it_spells,
    ),
    (
        "a_broken_file_shows_the_sentence_of_the_golden",
        a_broken_file_shows_the_sentence_of_the_golden,
    ),
    (
        "a_file_without_the_break_shows_no_such_sentence",
        a_file_without_the_break_shows_no_such_sentence,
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
const MONTH_END: &str = "procedures/month_end.sql";
const ORDERS_FEED: &str = "pipelines/orders_feed.sql";
const ORDERS_PROC: &str = "pipelines/orders_proc.sql";
const FEE_REPORT: &str = "models/marts/fee_report.sql";
const OBJECT_NAMES: &str = "procedures/object_names.sql";
const ALIAS_NAMES: &str = "procedures/alias_names.sql";
const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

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

fn position_of(text: &str, offset: usize) -> (u32, u32) {
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |found| found + 1);
    (line, before[line_start..].encode_utf16().count() as u32)
}

/// The card as the golden shows it: links as `[name]`.
fn plain(markdown: &str) -> String {
    s2_cards::strip_link_targets(markdown)
        .trim_end()
        .to_string()
}

/// The 4-backtick block after the text that holds `sentence`, in the hover section.
fn card_after(sentence: &str) -> String {
    let text = golden();
    let section = text.split("\n## hover\n").nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    let mut blocks = section.split("````\n").collect::<Vec<_>>();
    // Text, block, text, block, ..., text.
    let mut found = None;
    while blocks.len() >= 2 {
        let above = blocks.remove(0);
        let block = blocks.remove(0);
        if above.contains(sentence) {
            found = Some(block.trim_end().to_string());
            break;
        }
    }
    found.unwrap_or_else(|| panic!("no card after `{sentence}`"))
}

struct Client {
    root: PathBuf,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
    notifications: Vec<Notification>,
    responses: Vec<Response>,
    /// The version of each open file's text.
    versions: std::collections::BTreeMap<String, i32>,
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
            versions: std::collections::BTreeMap::new(),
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
        match self.try_request(method, params) {
            Ok(result) => result,
            Err(message) => panic!("{method} failed: {message}"),
        }
    }

    /// The answer, or the sentence the server refuses with.
    fn try_request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        loop {
            if let Some(position) =
                self.responses.iter().position(|found| found.id == id)
            {
                return self
                    .responses
                    .remove(position)
                    .response_result
                    .map_err(|error| error.message);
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

    /// Puts `text` on screen: the file is opened, or its text changed.
    fn show(&mut self, relative: &str, text: &str) {
        let uri = self.uri(relative);
        match self.versions.get(relative).copied() {
            None => {
                self.versions.insert(relative.to_string(), 1);
                self.notify(
                    "textDocument/didOpen",
                    json!({"textDocument": {"uri": uri, "languageId": "jinja-sql",
                                            "version": 1, "text": text}}),
                );
            }
            Some(version) => {
                self.versions.insert(relative.to_string(), version + 1);
                self.notify(
                    "textDocument/didChange",
                    json!({"textDocument": {"uri": uri, "version": version + 1},
                           "contentChanges": [{"text": text}]}),
                );
            }
        }
    }

    fn open(&mut self, relative: &str, text: &str) {
        self.show(relative, text);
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

    /// Everything published for a file opened with `text`, once a problem has been.
    fn problems_of_new_file(&mut self, relative: &str, text: &str) -> Vec<String> {
        self.open(relative, text);
        let uri = self.uri(relative);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let published: Vec<&Value> = self
                .notifications
                .iter()
                .filter(|note| {
                    note.method == "textDocument/publishDiagnostics"
                        && note.params["uri"] == uri.as_str()
                })
                .map(|note| &note.params)
                .collect();
            if published
                .iter()
                .any(|params| !params["diagnostics"].as_array().unwrap().is_empty())
            {
                return published.iter().map(|params| params.to_string()).collect();
            }
            assert!(Instant::now() < deadline, "no problem for {relative}");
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

    /// The items of `textDocument/completion` at `▮` in `text_with_cursor`, as the
    /// golden prints them, in the order the editor keeps (`sortText`).
    fn complete(&mut self, relative: &str, text_with_cursor: &str) -> Vec<String> {
        describe_items(&self.ask_completion(relative, text_with_cursor))
    }

    fn ask_completion(&mut self, relative: &str, text_with_cursor: &str) -> Value {
        let offset = text_with_cursor.find('▮').expect("a cursor");
        let text = text_with_cursor.replacen('▮', "", 1);
        let (line, character) = position_of(&text, offset);
        self.show(relative, &text);
        self.request(
            "textDocument/completion",
            json!({"textDocument": {"uri": self.uri(relative)},
                   "position": {"line": line, "character": character},
                   "context": {"triggerKind": 1}}),
        )
    }

    /// The card at the first character of `marker` (plus `shift`) in `text`, the text
    /// of the file on screen.
    fn hover_in(
        &mut self,
        relative: &str,
        text: &str,
        marker: &str,
        shift: usize,
    ) -> Option<String> {
        let offset = text
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} in {relative}"));
        let (line, character) = position_of(text, offset + shift);
        let found = self.request(
            "textDocument/hover",
            json!({"textDocument": {"uri": self.uri(relative)},
                   "position": {"line": line, "character": character}}),
        );
        assert!(
            found.is_null() || found["contents"]["kind"] == "markdown",
            "{found}"
        );
        found["contents"]["value"].as_str().map(str::to_string)
    }

    /// The places of `textDocument/definition` (`include` is `None`) or
    /// `textDocument/references` at the first character of `marker` (plus `shift`) in
    /// `text`, as the golden prints them: `file line:column-line:column`.
    fn places_at(
        &mut self,
        relative: &str,
        text: &str,
        marker: &str,
        shift: usize,
        include: Option<bool>,
    ) -> Vec<String> {
        let offset = text
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} in {relative}"));
        let (line, character) = position_of(text, offset + shift);
        let mut params = json!({"textDocument": {"uri": self.uri(relative)},
                                "position": {"line": line, "character": character}});
        let method = match include {
            None => "textDocument/definition",
            Some(include) => {
                params["context"] = json!({"includeDeclaration": include});
                "textDocument/references"
            }
        };
        let found = self.request(method, params);
        let prefix = format!("file://{}/", self.root.display());
        found
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|place| {
                let at = |point: &Value| {
                    format!(
                        "{}:{}",
                        point["line"].as_u64().unwrap() + 1,
                        point["character"].as_u64().unwrap() + 1
                    )
                };
                format!(
                    "{} {}-{}",
                    place["uri"]
                        .as_str()
                        .unwrap()
                        .strip_prefix(&prefix)
                        .unwrap_or("?"),
                    at(&place["range"]["start"]),
                    at(&place["range"]["end"])
                )
            })
            .collect()
    }

    /// `textDocument/prepareRename` (`new_name` is `None`) or `textDocument/rename` at
    /// the first character of `marker` (plus `shift`) in `text`.
    fn rename_at(
        &mut self,
        relative: &str,
        text: &str,
        marker: &str,
        shift: usize,
        new_name: Option<&str>,
    ) -> Result<Value, String> {
        let offset = text
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} in {relative}"));
        let (line, character) = position_of(text, offset + shift);
        let mut params = json!({"textDocument": {"uri": self.uri(relative)},
                                "position": {"line": line, "character": character}});
        match new_name {
            None => self.try_request("textDocument/prepareRename", params),
            Some(new_name) => {
                params["newName"] = json!(new_name);
                self.try_request("textDocument/rename", params)
            }
        }
    }

    /// The text edits of a workspace edit, `file line:column old → new`, the old text
    /// read from `texts` (by relative path) or the saved file.
    fn describe_edits(&self, edit: &Value, texts: &[(&str, &str)]) -> Vec<String> {
        let prefix = format!("file://{}/", self.root.display());
        let mut lines = Vec::new();
        for change in edit["documentChanges"].as_array().into_iter().flatten() {
            let file = change["textDocument"]["uri"]
                .as_str()
                .unwrap()
                .strip_prefix(&prefix)
                .unwrap()
                .to_string();
            let text = match texts.iter().find(|(path, _)| *path == file) {
                Some((_, text)) => text.to_string(),
                None => std::fs::read_to_string(self.root.join(&file)).unwrap(),
            };
            for text_edit in change["edits"].as_array().unwrap() {
                let at = |point: &Value| {
                    offset_of(
                        &text,
                        point["line"].as_u64().unwrap() as u32,
                        point["character"].as_u64().unwrap() as u32,
                    )
                };
                let (from, to) = (
                    at(&text_edit["range"]["start"]),
                    at(&text_edit["range"]["end"]),
                );
                let line = text[..from].matches('\n').count() + 1;
                let line_start = text[..from].rfind('\n').map_or(0, |found| found + 1);
                let column = text[line_start..from].chars().count() + 1;
                lines.push(format!(
                    "{file} {line}:{column} {} → {}",
                    &text[from..to],
                    text_edit["newText"].as_str().unwrap()
                ));
            }
        }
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

/// The files of the golden, in a project of their own.
fn start_with_files(name: &str) -> Client {
    start_with_more_files(name, &[])
}

/// The files of the golden, and the golden files `more`.
fn start_with_more_files(name: &str, more: &[&str]) -> Client {
    let mut paths = vec![LOAD_ORDERS, RELOAD_ORDERS, MONTH_END, ORDERS_FEED];
    paths.extend_from_slice(more);
    let texts: Vec<String> = paths.iter().map(|path| golden_file(path)).collect();
    let extra: Vec<(&str, &str)> = paths
        .iter()
        .copied()
        .zip(texts.iter().map(String::as_str))
        .collect();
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

/// Each place: where it is, and the sentence above the card of the golden for it.
const DECLARED_PLACES: [(&str, &str, usize, &str); 8] = [
    ("batch_id, ': '", "", 2, "`batch_id` in line 14"),
    (
        "batch_id BIGINT",
        "its definition",
        2,
        "`batch_id` in line 14",
    ),
    ("total = total", "", 1, "`total` in\nline 10"),
    ("= total + r", "its use", 3, "`total` in\nline 10"),
    ("total DECIMAL", "its definition", 1, "`total` in\nline 10"),
    ("COLLECT(q)", "", 8, "`q` in line 9"),
    ("r.amount;", "", 0, "`r` in line 10"),
    ("RETURN amount", "", 8, "`amount` in line 21"),
];

fn check_declared_cards(client: &mut Client, text: &str, state: &str) {
    for (marker, what, shift, sentence) in DECLARED_PLACES {
        let found = client
            .hover_in(LOAD_ORDERS, text, marker, shift)
            .unwrap_or_else(|| panic!("{state}: no card at {marker}"));
        assert_eq!(
            plain(&found),
            card_after(sentence),
            "{state}: {marker} {what}"
        );
    }
}

fn a_parameter_or_variable_has_its_type_and_where_it_is_declared() {
    let mut client = start_with_files("hover-declared");
    let text = golden_file(LOAD_ORDERS);
    check_declared_cards(&mut client, &text, "saved");
    client.open(LOAD_ORDERS, &text);
    check_declared_cards(&mut client, &text, "open");
    let found = client
        .hover_in(LOAD_ORDERS, &text, "batch_id, ': '", 2)
        .unwrap();
    let target = format!("[line 3]({}#L3,41)", client.uri(LOAD_ORDERS));
    assert!(found.contains(&target), "{found}");
    client.shutdown();
}

fn what_is_no_name_of_the_routine_has_no_card_of_it() {
    let mut client = start_with_files("hover-no-card");
    let text = golden_file(LOAD_ORDERS);
    for (marker, shift) in [
        ("r.amount", 3),
        ("SELECT amount FROM", 8),
        ("'batch '", 2),
        ("INTO audit", 6),
        ("DELIMITER", 2),
    ] {
        assert_eq!(
            client.hover_in(LOAD_ORDERS, &text, marker, shift),
            None,
            "{marker}"
        );
    }
    let month = golden_file(MONTH_END);
    assert_eq!(client.hover_in(MONTH_END, &month, "AS fee", 4), None);
    client.shutdown();
}

fn a_table_in_a_body_has_the_card_a_model_shows() {
    let mut client = start_with_files("hover-table");
    let text = golden_file(LOAD_ORDERS);
    let in_body = client
        .hover_in(LOAD_ORDERS, &text, "analytics.sat_order", 14)
        .unwrap();
    let model = std::fs::read_to_string(client.root.join(CUSTOMER_ORDERS)).unwrap();
    let in_model = client
        .hover_in(CUSTOMER_ORDERS, &model, "ref('sat_order')", 7)
        .unwrap();
    assert_eq!(plain(&in_body), plain(&in_model));
    assert!(
        in_body.starts_with("**sat_order** · table in analytics"),
        "{in_body}"
    );
    let concat = client.hover_in(LOAD_ORDERS, &text, "CONCAT(", 2).unwrap();
    assert!(
        concat.starts_with(&card_after("`CONCAT` in\nline 14")),
        "{concat}"
    );
    client.shutdown();
}

fn check_routine_cards(client: &mut Client) {
    let month = golden_file(MONTH_END);
    let load = golden_file(LOAD_ORDERS);
    let procedure = card_after("`load_orders` in `procedures/month_end.sql`");
    let function = card_after("`fee` in `procedures/month_end.sql`");
    let places = [
        (MONTH_END, &month, "CALL load_orders(7)", 7, &procedure),
        (MONTH_END, &month, "fee(100)", 1, &function),
        (LOAD_ORDERS, &load, "PROCEDURE load_orders(", 12, &procedure),
        (LOAD_ORDERS, &load, "FUNCTION fee(", 11, &function),
    ];
    for (file, text, marker, shift, golden) in places {
        let found = client.hover_in(file, text, marker, shift).unwrap();
        assert_eq!(plain(&found), *golden, "{file}: {marker}");
    }
}

fn a_call_of_a_routine_a_file_creates_has_its_signature_and_file() {
    let mut client = start_with_files("hover-call");
    check_routine_cards(&mut client);
    let month = golden_file(MONTH_END);
    let found = client
        .hover_in(MONTH_END, &month, "CALL load_orders(7)", 7)
        .unwrap();
    let target = format!("[procedures/load_orders.sql]({}", client.uri(LOAD_ORDERS));
    assert!(found.contains(&target), "{found}");
    assert_eq!(
        client.hover_in(MONTH_END, &month, "CALL load_orders(7)", 0),
        None,
        "the word CALL"
    );
    client.shutdown();
}

fn a_routine_of_a_file_being_typed_is_read_as_typed() {
    let mut client = start_with_files("hover-typed");
    let load = golden_file(LOAD_ORDERS);
    let typed = load.replace("batch_id BIGINT", "batch_id INT, note TEXT");
    client.open(LOAD_ORDERS, &typed);
    let month = golden_file(MONTH_END);
    let found = client
        .hover_in(MONTH_END, &month, "CALL load_orders(7)", 7)
        .unwrap();
    assert!(
        found.starts_with("**load_orders**(batch_id int, note text) · procedure"),
        "{found}"
    );
    let found = client
        .hover_in(LOAD_ORDERS, &typed, "note TEXT", 1)
        .unwrap();
    assert!(
        found.starts_with("**note** · parameter of load_orders · text"),
        "{found}"
    );
    client.shutdown();
}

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

/// `text` with the lines after `line` (counted from 1) put in, or line `line` replaced.
fn insert_after(text: &str, line: usize, new: &[&str]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for (offset, typed) in new.iter().enumerate() {
        lines.insert(line + offset, typed.to_string());
    }
    lines.join("\n") + "\n"
}

fn replace_line(text: &str, line: usize, new: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines[line - 1] = new.to_string();
    lines.join("\n") + "\n"
}

/// The lines of the block after the text that holds `sentence`, in the completion section.
fn list_after(sentence: &str) -> Vec<String> {
    lines_of(&golden_block("completion", sentence))
}

fn completion_in_a_body_offers_the_names_in_scope() {
    let mut client = start_with_files("complete-names");
    let text = golden_file(LOAD_ORDERS);
    let in_loop = insert_after(&text, 11, &["        ▮"]);
    assert_eq!(
        client.complete(LOAD_ORDERS, &in_loop),
        list_after("after line 11, inside the loop")
    );
    let outside = insert_after(&text, 16, &["    ▮"]);
    let names = list_after("after line 16, outside the loop");
    assert_eq!(client.complete(LOAD_ORDERS, &outside), names);
    let in_condition = replace_line(&text, 13, "    IF n > ▮ THEN");
    assert_eq!(client.complete(LOAD_ORDERS, &in_condition), names);
    let in_declaration = replace_line(
        &text,
        7,
        "    q QUERY(amount DECIMAL(18,2)) = SELECT amount FROM analytics.sat_order WHERE amount > ▮;",
    );
    let found = client.complete(LOAD_ORDERS, &in_declaration);
    assert_eq!(found[..3], list_after("only what is declared above it")[..]);
    let function = insert_after(&text, 20, &["    RETURN ▮;"]);
    assert_eq!(
        client.complete(LOAD_ORDERS, &function),
        list_after("a new line after line 20")
    );
    client.open(LOAD_ORDERS, &text);
    let again = client.complete(LOAD_ORDERS, &outside);
    assert_eq!(again, names, "the file is open");
    client.shutdown();
}

fn inside_a_query_a_body_gets_the_list_a_model_query_gets() {
    let mut client = start_with_files("complete-query");
    let text = golden_file(LOAD_ORDERS);
    let names = list_after("after line 16, outside the loop");
    let in_where = replace_line(
        &text,
        16,
        "    ECHO SELECT amount FROM analytics.sat_order WHERE amount > ▮;",
    );
    let found = client.complete(LOAD_ORDERS, &in_where);
    let scratch = client.complete(
        "scratch.sql",
        "select amount from analytics.sat_order where amount > ▮",
    );
    assert!(scratch.len() > 4, "{scratch:?}");
    assert_eq!(found[..4], names[..]);
    assert_eq!(
        found[4..],
        scratch[..],
        "the list the query gets on its own"
    );
    let in_from = replace_line(&text, 16, "    ECHO SELECT amount FROM ▮;");
    let found = client.complete(LOAD_ORDERS, &in_from);
    let scratch = client.complete("scratch.sql", "select amount from ▮");
    assert_eq!(
        found, scratch,
        "no name of the routine where a table is written"
    );
    client.shutdown();
}

fn completion_in_a_body_offers_nothing_where_no_name_can_be_written() {
    let mut client = start_with_files("complete-nothing");
    let text = golden_file(LOAD_ORDERS);
    let after_dot = replace_line(&text, 10, "        total = r.▮;");
    assert_eq!(
        client.complete(LOAD_ORDERS, &after_dot),
        Vec::<String>::new()
    );
    let in_text = text.replace("CONCAT('batch '", "CONCAT('batch ▮'");
    assert_eq!(client.complete(LOAD_ORDERS, &in_text), Vec::<String>::new());
    let after_value = replace_line(&text, 10, "        total = total ▮;");
    assert_eq!(
        client.complete(LOAD_ORDERS, &after_value),
        Vec::<String>::new()
    );
    let in_type = insert_after(&text, 6, &["    z ▮"]);
    assert_eq!(client.complete(LOAD_ORDERS, &in_type), Vec::<String>::new());
    client.shutdown();
}

fn the_head_of_an_if_or_while_offers_names_only_where_a_value_can_be_written() {
    let mut client = start_with_files("complete-heads");
    let text = golden_file(LOAD_ORDERS);
    let names = list_after("after line 16, outside the loop");
    for (heading, written) in [
        ("IF", "n > 0 ▮ THEN"),
        ("IF", "n ▮ THEN"),
        ("IF", "(n > 0) ▮ THEN"),
        ("IF", "n = 'a' ▮ THEN"),
        ("IF", "n IS NULL ▮ THEN"),
        ("IF", "n > 0 AND n < 9 ▮ THEN"),
        ("IF", "n > 0 ▮"),
        ("ELSIF", "n > 0 ▮ THEN"),
        ("ELSEIF", "n ▮ THEN"),
        ("WHILE", "n < 10 ▮ LOOP"),
        ("WHILE", "n ▮ LOOP"),
        ("WHILE", "(n < 10) ▮ LOOP"),
        ("WHILE", "n < 10 ▮"),
        ("WHEN", "1 ▮ THEN"),
        ("WHEN", "'a' ▮ THEN"),
    ] {
        let typed = condition_in_loop(&text, heading, written);
        assert_eq!(
            client.complete(LOAD_ORDERS, &typed),
            Vec::<String>::new(),
            "{heading} {written}"
        );
    }
    for (heading, written) in [
        ("IF", "▮ THEN"),
        ("IF", "n > ▮ THEN"),
        ("IF", "n > 0 AND ▮ THEN"),
        ("IF", "NOT ▮ THEN"),
        ("IF", "(▮) THEN"),
        ("ELSIF", "n > ▮ THEN"),
        ("WHILE", "▮ LOOP"),
        ("WHILE", "n < ▮ LOOP"),
        ("WHILE", "n < 10 OR ▮ LOOP"),
        ("WHEN", "▮ THEN"),
        ("WHEN", "n + ▮ THEN"),
    ] {
        let typed = condition_in_loop(&text, heading, written);
        let found = client.complete(LOAD_ORDERS, &typed);
        assert!(
            found.len() >= names.len() && found[..names.len()] == names[..],
            "{heading} {written}: {found:?}"
        );
    }
    client.shutdown();
}

/// Line 13 of the file, `IF n > 0 THEN`, as the head of an `IF`, an `ELSIF` after it, a
/// `WHILE` loop or a `WHEN` of a `CASE` after line 16, with `written` after the word.
fn condition_in_loop(text: &str, heading: &str, written: &str) -> String {
    let head = format!("    {heading} {written}");
    match heading {
        "ELSIF" | "ELSEIF" => insert_after(
            &replace_line(text, 13, "    IF n > 0 THEN"),
            14,
            &[&head, "        n += 1;"],
        ),
        "WHILE" => replace_line(&replace_line(text, 13, &head), 15, "    END LOOP;"),
        "WHEN" => insert_after(
            text,
            16,
            &["    CASE n", &head, "        n += 1;", "    END CASE;"],
        ),
        _ => replace_line(text, 13, &head),
    }
}

fn the_card_beside_a_name_of_the_routine_is_its_hover() {
    let mut client = start_with_files("complete-card");
    let text = golden_file(LOAD_ORDERS);
    let outside = insert_after(&text, 16, &["    ▮"]);
    let answer = client.ask_completion(LOAD_ORDERS, &outside);
    let items = answer["items"].as_array().unwrap().clone();
    let mut cards = Vec::new();
    for label in ["total", "q", "batch_id"] {
        let item = items.iter().find(|item| item["label"] == label).unwrap();
        let resolved = client.request("completionItem/resolve", item.clone());
        cards.push(
            resolved["documentation"]["value"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let hovered: Vec<String> = [("total", "total = total", 1), ("q", "COLLECT(q)", 8)]
        .iter()
        .map(|(_, marker, shift)| {
            client.hover_in(LOAD_ORDERS, &text, marker, *shift).unwrap()
        })
        .collect();
    assert_eq!(plain(&cards[0]), plain(&hovered[0]));
    assert_eq!(plain(&cards[1]), plain(&hovered[1]));
    assert_eq!(plain(&cards[2]), card_after("`batch_id` in line 14"));
    client.shutdown();
}

fn signature_help_works_in_a_query_of_a_body() {
    let mut client = start_with_files("complete-signature");
    let text = golden_file(LOAD_ORDERS);
    let typed = replace_line(&text, 16, "    ECHO SELECT upper(▮;");
    let offset = typed.find('▮').unwrap();
    let shown = typed.replacen('▮', "", 1);
    client.show(LOAD_ORDERS, &shown);
    let (line, character) = position_of(&shown, offset);
    let help = client.request(
        "textDocument/signatureHelp",
        json!({"textDocument": {"uri": client.uri(LOAD_ORDERS)},
               "position": {"line": line, "character": character}}),
    );
    let label = help["signatures"][0]["label"].as_str().unwrap_or_default();
    assert!(label.starts_with("upper("), "{help}");
    client.shutdown();
}

fn the_outline_of_a_pipeline_is_the_golden() {
    let mut client = start_with_files("outline-pipeline");
    let golden = golden_block("outline", "`pipelines/orders_feed.sql`:");
    assert_eq!(client.outline(ORDERS_FEED), lines_of(&golden), "saved");
    let text = golden_file(ORDERS_FEED);
    client.open(ORDERS_FEED, &text);
    assert_eq!(client.outline(ORDERS_FEED), lines_of(&golden), "open");
    client.shutdown();
}

fn the_target_table_of_a_pipeline_has_the_card_of_a_model() {
    let mut client = start_with_files("hover-pipeline");
    let text = golden_file(ORDERS_FEED);
    let target = client
        .hover_in(ORDERS_FEED, &text, "analytics.sat_order", 14)
        .unwrap();
    let model = std::fs::read_to_string(client.root.join(CUSTOMER_ORDERS)).unwrap();
    let in_model = client
        .hover_in(CUSTOMER_ORDERS, &model, "ref('sat_order')", 7)
        .unwrap();
    assert_eq!(plain(&target), plain(&in_model));
    for (marker, shift) in [
        ("orders_feed", 2),
        ("KAFKA", 1),
        ("BATCH_INTERVAL", 3),
        ("FORMAT JSON", 1),
        ("hub_order_hkey <-", 2),
    ] {
        assert_eq!(
            client.hover_in(ORDERS_FEED, &text, marker, shift),
            None,
            "{marker}"
        );
    }
    client.shutdown();
}

fn completion_in_a_pipeline_offers_the_words_that_fit_and_the_columns() {
    let mut client = start_with_files("complete-pipeline");
    let text = golden_file(ORDERS_FEED);
    let between = insert_after(&text, 5, &["▮"]);
    assert_eq!(
        client.complete(ORDERS_FEED, &between),
        list_after("A new line after line 5, between the options")
    );
    let after_target = replace_line(&text, 7, "▮");
    assert_eq!(
        client.complete(ORDERS_FEED, &after_target),
        list_after("Line 7 retyped as `▮`")
    );
    let columns = replace_line(&text, 8, "(▮");
    assert_eq!(
        client.complete(ORDERS_FEED, &columns),
        list_after("retyped as `(▮`")
    );
    let some_written = replace_line(&text, 8, "(hub_order_hkey <- hub_order_hkey, ▮");
    assert_eq!(
        client.complete(ORDERS_FEED, &some_written),
        list_after("`(hub_order_hkey <- hub_order_hkey, ▮`")
    );
    let set = replace_line(&text, 8, "(hub_order_hkey <- hub_order_hkey)\nSET ▮;");
    assert_eq!(
        client.complete(ORDERS_FEED, &set),
        list_after("retyped as `(▮`"),
        "after SET all the columns"
    );
    for nothing in [
        replace_line(&text, 8, "(amount <- ▮"),
        text.replace("127.0.0.1:9/orders", "127.0.0.1:9/orders▮"),
        replace_line(&text, 2, "LOAD DATA ▮"),
        replace_line(&text, 6, "INTO TABLE ▮"),
        replace_line(&text, 6, "INTO TABLE audit")
            .replace("(hub_order_hkey <-", "(▮ hub_order_hkey <-"),
    ] {
        assert_eq!(
            client.complete(ORDERS_FEED, &nothing),
            Vec::<String>::new(),
            "{nothing}"
        );
    }
    client.shutdown();
}

fn no_answer_about_a_pipeline_shows_a_secret() {
    let mut client = start_with_files("pipeline-secret");
    let text = "CREATE PIPELINE from_s3 AS
LOAD DATA S3 'bucket/orders'
CONFIG '{\"region\": \"eu-west-1\"}'
CREDENTIALS '{\"aws_secret_access_key\": \"S3CR3T-never-shown\"}'
BATCH_INTERVAL 1000
INTO TABLE analytics.sat_order
FORMAT JSON
(amount <- amount);
";
    client.open("pipelines/from_s3.sql", text);
    let outline = client.request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": client.uri("pipelines/from_s3.sql")}}),
    );
    assert!(
        outline[0]["children"].as_array().unwrap().len() >= 3,
        "{outline}"
    );
    let mut everything = vec![outline.to_string()];
    for (marker, shift) in [
        ("CREDENTIALS", 3),
        ("S3CR3T", 2),
        ("CONFIG", 2),
        ("'bucket", 3),
    ] {
        let found = client.hover_in("pipelines/from_s3.sql", text, marker, shift);
        everything.push(format!("{found:?}"));
    }
    let typed = text.replace("BATCH_INTERVAL 1000", "▮");
    everything.push(client.complete("pipelines/from_s3.sql", &typed).join("\n"));
    for found in &everything {
        assert!(!found.contains("S3CR3T"), "{found}");
        assert!(!found.contains("eu-west-1"), "{found}");
    }
    client.shutdown();
}

fn no_answer_about_a_broken_pipeline_shows_a_secret() {
    let mut client = start_with_files("pipeline-problems");
    let secret = "S3CR3T-never-shown";
    let json = format!(r#"'{{"key": "{secret}"}}'"#);
    let pipeline = |clause: &str| {
        format!(
            "CREATE PIPELINE from_s3 AS
LOAD DATA S3 'bucket/orders'
{clause}
BATCH_INTERVAL 1000
INTO TABLE analytics.sat_order
FORMAT JSON
(amount <- amount);
"
        )
    };
    let hidden = lines_of(&golden_block("problems", "says which clause it is"));
    let broken = [
        (pipeline(&format!("CREDENTIALS {secret}")), true),
        (pipeline(&format!("CREDENTIALS {json} '{secret}'")), true),
        (
            pipeline(&format!("CREDENTIALS {}", json.trim_matches('\''))),
            true,
        ),
        (pipeline(&format!("CONFIG {secret} CREDENTIALS 'x'")), true),
        (pipeline(&format!("CONFIG {json} CONFIG {json}")), true),
        (
            pipeline(&format!("CREDENTIALS {json} CREDENTIALS {json}")),
            true,
        ),
        (pipeline(&format!("CREDENTIALS = {json}")), true),
        (pipeline(&format!("CREDENTIALS ({json}")), true),
        (pipeline(&format!("CREDENTIALS 1 {json}")), true),
        (pipeline(&format!("CREDENTIALS {json} {secret}")), true),
        (
            format!("ALTER PIPELINE from_s3 SET CREDENTIALS {secret};\n"),
            true,
        ),
        (
            format!("ALTER PIPELINE from_s3 SET CONFIG {json} {json};\n"),
            true,
        ),
        // A string that never ends says nothing of what is in it.
        (
            pipeline(&format!("CREDENTIALS {}", json.trim_end_matches('\''))),
            false,
        ),
        // A problem that is no problem of the clause says what it says.
        (
            pipeline(&format!("CREDENTIALS {json}"))
                .replace("(amount <- amount)", "(amount <- "),
            false,
        ),
    ];
    for (number, (text, is_hidden)) in broken.iter().enumerate() {
        let file = format!("pipelines/broken_{number}.sql");
        let published = client.problems_of_new_file(&file, text);
        for shown in &published {
            assert!(!shown.contains(secret), "{text}: {shown}");
            assert!(!shown.contains(r#"{\"key\""#), "{text}: {shown}");
        }
        let outline = client.request(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": client.uri(&file)}}),
        );
        let hover = client.hover_in(&file, text, secret, 2);
        let typed = text.replacen(secret, "▮", 1);
        let items = client.complete(&file, &typed).join("\n");
        for shown in [outline.to_string(), format!("{hover:?}"), items] {
            assert!(!shown.contains(secret), "{text}: {shown}");
        }
        let said_hidden = published
            .iter()
            .any(|shown| hidden.iter().any(|line| shown.contains(line.as_str())));
        assert_eq!(said_hidden, *is_hidden, "{text}: {published:?}");
    }
    client.shutdown();
}

fn a_byte_order_mark_leaves_a_procedure_file_as_it_reads_without_it() {
    let load = golden_file(LOAD_ORDERS);
    let marked_file = "procedures/marked.sql";
    let marked = format!("\u{feff}{load}");
    let mut client = Client::start(
        "byte-order-mark",
        &[(LOAD_ORDERS, load.as_str()), (marked_file, marked.as_str())],
    );
    let golden = lines_of(&golden_block("outline", "`procedures/load_orders.sql`:"));
    assert_eq!(client.outline(marked_file), golden, "saved");
    client.open(marked_file, &marked);
    assert_eq!(client.outline(marked_file), golden, "open");
    assert_eq!(
        client.published(marked_file),
        Vec::<Value>::new(),
        "problems"
    );
    client.shutdown();
}

/// The blocks of a section of the golden, fenced with three backticks.
fn golden_fences(section: &str) -> Vec<String> {
    let text = golden();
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

/// The places of the block of `definition and references` that starts with `title`.
fn golden_places(title: &str) -> Vec<String> {
    let blocks = golden_fences("definition and references");
    let block = blocks
        .iter()
        .find(|block| block.lines().next() == Some(title))
        .unwrap_or_else(|| panic!("no block {title}"));
    block.lines().skip(1).map(str::to_string).collect()
}

/// The answer the golden gives to the definition asked as `question`.
fn golden_definition(question: &str) -> Vec<String> {
    let blocks = golden_fences("definition and references");
    let block = blocks
        .iter()
        .find(|block| block.starts_with("batch_id, line 14"))
        .unwrap();
    let line = block
        .lines()
        .find_map(|line| line.strip_prefix(question)?.strip_prefix(" → "))
        .unwrap_or_else(|| panic!("no answer for {question}"));
    vec![line.to_string()]
}

/// Where each question of the golden's definition block is asked: file, a marker in its
/// text and how far into the marker the cursor stands.
const DEFINITIONS: [(&str, &str, &str, usize); 11] = [
    (
        "batch_id, line 14 (CONCAT('batch ', batch_id)",
        LOAD_ORDERS,
        "batch_id, ': '",
        2,
    ),
    (
        "batch_id, line 3, where it is declared",
        LOAD_ORDERS,
        "batch_id BIGINT",
        2,
    ),
    (
        "total, line 10, either of the two",
        LOAD_ORDERS,
        "total = total",
        1,
    ),
    (
        "n, line 16 (ECHO SELECT n AS orders)",
        LOAD_ORDERS,
        "n AS orders",
        0,
    ),
    ("q, line 9 (COLLECT(q))", LOAD_ORDERS, "COLLECT(q)", 8),
    ("r, line 10 (r.amount)", LOAD_ORDERS, "r.amount", 0),
    (
        "amount, line 21 (RETURN amount)",
        LOAD_ORDERS,
        "RETURN amount",
        8,
    ),
    (
        "load_orders, month_end.sql line 7 (CALL load_orders(7))",
        MONTH_END,
        "CALL load_orders(7)",
        7,
    ),
    (
        "fee, month_end.sql line 5 (fee(100))",
        MONTH_END,
        "fee(100)",
        1,
    ),
    (
        "load_orders, load_orders.sql line 3, where it is created",
        LOAD_ORDERS,
        "PROCEDURE load_orders(",
        12,
    ),
    (
        "load_orders, orders_proc.sql line 3 (INTO PROCEDURE load_orders)",
        ORDERS_PROC,
        "INTO PROCEDURE load_orders",
        18,
    ),
];

fn definition_goes_to_where_a_name_is_declared_or_created() {
    let mut client = start_with_more_files("definition", &[ORDERS_PROC]);
    for open in [false, true] {
        if open {
            for file in [LOAD_ORDERS, MONTH_END, ORDERS_PROC] {
                client.open(file, &golden_file(file));
            }
        }
        for (question, file, marker, shift) in DEFINITIONS {
            let text = golden_file(file);
            assert_eq!(
                client.places_at(file, &text, marker, shift, None),
                golden_definition(question),
                "{question} (open: {open})"
            );
        }
        let text = golden_file(LOAD_ORDERS);
        let both = client.places_at(LOAD_ORDERS, &text, "= total + r", 3, None);
        assert_eq!(both, golden_definition("total, line 10, either of the two"));
    }
    client.shutdown();
}

fn no_definition_for_what_is_no_name_of_the_routine() {
    let mut client = start_with_files("definition-none");
    let load = golden_file(LOAD_ORDERS);
    let month = golden_file(MONTH_END);
    let nothing = Vec::<String>::new();
    for (marker, shift) in [
        ("r.amount", 3),
        ("SELECT amount FROM", 8),
        ("total AS amount", 10),
        ("'batch '", 2),
        ("INTO audit", 6),
    ] {
        assert_eq!(
            client.places_at(LOAD_ORDERS, &load, marker, shift, None),
            nothing,
            "{marker}"
        );
    }
    for (marker, shift) in [("AS fee", 4), ("CALL load_orders", 1)] {
        assert_eq!(
            client.places_at(MONTH_END, &month, marker, shift, None),
            nothing,
            "{marker}"
        );
    }
    client.shutdown();
}

/// Where each block of the golden's references is asked.
const REFERENCES: [(&str, &str, &str, usize); 11] = [
    ("`total`", LOAD_ORDERS, "total = total", 1),
    ("`n`, in `load_orders`", LOAD_ORDERS, "n AS orders", 0),
    ("`r`", LOAD_ORDERS, "r.amount", 0),
    ("`amount`, in `fee`", LOAD_ORDERS, "RETURN amount", 8),
    ("`load_orders`", MONTH_END, "CALL load_orders(7)", 7),
    ("`fee`", MONTH_END, "fee(100)", 1),
    ("`tmp`, in `names_a`", OBJECT_NAMES, "names_a(tmp INT)", 9),
    ("`tmp`, in `names_b`", OBJECT_NAMES, "names_b(tmp INT)", 9),
    ("`tmp`, in `names_c`", OBJECT_NAMES, "names_c(tmp INT", 9),
    ("`helper`, in `names_c`", OBJECT_NAMES, "helper INT) AS", 1),
    ("`tmp`, in `alias_a`", ALIAS_NAMES, "alias_a(tmp INT)", 9),
];

fn references_are_every_place_that_reads_the_name() {
    let mut client =
        start_with_more_files("references", &[ORDERS_PROC, OBJECT_NAMES, ALIAS_NAMES]);
    for (title, file, marker, shift) in REFERENCES {
        let text = golden_file(file);
        assert_eq!(
            client.places_at(file, &text, marker, shift, Some(true)),
            golden_places(title),
            "{title}"
        );
    }
    let load = golden_file(LOAD_ORDERS);
    let everywhere = golden_places("`total`");
    for (marker, shift) in [
        ("total DECIMAL", 1),
        ("= total + r", 3),
        ("total AS amount", 1),
    ] {
        assert_eq!(
            client.places_at(LOAD_ORDERS, &load, marker, shift, Some(true)),
            everywhere,
            "from {marker}"
        );
    }
    client.shutdown();
}

fn references_without_the_declaration_leave_out_the_definitions() {
    let mut client = start_with_more_files("references-plain", &[ORDERS_PROC]);
    let load = golden_file(LOAD_ORDERS);
    let month = golden_file(MONTH_END);
    assert_eq!(
        client.places_at(LOAD_ORDERS, &load, "batch_id BIGINT", 2, Some(false)),
        ["procedures/load_orders.sql 14:60-14:68"]
    );
    assert_eq!(
        client.places_at(MONTH_END, &month, "fee(100)", 1, Some(false)),
        ["procedures/month_end.sql 5:25-5:28"]
    );
    assert_eq!(
        client.places_at(MONTH_END, &month, "CALL load_orders(7)", 7, Some(false)),
        [
            "pipelines/orders_proc.sql 3:16-3:27",
            "procedures/month_end.sql 7:10-7:21"
        ]
    );
    client.shutdown();
}

fn a_call_typed_into_an_open_file_is_a_reference_and_a_deleted_one_is_not() {
    let mut client = start_with_files("references-open");
    let load = golden_file(LOAD_ORDERS);
    let month = golden_file(MONTH_END);
    let typed = month.replace(
        "    ECHO SELECT due AS fee;",
        "    CALL load_orders(8);\n    ECHO SELECT due AS fee;",
    );
    client.open(MONTH_END, &typed);
    let found =
        client.places_at(LOAD_ORDERS, &load, "PROCEDURE load_orders(", 12, Some(true));
    assert_eq!(
        found,
        [
            "procedures/load_orders.sql 3:29-3:40",
            "procedures/month_end.sql 7:10-7:21",
            "procedures/month_end.sql 8:10-8:21",
        ]
    );
    let deleted = month.replace("    CALL load_orders(7);\n", "");
    client.show(MONTH_END, &deleted);
    let found =
        client.places_at(LOAD_ORDERS, &load, "PROCEDURE load_orders(", 12, Some(true));
    assert_eq!(found, ["procedures/load_orders.sql 3:29-3:40"]);
    client.shutdown();
}

fn a_call_in_a_model_is_a_reference_and_goes_to_the_definition() {
    let load = golden_file(LOAD_ORDERS);
    let month = golden_file(MONTH_END);
    let model = golden_file(FEE_REPORT);
    let extra = [
        (LOAD_ORDERS, load.as_str()),
        (MONTH_END, month.as_str()),
        (FEE_REPORT, model.as_str()),
    ];
    let mut client = Client::start("references-model", &extra);
    let found = client.places_at(MONTH_END, &month, "fee(100)", 1, Some(true));
    let mut expected = vec!["models/marts/fee_report.sql 1:8-1:11".to_string()];
    expected.extend(golden_places("`fee`"));
    assert_eq!(found, expected);
    assert_eq!(
        client.places_at(FEE_REPORT, &model, "fee(amount)", 1, None),
        ["procedures/load_orders.sql 19:28-19:31"]
    );
    client.shutdown();
}

/// The report of the golden's `rename` section that starts with `title`.
fn golden_rename_report(title: &str) -> String {
    golden_fences("rename")
        .into_iter()
        .find(|block| block.lines().next() == Some(title))
        .unwrap_or_else(|| panic!("no report {title}"))
}

/// The edits of a report, `file line:column old → new`, in its order.
fn golden_rename_edits(report: &str) -> Vec<String> {
    let mut edits = Vec::new();
    let mut file = String::new();
    for line in report.lines().skip(1) {
        if !line.starts_with(' ') && line.ends_with(".sql") {
            file = line.to_string();
            continue;
        }
        let Some((place, rest)) = line.trim_start().split_once(' ') else {
            continue;
        };
        let is_place = place.split_once(':').is_some_and(|(row, column)| {
            row.parse::<u32>().is_ok() && column.parse::<u32>().is_ok()
        });
        let Some((old, new)) = rest.trim_start().split_once(" → ") else {
            continue;
        };
        if is_place {
            let new = new.split("   ").next().unwrap().trim_end();
            edits.push(format!("{file} {place} {old} → {new}"));
        }
    }
    edits
}

/// The sentence of the golden's `rename` section that starts with `start`.
fn golden_rename_sentence(start: &str) -> String {
    golden_fences("rename")
        .iter()
        .flat_map(|block| block.lines().map(str::to_string).collect::<Vec<_>>())
        .find(|line| line.starts_with(start))
        .unwrap_or_else(|| panic!("no sentence {start}"))
}

fn prepare_rename_gives_the_name_and_where_it_stands() {
    let mut client = start_with_more_files("prepare-rename", &[ORDERS_PROC]);
    let load = golden_file(LOAD_ORDERS);
    let month = golden_file(MONTH_END);
    let feed = golden_file(ORDERS_PROC);
    let range = |line: u32, from: u32, to: u32, placeholder: &str| {
        json!({"range": {"start": {"line": line, "character": from},
                         "end": {"line": line, "character": to}},
               "placeholder": placeholder})
    };
    assert_eq!(
        client.rename_at(LOAD_ORDERS, &load, "batch_id, ': '", 2, None),
        Ok(range(13, 59, 67, "batch_id"))
    );
    assert_eq!(
        client.rename_at(LOAD_ORDERS, &load, "r.amount", 0, None),
        Ok(range(9, 24, 25, "r"))
    );
    assert_eq!(
        client.rename_at(MONTH_END, &month, "CALL load_orders(7)", 8, None),
        Ok(range(6, 9, 20, "load_orders"))
    );
    assert_eq!(
        client.rename_at(ORDERS_PROC, &feed, "INTO PROCEDURE load_orders", 18, None),
        Ok(range(2, 15, 26, "load_orders"))
    );
    let nothing = Err("There is no name here to rename.".to_string());
    for (marker, shift) in [
        ("r.amount", 3),
        ("SELECT amount FROM", 8),
        ("'batch '", 2),
        ("INTO audit", 6),
    ] {
        assert_eq!(
            client.rename_at(LOAD_ORDERS, &load, marker, shift, None),
            nothing,
            "{marker}"
        );
    }
    client.shutdown();
}

fn renaming_a_name_of_a_routine_is_applied_at_once_with_the_golden_edits() {
    let mut client = start_with_files("rename-at-once");
    let load = golden_file(LOAD_ORDERS);
    let report = golden_rename_report(
        "Rename the variable total to grand_total in procedures/load_orders.sql",
    );
    for open in [false, true] {
        if open {
            client.open(LOAD_ORDERS, &load);
            // Read as text of the workspace, which is scratch SQL to the editor.
            client.published(LOAD_ORDERS);
        }
        let edit = client
            .rename_at(LOAD_ORDERS, &load, "= total + r", 3, Some("grand_total"))
            .unwrap();
        assert_eq!(
            client.describe_edits(&edit, &[]),
            golden_rename_edits(&report),
            "open: {open}"
        );
        assert!(
            edit["changeAnnotations"].is_null(),
            "applied at once: {edit}"
        );
    }
    for (marker, shift, new, title) in [
        (
            "batch_id BIGINT",
            2,
            "lot_id",
            "Rename the parameter batch_id to lot_id in procedures/load_orders.sql",
        ),
        (
            "r.amount",
            0,
            "item",
            "Rename the loop variable r to item in procedures/load_orders.sql",
        ),
    ] {
        let edit = client
            .rename_at(LOAD_ORDERS, &load, marker, shift, Some(new))
            .unwrap();
        let edits = client.describe_edits(&edit, &[]);
        assert!(
            !edits.is_empty() && edits.iter().all(|line| line.starts_with(LOAD_ORDERS))
        );
        assert!(title.contains(new), "{title}");
    }
    client.shutdown();
}

fn renaming_a_routine_opens_the_preview_under_the_first_line_of_the_report() {
    let mut client = start_with_more_files("rename-preview", &[ORDERS_PROC]);
    let month = golden_file(MONTH_END);
    let report = golden_rename_report("Rename the procedure load_orders to load_all");
    let edit = client
        .rename_at(
            MONTH_END,
            &month,
            "CALL load_orders(7)",
            8,
            Some("load_all"),
        )
        .unwrap();
    assert_eq!(
        client.describe_edits(&edit, &[]),
        golden_rename_edits(&report)
    );
    let annotation = &edit["changeAnnotations"]["dbt-s2-change"];
    assert_eq!(annotation["label"], report.lines().next().unwrap());
    assert_eq!(annotation["needsConfirmation"], true);
    assert_eq!(annotation["description"], "3 edits in 3 files");
    for change in edit["documentChanges"].as_array().unwrap() {
        for text_edit in change["edits"].as_array().unwrap() {
            assert_eq!(text_edit["annotationId"], "dbt-s2-change");
        }
    }
    client.shutdown();
}

fn a_rename_reads_the_files_as_they_are_typed() {
    let mut client = start_with_files("rename-typed");
    let load = golden_file(LOAD_ORDERS);
    let month = golden_file(MONTH_END);
    let typed_month = month.replace(
        "    ECHO SELECT due AS fee;",
        "    CALL load_orders(8);\n    ECHO SELECT due AS fee;",
    );
    client.open(MONTH_END, &typed_month);
    client.published(MONTH_END);
    let edit = client
        .rename_at(
            LOAD_ORDERS,
            &load,
            "PROCEDURE load_orders(",
            12,
            Some("load_all"),
        )
        .unwrap();
    assert_eq!(
        client.describe_edits(&edit, &[(MONTH_END, &typed_month)]),
        [
            "procedures/load_orders.sql 3:29 load_orders → load_all",
            "procedures/month_end.sql 7:10 load_orders → load_all",
            "procedures/month_end.sql 8:10 load_orders → load_all",
        ]
    );
    let versions: Vec<Option<i64>> = edit["documentChanges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["textDocument"]["version"].as_i64())
        .collect();
    assert_eq!(
        versions,
        [None, Some(1)],
        "the open file is edited as it is"
    );

    let typed_load = format!("-- typed, not saved\n{load}");
    client.open(LOAD_ORDERS, &typed_load);
    client.published(LOAD_ORDERS);
    let edit = client
        .rename_at(
            LOAD_ORDERS,
            &typed_load,
            "= total + r",
            3,
            Some("grand_total"),
        )
        .unwrap();
    let edits = client.describe_edits(&edit, &[(LOAD_ORDERS, &typed_load)]);
    assert_eq!(edits.len(), 5, "{edits:?}");
    assert!(
        edits[0].starts_with("procedures/load_orders.sql 6:5 "),
        "{edits:?}"
    );
    client.shutdown();
}

fn a_rename_that_cannot_be_proven_says_why_in_the_editor() {
    let load = golden_file(LOAD_ORDERS);
    let month = golden_file(MONTH_END);
    let model = golden_file(FEE_REPORT);
    let reload = golden_file(RELOAD_ORDERS);
    let trim = golden_file("procedures/trim_audit.sql");
    let extra = [
        (LOAD_ORDERS, load.as_str()),
        (MONTH_END, month.as_str()),
        (FEE_REPORT, model.as_str()),
        (RELOAD_ORDERS, reload.as_str()),
        ("procedures/trim_audit.sql", trim.as_str()),
    ];
    let mut client = Client::start("rename-refused", &extra);
    assert_eq!(
        client.rename_at(LOAD_ORDERS, &load, "batch_id BIGINT", 2, Some("n")),
        Err(golden_rename_sentence("load_orders already has"))
    );
    assert_eq!(
        client.rename_at(RELOAD_ORDERS, &reload, "n INT = 0", 0, Some("m")),
        Err(golden_rename_sentence(
            "procedures/reload_orders.sql has an error"
        ))
    );
    assert_eq!(
        client.rename_at("procedures/trim_audit.sql", &trim, "n INT", 0, Some("m")),
        Err(golden_rename_sentence("n at procedures/trim_audit.sql"))
    );
    assert_eq!(
        client.rename_at(LOAD_ORDERS, &load, "FUNCTION fee(", 11, Some("fee_for")),
        Err(golden_rename_sentence(
            "fee is also called in models/marts/fee_report.sql"
        ))
    );
    assert_eq!(
        client.rename_at(MONTH_END, &month, "fee(100)", 1, Some("concat")),
        Err(golden_rename_sentence(
            "concat is a function of SingleStore."
        ))
    );
    client.shutdown();
}

/// The problems of the golden's section `problems` that name a file: the file, then
/// `severity place message`, then the related places.
type GoldenProblem = (String, String, String, String, Vec<(String, String)>);

fn golden_problems() -> Vec<GoldenProblem> {
    golden_fences("problems")
        .into_iter()
        .filter(|block| {
            block.starts_with("procedures/") || block.starts_with("pipelines/")
        })
        .map(|block| {
            let mut lines = block.lines();
            let file = lines.next().unwrap().to_string();
            let (severity, rest) = lines.next().unwrap().split_once(' ').unwrap();
            let (place, message) = rest.split_once(' ').unwrap();
            let related = lines
                .filter_map(|line| line.trim().strip_prefix("related "))
                .map(|rest| {
                    let (place, message) = rest.split_once(' ').unwrap();
                    (place.to_string(), message.to_string())
                })
                .collect();
            (
                file,
                severity.to_string(),
                place.to_string(),
                message.to_string(),
                related,
            )
        })
        .collect()
}

/// `line:column-line:column` of an LSP range, 1-based.
fn describe_range(range: &Value) -> String {
    let at = |point: &Value| {
        format!(
            "{}:{}",
            point["line"].as_u64().unwrap() + 1,
            point["character"].as_u64().unwrap() + 1
        )
    };
    format!("{}-{}", at(&range["start"]), at(&range["end"]))
}

fn a_broken_file_shows_the_sentence_of_the_golden() {
    let golden = golden_problems();
    assert_eq!(golden.len(), 8);
    let mut client = start_with_files("problems");
    for (file, severity, place, message, related) in golden {
        let text = golden_file(&file);
        client.problems_of_new_file(&file, &text);
        let shown = client.published(&file);
        assert_eq!(shown.len(), 1, "{file}: {shown:?}");
        let problem = &shown[0];
        let level = match problem["severity"].as_u64() {
            Some(1) => "error",
            Some(2) => "warning",
            other => panic!("{file}: severity {other:?}"),
        };
        assert_eq!(level, severity, "{file}");
        assert_eq!(describe_range(&problem["range"]), place, "{file}");
        assert_eq!(problem["message"], message, "{file}");
        let shown_related: Vec<(String, String)> = problem["relatedInformation"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|info| {
                (
                    describe_range(&info["location"]["range"]),
                    info["message"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(shown_related, related, "{file}");
    }
    client.shutdown();
}

fn a_file_without_the_break_shows_no_such_sentence() {
    let mut client = start_with_files("no-problems");
    let load = golden_file(LOAD_ORDERS);
    client.open(LOAD_ORDERS, &load);
    assert_eq!(client.published(LOAD_ORDERS), Vec::<Value>::new());
    let scratch = "select 'abc";
    let shown = client.problems_of_new_file("scratch.sql", scratch);
    assert!(
        shown
            .iter()
            .any(|text| text.contains("SQL syntax error: Unterminated string literal")),
        "{shown:?}"
    );
    client.shutdown();
}

fn renaming_a_parameter_leaves_the_objects_it_spells() {
    let mut client =
        start_with_more_files("rename-objects", &[OBJECT_NAMES, ALIAS_NAMES]);
    let text = golden_file(OBJECT_NAMES);
    let edit = client
        .rename_at(OBJECT_NAMES, &text, "names_a(tmp INT)", 9, Some("zz"))
        .unwrap();
    assert_eq!(
        client.describe_edits(&edit, &[]),
        [
            "procedures/object_names.sql 1:37 tmp → zz",
            "procedures/object_names.sql 5:29 tmp → zz",
            "procedures/object_names.sql 7:17 tmp → zz",
        ]
    );
    let edit = client
        .rename_at(OBJECT_NAMES, &text, "helper INT) AS", 1, Some("aid"))
        .unwrap();
    assert_eq!(
        client.describe_edits(&edit, &[]),
        [
            "procedures/object_names.sql 19:46 helper → aid",
            "procedures/object_names.sql 24:27 helper → aid",
        ]
    );
    let aliases = golden_file(ALIAS_NAMES);
    assert_eq!(
        client.rename_at(ALIAS_NAMES, &aliases, "alias_a(tmp INT)", 9, Some("zz")),
        Err(golden_rename_sentence(
            "tmp at procedures/alias_names.sql:3:43"
        ))
    );
    client.shutdown();
}

fn a_word_that_names_an_object_has_no_card_of_the_parameter() {
    let mut client = start_with_more_files("hover-objects", &[OBJECT_NAMES]);
    let text = golden_file(OBJECT_NAMES);
    for (marker, shift) in [
        ("DROP TABLE tmp;", 11),
        ("TABLE tmp (tmp", 6),
        ("sat_order tmp", 10),
        ("ADD COLUMN tmp", 11),
        ("PROCEDURE IF EXISTS helper", 20),
    ] {
        assert_eq!(
            client.hover_in(OBJECT_NAMES, &text, marker, shift),
            None,
            "{marker}"
        );
    }
    for (marker, shift) in [("VALUES (tmp)", 8), ("ECHO SELECT tmp AS v;", 12)] {
        let found = client.hover_in(OBJECT_NAMES, &text, marker, shift).unwrap();
        assert!(
            found.starts_with("**tmp** · parameter of names_a"),
            "{marker}: {found}"
        );
    }
    client.shutdown();
}
