//! Scripted LSP sessions for rename and the other changes, against
//! `fixtures/rename_vault` and the texts of `fixtures/edit/goldens/changes.md`; the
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

use lsp_server::{Message, Notification, Request, RequestId, Response, ResponseError};
use s2_engine::{EngineOptions, EnvPlaceholder, gather_offline_environment};
use serde_json::{Value, json};

static PLACEHOLDERS: OnceLock<Vec<EnvPlaceholder>> = OnceLock::new();

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
    (
        "prepare_rename_gives_the_range_or_the_refusal",
        prepare_rename_gives_the_range_or_the_refusal,
    ),
    (
        "renaming_the_hub_key_is_the_golden_edit_set",
        renaming_the_hub_key_is_the_golden_edit_set,
    ),
    (
        "a_model_that_ends_with_a_star_writes_it_out_and_the_rename_follows_through_the_server",
        a_model_that_ends_with_a_star_writes_it_out_and_the_rename_follows_through_the_server,
    ),
    (
        "a_star_that_is_written_out_has_a_group_of_its_own_in_the_preview",
        a_star_that_is_written_out_has_a_group_of_its_own_in_the_preview,
    ),
    (
        "a_rename_inside_one_file_reads_the_text_on_screen",
        a_rename_inside_one_file_reads_the_text_on_screen,
    ),
    (
        "a_rename_across_files_is_refused_while_a_file_it_changes_is_unsaved",
        a_rename_across_files_is_refused_while_a_file_it_changes_is_unsaved,
    ),
    (
        "renaming_a_model_renames_its_file_and_its_refs",
        renaming_a_model_renames_its_file_and_its_refs,
    ),
    (
        "a_model_file_renamed_updates_its_refs",
        a_model_file_renamed_updates_its_refs,
    ),
    (
        "code_actions_are_offered_or_greyed_out_with_their_reason",
        code_actions_are_offered_or_greyed_out_with_their_reason,
    ),
    ("expanding_a_star_is_one_edit", expanding_a_star_is_one_edit),
    (
        "a_newer_rename_request_cancels_the_older_one",
        a_newer_rename_request_cancels_the_older_one,
    ),
    (
        "a_file_rename_after_a_discarded_preview_updates_the_refs",
        a_file_rename_after_a_discarded_preview_updates_the_refs,
    ),
    (
        "a_model_file_renamed_without_its_refs_says_so",
        a_model_file_renamed_without_its_refs_says_so,
    ),
    (
        "the_main_loop_answers_hover_while_a_rename_is_proved",
        the_main_loop_answers_hover_while_a_rename_is_proved,
    ),
    (
        "a_rename_right_after_a_save_is_refused_until_the_save_is_read",
        a_rename_right_after_a_save_is_refused_until_the_save_is_read,
    ),
    (
        "a_prepare_rename_does_not_cancel_a_running_rename",
        a_prepare_rename_does_not_cancel_a_running_rename,
    ),
    (
        "a_model_saved_with_a_byte_order_mark_is_renamed_where_the_editor_shows_it",
        a_model_saved_with_a_byte_order_mark_is_renamed_where_the_editor_shows_it,
    ),
];

fn main() {
    let placeholders =
        gather_offline_environment(&EngineOptions::for_project(&rename_vault()))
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

fn rename_vault() -> PathBuf {
    fixtures().join("rename_vault")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-rename-tests-{}", std::process::id()))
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

/// The fenced blocks of one section of `changes.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/changes.md")).unwrap();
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

/// A sentence of a golden as one line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The edits of a report, `file line:column old → new`, in its order.
fn golden_edits(report: &str) -> Vec<String> {
    let mut edits = Vec::new();
    let mut file = String::new();
    for line in report.lines() {
        let is_file = !line.starts_with(' ')
            && (line.ends_with(".sql") || line.ends_with(".yml"))
            && !line.contains(" → ");
        if is_file {
            file = line.to_string();
            continue;
        }
        let trimmed = line.trim_start();
        let Some((place, rest)) = trimmed.split_once(' ') else {
            continue;
        };
        let is_place = place.split_once(':').is_some_and(|(line, column)| {
            line.parse::<u32>().is_ok() && column.parse::<u32>().is_ok()
        });
        if !is_place || !line.starts_with("  ") || !rest.contains(" → ") {
            continue;
        }
        let rest = rest.trim_start();
        let (old, new) = rest.split_once(" → ").unwrap();
        let new = new.split("   ").next().unwrap().trim_end();
        edits.push(format!("{file} {place} {old} → {new}"));
    }
    edits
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
    /// Ids of the responses, in the order they came.
    arrivals: Vec<RequestId>,
    server: Option<JoinHandle<()>>,
}

impl Client {
    /// A ready session on a fresh copy of `rename_vault` with `extra_files`.
    fn start(name: &str, extra_files: &[(&str, &str)]) -> Client {
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        copy_directory(&rename_vault(), &project);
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
            .set_read_timeout(Some(Duration::from_secs(300)))
            .unwrap();
        let mut client = Client {
            root: project.canonicalize().unwrap(),
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next_id: 0,
            notifications: Vec::new(),
            responses: Vec::new(),
            arrivals: Vec::new(),
            server: Some(server),
        };
        let initialization = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": scratch.join("cache").display().to_string(),
            "debounceMs": 50,
        });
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

    fn relative(&self, uri: &str) -> String {
        uri.strip_prefix(&format!("file://{}/", self.root.display()))
            .unwrap_or(uri)
            .to_string()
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
            Message::Response(response) => {
                self.arrivals.push(response.id.clone());
                self.responses.push(response);
            }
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

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params);
        match self.response(&id) {
            Ok(result) => result,
            Err(error) => panic!("{method} failed: {}", error.message),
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

    fn open(&mut self, relative: &str, text: &str) {
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "jinja-sql",
                                    "version": 1, "text": text}}),
        );
    }

    /// The place of the first character of `marker` (plus `shift`) in `text`.
    fn place(text: &str, marker: &str, shift: usize) -> (u32, u32) {
        let offset = text.find(marker).unwrap_or_else(|| panic!("{marker}"));
        position_of(text, offset + shift)
    }

    fn at(&self, relative: &str, (line, character): (u32, u32)) -> Value {
        json!({"textDocument": {"uri": self.uri(relative)},
               "position": {"line": line, "character": character}})
    }

    fn prepare_rename(
        &mut self,
        relative: &str,
        place: (u32, u32),
    ) -> Result<Value, ResponseError> {
        let id =
            self.send_request("textDocument/prepareRename", self.at(relative, place));
        self.response(&id)
    }

    fn send_rename(
        &mut self,
        relative: &str,
        place: (u32, u32),
        new_name: &str,
    ) -> RequestId {
        let mut params = self.at(relative, place);
        params["newName"] = json!(new_name);
        self.send_request("textDocument/rename", params)
    }

    fn rename(
        &mut self,
        relative: &str,
        place: (u32, u32),
        new_name: &str,
    ) -> Result<Value, ResponseError> {
        let id = self.send_rename(relative, place, new_name);
        self.response(&id)
    }

    fn code_actions(
        &mut self,
        relative: &str,
        place: (u32, u32),
        context: Value,
    ) -> Vec<Value> {
        let position = json!({"line": place.0, "character": place.1});
        let found = self.request(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": self.uri(relative)},
                   "range": {"start": position, "end": position},
                   "context": context}),
        );
        found.as_array().cloned().unwrap_or_default()
    }

    /// The last `dbtS2/changePlaces` the server sent.
    fn change_places(&mut self) -> Option<Value> {
        self.notifications
            .iter()
            .rev()
            .find(|note| note.method == "dbtS2/changePlaces")
            .map(|note| note.params.clone())
    }

    /// The text edits of a workspace edit, `file line:column old → new`, with the old
    /// text read from `texts` (by relative path) or the saved file.
    fn describe_edits(&self, edit: &Value, texts: &[(&str, &str)]) -> Vec<String> {
        let mut lines = Vec::new();
        for change in edit["documentChanges"].as_array().into_iter().flatten() {
            if change.get("kind").is_some() {
                continue;
            }
            let file = self.relative(change["textDocument"]["uri"].as_str().unwrap());
            let text = texts
                .iter()
                .find(|(path, _)| *path == file)
                .map(|(_, text)| text.to_string())
                .unwrap_or_else(|| self.text(&file));
            for text_edit in change["edits"].as_array().unwrap() {
                let start = &text_edit["range"]["start"];
                let end = &text_edit["range"]["end"];
                let line = start["line"].as_u64().unwrap() as u32;
                let character = start["character"].as_u64().unwrap() as u32;
                let from = offset_of(&text, line, character);
                let to = offset_of(
                    &text,
                    end["line"].as_u64().unwrap() as u32,
                    end["character"].as_u64().unwrap() as u32,
                );
                let column = text[offset_of(&text, line, 0)..from].chars().count() + 1;
                lines.push(format!(
                    "{file} {}:{column} {} → {}",
                    line + 1,
                    one_line(&text[from..to]),
                    one_line(text_edit["newText"].as_str().unwrap())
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

/// The file operations of a workspace edit, `kind old → new`.
fn describe_operations(edit: &Value, client: &Client) -> Vec<String> {
    edit["documentChanges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|change| {
            let kind = change.get("kind")?.as_str()?;
            let old = change["oldUri"].as_str().or(change["uri"].as_str())?;
            let new = change["newUri"].as_str().unwrap_or("");
            Some(format!(
                "{kind} {} → {}",
                client.relative(old),
                client.relative(new)
            ))
        })
        .collect()
}

/// `text` with the edits of one document applied.
fn apply_document_edits(text: &str, edits: &[Value]) -> String {
    let mut placed: Vec<(usize, usize, String)> = edits
        .iter()
        .map(|edit| {
            let at = |point: &Value| {
                offset_of(
                    text,
                    point["line"].as_u64().unwrap() as u32,
                    point["character"].as_u64().unwrap() as u32,
                )
            };
            (
                at(&edit["range"]["start"]),
                at(&edit["range"]["end"]),
                edit["newText"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    placed.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut written = text.to_string();
    for (start, end, new_text) in placed {
        written.replace_range(start..end, &new_text);
    }
    written
}

const HUB: &str = "models/raw_vault/hub_customer.sql";
const ORDERS: &str = "models/marts/customer_orders.sql";
const LOST: &str = "models/marts/customer_orders_lost.sql";
const DIM: &str = "models/marts/dim_customer.sql";
const SAT_ORDER: &str = "models/raw_vault/sat_order.sql";

/// F2 on line 1 of `hub_customer.sql`.
const HUB_KEY: (u32, u32) = (0, 9);

fn refusal_of(answer: Result<Value, ResponseError>) -> String {
    match answer {
        Ok(value) => panic!("answered {value}"),
        Err(error) => {
            assert_eq!(error.code, lsp_server::ErrorCode::RequestFailed as i32);
            error.message
        }
    }
}

// ---- the tests ------------------------------------------------------------------------

fn prepare_rename_gives_the_range_or_the_refusal() {
    let mut client = Client::start("prepare", &[]);
    let found = client.prepare_rename(HUB, HUB_KEY).unwrap();
    assert_eq!(
        found,
        json!({"range": {"start": {"line": 0, "character": 7},
                         "end": {"line": 0, "character": 24}},
               "placeholder": "hub_customer_hkey"})
    );

    let lost = client.text(LOST);
    let sat_order = Client::place(&lost, "    sat_order.amount", 5);
    let refusal = refusal_of(client.prepare_rename(LOST, sat_order));
    assert_eq!(refusal, one_line(&golden("refused", 2)));

    let orders = client.text(ORDERS);
    let count = Client::place(&orders, "count(*)", 1);
    let refusal = refusal_of(client.prepare_rename(ORDERS, count));
    assert_eq!(refusal, "count is a function of SingleStore.");

    let refusal = refusal_of(client.prepare_rename(ORDERS, (37, 2)));
    assert_eq!(refusal, "There is no name here to rename.");
    client.shutdown();
}

fn renaming_the_hub_key_is_the_golden_edit_set() {
    let mut client = Client::start("hub-key", &[]);
    let report = golden("a column of a model", 0);
    let started = Instant::now();
    let edit = client.rename(HUB, HUB_KEY, "customer_hkey").unwrap();
    println!(
        "    the hub-key rename took {} ms",
        started.elapsed().as_millis()
    );
    assert_eq!(client.describe_edits(&edit, &[]), golden_edits(&report));
    assert!(describe_operations(&edit, &client).is_empty());

    let annotation = &edit["changeAnnotations"]["dbt-s2-change"];
    assert_eq!(annotation["label"], report.lines().next().unwrap());
    assert_eq!(annotation["needsConfirmation"], true);
    let description = annotation["description"].as_str().unwrap();
    assert!(
        description.starts_with(
            "28 edits in 12 files · 1 place to change by hand · 1 place to look at · 20 other places"
        ),
        "{description}"
    );
    for change in edit["documentChanges"].as_array().unwrap() {
        for text_edit in change["edits"].as_array().unwrap() {
            assert_eq!(text_edit["annotationId"], "dbt-s2-change");
        }
    }

    let places = client.change_places().expect("the places of the change");
    assert_eq!(places["title"], report.lines().next().unwrap());
    let by_hand = places["byHand"].as_array().unwrap();
    assert_eq!(by_hand.len(), 1);
    assert_eq!(
        by_hand[0]["place"],
        "models/marts/customers_with_orders.sql:3:5"
    );
    assert!(
        one_line(&report).contains(&one_line(by_hand[0]["reason"].as_str().unwrap())),
        "{}",
        by_hand[0]["reason"]
    );
    let look_at = places["lookAt"].as_array().unwrap();
    assert_eq!(look_at.len(), 1);
    assert_eq!(
        look_at[0]["place"],
        "models/raw_vault/hub_customer.yml:5:40"
    );
    assert_eq!(places["edits"].as_array().unwrap().len(), 28);
    assert_eq!(places["notes"].as_array().unwrap().len(), 1);

    let dim = client.text(DIM);
    let reader = Client::place(&dim, "= customers.hub_customer_hkey", 14);
    assert_eq!(reader.0, 6, "the join on line 7");
    let from_reader = client.rename(DIM, reader, "customer_hkey").unwrap();
    assert_eq!(
        from_reader["changeAnnotations"]["dbt-s2-change"]["label"],
        report.lines().next().unwrap()
    );
    assert_eq!(
        client.describe_edits(&from_reader, &[]),
        golden_edits(&report)
    );
    client.shutdown();
}

const MARTS_YML: &str = "models/marts/marts.yml";
const RANKED: &str = "models/marts/country_ranked.sql";
const STAR_SECTION: &str = "a column that a model passes on with `*`";

fn a_model_that_ends_with_a_star_writes_it_out_and_the_rename_follows_through_the_server()
 {
    let mut client = Client::start("star", &[]);
    // `country_names` is `with final as (select * from ref_country) select * from final`:
    // the new name begins in the model, whose star is written out; the readers follow.
    let marts = client.text(MARTS_YML);
    let at = Client::place(&marts, "- name: country_name\n        description", 10);
    let edit = client.rename(MARTS_YML, at, "title").unwrap();
    assert_eq!(
        client.describe_edits(&edit, &[]),
        golden_edits(&golden(STAR_SECTION, 0))
    );

    // F2 on the name that `as` writes in the CTE: the new name begins there, and the
    // order by of the last select that reads it follows.
    let ranked = client.text(RANKED);
    let at = Client::place(&ranked, "as label", 4);
    let edit = client.rename(RANKED, at, "caption").unwrap();
    assert_eq!(
        client.describe_edits(&edit, &[]),
        golden_edits(&golden(STAR_SECTION, 2))
    );
    client.shutdown();
}

fn a_star_that_is_written_out_has_a_group_of_its_own_in_the_preview() {
    let mut client = Client::start("star-group", &[]);
    // F2 on the entry of `customers_current` in YAML: its `*` is written out, and the
    // reader and the YAML follow.
    let yaml = client.text("models/marts/customers_current.yml");
    let at = Client::place(&yaml, "- name: hub_customer_hkey", 10);
    let edit = client
        .rename("models/marts/customers_current.yml", at, "customer_hkey")
        .unwrap();
    let annotations = &edit["changeAnnotations"];
    assert_eq!(
        annotations["dbt-s2-written-out"]["label"],
        "The * is written out"
    );
    assert_eq!(annotations["dbt-s2-written-out"]["needsConfirmation"], true);
    assert_eq!(
        annotations["dbt-s2-change"]["label"],
        golden(STAR_SECTION, 3).lines().next().unwrap()
    );
    let mut starred = Vec::new();
    for change in edit["documentChanges"].as_array().unwrap() {
        for text_edit in change["edits"].as_array().unwrap() {
            let id = text_edit["annotationId"].as_str().unwrap();
            if id == "dbt-s2-written-out" {
                starred.push(text_edit["newText"].as_str().unwrap().to_string());
            } else {
                assert_eq!(id, "dbt-s2-change");
            }
        }
    }
    assert_eq!(
        starred,
        [
            "\n    hub_customer_hkey as customer_hkey,\n    customer_bk,\n    dv_load_ts\n"
        ]
    );
    client.shutdown();
}

fn a_rename_inside_one_file_reads_the_text_on_screen() {
    let mut client = Client::start("on-screen", &[]);
    let saved = client.text(ORDERS);
    let typed = format!("-- typed, not saved\n{saved}");
    client.open(ORDERS, &typed);
    let edit = client.rename(ORDERS, (1, 6), "hubs").unwrap();
    let expected: Vec<String> = golden_edits(&golden("a name inside one file", 0))
        .iter()
        .map(|line| {
            let (file, rest) = line.split_once(' ').unwrap();
            let (place, rest) = rest.split_once(' ').unwrap();
            let (row, column) = place.split_once(':').unwrap();
            let row: u32 = row.parse().unwrap();
            format!("{file} {}:{column} {rest}", row + 1)
        })
        .collect();
    assert_eq!(client.describe_edits(&edit, &[(ORDERS, &typed)]), expected);
    assert!(
        edit["changeAnnotations"].is_null(),
        "applied at once: {edit}"
    );
    let document = &edit["documentChanges"][0];
    assert_eq!(document["textDocument"]["version"], 1);
    let renamed = apply_document_edits(&typed, document["edits"].as_array().unwrap());
    assert!(
        renamed.starts_with("-- typed, not saved\nwith hubs as (\n"),
        "{renamed}"
    );
    assert!(renamed.contains("    from hubs\n"), "{renamed}");
    client.shutdown();
}

fn a_rename_across_files_is_refused_while_a_file_it_changes_is_unsaved() {
    let mut client = Client::start("unsaved", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &format!("{saved}-- not saved\n"));
    let refusal = refusal_of(client.rename(HUB, HUB_KEY, "customer_hkey"));
    assert_eq!(
        refusal,
        "models/marts/dim_customer.sql has changes that are not saved. A rename that \
         leaves the file reads the saved project."
    );
    client.shutdown();
}

fn renaming_a_model_renames_its_file_and_its_refs() {
    let mut client = Client::start("model", &[]);
    let report = golden("a model's name", 0);
    let orders = client.text(ORDERS);
    let in_ref = Client::place(&orders, "ref('sat_order')", 6);
    let found = client.prepare_rename(ORDERS, in_ref).unwrap();
    assert_eq!(found["placeholder"], "sat_order");
    let edit = client.rename(ORDERS, in_ref, "sat_order_v2").unwrap();
    assert_eq!(client.describe_edits(&edit, &[]), golden_edits(&report));
    assert_eq!(
        describe_operations(&edit, &client),
        vec![
            "rename models/raw_vault/sat_order.sql → models/raw_vault/sat_order_v2.sql"
        ]
    );
    let changes = edit["documentChanges"].as_array().unwrap();
    assert_eq!(
        changes.last().unwrap()["kind"],
        "rename",
        "the file goes last"
    );
    let annotation = &edit["changeAnnotations"]["dbt-s2-change"];
    assert_eq!(annotation["label"], report.lines().next().unwrap());
    assert_eq!(
        annotation["description"],
        "3 edits in 3 files, 1 file renamed · 1 place to change by hand · found by name, not proven"
    );
    let places = client.change_places().expect("the places of the change");
    assert_eq!(
        places["byHand"][0]["place"],
        "models/marts/customer_orders_lost.sql:9:1"
    );

    let announced = json!({"files": [{
        "oldUri": client.uri(SAT_ORDER),
        "newUri": client.uri("models/raw_vault/sat_order_v2.sql"),
    }]});
    let again = client.request("workspace/willRenameFiles", announced);
    assert!(again.is_null(), "the refs are changed already: {again}");
    client.shutdown();
}

fn a_model_file_renamed_updates_its_refs() {
    let mut client = Client::start("model-file", &[]);
    let report = golden("a model's name", 0);
    let announced = json!({"files": [{
        "oldUri": client.uri(SAT_ORDER),
        "newUri": client.uri("models/raw_vault/sat_order_v2.sql"),
    }]});
    let edit = client.request("workspace/willRenameFiles", announced);
    assert_eq!(client.describe_edits(&edit, &[]), golden_edits(&report));
    assert!(describe_operations(&edit, &client).is_empty(), "{edit}");
    assert!(
        edit["changeAnnotations"].is_null(),
        "applied at once: {edit}"
    );
    let places = client.change_places().expect("the places of the change");
    assert_eq!(
        places["byHand"][0]["place"],
        "models/marts/customer_orders_lost.sql:9:1"
    );

    let moved = json!({"files": [{
        "oldUri": client.uri(SAT_ORDER),
        "newUri": client.uri("models/marts/sat_order.sql"),
    }]});
    let edit = client.request("workspace/willRenameFiles", moved);
    assert!(
        edit.is_null(),
        "a moved file keeps its model's name: {edit}"
    );

    let notes = json!({"files": [{
        "oldUri": client.uri("models/marts/marts.yml"),
        "newUri": client.uri("models/marts/marts_v2.yml"),
    }]});
    assert!(client.request("workspace/willRenameFiles", notes).is_null());
    client.shutdown();
}

fn titles(actions: &[Value]) -> Vec<String> {
    actions
        .iter()
        .map(|action| action["title"].as_str().unwrap().to_string())
        .collect()
}

fn code_actions_are_offered_or_greyed_out_with_their_reason() {
    const UNDECLARED: &str = "models/marts/undeclared_star.sql";
    let sources =
        std::fs::read_to_string(rename_vault().join("models/sources.yml")).unwrap();
    let sources = format!("{sources}      - name: undeclared\n");
    let mut client = Client::start(
        "code-actions",
        &[
            ("models/sources.yml", &sources),
            (
                UNDECLARED,
                "select * from {{ source('raw', 'undeclared') }}\n",
            ),
        ],
    );
    let refactor = json!({"diagnostics": [], "only": ["refactor"]});
    let plain = json!({"diagnostics": []});

    let orders = client.text(ORDERS);
    let star = Client::place(&orders, "select *", 7);
    let actions = client.code_actions(ORDERS, star, plain.clone());
    assert!(
        titles(&actions).contains(&"Expand `*` to 3 columns".to_string()),
        "{actions:?}"
    );
    let expand = actions
        .iter()
        .find(|action| action["title"] == "Expand `*` to 3 columns")
        .unwrap();
    assert_eq!(expand["kind"], "refactor.rewrite");
    assert!(expand["disabled"].is_null());

    let problem = json!({
        "range": {"start": {"line": star.0, "character": star.1},
                  "end": {"line": star.0, "character": star.1 + 1}},
        "message": "a star", "source": "dbt S2", "code": "select-star"});
    let with_problem = json!({"diagnostics": [problem]});
    let actions = client.code_actions(ORDERS, star, with_problem);
    let expand = actions
        .iter()
        .find(|action| action["title"] == "Expand `*` to 3 columns")
        .unwrap();
    assert_eq!(
        expand["kind"], "quickfix",
        "on the light bulb with its problem"
    );
    assert_eq!(expand["diagnostics"][0]["code"], "select-star");

    let actions = client.code_actions(
        "models/marts/customer_countries.sql",
        (0, 8),
        refactor.clone(),
    );
    assert!(
        titles(&actions).contains(&"Add the table name to 2 columns".to_string()),
        "{actions:?}"
    );

    let actions = client.code_actions(
        "models/marts/customers_current.sql",
        (1, 2),
        refactor.clone(),
    );
    assert!(
        titles(&actions).contains(&"Add 1 column to customers_current.yml".to_string()),
        "{actions:?}"
    );
    let actions = client.code_actions(
        "models/marts/customers_current.yml",
        (3, 10),
        refactor.clone(),
    );
    assert_eq!(
        titles(&actions),
        vec!["Add 1 column to customers_current.yml"]
    );

    let actions =
        client.code_actions("models/marts/customer_keys.sql", (0, 2), refactor.clone());
    let describe = actions
        .iter()
        .find(|action| action["title"] == "Describe customer_keys in customer_keys.yml")
        .unwrap_or_else(|| panic!("{actions:?}"));
    let operations = describe_operations(&describe["edit"], &client);
    assert_eq!(operations, vec!["create models/marts/customer_keys.yml → "]);

    let actions = client.code_actions(UNDECLARED, (0, 7), refactor);
    let greyed = actions
        .iter()
        .find(|action| action["title"] == "Expand `*`")
        .unwrap_or_else(|| panic!("{actions:?}"));
    let reason = greyed["disabled"]["reason"].as_str().unwrap();
    assert!(
        reason.ends_with(" declares no columns: the list would be a guess."),
        "{reason}"
    );
    assert!(greyed["edit"].is_null());

    let position = json!({"line": star.0, "character": star.1});
    let params = json!({"textDocument": {"uri": client.uri(ORDERS)},
                        "range": {"start": position, "end": position},
                        "context": {"diagnostics": []}});
    let light_bulb = client.send_request("textDocument/codeAction", params.clone());
    let menu = client.send_request("textDocument/codeAction", params);
    assert!(
        client.response(&light_bulb).is_ok(),
        "a second request cancelled the first"
    );
    assert!(client.response(&menu).is_ok());

    let nothing = client.code_actions(ORDERS, (37, 1), plain);
    assert!(
        !titles(&nothing)
            .iter()
            .any(|title| title.starts_with("Expand")),
        "{nothing:?}"
    );
    client.shutdown();
}

fn expanding_a_star_is_one_edit() {
    let mut client = Client::start("expand", &[]);
    let orders = client.text(ORDERS);
    let star = Client::place(&orders, "select *", 7);
    let actions = client.code_actions(ORDERS, star, json!({"diagnostics": []}));
    let expand = actions
        .iter()
        .find(|action| action["title"] == "Expand `*` to 3 columns")
        .unwrap();
    let changes = expand["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    let edits = changes[0]["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    let expanded = apply_document_edits(&orders, edits);
    let golden = golden("expand `*`", 0);
    assert!(
        expanded.starts_with(&format!("with customers as (\n{golden}\n")),
        "{expanded}"
    );
    client.shutdown();
}

fn a_newer_rename_request_cancels_the_older_one() {
    let mut client = Client::start("cancel", &[]);
    let older = client.send_rename(HUB, HUB_KEY, "customer_hkey");
    let newer = client.send_rename(HUB, HUB_KEY, "customer_key");
    let newer_answer = client.response(&newer).unwrap();
    let older_answer = client.response(&older);
    match older_answer {
        Err(error) => {
            assert_eq!(error.code, lsp_server::ErrorCode::RequestCanceled as i32)
        }
        Ok(_) => panic!("the older rename was answered"),
    }
    assert!(newer_answer["documentChanges"].as_array().unwrap().len() > 5);
    client.shutdown();
}

fn the_main_loop_answers_hover_while_a_rename_is_proved() {
    let mut client = Client::start("hover-meanwhile", &[]);
    let rename = client.send_rename(HUB, HUB_KEY, "customer_hkey");
    let hover = client.send_request("textDocument/hover", client.at(ORDERS, (38, 6)));
    client.response(&hover).unwrap();
    client.response(&rename).unwrap();
    let hover_at = client.arrivals.iter().position(|id| *id == hover).unwrap();
    let rename_at = client.arrivals.iter().position(|id| *id == rename).unwrap();
    assert!(hover_at < rename_at, "the hover waited for the rename");
    client.shutdown();
}

const ALL_KEYS: &str = "models/marts/all_keys.sql";

fn a_file_rename_after_a_discarded_preview_updates_the_refs() {
    let mut client = Client::start("discarded", &[]);
    let report = golden("a model's name", 0);
    let keys = client.text(ALL_KEYS);
    client.open(ALL_KEYS, &keys);
    let orders = client.text(ORDERS);
    let in_ref = Client::place(&orders, "ref('sat_order')", 6);
    let announced = json!({"files": [{
        "oldUri": client.uri(SAT_ORDER),
        "newUri": client.uri("models/raw_vault/sat_order_v2.sql"),
    }]});

    // The preview is discarded: the file renamed later is the person's own rename.
    client.rename(ORDERS, in_ref, "sat_order_v2").unwrap();
    let edit = client.request("workspace/willRenameFiles", announced.clone());
    assert_eq!(client.describe_edits(&edit, &[]), golden_edits(&report));

    // The preview is applied: its edits stand in the documents before the rename.
    client.rename(ORDERS, in_ref, "sat_order_v2").unwrap();
    let applied = keys.replacen("ref('sat_order')", "ref('sat_order_v2')", 1);
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": client.uri(ALL_KEYS), "version": 2},
               "contentChanges": [{"text": applied}]}),
    );
    let again = client.request("workspace/willRenameFiles", announced);
    assert!(again.is_null(), "the refs are changed already: {again}");
    client.shutdown();
}

fn a_model_file_renamed_without_its_refs_says_so() {
    let mut client = Client::start("refused-file", &[]);
    let announced = json!({"files": [{
        "oldUri": client.uri(SAT_ORDER),
        "newUri": client.uri("models/raw_vault/9sat.sql"),
    }]});
    let edit = client.request("workspace/willRenameFiles", announced);
    assert!(edit.is_null(), "{edit}");
    let said = client
        .notifications
        .iter()
        .rev()
        .find(|note| note.method == "window/showMessage")
        .map(|note| note.params["message"].clone());
    assert_eq!(
        said,
        Some(json!(
            "models/raw_vault/9sat.sql is renamed, and no ref('sat_order') was changed: \
             `9sat` is not a name dbt S2 writes: use letters, digits and _, and do not \
             start with a digit."
        ))
    );
    client.shutdown();
}

fn a_rename_right_after_a_save_is_refused_until_the_save_is_read() {
    let mut client = Client::start("save-then-rename", &[]);
    let saved = format!("{}-- one more line\n", client.text(DIM));
    std::fs::write(client.root.join(DIM), &saved).unwrap();
    client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": client.uri(DIM)}}),
    );
    let refusal = refusal_of(client.rename(HUB, HUB_KEY, "customer_hkey"));
    assert_eq!(
        refusal,
        "models/marts/dim_customer.sql changed since dbt S2 last read the project. Try \
         again once it is read."
    );
    // Once the save is read, the same rename is answered.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let read = client.notifications.iter().any(|note| {
            note.method == "dbtS2/status" && note.params["phase"] == "ready"
        });
        if read {
            break;
        }
        assert!(Instant::now() < deadline, "the save was not read in 30 s");
        client.receive();
    }
    let edit = client.rename(HUB, HUB_KEY, "customer_hkey").unwrap();
    assert!(edit["documentChanges"].as_array().unwrap().len() > 5);
    client.shutdown();
}

fn a_prepare_rename_does_not_cancel_a_running_rename() {
    let mut client = Client::start("prepare-meanwhile", &[]);
    let rename = client.send_rename(HUB, HUB_KEY, "customer_hkey");
    let prepare =
        client.send_request("textDocument/prepareRename", client.at(HUB, HUB_KEY));
    client.response(&prepare).unwrap();
    let answer = client.response(&rename).unwrap();
    assert!(answer["documentChanges"].as_array().unwrap().len() > 5);
    client.shutdown();
}

fn a_model_saved_with_a_byte_order_mark_is_renamed_where_the_editor_shows_it() {
    const MARKED: &str = "models/marts/marked.sql";
    // The editor shows the file without its mark, and counts characters without it.
    let shown = "select hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let saved = format!("\u{feff}{shown}");
    let mut client = Client::start("byte-order-mark", &[(MARKED, &saved)]);
    let edit = client.rename(HUB, HUB_KEY, "customer_hkey").unwrap();
    let edits = client.describe_edits(&edit, &[(MARKED, shown)]);
    let expected = format!("{MARKED} 1:8 hub_customer_hkey → customer_hkey");
    assert!(edits.contains(&expected), "{edits:#?}");

    client.open(MARKED, shown);
    let found = client.prepare_rename(MARKED, (0, 7)).unwrap();
    assert_eq!(
        found,
        json!({"range": {"start": {"line": 0, "character": 7},
                         "end": {"line": 0, "character": 24}},
               "placeholder": "hub_customer_hkey"})
    );
    client.shutdown();
}
