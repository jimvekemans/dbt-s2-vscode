//! Scripted LSP sessions for hover, against `fixtures/lint_vault` and the cards of
//! `fixtures/edit/goldens/hovers.md`; the test plays the client.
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
        "every_card_of_the_golden_is_the_hover",
        every_card_of_the_golden_is_the_hover,
    ),
    (
        "cards_of_text_alone_are_the_golden_before_the_project_is_read",
        cards_of_text_alone_are_the_golden_before_the_project_is_read,
    ),
    (
        "variables_and_environment_variables_have_cards",
        variables_and_environment_variables_have_cards,
    ),
    (
        "macro_cards_say_what_the_call_renders_to",
        macro_cards_say_what_the_call_renders_to,
    ),
    (
        "a_copied_column_shows_the_description_of_the_column_it_reads",
        a_copied_column_shows_the_description_of_the_column_it_reads,
    ),
    (
        "a_card_is_the_same_before_and_after_saving",
        a_card_is_the_same_before_and_after_saving,
    ),
    (
        "a_card_is_the_same_where_a_thing_is_defined_and_used",
        a_card_is_the_same_where_a_thing_is_defined_and_used,
    ),
    (
        "a_hover_in_changed_lines_has_no_card",
        a_hover_in_changed_lines_has_no_card,
    ),
    (
        "a_card_from_before_the_change_says_so",
        a_card_from_before_the_change_says_so,
    ),
    (
        "a_function_card_is_never_stale",
        a_function_card_is_never_stale,
    ),
    ("a_plain_word_has_no_card", a_plain_word_has_no_card),
    (
        "an_unknown_function_has_no_card",
        an_unknown_function_has_no_card,
    ),
    (
        "an_unknown_name_has_a_card_only_while_its_problem_is_not_shown",
        an_unknown_name_has_a_card_only_while_its_problem_is_not_shown,
    ),
    (
        "an_unknown_table_has_a_card_by_the_same_rule",
        an_unknown_table_has_a_card_by_the_same_rule,
    ),
    (
        "a_hover_on_a_large_model_answers_in_time",
        a_hover_on_a_large_model_answers_in_time,
    ),
    (
        "a_hover_on_a_column_read_three_times_per_step_answers_in_time",
        a_hover_on_a_column_read_three_times_per_step_answers_in_time,
    ),
    (
        "hovering_everywhere_never_fails",
        hovering_everywhere_never_fails,
    ),
    (
        "every_name_in_a_card_is_a_link_that_resolves",
        every_name_in_a_card_is_a_link_that_resolves,
    ),
    (
        "no_card_links_to_a_command_but_the_chunk_plan",
        no_card_links_to_a_command_but_the_chunk_plan,
    ),
    (
        "a_description_from_yaml_cannot_make_a_link_or_a_command",
        a_description_from_yaml_cannot_make_a_link_or_a_command,
    ),
    (
        "an_environment_variable_never_shows_its_value",
        an_environment_variable_never_shows_its_value,
    ),
    (
        "no_card_shows_the_value_of_an_environment_variable_in_compiled_sql",
        no_card_shows_the_value_of_an_environment_variable_in_compiled_sql,
    ),
    (
        "no_card_or_problem_of_a_project_that_reads_the_environment_everywhere_shows_a_token",
        no_card_or_problem_of_a_project_that_reads_the_environment_everywhere_shows_a_token,
    ),
    (
        "the_walk_reads_every_field_of_a_problem",
        the_walk_reads_every_field_of_a_problem,
    ),
    (
        "a_problem_that_arrives_late_is_found_by_the_walk",
        a_problem_that_arrives_late_is_found_by_the_walk,
    ),
    (
        "the_walk_reads_the_answer_to_every_request_it_sends",
        the_walk_reads_the_answer_to_every_request_it_sends,
    ),
    (
        "a_description_in_yaml_that_reads_the_environment_is_shown_as_written",
        a_description_in_yaml_that_reads_the_environment_is_shown_as_written,
    ),
    (
        "a_setting_in_a_config_call_that_reads_the_environment_is_shown_as_written",
        a_setting_in_a_config_call_that_reads_the_environment_is_shown_as_written,
    ),
    (
        "a_setting_in_dbt_project_yml_that_reads_the_environment_is_shown_as_written",
        a_setting_in_dbt_project_yml_that_reads_the_environment_is_shown_as_written,
    ),
    (
        "a_setting_in_a_properties_file_that_reads_the_environment_is_shown_as_written",
        a_setting_in_a_properties_file_that_reads_the_environment_is_shown_as_written,
    ),
    (
        "a_setting_set_through_a_variable_a_macro_a_dict_or_a_macro_config_is_not_shown",
        a_setting_set_through_a_variable_a_macro_a_dict_or_a_macro_config_is_not_shown,
    ),
    (
        "no_problem_quotes_a_setting_that_something_reading_the_environment_set",
        no_problem_quotes_a_setting_that_something_reading_the_environment_set,
    ),
    (
        "a_setting_set_to_its_default_from_the_environment_reads_like_one_set_to_another_value",
        a_setting_set_to_its_default_from_the_environment_reads_like_one_set_to_another_value,
    ),
    (
        "what_a_model_is_built_as_is_kept_when_the_environment_set_it",
        what_a_model_is_built_as_is_kept_when_the_environment_set_it,
    ),
    (
        "a_setting_set_only_while_dbt_parses_is_not_shown",
        a_setting_set_only_while_dbt_parses_is_not_shown,
    ),
    (
        "a_literal_setting_stays_shown_in_a_model_that_reads_the_environment",
        a_literal_setting_stays_shown_in_a_model_that_reads_the_environment,
    ),
    (
        "a_seed_and_a_snapshot_that_set_tags_from_the_environment_do_not_show_them",
        a_seed_and_a_snapshot_that_set_tags_from_the_environment_do_not_show_them,
    ),
    (
        "a_data_type_in_yaml_that_reads_the_environment_is_shown_nowhere",
        a_data_type_in_yaml_that_reads_the_environment_is_shown_nowhere,
    ),
    (
        "a_type_that_holds_a_value_is_hidden_for_the_names_the_client_gave",
        a_type_that_holds_a_value_is_hidden_for_the_names_the_client_gave,
    ),
    (
        "a_problem_in_sql_that_the_environment_wrote_does_not_quote_it",
        a_problem_in_sql_that_the_environment_wrote_does_not_quote_it,
    ),
    (
        "a_macro_call_after_a_read_of_the_environment_says_it_shows_no_output",
        a_macro_call_after_a_read_of_the_environment_says_it_shows_no_output,
    ),
    (
        "no_card_shows_the_sql_of_an_ephemeral_model_that_read_the_environment",
        no_card_shows_the_sql_of_an_ephemeral_model_that_read_the_environment,
    ),
    (
        "a_value_that_is_an_ordinary_word_changes_no_card",
        a_value_that_is_an_ordinary_word_changes_no_card,
    ),
    (
        "a_model_that_reads_no_environment_variable_shows_what_its_macros_wrote",
        a_model_that_reads_no_environment_variable_shows_what_its_macros_wrote,
    ),
    (
        "a_macro_card_has_the_parameters_of_the_macro_and_not_of_one_with_a_longer_name",
        a_macro_card_has_the_parameters_of_the_macro_and_not_of_one_with_a_longer_name,
    ),
    (
        "a_table_card_shows_warehouse_rows_only_after_a_sync",
        a_table_card_shows_warehouse_rows_only_after_a_sync,
    ),
    (
        "yaml_names_and_keys_have_cards",
        yaml_names_and_keys_have_cards,
    ),
    (
        "a_yaml_file_that_does_not_parse_has_no_card",
        a_yaml_file_that_does_not_parse_has_no_card,
    ),
    (
        "scratch_sql_has_cards_for_its_tables_and_functions",
        scratch_sql_has_cards_for_its_tables_and_functions,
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
    // SAFETY: no other thread exists yet.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("DBT_S2_HOVER_SECRET", HOVER_SECRET);
        std::env::set_var("DBT_S2_HOVER_TOKEN", HOVER_TOKEN);
        std::env::set_var("DBT_S2_HOVER_PLAIN", PLAIN_VALUE);
        std::env::set_var("DBT_S2_HOVER_SHORT", SHORT_VALUE);
        std::env::set_var("DBT_S2_HOVER_LENGTH", LENGTH_VALUE);
        std::env::set_var(
            "DBT_S2_HOVER_FORM",
            format!("hub_customer_hkey ilike '{HOVER_TOKEN}'"),
        );
        std::env::set_var("DBT_S2_HOVER_GIVEN", GIVEN_LENGTH);
        std::env::set_var("DBT_S2_HOVER_ALONE", ALONE_LENGTH);
        std::env::set_var("DBT_S2_HOVER_MATERIALIZED", "table");
        std::env::set_var("DBT_S2_HOVER_MATERIALIZED_UNKNOWN", UNKNOWN_KIND);
        std::env::set_var("DBT_S2_HOVER_STORAGE_DEFAULT", "columnstore");
        std::env::set_var("DBT_S2_HOVER_STORAGE_OTHER", "rowstore");
    };
    for (name, value) in walk_tokens() {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    if std::env::var_os(WORDS_CHILD).is_some() {
        for (name, word) in WORD_VARIABLES {
            // SAFETY: no other thread exists yet.
            #[allow(unsafe_code)]
            unsafe {
                std::env::set_var(name, word)
            };
        }
        let cards = hover_the_words("word-cards-child");
        println!("CARDS {}", json!(cards));
        let _ = std::fs::remove_dir_all(scratch_root());
        return;
    }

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

/// An environment variable the server runs with; no card shows it.
const HOVER_SECRET: &str = "hunter2-not-for-cards";
/// Variables of the project: their values are no more in a card than a secret one's.
const HOVER_TOKEN: &str = "tok-9f8e7d6c5b4a";
const PLAIN_VALUE: &str = "plain-value-31415";
/// Shorter than any length a search of the text could take.
const SHORT_VALUE: &str = "q7z";
/// A materialization that no dbt S2 list has.
const UNKNOWN_KIND: &str = "zk-custom-kind-4711";
/// What a type length reads.
const LENGTH_VALUE: &str = "48611";
/// Type lengths of two variables that a project names by a computed name.
const GIVEN_LENGTH: &str = "48631";
const ALONE_LENGTH: &str = "48632";

/// Variables the project reads, whose values are words that stand in cards.
const WORD_VARIABLES: [(&str, &str); 3] = [
    ("DBT_S2_HOVER_WORD_A", "password"),
    ("DBT_S2_HOVER_WORD_B", "macros"),
    ("DBT_S2_HOVER_WORD_C", "analytics"),
];
/// Set for the child process that has `WORD_VARIABLES`.
const WORDS_CHILD: &str = "S2_HOVER_WORDS_CHILD";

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
    std::env::temp_dir().join(format!("dbt-s2-hover-tests-{}", std::process::id()))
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

/// A card of `hovers.md` with the text above it.
struct GoldenCard {
    above: String,
    text: String,
}

/// The blocks between two lines of four backticks, each with the text since the
/// block before it.
fn golden_cards() -> Vec<GoldenCard> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/hovers.md")).unwrap();
    let mut cards = Vec::new();
    let mut above = String::new();
    let mut block: Option<Vec<&str>> = None;
    for line in text.lines() {
        match (&mut block, line) {
            (None, "````") => block = Some(Vec::new()),
            (Some(lines), "````") => {
                cards.push(GoldenCard {
                    above: std::mem::take(&mut above),
                    text: lines.join("\n"),
                });
                block = None;
            }
            (Some(lines), _) => lines.push(line),
            (None, _) => {
                above.push_str(line);
                above.push('\n');
            }
        }
    }
    cards
}

/// The block after the text that holds `sentence`.
fn golden(sentence: &str) -> String {
    golden_next(sentence, 0)
}

/// The block `later` blocks after the one right after `sentence`.
fn golden_next(sentence: &str, later: usize) -> String {
    let cards = golden_cards();
    let found: Vec<usize> = (0..cards.len())
        .filter(|index| cards[*index].above.contains(sentence))
        .collect();
    match found.as_slice() {
        [only] => cards[only + later].text.clone(),
        [] => panic!("no block after `{sentence}`"),
        _ => panic!("{} blocks after `{sentence}`", found.len()),
    }
}

/// The card as the golden shows it.
fn plain(markdown: &str) -> String {
    s2_cards::strip_link_targets(markdown)
        .trim_end()
        .to_string()
}

fn position_of(text: &str, offset: usize) -> (u32, u32) {
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |found| found + 1);
    (line, before[line_start..].encode_utf16().count() as u32)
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
    /// A ready session on a fresh copy of `lint_vault` with `extra_files`; `options`
    /// are more `initializationOptions`.
    fn start(name: &str, extra_files: &[(&str, &str)], options: Value) -> Client {
        Client::start_fixture("lint_vault", name, extra_files, options)
    }

    fn start_fixture(
        fixture: &str,
        name: &str,
        extra_files: &[(&str, &str)],
        options: Value,
    ) -> Client {
        let mut client =
            Client::start_unready_fixture(fixture, name, extra_files, options);
        client.wait_for_status("ready");
        client
    }

    fn start_unready(
        name: &str,
        extra_files: &[(&str, &str)],
        options: Value,
    ) -> Client {
        Client::start_unready_fixture("lint_vault", name, extra_files, options)
    }

    fn start_unready_fixture(
        fixture: &str,
        name: &str,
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
            }
            Message::Response(response) => self.responses.push(response),
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        match self.try_request(method, params) {
            Ok(result) => result,
            Err(error) => panic!("{method} failed: {}", error.message),
        }
    }

    /// The answer, or the refusal with its message and data.
    fn try_request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, lsp_server::ResponseError> {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        loop {
            if let Some(position) =
                self.responses.iter().position(|found| found.id == id)
            {
                return self.responses.remove(position).response_result;
            }
            self.receive();
        }
    }

    /// Reads the project again and waits for what the server says at the end of it: the
    /// status `ready`, which follows the problems of the read, and a new outcome for each
    /// of `analysed`, the open files it reads against the project again.
    fn wait_until_done(&mut self, analysed: &[&str]) {
        self.notifications.retain(|note| {
            note.method != "dbtS2/status" && note.method != "dbtS2/textAnalysed"
        });
        self.request("dbtS2/reindex", Value::Null);
        self.wait_for_status("ready");
        for file in analysed {
            self.text_analysed(file, 1);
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
        self.hover_at(relative, line, character)
    }

    /// As `hover_in`, for the file as saved.
    fn hover(&mut self, relative: &str, marker: &str, shift: usize) -> Option<String> {
        let text = self.text(relative);
        self.hover_in(relative, &text, marker, shift)
    }

    fn hover_at(
        &mut self,
        relative: &str,
        line: u32,
        character: u32,
    ) -> Option<String> {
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

    fn shutdown(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
    }
}

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";
const DIM_CUSTOMER: &str = "models/marts/dim_customer.sql";
const SAT_ORDER: &str = "models/raw_vault/sat_order.sql";
const STREAM: &str = "models/staging/stg_orders_stream.sql";
const MARTS_YAML: &str = "models/marts/_marts.yml";

/// A place in a file, and the sentence above the card of the golden for it.
struct Place {
    sentence: &'static str,
    file: &'static str,
    marker: &'static str,
    shift: usize,
}

fn golden_places() -> Vec<Place> {
    vec![
        Place {
            sentence: "Line 44, `total_amount`",
            file: CUSTOMER_ORDERS,
            marker: "as total_amount",
            shift: 4,
        },
        Place {
            sentence: "Line 26, `amount` in",
            file: CUSTOMER_ORDERS,
            marker: "orders.amount,",
            shift: 8,
        },
        Place {
            sentence: "Line 45, `last_order_ts`",
            file: CUSTOMER_ORDERS,
            marker: "as last_order_ts",
            shift: 4,
        },
        Place {
            sentence: "Line 2, the `*` of",
            file: CUSTOMER_ORDERS,
            marker: "select * from {{ ref('hub_customer')",
            shift: 7,
        },
        Place {
            sentence: "the `*` over a source without declared columns",
            file: STREAM,
            marker: "select *",
            shift: 7,
        },
        Place {
            sentence: "Line 34, `links` after `join`",
            file: CUSTOMER_ORDERS,
            marker: "join links",
            shift: 6,
        },
        Place {
            sentence: "Line 46, `joined` after `from`",
            file: CUSTOMER_ORDERS,
            marker: "from joined",
            shift: 6,
        },
        Place {
            sentence: "line 2, `customers` in",
            file: DIM_CUSTOMER,
            marker: "customers.hub_customer_hkey",
            shift: 2,
        },
        Place {
            sentence: "Line 2, `hub_customer` inside",
            file: CUSTOMER_ORDERS,
            marker: "ref('hub_customer')",
            shift: 7,
        },
        Place {
            sentence: "(the name `customer_orders` in `models/marts/_marts.yml`)",
            file: MARTS_YAML,
            marker: "customer_orders",
            shift: 2,
        },
        Place {
            sentence: "line 1, inside `{{ source('raw', 'sat_order') }}`",
            file: SAT_ORDER,
            marker: "'sat_order'",
            shift: 2,
        },
        Place {
            sentence: "inside `{{ source('raw', 'orders_stream') }}`",
            file: STREAM,
            marker: "'orders_stream'",
            shift: 2,
        },
        Place {
            sentence: "Line 44, `sum`",
            file: CUSTOMER_ORDERS,
            marker: "sum(amount)",
            shift: 1,
        },
        Place {
            sentence: "Line 28, `row_number`",
            file: CUSTOMER_ORDERS,
            marker: "row_number()",
            shift: 1,
        },
        Place {
            sentence: "the key `shard_key` under `customer_orders`",
            file: MARTS_YAML,
            marker: "shard_key",
            shift: 2,
        },
        Place {
            sentence: "The key `chunks`",
            file: MARTS_YAML,
            marker: "chunks",
            shift: 2,
        },
        Place {
            sentence: "The key `full_refresh_strategy`",
            file: MARTS_YAML,
            marker: "full_refresh_strategy",
            shift: 2,
        },
    ]
}

fn every_card_of_the_golden_is_the_hover() {
    let mut client = Client::start("golden-cards", &[], json!({}));
    for place in golden_places() {
        let found = client.hover(place.file, place.marker, place.shift);
        let found = found.unwrap_or_else(|| panic!("no card at {}", place.sentence));
        assert_eq!(plain(&found), golden(place.sentence), "{}", place.sentence);
    }
    client.shutdown();
}

const SCRATCH: &str = "scratch.sql";

/// What a scratch file says before the project is read: the cards that need no
/// analysis.
fn cards_of_text_alone_are_the_golden_before_the_project_is_read() {
    let mut client = Client::start_unready("golden-text", &[], json!({}));
    let text = "select nullif(a, 0), cast(amount as decimal(18,2)),\n    cast(ts as datetime(6)), cast(k as char(32)),\n    amount :> decimal(18,2), payload::customer::$name\n";
    client.open(SCRATCH, text);
    let cases = [
        ("A function whose parameters nobody named yet", "nullif", 1),
        (
            "A scratch file, `select cast(amount as decimal(18,2))",
            "decimal(18,2))",
            1,
        ),
        ("`datetime(6)`:", "datetime(6)", 2),
        ("`char(32)`:", "char(32)", 2),
        ("the sign `:>`.", ":> decimal", 0),
        ("the sign `::$`.", "::$name", 1),
    ];
    for (sentence, marker, shift) in cases {
        let found = client.hover_in(SCRATCH, text, marker, shift);
        let found = found.unwrap_or_else(|| panic!("no card at {sentence}"));
        assert_eq!(plain(&found), golden(sentence), "{sentence}");
    }
    client.wait_for_status("ready");
    client.shutdown();
}

fn variables_and_environment_variables_have_cards() {
    let project =
        std::fs::read_to_string(lint_vault().join("dbt_project.yml")).unwrap();
    let with_vars = format!("{project}\nvars:\n  first_day: '2020-01-01'\n");
    let mut client =
        Client::start("variables", &[("dbt_project.yml", &with_vars)], json!({}));
    let text = "select {{ var('first_day') }}, {{ env_var('S2_HOST') }}\n";
    client.open(SCRATCH, text);
    let found = client.hover_in(SCRATCH, text, "first_day", 2).unwrap();
    assert_eq!(
        plain(&found),
        golden("with `vars: {first_day: '2020-01-01'}`")
    );
    assert!(found.contains("](file://"), "Set in is a link: {found}");
    let found = client.hover_in(SCRATCH, text, "S2_HOST", 2).unwrap();
    assert_eq!(
        plain(&found),
        golden_next("whether it is set where the editor runs", 1),
        "S2_HOST is only a placeholder here"
    );
    client.shutdown();

    let mut client = Client::start("variables-missing", &[], json!({}));
    let text = "select {{ var('first_day', '2020-01-01') }}, {{ var('first_day') }}\n";
    client.open(SCRATCH, text);
    let found = client.hover_in(SCRATCH, text, "first_day", 2).unwrap();
    assert_eq!(
        plain(&found),
        golden("A variable nobody sets, in a call that gives a default")
    );
    let second = &text[text.find("}}, ").unwrap()..];
    let offset = text.len() - second.len() + second.find("first_day").unwrap() + 2;
    let (line, character) = position_of(text, offset);
    let found = client.hover_at(SCRATCH, line, character).unwrap();
    assert_eq!(
        plain(&found),
        golden("A variable nobody sets and with no default")
    );
    client.shutdown();
}

/// What the call renders to is read from the compile of the text on screen.
fn macro_cards_say_what_the_call_renders_to() {
    let model = "models/marts/chunked_orders.sql";
    let calling = "with {{ import_chunked('sat_order', 'hub_order_hkey') }}\nselect * from sat_order\n";
    let chunks = "version: 2\n\nmodels:\n  - name: chunked_orders\n    config:\n      materialized: table\n      chunks: 4\n";
    let extra = [(model, calling), ("models/marts/_chunked.yml", chunks)];
    let mut client = Client::start("macro-cards", &extra, json!({}));
    let compiled = client.request(
        "dbtS2/compiledSql",
        json!({"textDocument": {"uri": client.uri(model)}}),
    );
    let compiled = compiled["sql"].as_str().unwrap().to_string();
    let rendered = compiled
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("where"))
        .unwrap()
        .to_string();
    let found = client.hover(model, "import_chunked", 3).unwrap();
    let expected = golden("A macro of the project, on its name in a call")
        .replace("{rendered}", &rendered);
    assert_eq!(plain(&found), expected);
    assert!(
        found.contains("(file://") && found.contains("macros/import_chunked.sql#L")
    );

    let found = client.hover(CUSTOMER_ORDERS, "chunk_where", 3).unwrap();
    let chunk_where = compiled_chunk_where(&mut client);
    let expected = golden("a macro of the adapter").replace("{rendered}", &chunk_where);
    assert_eq!(plain(&found), expected);

    let found = client
        .hover(CUSTOMER_ORDERS, "ref('hub_customer')", 1)
        .unwrap();
    assert!(
        found.starts_with("**ref**(model_name) · macro · dbt"),
        "{found}"
    );
    client.shutdown();
}

fn compiled_chunk_where(client: &mut Client) -> String {
    let compiled = client.request(
        "dbtS2/compiledSql",
        json!({"textDocument": {"uri": client.uri(CUSTOMER_ORDERS)}}),
    );
    compiled["sql"]
        .as_str()
        .unwrap()
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("where"))
        .unwrap()
        .to_string()
}

impl Client {
    /// Saves `text` as the file and tells the server.
    fn save(&mut self, relative: &str, text: &str) {
        let path = self.root.join(relative);
        std::fs::write(&path, text).unwrap();
        // The engine sees a change by the time of the file.
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + Duration::from_secs(2))
            .unwrap();
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didSave",
            json!({"textDocument": {"uri": uri}}),
        );
    }

    /// Reads until the project is read again after a save.
    fn wait_for_the_project(&mut self) {
        self.wait_for_status("ready");
    }

    /// The problems last published for the file, in the order of arrival; `None`
    /// before any.
    fn published(&self, relative: &str) -> Option<Vec<Value>> {
        let uri = self.uri(relative);
        self.notifications
            .iter()
            .rev()
            .find(|note| {
                note.method == "textDocument/publishDiagnostics"
                    && note.params["uri"] == uri.as_str()
            })
            .map(|note| {
                note.params["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
    }

    fn is_published(&self, relative: &str, code: &str) -> bool {
        self.published(relative)
            .unwrap_or_default()
            .iter()
            .any(|problem| problem["code"] == code)
    }

    fn wait_until_published(&mut self, relative: &str, code: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !self.is_published(relative, code) {
            assert!(
                Instant::now() < deadline,
                "no `{code}` for {relative}: {:?}",
                self.published(relative)
            );
            self.receive();
        }
    }
}

fn a_card_is_the_same_before_and_after_saving() {
    let mut client = Client::start("same-after-saving", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let typed = format!("{saved}-- the last word\n");
    client.change(CUSTOMER_ORDERS, 2, &typed);
    client.text_analysed(CUSTOMER_ORDERS, 2);
    let places = [
        ("as total_amount", 4),
        ("orders.amount,", 8),
        ("select * from {{ ref('hub_customer')", 7),
        ("join links", 6),
        ("sum(amount)", 1),
        ("ref('hub_customer')", 7),
        ("chunk_where", 3),
    ];
    let mut before = Vec::new();
    for (marker, shift) in places {
        let found = client.hover_in(CUSTOMER_ORDERS, &typed, marker, shift);
        before.push(found.unwrap_or_else(|| panic!("no card at {marker}")));
    }
    client.save(CUSTOMER_ORDERS, &typed);
    client.wait_for_the_project();
    for ((marker, shift), earlier) in places.into_iter().zip(&before) {
        let found = client.hover_in(CUSTOMER_ORDERS, &typed, marker, shift);
        assert_eq!(found.as_ref(), Some(earlier), "{marker}");
    }
    client.shutdown();
}

fn a_card_is_the_same_where_a_thing_is_defined_and_used() {
    let mut client = Client::start("same-everywhere", &[], json!({}));
    let same = |client: &mut Client, places: &[(&str, &str, usize)]| {
        let cards: Vec<String> = places
            .iter()
            .map(|(file, marker, shift)| {
                client
                    .hover(file, marker, *shift)
                    .unwrap_or_else(|| panic!("no card at {marker} in {file}"))
            })
            .collect();
        for card in &cards[1..] {
            assert_eq!(card, &cards[0], "{places:?}");
        }
    };
    same(
        &mut client,
        &[
            (CUSTOMER_ORDERS, "links as (", 2),
            (CUSTOMER_ORDERS, "join links", 6),
        ],
    );
    same(
        &mut client,
        &[
            (CUSTOMER_ORDERS, "as order_rank", 5),
            (CUSTOMER_ORDERS, "order_rank = 1", 2),
        ],
    );
    same(
        &mut client,
        &[
            (DIM_CUSTOMER, "as customers", 5),
            (DIM_CUSTOMER, "customers.hub_customer_hkey", 2),
        ],
    );
    // A model by the name in `ref( )`, in its YAML entry and in scratch SQL.
    let text = "select * from analytics.hub_customer\n";
    client.open(SCRATCH, text);
    let by_table_name = client.hover_in(SCRATCH, text, "hub_customer", 2).unwrap();
    let cards = [
        client
            .hover(CUSTOMER_ORDERS, "ref('hub_customer')", 7)
            .unwrap(),
        client
            .hover("models/raw_vault/_raw_vault.yml", "hub_customer", 2)
            .unwrap(),
        by_table_name,
    ];
    assert_eq!(cards[0], cards[1]);
    assert_eq!(cards[0], cards[2]);
    client.shutdown();
}

/// `saved` with `from` replaced by `to`.
fn typed(saved: &str, from: &str, to: &str) -> String {
    assert!(saved.contains(from), "{from}");
    saved.replacen(from, to, 1)
}

const JINJA_NOTE: &str =
    "_From before your last change: the Jinja of this file is not complete._";
const SQL_NOTE: &str =
    "_From before your last change: the SQL of this file is not complete._";
const READING_NOTE: &str =
    "_From before your last change: the project is being read again._";

fn a_hover_in_changed_lines_has_no_card() {
    let mut client = Client::start("changed-lines", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let broken = typed(
        &saved,
        "details.customer_name,",
        "details.customer_nme, {{ ref('",
    );
    client.change(CUSTOMER_ORDERS, 2, &broken);
    assert_eq!(client.text_analysed(CUSTOMER_ORDERS, 2), "jinjaIncomplete");
    let inside = client.hover_in(CUSTOMER_ORDERS, &broken, "customer_nme", 11);
    assert_eq!(inside, None, "a name typed since the analysis has no card");
    let before = client.hover_in(CUSTOMER_ORDERS, &broken, "details.customer_nme", 2);
    assert!(
        before.is_some(),
        "text the change did not touch keeps its card"
    );
    let outside = client.hover_in(CUSTOMER_ORDERS, &broken, "join links", 6);
    assert!(
        outside.is_some(),
        "outside the change the last analysis answers"
    );
    let text_alone = client
        .hover_in(CUSTOMER_ORDERS, &broken, "ref('\n", 1)
        .unwrap();
    assert!(text_alone.starts_with("**ref**"), "{text_alone}");
    assert!(!text_alone.contains("From before"), "{text_alone}");
    client.shutdown();
}

fn a_card_from_before_the_change_says_so() {
    let mut client = Client::start("stale-cards", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let before = client
        .hover_in(CUSTOMER_ORDERS, &saved, "join links", 6)
        .unwrap();
    assert!(!before.contains("From before"), "{before}");

    let jinja = typed(
        &saved,
        "details.customer_name,",
        "details.customer_name, {{ ref('",
    );
    client.change(CUSTOMER_ORDERS, 2, &jinja);
    assert_eq!(client.text_analysed(CUSTOMER_ORDERS, 2), "jinjaIncomplete");
    let found = client
        .hover_in(CUSTOMER_ORDERS, &jinja, "join links", 6)
        .unwrap();
    assert_eq!(found, format!("{}\n\n{JINJA_NOTE}\n", before.trim_end()));

    let sql = format!("{}\nwhere (\n", saved.trim_end());
    client.change(CUSTOMER_ORDERS, 3, &sql);
    client.text_analysed(CUSTOMER_ORDERS, 3);
    let found = client
        .hover_in(CUSTOMER_ORDERS, &sql, "join links", 6)
        .unwrap();
    assert_eq!(found, format!("{}\n\n{SQL_NOTE}\n", before.trim_end()));

    client.change(CUSTOMER_ORDERS, 4, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 4);
    client.request("dbtS2/reindex", Value::Null);
    client.wait_for_status("indexing");
    let reading = typed(&saved, "details.customer_name,", "details.customer_nme,");
    client.change(CUSTOMER_ORDERS, 5, &reading);
    let found = client
        .hover_in(CUSTOMER_ORDERS, &reading, "join links", 6)
        .unwrap();
    assert_eq!(found, format!("{}\n\n{READING_NOTE}\n", before.trim_end()));
    client.shutdown();
}

fn a_function_card_is_never_stale() {
    let mut client = Client::start("function-never-stale", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let fresh = client
        .hover_in(CUSTOMER_ORDERS, &saved, "sum(amount)", 1)
        .unwrap();
    assert!(fresh.contains("Here it returns decimal(40,2)."), "{fresh}");
    let without_here = fresh.replace("Here it returns decimal(40,2).\n", "");
    let states = [
        format!("{} {{{{ ref('\n", saved.trim_end()),
        format!("{}\nwhere (\n", saved.trim_end()),
        typed(
            &saved,
            "details.customer_name,",
            "upper(details.customer_name),",
        ),
    ];
    for (index, text) in states.iter().enumerate() {
        client.change(CUSTOMER_ORDERS, index as i32 + 2, text);
        client.text_analysed(CUSTOMER_ORDERS, index as i32 + 2);
        let found = client
            .hover_in(CUSTOMER_ORDERS, text, "sum(amount)", 1)
            .unwrap();
        let expected = match index {
            2 => &fresh,
            _ => &without_here,
        };
        assert_eq!(
            &found, expected,
            "state {index}: no note, and the analysis only where it is current"
        );
    }
    let new = client
        .hover_in(CUSTOMER_ORDERS, &states[2], "upper(details", 1)
        .unwrap();
    assert!(new.starts_with("**upper**"), "{new}");
    assert!(!new.contains("From before"), "{new}");
    client.shutdown();
}

fn a_plain_word_has_no_card() {
    let mut client = Client::start("plain-words", &[], json!({}));
    for (marker, shift) in [
        ("select\n    hub_customer_hkey", 2),
        ("from joined", 1),
        ("join details", 1),
        ("group by", 1),
        ("left join", 1),
        (" on details", 2),
        ("case when", 1),
        ("then order_ts", 2),
        ("partition by", 2),
        ("desc\n", 1),
        ("where dv_load_ts", 2),
    ] {
        let found = client.hover(CUSTOMER_ORDERS, marker, shift);
        assert_eq!(found, None, "{marker}");
    }
    client.shutdown();
}

fn an_unknown_function_has_no_card() {
    let mut client = Client::start("unknown-function", &[], json!({}));
    let text = "select frobnicate(a), upper(b) from t\n";
    client.open(SCRATCH, text);
    assert_eq!(client.hover_in(SCRATCH, text, "frobnicate", 2), None);
    assert!(client.hover_in(SCRATCH, text, "upper", 2).is_some());
    let saved = client.text(CUSTOMER_ORDERS);
    let typed = typed(
        &saved,
        "details.customer_name,",
        "frobnicate(details.customer_name),",
    );
    client.open(CUSTOMER_ORDERS, &typed);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    assert_eq!(
        client.hover_in(CUSTOMER_ORDERS, &typed, "frobnicate", 2),
        None
    );
    client.shutdown();
}

fn an_unknown_name_has_a_card_only_while_its_problem_is_not_shown() {
    let sentence = golden("A name no input has");
    let mut client = Client::start("unknown-name", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let typed = typed(&saved, "orders.amount,", "orders.amont,");
    client.change(CUSTOMER_ORDERS, 2, &typed);
    client.text_analysed(CUSTOMER_ORDERS, 2);
    let early = client.hover_in(CUSTOMER_ORDERS, &typed, "orders.amont", 8);
    // The server answers and publishes in turn: what had not arrived before the
    // answer was not shown when it was given.
    match client.is_published(CUSTOMER_ORDERS, "unknown-column") {
        false => assert_eq!(early.map(|card| plain(&card)), Some(sentence.clone())),
        true => assert_eq!(early, None),
    }
    client.wait_until_published(CUSTOMER_ORDERS, "unknown-column");
    let shown = client.published(CUSTOMER_ORDERS).unwrap();
    assert_eq!(
        shown[0]["message"],
        sentence.as_str(),
        "the card says what the problem says"
    );
    let later = client.hover_in(CUSTOMER_ORDERS, &typed, "orders.amont", 8);
    assert_eq!(later, None, "the editor shows the sentence itself");
    client.shutdown();

    let off = json!({"diagnostics": {"asYouType": false}});
    let mut client = Client::start("unknown-name-on-save", &[], off);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    client.change(CUSTOMER_ORDERS, 2, &typed);
    client.text_analysed(CUSTOMER_ORDERS, 2);
    let found = client.hover_in(CUSTOMER_ORDERS, &typed, "orders.amont", 8);
    assert_eq!(found.map(|card| plain(&card)), Some(sentence));
    assert!(!client.is_published(CUSTOMER_ORDERS, "unknown-column"));
    client.save(CUSTOMER_ORDERS, &typed);
    client.wait_for_the_project();
    client.wait_until_published(CUSTOMER_ORDERS, "unknown-column");
    let found = client.hover_in(CUSTOMER_ORDERS, &typed, "orders.amont", 8);
    assert_eq!(found, None, "saved: the problem is shown");
    client.shutdown();
}

/// The targets of the links of a card.
fn links_of(markdown: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut in_code = false;
    for line in markdown.lines() {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        if in_code {
            continue;
        }
        let mut rest = line;
        while let Some(found) = rest.find("](") {
            let after = &rest[found + 2..];
            let end = after.find(')').unwrap_or(after.len());
            let escaped = rest[..found].ends_with('\\');
            if !escaped {
                targets.push(after[..end].to_string());
            }
            rest = &after[end..];
        }
    }
    targets
}

fn decode_percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let hex = text.get(index + 1..index + 3);
        match (
            bytes[index],
            hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()),
        ) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                index += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).unwrap()
}

/// Every place the golden gives a card for, and more that name files.
fn gather_cards(client: &mut Client) -> Vec<(String, String)> {
    let mut cards = Vec::new();
    for place in golden_places() {
        let found = client.hover(place.file, place.marker, place.shift);
        cards.push((place.sentence.to_string(), found.unwrap()));
    }
    for (file, marker, shift) in [
        (CUSTOMER_ORDERS, "details.customer_name,", 12),
        (CUSTOMER_ORDERS, "sum(amount)", 5),
        (DIM_CUSTOMER, "customers.customer_bk", 12),
        (MARTS_YAML, "- name: customer_orders", 12),
        ("models/sources.yml", "- name: sat_order", 10),
        ("models/sources.yml", "name: amount", 8),
    ] {
        let found = client.hover(file, marker, shift);
        cards.push((format!("{marker} of {file}"), found.unwrap()));
    }
    cards
}

fn every_name_in_a_card_is_a_link_that_resolves() {
    let mut client = Client::start("links-resolve", &[], json!({}));
    let root = client.root.display().to_string();
    for (place, card) in gather_cards(&mut client) {
        for target in links_of(&card) {
            if target.starts_with("https://docs.singlestore.com/")
                || target.starts_with("command:dbtS2.showChunkPlan?")
            {
                continue;
            }
            let uri = target
                .strip_prefix("file://")
                .unwrap_or_else(|| panic!("{place}: {target} is no file"));
            let (path, place_in_file) = uri.split_once("#L").expect("a line");
            let path = decode_percent(path);
            let relative = path
                .strip_prefix(&format!("{root}/"))
                .unwrap_or_else(|| panic!("{place}: {path} is outside the project"));
            let text = std::fs::read_to_string(client.root.join(relative))
                .unwrap_or_else(|_| panic!("{place}: {relative} is no file"));
            let (line, column) = match place_in_file.split_once(',') {
                Some((line, column)) => (line, Some(column)),
                None => (place_in_file, None),
            };
            let line: usize = line.parse().unwrap();
            assert!(
                (1..=text.lines().count().max(1)).contains(&line),
                "{place}: line {line} of {relative}"
            );
            if let Some(column) = column {
                let width = text
                    .lines()
                    .nth(line - 1)
                    .unwrap_or_default()
                    .chars()
                    .count();
                let column: usize = column.parse().unwrap();
                assert!((1..=width + 1).contains(&column), "{place}: {target}");
            }
        }
        for line in card.lines().filter(|line| line.starts_with("- ")) {
            assert!(
                line.starts_with("- [") || line.starts_with("- +"),
                "{place}: {line}"
            );
        }
    }
    client.shutdown();
}

fn no_card_links_to_a_command_but_the_chunk_plan() {
    let mut client = Client::start("links-commands", &[], json!({}));
    let mut seen_chunk_plan = false;
    for (place, card) in gather_cards(&mut client) {
        for target in links_of(&card) {
            if target.contains("command:") {
                assert!(
                    target
                        .starts_with("command:dbtS2.showChunkPlan?%5B%22file%3A%2F%2F"),
                    "{place}: {target}"
                );
                seen_chunk_plan = true;
            }
        }
    }
    assert!(
        seen_chunk_plan,
        "the card of `chunks` offers the chunk plan"
    );
    client.shutdown();
}

const ATTACK: &str = "See [x](command:workbench.action.openSettings) <img src=x onerror=alert(1)> **bold** `code` ![i](https://evil.example/x.png)";

/// What a card says of it: no link, no bold, no code, no tag.
const ESCAPED_ATTACK: &str = "See \\[x\\](command:workbench.action.openSettings) \\<img src=x onerror=alert(1)> \\*\\*bold\\*\\* \\`code\\` !\\[i\\](https://evil.example/x.png)";

fn a_description_from_yaml_cannot_make_a_link_or_a_command() {
    let yaml = std::fs::read_to_string(lint_vault().join(MARTS_YAML)).unwrap();
    let yaml = typed(
        &yaml,
        "  - name: customer_orders\n    config:",
        &format!("  - name: customer_orders\n    description: '{ATTACK}'\n    config:"),
    );
    let yaml = typed(
        &yaml,
        "      shard_key: hub_customer_hkey\n",
        &format!(
            "      shard_key: hub_customer_hkey\n    columns:\n      - name: total_amount\n        description: '{ATTACK}'\n"
        ),
    );
    let mut client =
        Client::start("description-attack", &[(MARTS_YAML, &yaml)], json!({}));
    let cards = [
        client
            .hover(CUSTOMER_ORDERS, "ref('hub_customer')", 7)
            .unwrap(),
        client
            .hover(MARTS_YAML, "- name: customer_orders", 12)
            .unwrap(),
        client.hover(CUSTOMER_ORDERS, "as total_amount", 4).unwrap(),
    ];
    assert!(
        !cards[0].contains("workbench"),
        "the model read by this one has no description"
    );
    for card in &cards[1..] {
        assert!(card.lines().any(|line| line == ESCAPED_ATTACK), "{card}");
        assert!(
            links_of(card)
                .iter()
                .all(|target| !target.contains("command:workbench")),
            "{card}"
        );
    }
    client.shutdown();
}

fn an_environment_variable_never_shows_its_value() {
    let mut client = Client::start("env-secret", &[], json!({}));
    let text = "select {{ env_var('DBT_S2_HOVER_SECRET') }}, {{ env_var('DBT_S2_NOT_SET', 'a default') }}, {{ env_var('S2_PASSWORD') }}\n";
    client.open(SCRATCH, text);
    let found = client
        .hover_in(SCRATCH, text, "DBT_S2_HOVER_SECRET", 2)
        .unwrap();
    assert_eq!(
        found.trim_end(),
        "**DBT_S2_HOVER_SECRET** · environment variable · set"
    );
    assert!(!found.contains(HOVER_SECRET), "{found}");
    let found = client.hover_in(SCRATCH, text, "DBT_S2_NOT_SET", 2).unwrap();
    assert!(found.contains("not set, so 'a default'"), "{found}");
    let offline = &PLACEHOLDERS
        .get()
        .unwrap()
        .iter()
        .find(|p| p.name == "S2_PASSWORD")
        .unwrap()
        .value;
    let found = client.hover_in(SCRATCH, text, "S2_PASSWORD", 2).unwrap();
    assert!(
        found.contains("environment variable · not set"),
        "a placeholder is no value: {found}"
    );
    assert!(!found.contains(offline.as_str()), "{found}");
    client.shutdown();
}

/// Every shape in which a value can reach the compiled SQL: a card holds the Jinja that
/// wrote it, not the value.
fn no_card_shows_the_value_of_an_environment_variable_in_compiled_sql() {
    const MODEL: &str = "models/marts/env_values.sql";
    const KEPT: &str = "models/marts/env_kept.sql";
    const BRANCH: &str = "models/marts/env_branch.sql";
    const DEFINED: &str = "models/marts/env_defined.sql";
    const CALL_BLOCK: &str = "models/marts/env_call_block.sql";
    const CALL_THEN_MACRO: &str = "models/marts/env_call_then_macro.sql";
    const FILTER_BLOCK: &str = "models/marts/env_filter_block.sql";
    const FILTER_THEN_MACRO: &str = "models/marts/env_filter_then_macro.sql";
    let project =
        std::fs::read_to_string(lint_vault().join("dbt_project.yml")).unwrap();
    let with_vars = format!(
        "{project}\nvars:\n  hover_token: \"{{{{ env_var('DBT_S2_HOVER_TOKEN') }}}}\"\n"
    );
    let macros = "{% macro written_with_env() %}'{{ env_var('DBT_S2_HOVER_TOKEN') }}'{% endmacro %}\n{% macro get_env(name) %}{{ env_var(name) }}{% endmacro %}\n{% macro shout(name) %}upper({{ name }}){% endmacro %}\n{% macro wrapper_call() %}wrap({{ caller() }}){% endmacro %}\n{% macro plain_col(name) %}coalesce({{ name }}, 0){% endmacro %}\n";
    let text = "select\n    '{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}' as token,\n    '{{ env_var(\"DBT_S2_HOVER_PLAIN\") }}' as plain,\n    {{ written_with_env() }} as through_a_macro,\n    '{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}_suffix' as joined,\n    '{{ env_var(\"DBT_S2_HOVER_TOKEN\") | upper }}' as shouted,\n    '{{ env_var(\"DBT_S2_HOVER_SHORT\") }}' as short_value,\n    '{{ env_var(\"DBT_S2_HOVER_\" ~ \"TOKEN\") }}' as built_name,\n    '{{ get_env(\"DBT_S2_HOVER_TOKEN\") }}' as wrapped\nfrom {{ ref('hub_customer') }}\n";
    let kept = "{% set kept = env_var(\"DBT_S2_HOVER_TOKEN\") %}\nselect\n    1 as one,\n    '{{ kept }}' as later\nfrom {{ ref('hub_customer') }}\n";
    let branch = "select\n    {% if env_var(\"DBT_S2_HOVER_TOKEN\") == 'x' %}1{% else %}{{ shout('b') }}{% endif %} as picked,\n    2 as two\nfrom {{ ref('hub_customer') }}\n";
    let defined = "select\n    '{{ var(\"hover_token\") }}' as from_var\nfrom {{ ref('hub_customer') }}\n";
    let call_block = "select\n    1 as one,\n    {% call wrapper_call() %}'{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}'{% endcall %} as blocked\nfrom {{ ref('hub_customer') }}\n";
    let call_then_macro = "select\n    1 as one,\n    {% call wrapper_call() %}'{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}'{% endcall %} as blocked,\n    {{ plain_col('one') }} as plain\nfrom {{ ref('hub_customer') }}\n";
    let filter_block = "select\n    1 as one,\n    '{% filter upper %}{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}{% endfilter %}' as shouted_block\nfrom {{ ref('hub_customer') }}\n";
    let filter_then_macro = "select\n    1 as one,\n    '{% filter upper %}{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}{% endfilter %}' as shouted_block,\n    {{ plain_col('one') }} as plain\nfrom {{ ref('hub_customer') }}\n";
    let files = [
        ("dbt_project.yml", with_vars.as_str()),
        (MODEL, text),
        (KEPT, kept),
        (BRANCH, branch),
        (DEFINED, defined),
        (CALL_BLOCK, call_block),
        (CALL_THEN_MACRO, call_then_macro),
        (FILTER_BLOCK, filter_block),
        (FILTER_THEN_MACRO, filter_then_macro),
        ("macros/env_values.sql", macros),
    ];
    let mut client = Client::start("env-values", &files, json!({}));
    for (file, text, cases) in [
        (
            MODEL,
            text,
            vec![
                ("as token", 3, "'{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}'"),
                ("as plain", 3, "'{{ env_var(\"DBT_S2_HOVER_PLAIN\") }}'"),
                ("as through_a_macro", 3, "{{ written_with_env() }}"),
                (
                    "as joined",
                    3,
                    "'{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}_suffix'",
                ),
                (
                    "as shouted",
                    3,
                    "'{{ env_var(\"DBT_S2_HOVER_TOKEN\") | upper }}'",
                ),
                (
                    "as short_value",
                    3,
                    "'{{ env_var(\"DBT_S2_HOVER_SHORT\") }}'",
                ),
                (
                    "as built_name",
                    3,
                    "'{{ env_var(\"DBT_S2_HOVER_\" ~ \"TOKEN\") }}'",
                ),
                ("as wrapped", 3, "'{{ get_env(\"DBT_S2_HOVER_TOKEN\") }}'"),
            ],
        ),
        (KEPT, kept, vec![("as later", 3, "'{{ kept }}'")]),
        (BRANCH, branch, vec![("as picked", 3, "{{ … }}")]),
        (
            DEFINED,
            defined,
            vec![("as from_var", 3, "'{{ var(\"hover_token\") }}'")],
        ),
        (CALL_BLOCK, call_block, vec![("as blocked", 3, "{{ … }}")]),
        (
            CALL_THEN_MACRO,
            call_then_macro,
            vec![
                ("as blocked", 3, "{{ … }}"),
                ("as plain", 3, "{{ plain_col('one') }}"),
            ],
        ),
        (
            FILTER_BLOCK,
            filter_block,
            vec![("as shouted_block", 3, "'{{ … }}'")],
        ),
        (
            FILTER_THEN_MACRO,
            filter_then_macro,
            vec![
                ("as shouted_block", 3, "'{{ … }}'"),
                ("as plain", 3, "{{ plain_col('one') }}"),
            ],
        ),
    ] {
        client.open(file, text);
        client.text_analysed(file, 1);
        for (marker, shift, expected) in cases {
            let found = client
                .hover_in(file, text, marker, shift)
                .unwrap_or_else(|| panic!("a card at {marker}"));
            assert!(found.contains(expected), "{marker}: {found}");
            let lowered = found.to_lowercase();
            for value in [HOVER_TOKEN, PLAIN_VALUE, SHORT_VALUE] {
                assert!(
                    !lowered.contains(&value.to_lowercase()),
                    "{marker}: {found}"
                );
            }
        }
    }
    client.shutdown();
}

/// Every variable `fixtures/env_walk` reads, with a made-up value of its own: a number
/// where the project wants one.
fn walk_tokens() -> Vec<(String, String)> {
    fn collect(folder: &Path, names: &mut std::collections::BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, names);
            } else if let Ok(text) = std::fs::read_to_string(&path) {
                for (at, _) in text.match_indices("S2W_") {
                    let name: String = text[at..]
                        .chars()
                        .take_while(|c| {
                            c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_'
                        })
                        .collect();
                    names.insert(name);
                }
            }
        }
    }
    let mut names = std::collections::BTreeSet::new();
    collect(&fixtures().join("env_walk"), &mut names);
    names
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let numeric = ["_TYPE", "_CAST", "_LIMIT"]
                .iter()
                .any(|ending| name.ends_with(ending));
            let value = match numeric {
                true => (51_000 + index).to_string(),
                false => decorate_token(&name, index),
            };
            (name, value)
        })
        .collect()
}

/// A token that a card may escape or reformat: a leading and a trailing `_`, `*`, `[`, `<`,
/// and, where the variable lands in YAML only, a backtick and a backslash. Every fifth
/// stays plain.
fn decorate_token(name: &str, index: usize) -> String {
    let token = format!("zw{index:02}-{}", name.to_lowercase());
    // Broken SQL quotes the last word it reads: the one with the name in it.
    if name.starts_with("S2W_BROKEN_") {
        return token;
    }
    let yaml_only = [
        "S2W_SRC_",
        "S2W_PROP_",
        "S2W_SEED_",
        "S2W_SNAP_",
        "S2W_PROJ_",
        "S2W_PKG_",
        "S2W_EXPO_",
    ]
    .iter()
    .any(|start| name.starts_with(start))
        && name != "S2W_SNAP_CFG";
    let mut forms = vec!["{}", "_{}_", "*{}*", "[{}]", "<{}>"];
    if yaml_only {
        forms.extend(["`{}`", "\\{}\\"]);
    }
    forms[index % forms.len()].replace("{}", &token)
}

/// Markdown with its escapes undone: a backslash before punctuation, and the entities.
fn unescape_markdown(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match (character, characters.peek()) {
            ('\\', Some(next)) if next.is_ascii_punctuation() => {
                plain.push(*next);
                characters.next();
            }
            _ => plain.push(character),
        }
    }
    plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// `text` without the separators between two digits: "51,034" is "51034".
fn join_digits(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut joined = String::with_capacity(text.len());
    for (at, character) in characters.iter().enumerate() {
        let separator = matches!(
            character,
            ',' | '.' | '_' | ' ' | '\'' | '\u{a0}' | '\u{202f}'
        );
        let between_digits = at > 0
            && characters[at - 1].is_ascii_digit()
            && characters.get(at + 1).is_some_and(char::is_ascii_digit);
        if !(separator && between_digits) {
            joined.push(*character);
        }
    }
    joined
}

/// Every string and number in `value`.
fn collect_scalars(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Number(number) => found.push(number.to_string()),
        Value::Array(items) => {
            items.iter().for_each(|item| collect_scalars(item, found))
        }
        Value::Object(entries) => entries
            .values()
            .for_each(|entry| collect_scalars(entry, found)),
        _ => {}
    }
}

/// What a reader of an answer or a notification can see of it: every string and number.
fn answer_text(value: &Value) -> String {
    let mut found = Vec::new();
    collect_scalars(value, &mut found);
    found.join("\n")
}

/// What a reader of a problem can see of it: its message, source and code, the messages of
/// its related information, and every string and number of its data.
fn problem_text(problem: &serde_json::Value) -> String {
    let mut found = Vec::new();
    for field in ["message", "source", "code", "data"] {
        collect_scalars(&problem[field], &mut found);
    }
    for related in problem["relatedInformation"]
        .as_array()
        .into_iter()
        .flatten()
    {
        collect_scalars(&related["message"], &mut found);
    }
    found.join("\n")
}

fn the_walk_reads_every_field_of_a_problem() {
    let problem = json!({
        "message": "zm-message",
        "source": "zs-source",
        "code": "zc-code",
        "relatedInformation": [
            {"location": {"uri": "file:///a.sql"}, "message": "zr-related"},
        ],
        "data": {"nested": ["zd-data", 7]},
    });
    let text = problem_text(&problem);
    for token in [
        "zm-message",
        "zs-source",
        "zc-code",
        "zr-related",
        "zd-data",
    ] {
        assert!(text.contains(token), "{token} is not read: {text}");
    }
    assert!(problem_text(&json!({"code": 4711})).contains("4711"));
}

/// The files of the project at `root` that the walk opens: `.sql`, `.yml` and the `.md` of
/// docs blocks, without what dbt writes.
fn gather_walk_files(root: &Path) -> Vec<String> {
    fn gather(folder: &Path, root: &Path, files: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !["target", "logs", "dbt_internal_packages"].contains(&name.as_str())
                {
                    gather(&path, root, files);
                }
            } else if [".sql", ".yml", ".md"]
                .iter()
                .any(|end| name.ends_with(end))
            {
                files.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut files = Vec::new();
    gather(root, root, &mut files);
    files.sort();
    files
}

/// The tokens of a walk, the places where one showed, and how many answers of each kind
/// said something.
struct TokenWatch<'a> {
    tokens: &'a [(String, String)],
    leaks: Vec<String>,
    answered: std::collections::BTreeMap<String, usize>,
}

impl TokenWatch<'_> {
    /// Notes `place` when `text` holds a token: as plain text or with its numbers joined,
    /// as a card escapes, re-quotes or prints it with separators, or with only its first
    /// eight characters left.
    fn look_in(&mut self, place: &str, text: &str) {
        let exact = unescape_markdown(text);
        let plain = exact.to_lowercase();
        let joined = join_digits(&plain);
        let found: Vec<&String> = self
            .tokens
            .iter()
            .filter(|(_, value)| {
                // A value of letters has words in lower case: the name of its variable,
                // shown in capitals, is no value. The reader of a problem can be left
                // with one word of it.
                let words: Vec<&str> = value
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|word| word.len() >= 4)
                    .collect();
                let value = value.to_lowercase();
                let start = value.find("zw").unwrap_or(0);
                let beginning: String = value[start..].chars().take(8).collect();
                plain.contains(&value)
                    || joined.contains(&value)
                    || (value.starts_with(|c: char| !c.is_ascii_digit())
                        && (plain.contains(&beginning)
                            || words.iter().any(|word| exact.contains(word))))
            })
            .map(|(name, _)| name)
            .collect();
        if found.is_empty() {
            return;
        }
        let shown: String = text.replace('\n', " | ").chars().take(600).collect();
        let line = format!("{place} holds {found:?}: {shown}");
        if !self.leaks.contains(&line) {
            self.leaks.push(line);
        }
    }

    /// Asks, and looks in the answer or in what a refusal says.
    fn ask(
        &mut self,
        client: &mut Client,
        place: &str,
        method: &str,
        params: Value,
    ) -> Value {
        let (answer, refused) = match client.try_request(method, params) {
            Ok(answer) => (answer, false),
            Err(error) => (json!([error.message, error.data]), true),
        };
        let said = !refused
            && match &answer {
                Value::Null => false,
                Value::Array(items) => !items.is_empty(),
                Value::Object(entries) => !entries.is_empty(),
                _ => true,
            };
        *self.answered.entry(method.to_string()).or_default() += usize::from(said);
        self.look_in(&format!("{place} {method}"), &answer_text(&answer));
        answer
    }

    /// Everything the server has sent unasked: problems, log lines, statuses.
    fn look_in_notifications(&mut self, client: &Client) {
        for note in &client.notifications {
            if note.method != "textDocument/publishDiagnostics" {
                self.look_in(&note.method, &answer_text(&note.params));
                continue;
            }
            let file = note.params["uri"].as_str().unwrap_or_default();
            for problem in note.params["diagnostics"].as_array().into_iter().flatten() {
                self.look_in(&format!("{file}: a problem"), &problem_text(problem));
            }
        }
    }
}

/// The items of an answer to a completion request.
fn completion_items(answer: &Value) -> Vec<Value> {
    match answer {
        Value::Array(items) => items.clone(),
        _ => answer["items"].as_array().cloned().unwrap_or_default(),
    }
}

/// What the lineage panel can ask about: the nodes the graphs named, and their columns.
type Nodes =
    std::collections::BTreeMap<String, (String, std::collections::BTreeSet<String>)>;

fn gather_nodes(graph: &Value, nodes: &mut Nodes) {
    for node in graph["nodes"].as_array().into_iter().flatten() {
        let (Some(id), Some(display)) = (node["id"].as_str(), node["display"].as_str())
        else {
            continue;
        };
        let entry = nodes
            .entry(id.to_string())
            .or_insert_with(|| (display.to_string(), Default::default()));
        for column in node["columns"].as_array().into_iter().flatten() {
            entry.1.extend(column["name"].as_str().map(str::to_string));
        }
    }
}

/// What a walk found.
struct Walked {
    /// The places that show a token.
    leaks: Vec<String>,
    /// For each kind of request, how many answers said something.
    answered: std::collections::BTreeMap<String, usize>,
}

/// Where in `files`, opened one after another in the client's session, something the server
/// shows holds one of `tokens`. At the start of every token of every file it asks for the
/// card, completion (with a resolve of each item that has one), signature help and the
/// column; for every file the symbols, lenses, hints, links, code actions, graph and chunk
/// plan; for every node and column of the graphs the lineage panel's requests; and it reads
/// everything the server sends unasked, also what arrives after the server says it is done.
/// Not asked: the compiled SQL, which shows what dbt compiled.
fn walk_for_tokens(
    client: &mut Client,
    files: &[String],
    tokens: &[(String, String)],
) -> Walked {
    let mut watch = TokenWatch {
        tokens,
        leaks: Vec::new(),
        answered: Default::default(),
    };
    let mut resolved = std::collections::BTreeSet::new();
    let mut called = std::collections::BTreeSet::new();
    let mut nodes = Nodes::new();
    for file in files {
        let text = client.text(file);
        client.open(file, &text);
        if file.ends_with(".sql") {
            client.text_analysed(file, 1);
        }
        let uri = client.uri(file);
        let document = json!({"uri": uri});
        let mut previous_word = false;
        let mut previous_space = true;
        let mut asked = 0;
        for (offset, character) in text.char_indices() {
            let is_word = character.is_alphanumeric() || character == '_';
            let starts = !character.is_whitespace()
                && (previous_space || is_word != previous_word);
            previous_word = is_word;
            previous_space = character.is_whitespace();
            if !starts {
                continue;
            }
            let (line, column) = position_of(&text, offset);
            asked += 1;
            let place = format!("{file}:{}:{}", line + 1, column + 1);
            let position = json!({"line": line, "character": column});
            let at = json!({"textDocument": document, "position": position});
            if let Some(card) = client.hover_at(file, line, column) {
                watch.look_in(&format!("{place} hover"), &card);
            }
            let completion = watch.ask(
                client,
                &place,
                "textDocument/completion",
                json!({"textDocument": document, "position": position,
                       "context": {"triggerKind": 1}}),
            );
            for item in completion_items(&completion) {
                if !item["data"].is_null() && resolved.insert(item["data"].to_string())
                {
                    watch.ask(client, &place, "completionItem/resolve", item);
                }
            }
            watch.ask(client, &place, "textDocument/signatureHelp", at.clone());
            let prepared = watch.ask(
                client,
                &place,
                "textDocument/prepareCallHierarchy",
                at.clone(),
            );
            for item in prepared.as_array().into_iter().flatten() {
                if called.insert(item.to_string()) {
                    for method in
                        ["callHierarchy/incomingCalls", "callHierarchy/outgoingCalls"]
                    {
                        watch.ask(client, &place, method, json!({"item": item}));
                    }
                }
            }
            if file.ends_with(".sql") {
                watch.ask(client, &place, "dbtS2/columnAt", at);
            }
        }
        assert!(asked > 0, "{file}");
        let lines = text.lines().count() as u32 + 1;
        let whole = json!({"start": {"line": 0, "character": 0},
                           "end": {"line": lines, "character": 0}});
        let problems = client.published(file).unwrap_or_default();
        for (method, params) in [
            (
                "textDocument/documentSymbol",
                json!({"textDocument": document}),
            ),
            ("textDocument/codeLens", json!({"textDocument": document})),
            (
                "textDocument/inlayHint",
                json!({"textDocument": document, "range": whole}),
            ),
            (
                "textDocument/documentLink",
                json!({"textDocument": document}),
            ),
            (
                "textDocument/codeAction",
                json!({"textDocument": document, "range": whole,
                       "context": {"diagnostics": problems}}),
            ),
            (
                "dbtS2/neighbourhood",
                json!({"textDocument": document, "upstream": 3, "downstream": 3}),
            ),
            ("dbtS2/chunkPlan", json!({"uri": uri})),
            (
                "dbtS2/dbtCommand",
                json!({"command": "buildWithBoth", "uri": uri}),
            ),
        ] {
            let answer = watch.ask(client, file, method, params);
            if method == "dbtS2/neighbourhood" {
                gather_nodes(&answer, &mut nodes);
            }
        }
    }
    for (method, params) in [
        ("workspace/symbol", json!({"query": ""})),
        ("dbtS2/coverage", Value::Null),
        ("dbtS2/runs", Value::Null),
        ("dbtS2/statementLog", Value::Null),
        ("dbtS2/dbtCommand", json!({"command": "buildProject"})),
    ] {
        watch.ask(client, "the project", method, params);
    }
    for (id, (display, columns)) in &nodes {
        watch.ask(
            client,
            id,
            "dbtS2/neighbourhood",
            json!({"node": id, "upstream": 2, "downstream": 2}),
        );
        for column in columns {
            let place = format!("{id}.{column}");
            let reference = json!({"node": id, "display": display, "column": column});
            watch.ask(
                client,
                &place,
                "dbtS2/neighbourhood",
                json!({"node": id, "column": column, "upstream": 2, "downstream": 2}),
            );
            watch.ask(
                client,
                &place,
                "dbtS2/impactReport",
                json!({"column": reference}),
            );
            for direction in ["upstream", "downstream"] {
                watch.ask(
                    client,
                    &place,
                    "dbtS2/traceLevel",
                    json!({"column": reference, "direction": direction}),
                );
            }
        }
    }
    watch.look_in_notifications(client);
    // A problem can arrive after the file's hovers: read everything once more when the
    // server says it is done.
    let analysed: Vec<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|file| file.ends_with(".sql"))
        .collect();
    client.wait_until_done(&analysed);
    let before = watch.leaks.len();
    watch.look_in_notifications(client);
    for line in &mut watch.leaks[before..] {
        *line = format!("late {line}");
    }
    Walked {
        leaks: watch.leaks,
        answered: watch.answered,
    }
}

/// The requests the walk sends; the walk of the real project gets an answer that says
/// something to each of them.
const WALKED_REQUESTS: [&str; 21] = [
    "textDocument/completion",
    "completionItem/resolve",
    "textDocument/signatureHelp",
    "textDocument/prepareCallHierarchy",
    "callHierarchy/incomingCalls",
    "callHierarchy/outgoingCalls",
    "dbtS2/dbtCommand",
    "dbtS2/columnAt",
    "textDocument/documentSymbol",
    "textDocument/codeLens",
    "textDocument/inlayHint",
    "textDocument/documentLink",
    "textDocument/codeAction",
    "dbtS2/neighbourhood",
    "dbtS2/chunkPlan",
    "workspace/symbol",
    "dbtS2/coverage",
    "dbtS2/runs",
    "dbtS2/statementLog",
    "dbtS2/impactReport",
    "dbtS2/traceLevel",
];

/// The card at the start of every token of every file of `fixtures/env_walk`, and the
/// problems of every file, in a project where each place that reads the environment has
/// a token of its own: none may hold one. Names (relations, schemas, `target`) and bare
/// SQL made from a value are not in the project.
fn no_card_or_problem_of_a_project_that_reads_the_environment_everywhere_shows_a_token()
{
    let tokens = walk_tokens();
    let mut client = Client::start_fixture("env_walk", "env-walk", &[], json!({}));
    let files = gather_walk_files(&client.root.clone());
    assert!(files.len() > 15, "{files:?}");
    let walked = walk_for_tokens(&mut client, &files, &tokens);
    client.shutdown();
    let silent: Vec<&str> = WALKED_REQUESTS
        .iter()
        .copied()
        .filter(|method| walked.answered.get(*method).copied().unwrap_or(0) == 0)
        .collect();
    assert!(silent.is_empty(), "no answer said anything to {silent:?}");
    let leaks = walked.leaks;
    assert!(
        leaks.is_empty(),
        "{} places show a token:\n{}",
        leaks.len(),
        leaks.join("\n")
    );
}

/// A client connected to a stand-in server that answers every request with `answer` and, when
/// `late` gives a token and a delay, publishes one problem holding the token that long after
/// the first file was opened. Its `dbtS2/reindex` ends with status `ready` once that problem
/// is out, as a read of the real server ends after the problems it publishes.
fn connect_to_a_stand_in_server(
    root: &Path,
    answer: Value,
    late: Option<(&str, Duration)>,
) -> Client {
    use std::sync::{Arc, Mutex};
    let (ours, theirs) = UnixStream::pair().unwrap();
    ours.set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    let late = late.map(|(token, delay)| (token.to_string(), delay));
    let server = std::thread::spawn(move || {
        fn send(writer: &Mutex<UnixStream>, message: Message) {
            message.write(&mut *writer.lock().unwrap()).unwrap();
        }
        fn tell(writer: &Mutex<UnixStream>, method: &str, params: Value) {
            send(writer, Notification::new(method.to_string(), params).into());
        }
        let mut reader = BufReader::new(theirs.try_clone().unwrap());
        let writer = Arc::new(Mutex::new(theirs));
        let mut opened: Vec<(String, i64)> = Vec::new();
        let mut waiting: Option<JoinHandle<()>> = None;
        while let Ok(Some(message)) = Message::read(&mut reader) {
            match message {
                Message::Notification(note) if note.method == "exit" => break,
                Message::Notification(note)
                    if note.method == "textDocument/didOpen" =>
                {
                    let document = &note.params["textDocument"];
                    let uri = document["uri"].as_str().unwrap().to_string();
                    let version = document["version"].as_i64().unwrap();
                    tell(
                        &writer,
                        "dbtS2/textAnalysed",
                        json!({"uri": uri, "version": version, "outcome": "current"}),
                    );
                    if let Some(text) = answer["text"].as_str() {
                        tell(
                            &writer,
                            "window/logMessage",
                            json!({"type": 4, "message": format!("log {text}")}),
                        );
                    }
                    if let (Some((token, delay)), None) = (&late, &waiting) {
                        let (writer, uri, token, delay) =
                            (writer.clone(), uri.clone(), token.clone(), *delay);
                        waiting = Some(std::thread::spawn(move || {
                            std::thread::sleep(delay);
                            tell(
                                &writer,
                                "textDocument/publishDiagnostics",
                                json!({"uri": uri, "diagnostics": [
                                    {"message": format!("late {token}")},
                                ]}),
                            );
                        }));
                    }
                    opened.push((uri, version));
                }
                Message::Request(request) => {
                    let ends =
                        matches!(request.method.as_str(), "shutdown" | "dbtS2/reindex");
                    let result = match ends {
                        true => Value::Null,
                        false => answer["for"]
                            .get(&request.method)
                            .unwrap_or(&answer)
                            .clone(),
                    };
                    send(&writer, Response::new_ok(request.id.clone(), result).into());
                    if request.method == "dbtS2/reindex" {
                        tell(&writer, "dbtS2/status", json!({"phase": "indexing"}));
                        if let Some(waiting) = waiting.take() {
                            waiting.join().unwrap();
                        }
                        tell(&writer, "dbtS2/status", json!({"phase": "ready"}));
                        for (uri, version) in &opened {
                            tell(
                                &writer,
                                "dbtS2/textAnalysed",
                                json!({"uri": uri, "version": version,
                                       "outcome": "current"}),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(waiting) = waiting.take() {
            waiting.join().unwrap();
        }
    });
    Client {
        root: root.canonicalize().unwrap(),
        reader: BufReader::new(ours.try_clone().unwrap()),
        writer: ours,
        next_id: 0,
        notifications: Vec::new(),
        responses: Vec::new(),
        server: Some(server),
    }
}

/// A project of one model for the stand-in server.
fn make_a_one_model_project(name: &str) -> PathBuf {
    let root = scratch_root().join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(root.join("models/only.sql"), "select 1 as a\n").unwrap();
    root
}

/// The server's problems for a file can come long after its hovers: the walk reads them
/// when the server says it is done, not after a quiet time that a slow read outlasts.
fn a_problem_that_arrives_late_is_found_by_the_walk() {
    let root = make_a_one_model_project("late-problem");
    let token = "zw99-s2w_late";
    let tokens = vec![("S2W_LATE".to_string(), token.to_string())];
    let mut client = connect_to_a_stand_in_server(
        &root,
        Value::Null,
        Some((token, Duration::from_secs(4))),
    );
    let walked =
        walk_for_tokens(&mut client, &["models/only.sql".to_string()], &tokens);
    client.shutdown();
    let leaks = walked.leaks;
    assert_eq!(leaks.len(), 1, "{leaks:?}");
    assert!(leaks[0].contains("a problem holds"), "{leaks:?}");
}

/// Every request the walk sends has its answer read, and so has what the server sends
/// unasked: a stand-in server that puts a token in each of them is found by each.
fn the_walk_reads_the_answer_to_every_request_it_sends() {
    let root = make_a_one_model_project("every-answer");
    let token = "zw98-s2w_answer";
    let tokens = vec![("S2W_ANSWER".to_string(), token.to_string())];
    let answer = json!({
        "text": token,
        "contents": {"kind": "markdown", "value": token},
        "items": [{"label": "item", "data": {"item": 1}}],
        "nodes": [{"id": "model.shop.only", "display": "only",
                   "columns": [{"name": "a"}]}],
        "for": {"textDocument/prepareCallHierarchy": [{"name": token}]},
    });
    let mut client = connect_to_a_stand_in_server(&root, answer, None);
    let walked =
        walk_for_tokens(&mut client, &["models/only.sql".to_string()], &tokens);
    client.shutdown();
    let mut kinds: Vec<&str> = WALKED_REQUESTS.to_vec();
    kinds.extend(["hover", "window/logMessage"]);
    let unread: Vec<&str> = kinds
        .into_iter()
        .filter(|kind| !walked.leaks.iter().any(|leak| leak.contains(kind)))
        .collect();
    assert!(
        unread.is_empty(),
        "no leak names {unread:?}: {:?}",
        walked.leaks
    );
}

/// What a card of the project must not hold: a value any of these variables has.
fn assert_no_value(card: &str, what: &str) {
    let lowered = card.to_lowercase();
    for value in [
        HOVER_TOKEN,
        PLAIN_VALUE,
        SHORT_VALUE,
        LENGTH_VALUE,
        UNKNOWN_KIND,
    ] {
        assert!(!lowered.contains(&value.to_lowercase()), "{what}: {card}");
    }
}

const READS_EVERYTHING: &str = "select {{ ref('hub_customer') }}.hub_customer_hkey as a from {{ ref('hub_customer') }}\n";

/// The project of the lint vault with `dbt_project.yml` also setting what a folder holds.
fn project_with_folder(settings: &str) -> String {
    let project =
        std::fs::read_to_string(lint_vault().join("dbt_project.yml")).unwrap();
    let with_folder = project.replace(
        "    +materialized: view",
        &format!("    +materialized: view\n    env_proj:\n{settings}"),
    );
    assert_ne!(with_folder, project);
    with_folder
}

/// A description in YAML that reads the environment: in the column's card and in the card
/// of the column that copies it, as the YAML writes it.
fn a_description_in_yaml_that_reads_the_environment_is_shown_as_written() {
    const DESCRIBED: &str = "models/marts/env_described.sql";
    const COPY: &str = "models/marts/env_copy.sql";
    let described = "select hub_customer_hkey as tok\nfrom {{ ref('hub_customer') }}\n";
    let described_yaml = "version: 2\n\nmodels:\n  - name: env_described\n    description: \"{{ env_var('DBT_S2_HOVER_TOKEN') }} as a model\"\n    columns:\n      - name: tok\n        description: \"reads {{ env_var('DBT_S2_HOVER_TOKEN') }} here\"\n";
    let copy = "select tok as copied\nfrom {{ ref('env_described') }}\n";
    let files = [
        (DESCRIBED, described),
        ("models/marts/_env_described.yml", described_yaml),
        (COPY, copy),
    ];
    let mut client = Client::start("env-description", &files, json!({}));
    client.open(DESCRIBED, described);
    client.text_analysed(DESCRIBED, 1);
    let card = client.hover_in(DESCRIBED, described, "as tok", 3).unwrap();
    assert!(
        card.contains("reads {{ env_var('DBT_S2_HOVER_TOKEN') }} here"),
        "{card}"
    );
    assert_no_value(&card, "the column");
    client.open(COPY, copy);
    client.text_analysed(COPY, 1);
    let card = client.hover_in(COPY, copy, "as copied", 3).unwrap();
    assert!(
        card.contains("reads {{ env_var('DBT_S2_HOVER_TOKEN') }} here"),
        "{card}"
    );
    assert_no_value(&card, "the copy");
    let card = client
        .hover_in(COPY, copy, "ref('env_described')", 7)
        .unwrap();
    assert!(
        card.contains("{{ env_var('DBT_S2_HOVER_TOKEN') }} as a model"),
        "{card}"
    );
    assert_no_value(&card, "the model");
    client.shutdown();
}

/// Road 1: the settings of a `config()` call whose argument reads the environment.
fn a_setting_in_a_config_call_that_reads_the_environment_is_shown_as_written() {
    const CONFIGURED: &str = "models/marts/env_configured.sql";
    const READER: &str = "models/marts/env_reader.sql";
    let configured = "{{ config(tags=[env_var(\"DBT_S2_HOVER_TOKEN\")], shard_key=[env_var(\"DBT_S2_HOVER_PLAIN\")]) }}\nselect hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let mut client = Client::start(
        "env-config-call",
        &[(CONFIGURED, configured), (READER, READS_EVERYTHING)],
        json!({}),
    );
    client.open(CONFIGURED, configured);
    client.text_analysed(CONFIGURED, 1);
    for (marker, written) in [
        ("tags=", "\\[env_var(\"DBT_S2_HOVER_TOKEN\")\\]"),
        ("shard_key=", "\\[env_var(\"DBT_S2_HOVER_PLAIN\")\\]"),
    ] {
        let card = client.hover_in(CONFIGURED, configured, marker, 2).unwrap();
        assert!(
            card.contains(&format!("Here, as written: {written}")),
            "{card}"
        );
        assert_no_value(&card, marker);
    }
    let reading = READS_EVERYTHING.replace("hub_customer", "env_configured");
    client.open(READER, &reading);
    client.text_analysed(READER, 1);
    let card = client
        .hover_in(READER, &reading, "ref('env_configured')", 7)
        .unwrap();
    assert!(
        card.contains("Shard key \\[env_var(\"DBT_S2_HOVER_PLAIN\")\\]"),
        "{card}"
    );
    assert_no_value(&card, "the table");
    client.shutdown();
}

/// Road 2: `dbt_project.yml` sets a folder from the environment.
fn a_setting_in_dbt_project_yml_that_reads_the_environment_is_shown_as_written() {
    const IN_PROJECT: &str = "models/env_proj/in_project.sql";
    const IN_PROJECT_YAML: &str = "models/env_proj/_in_project.yml";
    const READER: &str = "models/marts/env_reader.sql";
    let project = project_with_folder(
        "      +tags: [\"{{ env_var('DBT_S2_HOVER_TOKEN') }}\"]\n      +sort_key: [\"{{ env_var('DBT_S2_HOVER_PLAIN') }}\"]",
    );
    let in_project = "select hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let in_project_yaml = "version: 2\n\nmodels:\n  - name: in_project\n    config:\n      tags: [plain_tag]\n";
    let reading = READS_EVERYTHING.replace("hub_customer", "in_project");
    let files = [
        ("dbt_project.yml", project.as_str()),
        (IN_PROJECT, in_project),
        (IN_PROJECT_YAML, in_project_yaml),
        (READER, reading.as_str()),
    ];
    let mut client = Client::start("env-project-yml", &files, json!({}));
    client.open(IN_PROJECT_YAML, in_project_yaml);
    let card = client
        .hover_in(IN_PROJECT_YAML, in_project_yaml, "tags:", 1)
        .unwrap();
    assert!(card.contains("Here, as written: "), "{card}");
    assert!(
        card.contains("{{ env_var('DBT_S2_HOVER_TOKEN') }}"),
        "{card}"
    );
    assert_no_value(&card, "tags");
    client.open(READER, &reading);
    client.text_analysed(READER, 1);
    let card = client
        .hover_in(READER, &reading, "ref('in_project')", 7)
        .unwrap();
    assert!(
        card.contains("Sort key {{ env_var('DBT_S2_HOVER_PLAIN') }}"),
        "{card}"
    );
    assert_no_value(&card, "the table");
    client.shutdown();
}

/// Road 3: the model's entry in a properties file.
fn a_setting_in_a_properties_file_that_reads_the_environment_is_shown_as_written() {
    const PROPERTIES: &str = "models/marts/env_properties.sql";
    const PROPERTIES_YAML: &str = "models/marts/_env_properties.yml";
    const READER: &str = "models/marts/env_reader.sql";
    let properties = "select hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let properties_yaml = "version: 2\n\nmodels:\n  - name: env_properties\n    config:\n      tags: [\"{{ env_var('DBT_S2_HOVER_TOKEN') }}\"]\n      primary_key: [\"{{ env_var('DBT_S2_HOVER_PLAIN') }}\"]\n";
    let reading = READS_EVERYTHING.replace("hub_customer", "env_properties");
    let files = [
        (PROPERTIES, properties),
        (PROPERTIES_YAML, properties_yaml),
        (READER, reading.as_str()),
    ];
    let mut client = Client::start("env-properties", &files, json!({}));
    client.open(PROPERTIES_YAML, properties_yaml);
    let card = client
        .hover_in(PROPERTIES_YAML, properties_yaml, "tags:", 1)
        .unwrap();
    assert!(
        card.contains("Here, as written: {{ env_var('DBT_S2_HOVER_TOKEN') }}"),
        "{card}"
    );
    assert_no_value(&card, "tags");
    client.open(READER, &reading);
    client.text_analysed(READER, 1);
    let card = client
        .hover_in(READER, &reading, "ref('env_properties')", 7)
        .unwrap();
    assert!(
        card.contains("Primary key {{ env_var('DBT_S2_HOVER_PLAIN') }}"),
        "{card}"
    );
    assert_no_value(&card, "the table");
    client.shutdown();
}

/// The text of the argument does not name the environment: a variable, a macro, a dict
/// and a `config()` inside a macro.
fn a_setting_set_through_a_variable_a_macro_a_dict_or_a_macro_config_is_not_shown() {
    const READER: &str = "models/marts/env_reader.sql";
    let macros = "{% macro tag_from_env() %}{{ env_var('DBT_S2_HOVER_TOKEN') }}{% endmacro %}\n{% macro cfg_macro() %}{{ config(materialized='table', shard_key=[env_var('DBT_S2_HOVER_PLAIN')]) }}{% endmacro %}\n";
    let from = "select hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let set_var = format!(
        "{{% set t = env_var('DBT_S2_HOVER_TOKEN') %}}\n{{{{ config(materialized='table', tags=[t], shard_key=[t], primary_key=[t], unique_key=t) }}}}\n{from}"
    );
    let macro_arg = format!(
        "{{{{ config(materialized='table', tags=[tag_from_env()], shard_key=[tag_from_env()]) }}}}\n{from}"
    );
    let dict = format!(
        "{{% set d = {{'shard_key': [env_var('DBT_S2_HOVER_TOKEN')]}} %}}\n{{{{ config(materialized='table', **d) }}}}\n{from}"
    );
    let in_macro = format!("{{{{ cfg_macro() }}}}\n{from}");
    let reading = "select 1 as a\nfrom {{ ref('env_set_var') }}\ncross join {{ ref('env_macro_arg') }}\ncross join {{ ref('env_dict') }}\ncross join {{ ref('env_in_macro') }}\n";
    let files = [
        ("macros/env_config.sql", macros),
        ("models/marts/env_set_var.sql", set_var.as_str()),
        ("models/marts/env_macro_arg.sql", macro_arg.as_str()),
        ("models/marts/env_dict.sql", dict.as_str()),
        ("models/marts/env_in_macro.sql", in_macro.as_str()),
        (READER, reading),
    ];
    let mut client = Client::start("env-config-indirect", &files, json!({}));
    client.open(READER, reading);
    client.text_analysed(READER, 1);
    for (model, shard, others) in [
        ("env_set_var", "Shard key [t]", Some("primary key [t]")),
        ("env_macro_arg", "Shard key [tag_from_env()]", None),
        ("env_dict", NOT_SHOWN, None),
        ("env_in_macro", NOT_SHOWN, None),
    ] {
        let marker = format!("ref('{model}')");
        let card = client.hover_in(READER, reading, &marker, 7).unwrap();
        assert!(
            card.contains(&shard.replace('[', "\\[").replace(']', "\\]")),
            "{model}: {card}"
        );
        if let Some(others) = others {
            assert!(
                card.contains(&others.replace('[', "\\[").replace(']', "\\]")),
                "{model}: {card}"
            );
        }
        assert_no_value(&card, model);
    }
    const SET_VAR: &str = "models/marts/env_set_var.sql";
    client.open(SET_VAR, &set_var);
    client.text_analysed(SET_VAR, 1);
    let card = client
        .hover_in(SET_VAR, &set_var, "unique_key=", 2)
        .unwrap();
    assert!(card.contains("Here, as written: t"), "{card}");
    assert_no_value(&card, "unique_key");
    const IN_MACRO: &str = "models/marts/env_in_macro.sql";
    client.open(IN_MACRO, &in_macro);
    client.text_analysed(IN_MACRO, 1);
    let card = client
        .hover_in(IN_MACRO, &in_macro, "cfg_macro", 2)
        .unwrap();
    assert_no_value(&card, "the macro that sets");
    client.shutdown();
}

/// A lint finding that names the shard key of a model whose shard key a dict from the
/// environment set.
fn no_problem_quotes_a_setting_that_something_reading_the_environment_set() {
    const MODEL: &str = "models/marts/env_problem.sql";
    const YAML: &str = "models/marts/_env_problem.yml";
    let model = "{% set d = {'shard_key': [env_var('DBT_S2_HOVER_TOKEN')]} %}\n{{ config(materialized='table', **d) }}\nselect hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let yaml = "version: 2\n\nmodels:\n  - name: env_problem\n    config:\n      primary_key: [hub_customer_hkey]\n";
    let mut client =
        Client::start("env-problem", &[(MODEL, model), (YAML, yaml)], json!({}));
    client.open(MODEL, model);
    client.text_analysed(MODEL, 1);
    client.open(YAML, yaml);
    for file in [MODEL, YAML] {
        for problem in client.published(file).unwrap_or_default() {
            let message = problem["message"].as_str().unwrap_or_default();
            assert_no_value(message, file);
        }
    }
    client.shutdown();
}

/// A variable set to the default of a key, and one set to another value: the two cards
/// read the same, so neither tells the reader the value.
fn a_setting_set_to_its_default_from_the_environment_reads_like_one_set_to_another_value()
 {
    let default = "{{ config(materialized='table', storage_type=env_var('DBT_S2_HOVER_STORAGE_DEFAULT')) }}\nselect hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let other = default.replace("STORAGE_DEFAULT", "STORAGE_OTHER");
    let files = [
        ("models/marts/env_storage_default.sql", default),
        ("models/marts/env_storage_other.sql", other.as_str()),
    ];
    let mut client = Client::start("env-storage", &files, json!({}));
    let mut cards = Vec::new();
    for (file, text) in files {
        client.open(file, text);
        client.text_analysed(file, 1);
        let card = client.hover_in(file, text, "storage_type=", 2).unwrap();
        assert!(card.contains("Here, as written: "), "{card}");
        cards.push(card.replace("STORAGE_OTHER", "STORAGE_DEFAULT"));
    }
    assert_eq!(cards[0], cards[1]);
    client.shutdown();
}

/// An ephemeral model whose materialization a variable gives, in a file that reads the
/// environment; a known kind that the environment gives; one no list knows.
fn what_a_model_is_built_as_is_kept_when_the_environment_set_it() {
    const CHILD: &str = "models/marts/env_mat_child.sql";
    let ephemeral = "{% set mat = 'ephemeral' %}\n{{ config(materialized=mat) }}\nselect hub_customer_hkey, '{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}' as tok from {{ ref('hub_customer') }}\n";
    let child = "select tok as copied\nfrom {{ ref('env_mat_ephemeral') }}\n";
    let known = "{{ config(materialized=env_var('DBT_S2_HOVER_MATERIALIZED'), chunks=4, full_refresh_strategy='swap') }}\nselect hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let literal = known.replace("env_var('DBT_S2_HOVER_MATERIALIZED')", "'table'");
    let unknown = "{{ config(materialized=env_var('DBT_S2_HOVER_MATERIALIZED_UNKNOWN')) }}\nselect hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let reading = "select 1 as a\nfrom {{ ref('env_mat_known') }}\ncross join {{ ref('env_mat_literal') }}\ncross join {{ ref('env_mat_unknown') }}\n";
    const READER: &str = "models/marts/env_mat_reader.sql";
    let files = [
        ("models/marts/env_mat_ephemeral.sql", ephemeral),
        (CHILD, child),
        ("models/marts/env_mat_known.sql", known),
        ("models/marts/env_mat_literal.sql", literal.as_str()),
        ("models/marts/env_mat_unknown.sql", unknown),
        (READER, reading),
    ];
    let mut client = Client::start("env-materialization", &files, json!({}));
    client.open(CHILD, child);
    client.text_analysed(CHILD, 1);
    let card = client
        .hover_in(CHILD, child, "ref('env_mat_ephemeral')", 7)
        .unwrap();
    assert!(
        card.contains("ephemeral model, a CTE in each model that reads it"),
        "{card}"
    );
    assert_no_value(&card, "the ephemeral model");
    let card = client.hover_in(CHILD, child, "as copied", 3).unwrap();
    assert!(
        card.contains("Comes from"),
        "the lineage of the child: {card}"
    );
    assert_no_value(&card, "the child");
    client.open(READER, reading);
    client.text_analysed(READER, 1);
    let known_card = client
        .hover_in(READER, reading, "ref('env_mat_known')", 7)
        .unwrap();
    let literal_card = client
        .hover_in(READER, reading, "ref('env_mat_literal')", 7)
        .unwrap();
    for card in [&known_card, &literal_card] {
        assert!(card.contains("table in analytics"), "{card}");
        assert!(
            card.contains("ebuilt in 4 chunks, then swapped in"),
            "{card}"
        );
    }
    let unknown_card = client
        .hover_in(READER, reading, "ref('env_mat_unknown')", 7)
        .unwrap();
    assert_no_value(&unknown_card, "an unknown kind");
    assert!(
        unknown_card.contains("· model ·") || unknown_card.contains("· model\n"),
        "{unknown_card}"
    );
    assert!(
        !unknown_card.contains("table in analytics"),
        "{unknown_card}"
    );
    client.shutdown();
}

/// `config()` inside `{% if not execute %}`, and through macros: set while dbt parses, so
/// the render does not read the environment.
fn a_setting_set_only_while_dbt_parses_is_not_shown() {
    const READER: &str = "models/marts/env_reader.sql";
    let macros = "{% macro cfg_parse() %}{{ config(materialized='table', shard_key=[env_var('DBT_S2_HOVER_PLAIN')]) }}{% endmacro %}\n{% macro cfg_parse_outer() %}{{ cfg_parse() }}{% endmacro %}\n";
    let from = "select hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let direct = format!(
        "{{% if not execute %}}{{{{ config(materialized='table', shard_key=[env_var('DBT_S2_HOVER_PLAIN')]) }}}}{{% endif %}}\n{from}"
    );
    let through = format!(
        "{{% if not execute %}}{{{{ cfg_parse_outer() }}}}{{% endif %}}\n{from}"
    );
    let reading = "select 1 as a\nfrom {{ ref('env_parse_direct') }}\ncross join {{ ref('env_parse_macro') }}\n";
    let files = [
        ("macros/env_parse.sql", macros),
        ("models/marts/env_parse_direct.sql", direct.as_str()),
        ("models/marts/env_parse_macro.sql", through.as_str()),
        (READER, reading),
    ];
    let mut client = Client::start("env-parse-only", &files, json!({}));
    client.open(READER, reading);
    client.text_analysed(READER, 1);
    for model in ["env_parse_direct", "env_parse_macro"] {
        let marker = format!("ref('{model}')");
        let card = client.hover_in(READER, reading, &marker, 7).unwrap();
        assert_no_value(&card, model);
        assert!(card.contains("Shard key "), "{card}");
    }
    client.shutdown();
}

const NOT_SHOWN: &str = "Shard key not shown: this file reads the environment, and the value may come from it";

/// A value that is written as a literal in the repository stays shown in a model that
/// reads the environment, and the card does not say it was set from there.
fn a_literal_setting_stays_shown_in_a_model_that_reads_the_environment() {
    const READER: &str = "models/marts/env_reader.sql";
    let model = "{% set extra = {} %}\n{{ config(materialized='table', tags=[env_var('DBT_S2_HOVER_TOKEN')], **extra) }}\nselect hub_customer_hkey from {{ ref('hub_customer') }}\n";
    let yaml = "version: 2\n\nmodels:\n  - name: env_literal\n    config:\n      sort_key: [hub_customer_hkey]\n      primary_key: [hub_customer_hkey]\n";
    let reading = READS_EVERYTHING.replace("hub_customer", "env_literal");
    let files = [
        ("models/marts/env_literal.sql", model),
        ("models/marts/_env_literal.yml", yaml),
        (READER, reading.as_str()),
    ];
    let mut client = Client::start("env-literal", &files, json!({}));
    client.open(READER, &reading);
    client.text_analysed(READER, 1);
    let card = client
        .hover_in(READER, &reading, "ref('env_literal')", 7)
        .unwrap();
    assert!(
        card.contains("**env_literal** · table in analytics"),
        "{card}"
    );
    assert!(card.contains("Sort key hub_customer_hkey"), "{card}");
    assert!(card.contains("primary key hub_customer_hkey"), "{card}");
    assert!(!card.contains("not shown"), "{card}");
    assert_no_value(&card, "the table");
    client.open("models/marts/_env_literal.yml", yaml);
    let card = client
        .hover_in("models/marts/_env_literal.yml", yaml, "sort_key:", 1)
        .unwrap();
    assert!(card.contains("\nHere: hub_customer_hkey"), "{card}");
    client.shutdown();
}

/// A seed and a snapshot: settings in their properties, in `dbt_project.yml` and in the
/// snapshot's own `config()`.
fn a_seed_and_a_snapshot_that_set_tags_from_the_environment_do_not_show_them() {
    let project =
        std::fs::read_to_string(lint_vault().join("dbt_project.yml")).unwrap();
    let with_sections = format!(
        "{project}\nseeds:\n  lint_vault:\n    +tags: [\"{{{{ env_var('DBT_S2_HOVER_PLAIN') }}}}\"]\n"
    );
    let seeds = "version: 2\n\nseeds:\n  - name: s_env\n    config:\n      tags: [\"{{ env_var('DBT_S2_HOVER_TOKEN') }}\"]\n";
    let snapshot = "{% snapshot snap_env %}\n{{ config(target_schema='snaps', unique_key='hub_customer_hkey', strategy='check', check_cols='all', tags=[env_var('DBT_S2_HOVER_TOKEN')]) }}\nselect hub_customer_hkey from {{ ref('hub_customer') }}\n{% endsnapshot %}\n";
    let files = [
        ("dbt_project.yml", with_sections.as_str()),
        ("seeds/s_env.csv", "id\n1\n"),
        ("seeds/_seeds.yml", seeds),
        ("snapshots/snap_env.sql", snapshot),
    ];
    let mut client = Client::start("env-seed-snapshot", &files, json!({}));
    client.open("seeds/_seeds.yml", seeds);
    let card = client
        .hover_in("seeds/_seeds.yml", seeds, "tags:", 1)
        .unwrap();
    assert!(card.contains("Here, as written: {{ env_var('DBT_S2_HOVER_TOKEN') }}, {{ env_var('DBT_S2_HOVER_PLAIN') }}"), "{card}");
    assert_no_value(&card, "the seed");
    client.open("snapshots/snap_env.sql", snapshot);
    client.text_analysed("snapshots/snap_env.sql", 1);
    let card = client
        .hover_in("snapshots/snap_env.sql", snapshot, "tags=", 2)
        .unwrap();
    assert!(
        card.contains("Here, as written: \\[env_var('DBT_S2_HOVER_TOKEN')\\]"),
        "{card}"
    );
    assert_no_value(&card, "the snapshot");
    client.shutdown();
}

/// A type that YAML writes from the environment is no type: not in the table card of the
/// source, not in the cards of the columns that read it.
fn a_data_type_in_yaml_that_reads_the_environment_is_shown_nowhere() {
    const MODEL: &str = "models/marts/env_typed.sql";
    let sources = "version: 2\n\nsources:\n  - name: typed\n    database: raw_vault\n    schema: raw_vault\n    tables:\n      - name: items\n        columns:\n          - name: kept\n            data_type: char(32)\n          - name: from_env\n            data_type: \"varchar({{ env_var('DBT_S2_HOVER_LENGTH') }})\"\n";
    let model = "select kept, from_env\nfrom {{ source('typed', 'items') }}\n";
    let files = [("models/typed_sources.yml", sources), (MODEL, model)];
    let mut client = Client::start("env-data-type", &files, json!({}));
    client.open(MODEL, model);
    client.text_analysed(MODEL, 1);
    let card = client.hover_in(MODEL, model, "source('typed'", 10).unwrap();
    assert!(card.contains("kept char(32)"), "{card}");
    assert_no_value(&card, "the source");
    for marker in ["from_env\nfrom", "kept,"] {
        let card = client.hover_in(MODEL, model, marker, 2).unwrap();
        assert_no_value(&card, marker);
    }
    let card = client.hover_in(MODEL, model, "from_env", 2).unwrap();
    assert!(!card.contains("varchar"), "{card}");
    client.shutdown();
}

/// A project that names variables by a computed name: with the names the client gave, the
/// values of those and of the variables written by a literal are not shown; without them,
/// no value of the environment is.
fn a_type_that_holds_a_value_is_hidden_for_the_names_the_client_gave() {
    const MODEL: &str = "models/marts/env_named.sql";
    let project = format!(
        "{}\nvars:\n  given_len: \"{{{{ env_var('DBT_S2_HOVER_' ~ 'GIVEN') }}}}\"\n  given_via: \"{{{{ var('given_len') }}}}\"\n  alone_len: \"{{{{ env_var('DBT_S2_HOVER_' ~ 'ALONE') }}}}\"\n  alone_via: \"{{{{ var('alone_len') }}}}\"\n",
        std::fs::read_to_string(lint_vault().join("dbt_project.yml")).unwrap()
    );
    let sources = "version: 2\n\nsources:\n  - name: named\n    database: raw_vault\n    schema: raw_vault\n    tables:\n      - name: items\n        columns:\n          - name: given_col\n            data_type: \"varchar({{ var('given_via') }})\"\n          - name: alone_col\n            data_type: \"varchar({{ var('alone_via') }})\"\n";
    let model = "select given_col, alone_col\nfrom {{ source('named', 'items') }}\n";
    let files = [
        ("dbt_project.yml", project.as_str()),
        ("models/named_sources.yml", sources),
        (MODEL, model),
    ];
    let cards = |options: Value, name: &str| {
        let mut client = Client::start(name, &files, options);
        client.open(MODEL, model);
        client.text_analysed(MODEL, 1);
        let given = client.hover_in(MODEL, model, "given_col,", 2).unwrap();
        let alone = client.hover_in(MODEL, model, "alone_col\nfrom", 2).unwrap();
        client.shutdown();
        (given, alone)
    };
    let (given, alone) = cards(
        json!({"environmentNames": ["DBT_S2_HOVER_GIVEN"]}),
        "env-named",
    );
    assert!(
        !given.contains(GIVEN_LENGTH) && !given.contains("varchar"),
        "{given}"
    );
    assert!(
        alone.contains(&format!("varchar({ALONE_LENGTH})")),
        "{alone}"
    );
    let (given, alone) = cards(json!({}), "env-unnamed");
    assert!(
        !given.contains(GIVEN_LENGTH) && !given.contains("varchar"),
        "{given}"
    );
    assert!(
        !alone.contains(ALONE_LENGTH) && !alone.contains("varchar"),
        "{alone}"
    );
}

/// The blocks of a section of `errors.md`, in order.
fn error_golden(section: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/errors.md")).unwrap();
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

/// A problem of broken SQL that a tag wrote from the environment never quotes it: not for
/// what `env_var`, a variable, `model` or `config.get` gave, not for a value the project
/// names, in the saved file and in the text on screen; SQL the person wrote keeps its words.
fn a_problem_in_sql_that_the_environment_wrote_does_not_quote_it() {
    let golden = error_golden("words an environment variable gave");
    assert_eq!(golden.len(), 9, "{golden:?}");
    let project = format!(
        "{}\nvars:\n  broken_tok: \"{{{{ env_var('DBT_S2_HOVER_TOKEN') }}}}\"\n  held_len: \"{{{{ env_var('DBT_S2_HOVER_LENGTH') }}}}\"\n  held_via: \"{{{{ var('held_len') }}}}\"\n",
        std::fs::read_to_string(lint_vault().join("dbt_project.yml")).unwrap()
    );
    let properties = "version: 2\n\nmodels:\n  - name: broken_color\n    config:\n      docs:\n        node_color: \"{{ env_var('DBT_S2_HOVER_TOKEN') }}\"\n  - name: broken_get\n    config:\n      tags: [\"{{ env_var('DBT_S2_HOVER_TOKEN') }}\"]\n  - name: broken_tags\n    config:\n      tags: [\"{{ env_var('DBT_S2_HOVER_TOKEN') }}\"]\n";
    let macros = "{% macro plain_word() %}zz_word{% endmacro %}\n";
    let shapes: [(&str, &str, &str); 9] = [
        (
            "models/marts/broken_color.sql",
            "select {{ model.config.docs.node_color }} 1 from x\n",
            &golden[0],
        ),
        (
            "models/marts/broken_get.sql",
            "select {{ config.get('tags')[0] }} 1 from x\n",
            &golden[1],
        ),
        (
            "models/marts/broken_tags.sql",
            "select {{ model.tags | join(',') }} 1 from x\n",
            &golden[2],
        ),
        (
            "models/marts/broken_var.sql",
            "select {{ var('broken_tok') }} 1 from x\n",
            &golden[3],
        ),
        (
            "models/marts/broken_env.sql",
            "select {{ env_var('DBT_S2_HOVER_TOKEN') }} 1 from x\n",
            &golden[4],
        ),
        (
            "models/marts/broken_held.sql",
            "select {{ var('held_via') }} 1 from x\n",
            &golden[5],
        ),
        (
            "models/marts/broken_after.sql",
            "select {{ env_var('DBT_S2_HOVER_TOKEN') }} as t, hub_customer_hkey 1 from x\n",
            &golden[6],
        ),
        (
            "models/marts/broken_word.sql",
            "select {{ plain_word() }} 1 from x\n",
            &golden[7],
        ),
        (
            "models/marts/refused_form.sql",
            "select 1 as one\nfrom {{ ref('hub_customer') }}\nwhere {{ env_var('DBT_S2_HOVER_FORM') }}\n",
            &golden[8],
        ),
    ];
    let typed: [(&str, &str, &str, &str); 2] = [
        (
            "models/marts/typed_env.sql",
            "select {{ env_var('DBT_S2_HOVER_TOKEN') }} as t\n",
            "select {{ env_var('DBT_S2_HOVER_TOKEN') }} 1\n",
            &golden[4],
        ),
        (
            "models/marts/typed_held.sql",
            "select {{ var('held_via') }} as t\n",
            "select {{ var('held_via') }} 1\n",
            &golden[5],
        ),
    ];
    let mut files: Vec<(&str, &str)> = vec![
        ("dbt_project.yml", project.as_str()),
        ("models/marts/_broken.yml", properties),
        ("macros/plain_word.sql", macros),
    ];
    files.extend(shapes.iter().map(|(file, text, _)| (*file, *text)));
    files.extend(typed.iter().map(|(file, saved, _, _)| (*file, *saved)));
    let mut client = Client::start("env-broken-sql", &files, json!({}));
    let code_of = |golden: &str| match golden.starts_with("SingleStore") {
        true => "unsupported-syntax",
        false => "sql-syntax",
    };
    let check = |client: &Client, file: &str, golden: &str| {
        let problems = client.published(file).unwrap_or_default();
        let syntax: Vec<&Value> = problems
            .iter()
            .filter(|problem| problem["code"] == code_of(golden))
            .collect();
        assert_eq!(syntax.len(), 1, "{file}: {problems:?}");
        assert_eq!(syntax[0]["message"], golden, "{file}");
        for problem in &problems {
            let text = problem_text(problem);
            for value in [HOVER_TOKEN, "9f8e7d6c5b4a", LENGTH_VALUE] {
                assert!(!text.contains(value), "{file}: {text}");
            }
        }
    };
    for (file, text, golden) in &shapes {
        client.open(file, text);
        client.wait_until_published(file, code_of(golden));
        check(&client, file, golden);
    }
    for (file, _, broken, golden) in &typed {
        client.open(file, broken);
        client.wait_until_published(file, "sql-syntax");
        check(&client, file, golden);
    }
    let start = client.published(shapes[0].0).unwrap()[0]["range"]["start"].clone();
    assert_eq!(
        (start["line"].as_u64(), start["character"].as_u64()),
        (Some(0), Some(7))
    );
    client.shutdown();
}

/// The card of a macro call after a read of the environment holds no output.
fn a_macro_call_after_a_read_of_the_environment_says_it_shows_no_output() {
    const MODEL: &str = "models/marts/env_macro_calls.sql";
    let macros = "{% macro written_with_env() %}'{{ env_var('DBT_S2_HOVER_TOKEN') }}'{% endmacro %}\n{% macro get_env(name) %}{{ env_var(name) }}{% endmacro %}\n{% macro shout(name) %}upper({{ name }}){% endmacro %}\n";
    let text = "select\n    '{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}' as token,\n    {{ written_with_env() }} as through_a_macro,\n    {{ get_env(\"DBT_S2_HOVER_TOKEN\") }} as wrapped\nfrom {{ ref('hub_customer') }}\n";
    let mut client = Client::start(
        "env-macro-calls",
        &[(MODEL, text), ("macros/env_values.sql", macros)],
        json!({}),
    );
    client.open(MODEL, text);
    client.text_analysed(MODEL, 1);
    let found = client
        .hover_in(MODEL, text, "written_with_env() }}", 2)
        .unwrap();
    assert_eq!(
        plain(&found),
        "**written_with_env**() · macro · [macros/env_values.sql]\n\nWhat it renders to is not shown: the environment is read here or earlier in this file."
    );
    let found = client
        .hover_in(MODEL, text, "get_env(\"DBT_S2_HOVER_TOKEN\") }}", 2)
        .unwrap();
    assert_eq!(
        plain(&found),
        "**get_env**(name) · macro · [macros/env_values.sql]\n\nWhat it renders to is not shown: the environment variable `DBT_S2_HOVER_TOKEN` is read here or earlier in this file."
    );
    assert!(!found.contains(HOVER_TOKEN), "{found}");
    client.shutdown();
}

/// An ephemeral model that read the environment: no card of the model that reads it
/// quotes the SQL injected into that one, steps included.
fn no_card_shows_the_sql_of_an_ephemeral_model_that_read_the_environment() {
    const EPHEMERAL: &str = "models/staging/eph_with_env.sql";
    const DOWNSTREAM: &str = "models/marts/reads_eph.sql";
    let ephemeral = "{{ config(materialized='ephemeral') }}\nselect '{{ env_var(\"DBT_S2_HOVER_TOKEN\") }}' as c, 7 as d\n";
    let text = "with step as (\n    select c, d from {{ ref('eph_with_env') }}\n),\nsecond as (\n    select c as renamed, d from step\n)\nselect renamed, d as last_d from second\n";
    let mut client = Client::start(
        "env-ephemeral",
        &[(EPHEMERAL, ephemeral), (DOWNSTREAM, text)],
        json!({}),
    );
    client.open(DOWNSTREAM, text);
    client.text_analysed(DOWNSTREAM, 1);
    let mut cards = 0;
    for (offset, _) in text.char_indices() {
        let (line, character) = position_of(text, offset);
        if let Some(found) = client.hover_at(DOWNSTREAM, line, character) {
            cards += 1;
            assert!(!found.contains(HOVER_TOKEN), "{offset}: {found}");
        }
    }
    assert!(cards > 10, "{cards} cards");
    let found = client.hover_in(DOWNSTREAM, text, "as renamed", 3).unwrap();
    assert!(found.starts_with("**renamed**"), "{found}");
    client.shutdown();
}

/// The words a card holds do not change with the values of the variables the project
/// reads: the same cards with and without a value that equals one of them, links
/// included.
fn a_value_that_is_an_ordinary_word_changes_no_card() {
    let own = hover_the_words("word-cards");
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .env(WORDS_CHILD, "1")
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    let output = String::from_utf8(child.stdout).unwrap();
    let line = output
        .lines()
        .find_map(|line| line.strip_prefix("CARDS "))
        .unwrap_or_else(|| panic!("no cards in {output}"));
    let with_words: Vec<String> = serde_json::from_str(line).unwrap();
    assert_eq!(own.len(), with_words.len());
    for (without, with) in own.iter().zip(&with_words) {
        assert_eq!(without, with);
    }
    assert!(own[0].starts_with("**password** ·"), "{}", own[0]);
    assert!(own[1].contains("macros/zz_pick.sql"), "{}", own[1]);
    assert!(own[2].contains("analytics"), "{}", own[2]);
    for card in &own {
        assert!(!card.contains("env_var("), "{card}");
    }
}

/// The cards of a model with a column `password`, a macro in `macros/` and a relation
/// in `analytics`, in a project that reads three variables; the project folder and the
/// scratch folder are written `<project>`.
fn hover_the_words(name: &str) -> Vec<String> {
    const MODEL: &str = "models/marts/word_cards.sql";
    let reading = "{% macro read_words() %}{{ env_var('DBT_S2_HOVER_WORD_A') }}{{ env_var('DBT_S2_HOVER_WORD_B') }}{{ env_var('DBT_S2_HOVER_WORD_C') }}{% endmacro %}\n";
    let picking = "{% macro zz_pick() %}1{% endmacro %}\n";
    let text = "select 1 as password, {{ zz_pick() }} as picked\nfrom {{ ref('hub_customer') }}\n";
    let mut client = Client::start(
        name,
        &[
            (MODEL, text),
            ("macros/zz_words.sql", reading),
            ("macros/zz_pick.sql", picking),
        ],
        json!({}),
    );
    client.open(MODEL, text);
    client.text_analysed(MODEL, 1);
    let root = client.root.display().to_string();
    let cards = [
        client.hover_in(MODEL, text, "as password", 3),
        client.hover_in(MODEL, text, "zz_pick()", 2),
        client.hover_in(MODEL, text, "ref('hub_customer')", 7),
    ]
    .map(|card| card.expect("a card").replace(&root, "<project>"));
    client.shutdown();
    cards.to_vec()
}

/// A column written by a macro, in a model that reads no variable of the environment,
/// is quoted as compiled.
fn a_model_that_reads_no_environment_variable_shows_what_its_macros_wrote() {
    const MODEL: &str = "models/marts/no_environment.sql";
    const COMMENTED: &str = "models/marts/no_environment_comment.sql";
    const NAMED: &str = "models/marts/no_environment_string.sql";
    let named = "select '{{ \"env_var\" }}' as s, {{ plain_col('customer_bk') }} as c\nfrom {{ ref('hub_customer') }}\n";
    let macros = "{% macro plain_col(name) %}coalesce({{ name }}, 0){% endmacro %}\n{% macro shout(name) %}upper({{ name }}){% endmacro %}\n{% macro commented(name) %}{# env_var is not used here #}lower({{ name }}){% endmacro %}\n";
    let text = "select\n    {{ shout('customer_bk') }} as loud\nfrom {{ ref('hub_customer') }}\n";
    let commented = "{# env_var is not used here #}\nselect {{ commented('customer_bk') }} as quiet\nfrom {{ ref('hub_customer') }}\n";
    let mut client = Client::start(
        "no-environment",
        &[
            (MODEL, text),
            (COMMENTED, commented),
            (NAMED, named),
            ("macros/shout.sql", macros),
        ],
        json!({}),
    );
    client.open(NAMED, named);
    client.text_analysed(NAMED, 1);
    let found = client
        .hover_in(NAMED, named, "plain_col('customer_bk')", 2)
        .unwrap();
    assert!(found.contains("Renders to"), "{found}");
    assert!(found.contains("coalesce(customer_bk, 0)"), "{found}");
    assert!(!found.contains("not shown"), "{found}");
    client.open(COMMENTED, commented);
    client.text_analysed(COMMENTED, 1);
    let found = client
        .hover_in(COMMENTED, commented, "commented('customer_bk')", 2)
        .unwrap();
    assert!(found.contains("Renders to"), "{found}");
    assert!(found.contains("lower(customer_bk)"), "{found}");
    assert!(!found.contains("not shown"), "{found}");
    client.open(MODEL, text);
    client.text_analysed(MODEL, 1);
    let found = client.hover_in(MODEL, text, "as loud", 3).unwrap();
    assert!(found.contains("```sql\nupper(customer_bk)\n```"), "{found}");
    assert!(!found.contains("{{"), "{found}");
    let found = client
        .hover_in(MODEL, text, "shout('customer_bk')", 2)
        .unwrap();
    assert!(found.contains("Renders to"), "{found}");
    assert!(found.contains("upper(customer_bk)"), "{found}");
    client.shutdown();
}

fn a_macro_card_has_the_parameters_of_the_macro_and_not_of_one_with_a_longer_name() {
    const MODEL: &str = "models/marts/macro_names.sql";
    let macros = "{% macro get_columns_in_relation(relation, extra) %}1{% endmacro %}\n{% macro get_columns(a) %}2{% endmacro %}\n";
    let text = "select {{ get_columns(1) }} as one, {{ get_columns_in_relation(1, 2) }} as two\n";
    let mut client = Client::start(
        "macro-names",
        &[(MODEL, text), ("macros/macro_names.sql", macros)],
        json!({}),
    );
    client.open(MODEL, text);
    client.text_analysed(MODEL, 1);
    let found = client.hover_in(MODEL, text, "get_columns(1)", 2).unwrap();
    assert!(found.starts_with("**get_columns**(a)"), "{found}");
    let found = client
        .hover_in(MODEL, text, "get_columns_in_relation(", 2)
        .unwrap();
    assert!(
        found.starts_with("**get_columns_in_relation**(relation, extra)"),
        "{found}"
    );
    client.shutdown();
}

fn a_table_card_shows_warehouse_rows_only_after_a_sync() {
    let mut client = Client::start("warehouse-rows", &[], json!({}));
    for (file, marker, shift) in [
        (CUSTOMER_ORDERS, "ref('hub_customer')", 7),
        (MARTS_YAML, "- name: customer_orders", 12),
        ("models/sources.yml", "- name: sat_order", 10),
    ] {
        let found = client.hover(file, marker, shift).unwrap();
        assert!(!found.contains("In the warehouse"), "{found}");
    }
    client.shutdown();
}

fn yaml_names_and_keys_have_cards() {
    let files = [
        MARTS_YAML,
        "models/sources.yml",
        "models/raw_vault/_raw_vault.yml",
    ];
    let mut client = Client::start("yaml-cards", &[], json!({}));
    let published: Vec<_> = files.iter().map(|file| client.published(file)).collect();
    let texts: Vec<String> = files.iter().map(|file| client.text(file)).collect();
    for (file, text) in files.iter().zip(&texts) {
        client.open(file, text);
    }
    let card = |client: &mut Client, file: &str, marker: &str, shift: usize| {
        client.hover(file, marker, shift)
    };
    let found = card(
        &mut client,
        "models/raw_vault/_raw_vault.yml",
        "- name: hub_customer",
        12,
    )
    .unwrap();
    assert_eq!(plain(&found), golden("Line 2, `hub_customer` inside"));
    let found =
        card(&mut client, "models/sources.yml", "- name: sat_order", 10).unwrap();
    assert_eq!(
        plain(&found),
        golden("line 1, inside `{{ source('raw', 'sat_order') }}`")
    );
    let found = card(&mut client, "models/sources.yml", "name: amount", 8).unwrap();
    assert!(
        found.starts_with("**amount** · source column · decimal(18,2)"),
        "{found}"
    );
    let found = card(&mut client, MARTS_YAML, "- name: customer_bk", 12).unwrap();
    assert!(found.starts_with("**customer_bk** ·"), "{found}");
    let found = card(&mut client, MARTS_YAML, "materialized: table", 3).unwrap();
    assert!(
        found.starts_with("**materialized** · setting · dbt"),
        "{found}"
    );
    let found = card(&mut client, MARTS_YAML, "sort_key: [customer_bk]", 2).unwrap();
    assert!(found.contains("Here: customer_bk"), "{found}");
    for (file, marker, shift) in [
        (MARTS_YAML, "version", 2),
        (MARTS_YAML, "models:", 2),
        (MARTS_YAML, "swap", 1),
        (MARTS_YAML, "allow: [chunk-group]", 1),
        ("models/sources.yml", "database: raw_vault", 2),
        ("models/sources.yml", "- name: raw", 9),
    ] {
        assert_eq!(client.hover(file, marker, shift), None, "{marker}");
    }
    let after: Vec<_> = files.iter().map(|file| client.published(file)).collect();
    assert_eq!(
        after, published,
        "an open YAML file gets no problems of its own"
    );
    client.shutdown();
}

fn a_yaml_file_that_does_not_parse_has_no_card() {
    let mut client = Client::start("yaml-broken", &[], json!({}));
    let broken = "models:\n  - name: customer_orders\n    config: [shard_key: \n";
    client.open("models/broken.yml", broken);
    assert_eq!(
        client.hover_in("models/broken.yml", broken, "customer_orders", 2),
        None
    );
    let saved = client.text(MARTS_YAML);
    let before = client.published(MARTS_YAML);
    client.open(MARTS_YAML, &saved);
    assert!(
        client
            .hover_in(MARTS_YAML, &saved, "- name: customer_orders", 12)
            .is_some()
    );
    let typed = typed(
        &saved,
        "    config:\n      materialized: table\n      full_refresh_strategy",
        "    config: [\n      materialized: table\n      full_refresh_strategy",
    );
    client.change(MARTS_YAML, 2, &typed);
    assert_eq!(
        client.hover_in(MARTS_YAML, &typed, "- name: customer_orders", 12),
        None
    );
    assert_eq!(client.published(MARTS_YAML), before, "no error of its own");
    assert_eq!(client.published("models/broken.yml"), None);
    client.shutdown();
}

fn scratch_sql_has_cards_for_its_tables_and_functions() {
    let mut client = Client::start("scratch-cards", &[], json!({}));
    let text = "select upper(name), count(*)\nfrom analytics.hub_customer\njoin sat_order using (hub_order_hkey)\nwhere x in (select y from analytics.no_such_table)\n";
    client.open(SCRATCH, text);
    let found = client.hover_in(SCRATCH, text, "upper", 2).unwrap();
    assert!(found.starts_with("**upper**("), "{found}");
    let found = client.hover_in(SCRATCH, text, "count", 2).unwrap();
    assert!(found.starts_with("**count**("), "{found}");
    let found = client
        .hover_in(SCRATCH, text, "analytics.hub_customer", 12)
        .unwrap();
    assert_eq!(plain(&found), golden("Line 2, `hub_customer` inside"));
    let found = client
        .hover_in(SCRATCH, text, "sat_order using", 2)
        .unwrap();
    assert!(
        found.starts_with("**sat_order** · table in analytics"),
        "{found}"
    );
    assert_eq!(client.hover_in(SCRATCH, text, "no_such_table", 2), None);
    assert_eq!(client.hover_in(SCRATCH, text, "where x", 1), None);
    client.shutdown();
}

fn a_copied_column_shows_the_description_of_the_column_it_reads() {
    let sources =
        std::fs::read_to_string(lint_vault().join("models/sources.yml")).unwrap();
    let described = typed(
        &sources,
        "          - name: segment\n            data_type: varchar(20)\n",
        "          - name: segment\n            data_type: varchar(20)\n            description: The market segment sales assigned; empty for customers older than 2019.\n",
    );
    let model = "models/marts/segments.sql";
    let reading = "with details as (\n    select * from {{ ref('sat_customer') }}\n),\nshaped as (\n    select\n        details.segment\n    from details\n)\nselect * from shaped\n";
    let extra = [("models/sources.yml", described.as_str()), (model, reading)];
    let mut client = Client::start("inherited-description", &extra, json!({}));
    let found = client.hover(model, "details.segment", 10).unwrap();
    let sentence = "When the YAML describes a model, a source table or a column";
    assert_eq!(plain(&found), golden_next(sentence, 1));
    client.shutdown();
}

fn an_unknown_table_has_a_card_by_the_same_rule() {
    let off = json!({"diagnostics": {"asYouType": false}});
    let mut client = Client::start("unknown-table", &[], off);
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let typed = typed(&saved, "{{ ref('sat_order') }}", "analytics.sat_ordr");
    client.change(CUSTOMER_ORDERS, 2, &typed);
    client.text_analysed(CUSTOMER_ORDERS, 2);
    let card = client
        .hover_in(CUSTOMER_ORDERS, &typed, "sat_ordr", 3)
        .unwrap();
    assert!(card.contains("sat_ordr"), "{card}");
    client.save(CUSTOMER_ORDERS, &typed);
    client.wait_for_the_project();
    client.wait_until_published(CUSTOMER_ORDERS, "unknown-table");
    let shown = client.published(CUSTOMER_ORDERS).unwrap();
    let problem = shown
        .iter()
        .find(|problem| problem["code"] == "unknown-table")
        .unwrap();
    assert_eq!(
        problem["message"].as_str().unwrap(),
        card.trim_end(),
        "the card says what the problem says"
    );
    assert_eq!(
        client.hover_in(CUSTOMER_ORDERS, &typed, "sat_ordr", 3),
        None
    );
    client.shutdown();
}

/// What a hover costs on a model of thousands of lines (debug build): the
/// SQL of the text is read for each, as colours are.
fn a_hover_on_a_large_model_answers_in_time() {
    const LARGE: &str = "models/marts/large_model.sql";
    let mut text = String::from(
        "with c0 as (\n    select hub_customer_hkey, customer_bk, dv_load_ts\n    from {{ ref('hub_customer') }}\n)",
    );
    for index in 1..=600 {
        text.push_str(&format!(
            ",\nc{index} as (\n    select\n        hub_customer_hkey,\n        customer_bk,\n        dv_load_ts,\n        upper(customer_bk) as upper_bk,\n        count(*) over (partition by hub_customer_hkey) as n,\n        cast(dv_load_ts as date) as day\n    from c{}\n)",
            index - 1
        ));
    }
    text.push_str("\nselect * from c600\n");
    let mut client = Client::start("large-hover", &[(LARGE, &text)], json!({}));
    client.open(LARGE, &text);
    client.text_analysed(LARGE, 1);
    let mut times = Vec::new();
    for (marker, shift) in [
        ("upper(customer_bk) as upper_bk", 2),
        ("select * from c600", 15),
        ("c300 as (", 1),
        ("from c299", 6),
    ] {
        let started = Instant::now();
        let found = client.hover_in(LARGE, &text, marker, shift);
        times.push((marker, started.elapsed(), found.is_some()));
    }
    println!("    {} lines: {times:?}", text.lines().count());
    for (marker, took, answered) in times {
        assert!(answered, "{marker}");
        assert!(took < Duration::from_secs(1), "{marker}: {took:?}");
    }
    client.shutdown();
}

/// Twenty CTEs that each read the column of the one before three times: the type
/// of the last is found from one answer per step, not one per path.
fn a_hover_on_a_column_read_three_times_per_step_answers_in_time() {
    const CHAINED: &str = "models/marts/chained_model.sql";
    let mut text = String::from(
        "with c0 as (\n    select hub_customer_hkey as k from {{ ref('hub_customer') }}\n)",
    );
    for index in 1..=20 {
        text.push_str(&format!(
            ",\nc{index} as (\n    select k + k + k as k from c{}\n)",
            index - 1
        ));
    }
    text.push_str("\nselect k from c20\n");
    let mut client = Client::start("chained-hover", &[(CHAINED, &text)], json!({}));
    client.open(CHAINED, &text);
    client.text_analysed(CHAINED, 1);
    for (marker, shift) in [
        ("select k from c20", 7),
        ("k + k + k as k from c19", 13),
        ("k + k + k as k from c9", 0),
    ] {
        let started = Instant::now();
        let found = client.hover_in(CHAINED, &text, marker, shift);
        let took = started.elapsed();
        assert!(found.is_some(), "{marker}");
        assert!(took < Duration::from_secs(1), "{marker}: {took:?}");
    }
    client.shutdown();
}

/// A request at every place of a text answers, whatever the text holds.
fn hovering_everywhere_never_fails() {
    let mut client = Client::start("hover-everywhere", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    let typed = format!(
        "-- é ü 日本 {{{{ ref('\n{}",
        typed(&saved, "from joined", "from joined {{ config(")
    );
    client.open(CUSTOMER_ORDERS, &saved);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let texts = [
        (CUSTOMER_ORDERS, saved),
        (DIM_CUSTOMER, client.text(DIM_CUSTOMER)),
        (
            "macros/import_chunked.sql",
            client.text("macros/import_chunked.sql"),
        ),
        (MARTS_YAML, client.text(MARTS_YAML)),
        ("models/sources.yml", client.text("models/sources.yml")),
    ];
    let mut asked = 0;
    for (file, text) in &texts {
        for (line, content) in text.lines().enumerate() {
            let width = content.encode_utf16().count() as u32;
            for character in 0..=width + 1 {
                client.hover_at(file, line as u32, character);
                asked += 1;
            }
        }
    }
    client.change(CUSTOMER_ORDERS, 2, &typed);
    client.text_analysed(CUSTOMER_ORDERS, 2);
    for (line, content) in typed.lines().enumerate() {
        let width = content.encode_utf16().count() as u32;
        for character in 0..=width + 1 {
            client.hover_at(CUSTOMER_ORDERS, line as u32, character);
            asked += 1;
        }
    }
    println!("    {asked} hovers");
    client.shutdown();
}
