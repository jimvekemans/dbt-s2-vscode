//! Scripted LSP sessions over a real Unix socket against `fixtures/mini_vault`; the
//! test plays the client.
//!
//! A plain `main` instead of the test harness: the offline placeholders must be in
//! the environment before any thread exists, and the engine allows one project at a
//! time per process, so the sessions run one after another.

use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use lsp_server::{Message, Notification, Request, RequestId};
use s2_engine::{EngineOptions, EnvPlaceholder, gather_offline_environment};
use serde_json::{Value, json};

static PLACEHOLDERS: OnceLock<Vec<EnvPlaceholder>> = OnceLock::new();

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
    (
        "definition_on_a_column_goes_one_hop_upstream",
        definition_on_a_column_goes_one_hop_upstream,
    ),
    (
        "definition_inside_macro_output_lands_on_the_macro_call",
        definition_inside_macro_output_lands_on_the_macro_call,
    ),
    (
        "references_list_downstream_uses",
        references_list_downstream_uses,
    ),
    (
        "hover_matches_the_golden_text",
        hover_matches_the_golden_text,
    ),
    (
        "hover_links_land_on_the_column_they_name",
        hover_links_land_on_the_column_they_name,
    ),
    (
        "sql_error_is_reported_at_the_template_location",
        sql_error_is_reported_at_the_template_location,
    ),
    (
        "jinja_error_is_reported_at_the_template_location",
        jinja_error_is_reported_at_the_template_location,
    ),
    (
        "status_goes_from_indexing_to_ready_with_counts_and_placeholders",
        status_goes_from_indexing_to_ready_with_counts_and_placeholders,
    ),
    (
        "custom_requests_answer_from_the_snapshot",
        custom_requests_answer_from_the_snapshot,
    ),
    (
        "impact_report_matches_the_golden_text",
        impact_report_matches_the_golden_text,
    ),
    (
        "reindex_and_install_packages_reload_the_project",
        reindex_and_install_packages_reload_the_project,
    ),
    (
        "saving_an_edit_refreshes_the_lineage",
        saving_an_edit_refreshes_the_lineage,
    ),
    (
        "a_broken_model_keeps_the_last_good_lineage_marked_stale",
        a_broken_model_keeps_the_last_good_lineage_marked_stale,
    ),
    (
        "template_syntax_errors_are_reported_where_dbt_found_them",
        template_syntax_errors_are_reported_where_dbt_found_them,
    ),
    (
        "undefined_macro_is_reported_at_the_call",
        undefined_macro_is_reported_at_the_call,
    ),
    (
        "ref_to_a_missing_model_is_reported_at_the_ref",
        ref_to_a_missing_model_is_reported_at_the_ref,
    ),
    (
        "invalid_properties_yaml_is_reported_in_the_yaml_file",
        invalid_properties_yaml_is_reported_in_the_yaml_file,
    ),
    (
        "a_project_that_does_not_load_shows_the_error_in_the_file",
        a_project_that_does_not_load_shows_the_error_in_the_file,
    ),
    (
        "lint_findings_are_published_on_sql_and_yaml_files",
        lint_findings_are_published_on_sql_and_yaml_files,
    ),
    (
        "hint_findings_are_published_as_information",
        hint_findings_are_published_as_information,
    ),
    (
        "related_places_become_related_information",
        related_places_become_related_information,
    ),
    (
        "a_fixed_model_clears_its_lint_diagnostic",
        a_fixed_model_clears_its_lint_diagnostic,
    ),
    (
        "a_fixed_setting_clears_the_diagnostic_on_the_yaml_file",
        a_fixed_setting_clears_the_diagnostic_on_the_yaml_file,
    ),
    (
        "yaml_load_problems_and_lint_findings_share_a_file",
        yaml_load_problems_and_lint_findings_share_a_file,
    ),
    (
        "disabled_rules_are_not_published",
        disabled_rules_are_not_published,
    ),
    (
        "lint_options_change_without_a_restart",
        lint_options_change_without_a_restart,
    ),
    (
        "chunk_plan_is_answered_for_a_chunked_model",
        chunk_plan_is_answered_for_a_chunked_model,
    ),
    (
        "chunk_plan_of_an_unchunked_model_says_so",
        chunk_plan_of_an_unchunked_model_says_so,
    ),
    (
        "the_node_of_a_file_is_named_as_ref_takes_it",
        the_node_of_a_file_is_named_as_ref_takes_it,
    ),
    (
        "the_sources_no_yaml_declares_are_listed_and_declared_in_a_preview",
        the_sources_no_yaml_declares_are_listed_and_declared_in_a_preview,
    ),
    (
        "planning_sources_refuses_a_place_it_cannot_write_and_never_writes",
        planning_sources_refuses_a_place_it_cannot_write_and_never_writes,
    ),
    (
        "the_tables_of_a_model_and_of_scratch_sql_are_written_as_calls",
        the_tables_of_a_model_and_of_scratch_sql_are_written_as_calls,
    ),
    (
        "an_unknown_table_with_nothing_near_is_offered_as_a_source",
        an_unknown_table_with_nothing_near_is_offered_as_a_source,
    ),
    (
        "chunk_lens_shows_offline_and_matches_the_golden",
        chunk_lens_shows_offline_and_matches_the_golden,
    ),
    ("chunk_lens_follows_an_edit", chunk_lens_follows_an_edit),
    (
        "code_action_offers_the_explanation_of_a_lint_rule",
        code_action_offers_the_explanation_of_a_lint_rule,
    ),
    (
        "explain_rule_answers_the_golden_text",
        explain_rule_answers_the_golden_text,
    ),
    (
        "misplaced_chunk_where_gets_the_chunk_and_hint",
        misplaced_chunk_where_gets_the_chunk_and_hint,
    ),
    ("unsaved_text_is_analysed", unsaved_text_is_analysed),
    (
        "a_buffer_equal_to_the_saved_file_answers_the_same",
        a_buffer_equal_to_the_saved_file_answers_the_same,
    ),
    (
        "hover_and_definition_answer_on_a_changed_line",
        hover_and_definition_answer_on_a_changed_line,
    ),
    (
        "a_cte_typed_but_not_saved_is_in_the_outline_and_reachable",
        a_cte_typed_but_not_saved_is_in_the_outline_and_reachable,
    ),
    (
        "undo_to_the_saved_text_restores_the_saved_diagnostics",
        undo_to_the_saved_text_restores_the_saved_diagnostics,
    ),
    (
        "closing_the_document_returns_to_the_saved_answers",
        closing_the_document_returns_to_the_saved_answers,
    ),
    (
        "incomplete_jinja_keeps_the_last_answers_outside_the_change",
        incomplete_jinja_keeps_the_last_answers_outside_the_change,
    ),
    (
        "typing_during_a_reindex_is_analysed_when_the_index_ends",
        typing_during_a_reindex_is_analysed_when_the_index_ends,
    ),
    (
        "only_the_newest_version_of_a_buffer_is_analysed",
        only_the_newest_version_of_a_buffer_is_analysed,
    ),
    (
        "diagnostics_of_other_files_are_untouched_by_typing",
        diagnostics_of_other_files_are_untouched_by_typing,
    ),
    (
        "as_you_type_can_be_switched_off",
        as_you_type_can_be_switched_off,
    ),
    (
        "a_crash_while_analysing_typed_text_keeps_the_project",
        a_crash_while_analysing_typed_text_keeps_the_project,
    ),
    (
        "text_analysed_is_sent_for_every_newest_version",
        text_analysed_is_sent_for_every_newest_version,
    ),
    (
        "every_golden_of_errors_md_is_published_at_its_place",
        every_golden_of_errors_md_is_published_at_its_place,
    ),
    (
        "a_fix_is_a_code_action_and_applying_it_removes_the_problem",
        a_fix_is_a_code_action_and_applying_it_removes_the_problem,
    ),
    (
        "a_problem_inside_a_macros_sql_sits_on_the_call_without_a_fix",
        a_problem_inside_a_macros_sql_sits_on_the_call_without_a_fix,
    ),
    (
        "a_form_singlestore_refuses_is_said_when_jinja_writes_it",
        a_form_singlestore_refuses_is_said_when_jinja_writes_it,
    ),
    (
        "broken_sql_keeps_the_last_answers_outside_the_change",
        broken_sql_keeps_the_last_answers_outside_the_change,
    ),
    (
        "a_scratch_file_gets_exactly_the_two_errors_of_the_golden",
        a_scratch_file_gets_exactly_the_two_errors_of_the_golden,
    ),
    (
        "a_scratch_file_reads_models_through_ref_and_by_table_name",
        a_scratch_file_reads_models_through_ref_and_by_table_name,
    ),
    (
        "scratch_syntax_errors_do_not_wait_for_the_project",
        scratch_syntax_errors_do_not_wait_for_the_project,
    ),
    (
        "saving_a_scratch_file_starts_no_reindex",
        saving_a_scratch_file_starts_no_reindex,
    ),
    (
        "a_macro_file_gets_jinja_errors_while_typing",
        a_macro_file_gets_jinja_errors_while_typing,
    ),
    (
        "compiled_sql_follows_the_text_on_screen",
        compiled_sql_follows_the_text_on_screen,
    ),
    (
        "an_unknown_allow_name_is_published_at_its_yaml_place",
        an_unknown_allow_name_is_published_at_its_yaml_place,
    ),
    (
        "a_turned_off_model_keeps_its_hint_while_typing",
        a_turned_off_model_keeps_its_hint_while_typing,
    ),
    (
        "a_turned_off_model_gets_no_scratch_hint",
        a_turned_off_model_gets_no_scratch_hint,
    ),
    ("one_typo_gives_one_problem", one_typo_gives_one_problem),
    (
        "a_chain_too_long_to_read_gets_a_sentence_and_the_server_lives",
        a_chain_too_long_to_read_gets_a_sentence_and_the_server_lives,
    ),
    (
        "a_project_holding_a_chain_too_long_to_read_starts_and_serves_the_rest",
        a_project_holding_a_chain_too_long_to_read_starts_and_serves_the_rest,
    ),
    (
        "a_fix_names_the_problem_it_fixes",
        a_fix_names_the_problem_it_fixes,
    ),
    (
        "a_new_model_file_shows_its_model_problems_once_the_project_reads_it",
        a_new_model_file_shows_its_model_problems_once_the_project_reads_it,
    ),
    (
        "a_new_model_file_answers_and_saves_as_a_model_once_the_project_reads_it",
        a_new_model_file_answers_and_saves_as_a_model_once_the_project_reads_it,
    ),
    (
        "a_new_model_file_the_project_cannot_load_shows_why",
        a_new_model_file_the_project_cannot_load_shows_why,
    ),
    (
        "a_model_turned_on_again_loses_its_turned_off_hint",
        a_model_turned_on_again_loses_its_turned_off_hint,
    ),
    (
        "the_documentation_of_a_model_with_an_entry_is_read_from_its_sql_and_its_yaml",
        the_documentation_of_a_model_with_an_entry_is_read_from_its_sql_and_its_yaml,
    ),
    (
        "the_documentation_of_a_model_without_an_entry_says_where_one_would_be_written",
        the_documentation_of_a_model_without_an_entry_says_where_one_would_be_written,
    ),
    (
        "the_documentation_of_a_properties_file_follows_the_entry_under_the_position",
        the_documentation_of_a_properties_file_follows_the_entry_under_the_position,
    ),
    (
        "the_documentation_of_what_is_no_model_is_null",
        the_documentation_of_what_is_no_model_is_null,
    ),
    (
        "the_documentation_of_a_model_whose_text_cannot_be_read_is_stale",
        the_documentation_of_a_model_whose_text_cannot_be_read_is_stale,
    ),
    (
        "describe_answers_an_edit_that_applies_as_it_is_and_writes_nothing",
        describe_answers_an_edit_that_applies_as_it_is_and_writes_nothing,
    ),
    (
        "describe_creates_the_file_of_a_model_without_an_entry",
        describe_creates_the_file_of_a_model_without_an_entry,
    ),
    (
        "describe_refuses_with_a_sentence_and_says_when_there_is_nothing_to_write",
        describe_refuses_with_a_sentence_and_says_when_there_is_nothing_to_write,
    ),
];

fn main() {
    let placeholders =
        gather_offline_environment(&EngineOptions::for_project(&fixture()))
            .expect("fixture environment");
    for placeholder in &placeholders {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    PLACEHOLDERS.set(placeholders).unwrap();
    // The comparison of open and saved files also reads `live_shop`.
    let live_shop =
        gather_offline_environment(&EngineOptions::for_project(&live_shop()))
            .expect("live_shop environment");
    for placeholder in &live_shop {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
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

/// These sessions never go live.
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

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mini_vault")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-lsp-tests-{}", std::process::id()))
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

/// Bumps the modification time: the engine detects changes by it.
fn write_later(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(2))
        .unwrap();
}

fn golden(name: &str, root: &Path) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(name);
    let text = std::fs::read_to_string(path).unwrap();
    text.replace("{root}", &root.display().to_string())
}

/// The client side of one session.
struct Client {
    root: PathBuf,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
    notifications: Vec<Notification>,
    server: Option<JoinHandle<()>>,
}

impl Client {
    /// A fresh copy of the fixture, with `extra_files` written into it, served by a
    /// server thread that connects to our socket.
    fn start(name: &str, extra_files: &[(&str, &str)]) -> Client {
        Client::start_on(&fixture(), name, extra_files, json!({}))
    }

    /// Like `start`, on another fixture, with more `initializationOptions`.
    fn start_on(
        fixture: &Path,
        name: &str,
        extra_files: &[(&str, &str)],
        more_options: Value,
    ) -> Client {
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        copy_directory(fixture, &project);
        for (path, text) in extra_files {
            let file = project.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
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
        let root = project.canonicalize().unwrap();
        let mut client = Client {
            root,
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next_id: 0,
            notifications: Vec::new(),
            server: Some(server),
        };
        let mut options = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": scratch.join("cache").display().to_string(),
            "debounceMs": 50,
        });
        for (key, value) in more_options.as_object().unwrap() {
            options[key] = value.clone();
        }
        let initialized = client.request(
            "initialize",
            json!({"processId": null, "rootUri": null, "capabilities": {},
                   "initializationOptions": options}),
        );
        assert_eq!(initialized["capabilities"]["hoverProvider"], json!(true));
        client.notify("initialized", json!({}));
        client
    }

    fn started_and_ready(name: &str, extra_files: &[(&str, &str)]) -> Client {
        let mut client = Client::start(name, extra_files);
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

    fn receive(&mut self) -> Message {
        Message::read(&mut self.reader)
            .unwrap()
            .expect("the server hung up")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        loop {
            match self.receive() {
                Message::Response(response) if response.id == id => {
                    match response.response_result {
                        Ok(result) => return result,
                        Err(error) => panic!("{method} failed: {}", error.message),
                    }
                }
                Message::Notification(note) => self.notifications.push(note),
                _ => {}
            }
        }
    }

    /// The `data` of the error a request must fail with.
    fn request_refused(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        loop {
            match self.receive() {
                Message::Response(response) if response.id == id => {
                    match response.response_result {
                        Ok(result) => panic!("{method} answered {result}"),
                        Err(error) => return error.data.unwrap_or_default(),
                    }
                }
                Message::Notification(note) => self.notifications.push(note),
                _ => {}
            }
        }
    }

    /// The first `dbtS2/status` with this phase not yet consumed.
    fn wait_for_status(&mut self, phase: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let position = self.notifications.iter().position(|note| {
                note.method == "dbtS2/status" && note.params["phase"] == phase
            });
            if let Some(position) = position {
                let found = self.notifications.remove(position);
                let mut index = 0;
                self.notifications.retain(|note| {
                    index += 1;
                    index > position || note.method != "dbtS2/status"
                });
                return found.params;
            }
            assert!(Instant::now() < deadline, "no `{phase}` status");
            if let Message::Notification(note) = self.receive() {
                self.notifications.push(note);
            }
        }
    }

    /// The latest diagnostics published for the file, waiting for them if needed.
    fn diagnostics_for(&mut self, relative: &str) -> Vec<Value> {
        let uri = self.uri(relative);
        let found = |notes: &[Notification]| {
            notes
                .iter()
                .rev()
                .find(|note| {
                    note.method == "textDocument/publishDiagnostics"
                        && note.params["uri"] == uri.as_str()
                })
                .map(|note| note.params["diagnostics"].as_array().unwrap().clone())
        };
        loop {
            if let Some(diagnostics) = found(&self.notifications) {
                return diagnostics;
            }
            if let Message::Notification(note) = self.receive() {
                self.notifications.push(note);
            }
        }
    }

    /// Drops the diagnostics received for the file, so the next ones can be awaited.
    fn forget_diagnostics(&mut self, relative: &str) {
        let uri = self.uri(relative);
        self.notifications.retain(|note| {
            note.method != "textDocument/publishDiagnostics"
                || note.params["uri"] != uri.as_str()
        });
    }

    /// The message of the error a request must fail with.
    fn request_error(&mut self, method: &str, params: Value) -> String {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.send(Request::new(id.clone(), method.to_string(), params).into());
        loop {
            match self.receive() {
                Message::Response(response) if response.id == id => {
                    match response.response_result {
                        Ok(result) => panic!("{method} answered {result}"),
                        Err(error) => return error.message,
                    }
                }
                Message::Notification(note) => self.notifications.push(note),
                _ => {}
            }
        }
    }

    /// `{textDocument, position}` at the first character of `marker` (plus `shift`)
    /// in the file.
    fn at(&self, relative: &str, marker: &str, shift: usize) -> Value {
        let text = self.text(relative);
        let offset = text
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} in {relative}"));
        let (line, character) = position_of(&text, offset + shift);
        json!({"textDocument": {"uri": self.uri(relative)},
               "position": {"line": line, "character": character}})
    }

    fn save(&mut self, relative: &str, text: &str) {
        write_later(&self.root.join(relative), text);
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didSave",
            json!({"textDocument": {"uri": uri}}),
        );
    }

    fn shutdown(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap();
    }
}

fn position_of(text: &str, offset: usize) -> (u32, u32) {
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |found| found + 1);
    (line, before[line_start..].encode_utf16().count() as u32)
}

fn start_of(location: &Value) -> (String, u64, u64) {
    let start = &location["range"]["start"];
    (
        location["uri"].as_str().unwrap().to_string(),
        start["line"].as_u64().unwrap(),
        start["character"].as_u64().unwrap(),
    )
}

fn definition_on_a_column_goes_one_hop_upstream() {
    let mut client = Client::started_and_ready("definition", &[]);
    let dim = "models/marts/dim_customer.sql";

    let at = client.at(dim, "n.customer_name_uc", 2);
    let found = client.request("textDocument/definition", at);
    let target = start_of(&found[0]);
    let stg = client.uri("models/staging/stg_customer_names.sql");
    let upstream_item = client
        .text("models/staging/stg_customer_names.sql")
        .lines()
        .nth(1)
        .unwrap()
        .find("upper(")
        .unwrap() as u64;
    assert_eq!(
        target,
        (stg, 1, upstream_item),
        "column of an ephemeral model"
    );

    let legacy = "models/staging/stg_customer_legacy.sql";
    let at = client.at(legacy, "legacy_flag", 0);
    let found = client.request("textDocument/definition", at);
    assert_eq!(
        start_of(&found[0]),
        (client.uri("models/sources.yml"), 25, 0),
        "source column: its line in the YAML"
    );

    let at = client.at(dim, "hub_customer')", 0);
    let found = client.request("textDocument/definition", at);
    let hub = client.uri("models/raw_vault/hub_customer.sql");
    assert_eq!(start_of(&found[0]), (hub, 0, 0), "ref(...) opens the model");

    let at = client.at(legacy, "'customer_legacy'", 1);
    let found = client.request("textDocument/definition", at);
    let sources = client.uri("models/sources.yml");
    assert_eq!(
        start_of(&found[0]),
        (sources, 21, 0),
        "source(...) opens the YAML entry"
    );
    client.shutdown();
}

/// The shape of a step computed by a macro in a CTE, read in the final select.
const MACRO_STEP_MODEL: &str = "with ranked as (
    select
        hub_customer_hkey,
        {{ row_rank('hub_customer_hkey', 'dv_cdc_ts') }} as version_nr
    from {{ ref('sat_customer_details') }}
)
select r.hub_customer_hkey, r.version_nr as latest_version
from ranked as r
";

fn definition_inside_macro_output_lands_on_the_macro_call() {
    let extra = [("models/marts/customer_versions.sql", MACRO_STEP_MODEL)];
    let mut client = Client::started_and_ready("macro_call", &extra);
    let versions = "models/marts/customer_versions.sql";
    let at = client.at(versions, "r.version_nr", 2);
    let found = client.request("textDocument/definition", at);
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(
        start_of(&found[0]),
        (client.uri(versions), 3, 11),
        "on `row_rank(`"
    );

    let at = client.at(versions, "row_rank", 0);
    let hover = client.request("textDocument/hover", at);
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(
        text.starts_with("**row_rank**(partition_by, order_by) · macro · ["),
        "{text}"
    );
    assert!(
        text.contains("row_number() over (partition by hub_customer_hkey"),
        "{text}"
    );
    let at = client.at(versions, "as version_nr", 4);
    let hover = client.request("textDocument/hover", at);
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(
        text.starts_with("**version_nr** · window · bigint\n"),
        "{text}"
    );
    assert!(
        text.contains("row_number() over (partition by hub_customer_hkey"),
        "{text}"
    );

    let names = "models/staging/stg_customer_names.sql";
    let at = client.at(names, "rn = 1", 0);
    let found = client.request("textDocument/definition", at);
    let sat = client.uri("models/raw_vault/sat_customer_details.sql");
    assert_eq!(
        start_of(&found[0]),
        (sat.clone(), 6, 7),
        "in another model too"
    );

    let sat_file = "models/raw_vault/sat_customer_details.sql";
    let at = client.at(sat_file, "s.customer_name", 2);
    let found = client.request("textDocument/definition", at);
    let sources = client.uri("models/sources.yml");
    assert_eq!(
        start_of(&found[0]),
        (sources.clone(), 16, 0),
        "through `select *`"
    );

    let at = client.at(sat_file, "'raw.sat_customer_details'", 1);
    let found = client.request("textDocument/definition", at);
    assert_eq!(
        start_of(&found[0]),
        (sources, 13, 0),
        "a dependency name in the list"
    );

    let at = client.at(sat_file, "row_rank", 0);
    let found = client.request("textDocument/definition", at);
    let macro_file = client.uri("macros/row_rank.sql");
    assert_eq!(
        start_of(&found[0]),
        (macro_file, 0, 0),
        "a macro call opens the macro"
    );
    client.shutdown();
}

fn references_list_downstream_uses() {
    let mut client = Client::started_and_ready("references", &[]);
    let dim = "models/marts/dim_customer.sql";
    let mut at = client.at(dim, "h.customer_bk", 2);
    at["context"] = json!({"includeDeclaration": false});
    let found = client.request("textDocument/references", at);
    let mut starts: Vec<(String, u64, u64)> =
        found.as_array().unwrap().iter().map(start_of).collect();
    starts.sort();
    let mut expected = vec![
        (client.uri("models/marts/all_customers.sql"), 0, 26),
        (client.uri(dim), 0, 30),
    ];
    expected.sort();
    assert_eq!(starts, expected);

    let at = client.at("models/raw_vault/sat_customer_details.sql", "rn\n", 0);
    let mut at = at;
    at["context"] = json!({"includeDeclaration": false});
    let found = client.request("textDocument/references", at);
    let names = client.uri("models/staging/stg_customer_names.sql");
    assert_eq!(start_of(&found[0]), (names, 3, 6), "a filter is a use too");
    client.shutdown();
}

fn hover_matches_the_golden_text() {
    let mut client = Client::started_and_ready("hover", &[]);
    let at = client.at("models/raw_vault/sat_customer_details.sql", "row_rank", 2);
    let hover = client.request("textDocument/hover", at);
    assert_eq!(hover["contents"]["kind"], "markdown");
    let expected = golden("hover_row_rank_call.md", &client.root);
    assert_eq!(hover["contents"]["value"].as_str().unwrap(), expected);
    client.shutdown();
}

fn hover_links_land_on_the_column_they_name() {
    let mut client = Client::started_and_ready("hover-links", &[]);
    let at = client.at("models/marts/dim_customer.sql", "n.customer_name_uc", 2);
    let hover = client.request("textDocument/hover", at);
    let text = hover["contents"]["value"].as_str().unwrap().to_string();
    // `[model.column](file:///...sql#L<line>,<character>)`, the first into a model file.
    let (name, link) = text
        .split("](")
        .zip(text.split("](").skip(1))
        .filter_map(|(before, after)| {
            let name = before.rsplit('[').next()?;
            Some((name, after.split(')').next()?))
        })
        .find(|(_, link)| link.contains(".sql#L") && link.contains(','))
        .unwrap_or_else(|| panic!("no link into a model in {text}"));
    let (uri, place) = link.split_once("#L").unwrap();
    let (line, character) = place.split_once(',').expect("a line and a character");
    let position = json!({"line": line.parse::<u32>().unwrap() - 1,
                          "character": character.parse::<u32>().unwrap() - 1});
    let there = client.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": position}),
    );
    let there = there["contents"]["value"].as_str().unwrap_or_default();
    let column = name.rsplit('.').next().unwrap();
    assert!(
        there.starts_with(&format!("**{column}**")),
        "{name} -> {there}"
    );
    client.shutdown();
}

const BROKEN_SQL: &str = "select hub_customer_hkey,\n    customer_bk +* 2 as doubled\nfrom {{ ref('hub_customer') }}\n";
const BROKEN_MACRO: &str = "{% macro broken_expr() %}1 +* 2{% endmacro %}\n";
const BROKEN_MACRO_MODEL: &str = "select hub_customer_hkey,\n    {{ broken_expr() }} as x\nfrom {{ ref('hub_customer') }}\n";
const DISABLED_MODEL: &str = "{{ config(enabled=false) }}\nselect 1 as one\n";
const BROKEN_JINJA: &str = "select hub_customer_hkey, {{ undefined_macro_x('a') }} as x\nfrom {{ ref('hub_customer') }}\n";

fn sql_error_is_reported_at_the_template_location() {
    let extra = [
        ("models/marts/broken_sql.sql", BROKEN_SQL),
        ("macros/broken_expr.sql", BROKEN_MACRO),
        ("models/marts/broken_macro.sql", BROKEN_MACRO_MODEL),
    ];
    let mut client = Client::started_and_ready("sql_error", &extra);

    let found = client.diagnostics_for("models/marts/broken_sql.sql");
    assert_eq!(found.len(), 1, "{found:?}");
    let start = &found[0]["range"]["start"];
    assert_eq!(
        (start["line"].as_u64(), start["character"].as_u64()),
        (Some(1), Some(16))
    );
    let message = found[0]["message"].as_str().unwrap();
    assert_eq!(message, "Something is missing after `+`.");

    let found = client.diagnostics_for("models/marts/broken_macro.sql");
    assert_eq!(found.len(), 1, "{found:?}");
    let start = &found[0]["range"]["start"];
    assert_eq!(
        (start["line"].as_u64(), start["character"].as_u64()),
        (Some(1), Some(4))
    );
    let message = found[0]["message"].as_str().unwrap();
    assert!(
        message.contains("in the SQL that `broken_expr()` renders to"),
        "{message}"
    );
    client.shutdown();
}

fn jinja_error_is_reported_at_the_template_location() {
    let extra = [
        ("models/marts/broken_jinja.sql", BROKEN_JINJA),
        ("models/marts/disabled_model.sql", DISABLED_MODEL),
        (
            "models/marts/stray_end.sql",
            "select 1 as one\n{% endfor %}\n",
        ),
    ];
    let mut client = Client::started_and_ready("jinja_error", &extra);
    let root = client.root.display().to_string();
    let disabled = "models/marts/disabled_model.sql";
    let found = client.diagnostics_for(disabled);
    assert_eq!(found[0]["severity"], 4, "a hint: {found:?}");
    let hover = client.request("textDocument/hover", client.at(disabled, "select", 0));
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("turned off in the project configuration"),
        "{text}"
    );
    let refused =
        client.request_refused("dbtS2/columnAt", client.at(disabled, "select", 0));
    assert_eq!(refused["reason"], "disabled");
    assert_eq!(refused["file"], disabled);

    let broken = "models/marts/broken_jinja.sql";
    let refused = client.request_refused(
        "dbtS2/compiledSql",
        json!({"textDocument": {"uri": client.uri(broken)}}),
    );
    assert_eq!(refused["reason"], "notCompiled");
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("undefined_macro_x"), "{error}");

    let stray_end = "models/marts/stray_end.sql";
    let refused =
        client.request_refused("dbtS2/columnAt", client.at(stray_end, "select", 0));
    assert_eq!(refused["reason"], "loadFailed");
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("endfor"), "{error}");
    assert!(
        !refused["message"].as_str().unwrap().contains(&*root),
        "relative"
    );

    let refused = client.request_refused(
        "dbtS2/neighbourhood",
        json!({"textDocument": {"uri": client.uri("macros/row_rank.sql")}}),
    );
    assert_eq!(refused["reason"], "notInProject");

    let found = client.diagnostics_for("models/marts/broken_jinja.sql");
    assert_eq!(found.len(), 1, "{found:?}");
    let start = &found[0]["range"]["start"];
    assert_eq!(
        (start["line"].as_u64(), start["character"].as_u64()),
        (Some(0), Some(29))
    );
    let message = found[0]["message"].as_str().unwrap();
    assert_eq!(message, "There is no macro `undefined_macro_x`.");
    assert!(!message.contains("(in "), "{message}");
    client.shutdown();
}

fn status_goes_from_indexing_to_ready_with_counts_and_placeholders() {
    let mut client = Client::start("status", &[]);
    let indexing = client.wait_for_status("indexing");
    assert_eq!(indexing["connection"]["phase"], "offline");
    let ready = client.wait_for_status("ready");
    assert_eq!(ready["models"], 9);
    assert!(ready["columns"].as_u64().unwrap() > 20);
    assert!(ready["tracedShare"].as_f64().unwrap() > 0.9);
    let names: Vec<&str> = ready["placeholders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|placeholder| placeholder["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"S2_HOST"), "{names:?}");
    assert!(ready["staleFiles"].as_array().unwrap().is_empty());
    client.shutdown();
}

fn custom_requests_answer_from_the_snapshot() {
    let mut client = Client::started_and_ready("custom", &[]);
    let dim = "models/marts/dim_customer.sql";

    let at = client.at(dim, "h.customer_bk", 2);
    let column = client.request("dbtS2/columnAt", at);
    assert_eq!(column["kind"], "upstream");
    assert_eq!(
        column["columns"][0]["node"],
        "model.mini_vault.hub_customer"
    );
    assert_eq!(column["columns"][0]["column"], "customer_bk");

    let sat = "models/raw_vault/sat_customer_details.sql";
    let at = client.at(sat, "s.customer_email", 2);
    let column = client.request("dbtS2/columnAt", at);
    assert_eq!(column["kind"], "step");
    assert_eq!(column["columns"][0]["display"], "raw.sat_customer_details");

    let hub_bk = json!({"node": "model.mini_vault.hub_customer", "display": "hub_customer",
                        "column": "customer_bk"});
    let down = client.request(
        "dbtS2/traceLevel",
        json!({"column": hub_bk, "direction": "downstream"}),
    );
    let fed: Vec<(&str, &str)> = down["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| Some((item["model"].as_str()?, item["column"].as_str()?)))
        .collect();
    assert!(fed.contains(&("dim_customer", "customer_bk")), "{fed:?}");
    assert!(fed.contains(&("all_customers", "customer_bk")), "{fed:?}");
    assert_eq!(down["items"][0]["layer"], "analytics");
    let up = client.request(
        "dbtS2/traceLevel",
        json!({"column": hub_bk, "direction": "upstream"}),
    );
    assert_eq!(up["items"][0]["model"], "raw.hub_customer");
    assert_eq!(up["items"][0]["column"], "customer_bk");
    assert_eq!(up["items"][0]["expandable"], false);

    let graph = client.request(
        "dbtS2/neighbourhood",
        json!({"textDocument": {"uri": client.uri(dim)}}),
    );
    let nodes = graph["nodes"].as_array().unwrap();
    let centre = nodes.iter().find(|node| node["distance"] == 0).unwrap();
    assert_eq!(centre["columns"].as_array().unwrap().len(), 3);
    assert!(
        nodes
            .iter()
            .any(|node| node["display"] == "customer_profile")
    );
    let labels: Vec<&str> = graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edge| edge["label"].as_str().unwrap())
        .collect();
    assert!(
        labels.contains(&"copied") && labels.contains(&"join key"),
        "{labels:?}"
    );

    let narrowed = client.request(
        "dbtS2/neighbourhood",
        json!({"node": "dim_customer", "column": "customer_bk"}),
    );
    let centre = narrowed["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["distance"] == 0)
        .unwrap()
        .clone();
    let names: Vec<&str> = centre["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["customer_bk"], "only the picked column's path");

    let compiled = client.request(
        "dbtS2/compiledSql",
        json!({"textDocument": {"uri": client.uri(sat)}}),
    );
    let sql = compiled["sql"].as_str().unwrap();
    assert!(sql.contains("row_number() over"), "{sql}");
    assert_eq!(compiled["variants"], json!(["normal"]));

    let template = client.text(sat);
    let (line, character) =
        position_of(&template, template.find("s.customer_email").unwrap());
    let range = json!({"start": {"line": line, "character": character},
                       "end": {"line": line, "character": character + 16}});
    let to_compiled = client.request(
        "dbtS2/mapRange",
        json!({"textDocument": {"uri": client.uri(sat)}, "direction": "templateToCompiled",
               "range": range}),
    );
    assert_eq!(to_compiled["exact"], true);
    let compiled_range = to_compiled["ranges"][0].clone();
    let back = client.request(
        "dbtS2/mapRange",
        json!({"textDocument": {"uri": client.uri(sat)}, "direction": "compiledToTemplate",
               "range": compiled_range}),
    );
    assert_eq!(back["ranges"][0], range, "both ways");

    let behind_wrapper = "h.customer_bk";
    let compiled = client.request(
        "dbtS2/compiledSql",
        json!({"textDocument": {"uri": client.uri(dim)}}),
    );
    let shown = compiled["sql"].as_str().unwrap();
    assert!(shown.contains("select * from ("), "wrapped: {shown}");
    assert!(!shown.contains("EPHEMERAL"), "{shown}");
    let template = client.text(dim);
    let (line, character) =
        position_of(&template, template.find(behind_wrapper).unwrap());
    let range = json!({"start": {"line": line, "character": character},
                       "end": {"line": line, "character": character + 13}});
    let to_compiled = client.request(
        "dbtS2/mapRange",
        json!({"textDocument": {"uri": client.uri(dim)}, "direction": "templateToCompiled",
               "range": range}),
    );
    assert_eq!(to_compiled["exact"], true);
    let compiled_range = to_compiled["ranges"][0].clone();
    let at = |position: &Value| {
        let line = position["line"].as_u64().unwrap() as usize;
        let before: usize = shown.split_inclusive('\n').take(line).map(str::len).sum();
        before + position["character"].as_u64().unwrap() as usize
    };
    let (start, end) = (at(&compiled_range["start"]), at(&compiled_range["end"]));
    assert_eq!(&shown[start..end], behind_wrapper, "in the shown SQL");
    let back = client.request(
        "dbtS2/mapRange",
        json!({"textDocument": {"uri": client.uri(dim)}, "direction": "compiledToTemplate",
               "range": compiled_range}),
    );
    assert_eq!(back["ranges"][0], range, "both ways behind the wrapper");

    let coverage = client.request("dbtS2/coverage", Value::Null);
    assert_eq!(coverage["models"], 9);
    assert!(coverage["tracedShare"].as_f64().unwrap() > 0.9);
    client.shutdown();
}

fn impact_report_matches_the_golden_text() {
    let mut client = Client::started_and_ready("impact", &[]);
    let column = json!({"node": "model.mini_vault.hub_customer", "display": "hub_customer",
                        "column": "hub_customer_hkey"});
    let report = client.request("dbtS2/impactReport", json!({"column": column}));
    let expected = golden("impact_hub_customer_hkey.md", &client.root);
    assert_eq!(report["markdown"].as_str().unwrap(), expected);
    assert_eq!(report["valueFlowColumns"], 3);
    assert_eq!(report["rowUseModels"], 2);
    client.shutdown();
}

fn reindex_and_install_packages_reload_the_project() {
    let mut client = Client::started_and_ready("reindex", &[]);
    assert_eq!(client.request("dbtS2/reindex", Value::Null), Value::Null);
    client.wait_for_status("indexing");
    client.wait_for_status("ready");
    assert_eq!(
        client.request("dbtS2/installPackages", Value::Null),
        Value::Null
    );
    client.wait_for_status("indexing");
    let ready = client.wait_for_status("ready");
    assert_eq!(ready["models"], 9);
    client.shutdown();
}

fn saving_an_edit_refreshes_the_lineage() {
    let mut client = Client::started_and_ready("edit", &[]);
    let dim = "models/marts/dim_customer.sql";
    let edited = client.text(dim).replace(
        "n.customer_name_uc\n",
        "n.customer_name_uc, h.customer_bk as bk_copy\n",
    );
    client.save(dim, &edited);
    client.wait_for_status("ready");
    let at = client.at(dim, "bk_copy", 0);
    let column = client.request("dbtS2/columnAt", at);
    assert_eq!(column["kind"], "output");
    assert_eq!(column["columns"][0]["column"], "bk_copy");
    let at = client.at(dim, "h.customer_bk as", 2);
    let found = client.request("textDocument/definition", at);
    assert_eq!(
        found[0]["uri"],
        client.uri("models/raw_vault/hub_customer.sql")
    );
    client.shutdown();
}

fn a_broken_model_keeps_the_last_good_lineage_marked_stale() {
    let mut client = Client::started_and_ready("broken", &[]);
    let dim = "models/marts/dim_customer.sql";
    let good = client.text(dim);
    let broken = good.replace("n.customer_name_uc", "{{ undefined_macro_x() }}");
    client.save(dim, &broken);
    let stale = client.wait_for_status("stale");
    assert_eq!(stale["staleFiles"], json!([dim]));
    let found = client.diagnostics_for(dim);
    assert_eq!(found.len(), 1, "{found:?}");

    let hub_bk = json!({"node": "model.mini_vault.hub_customer", "display": "hub_customer",
                        "column": "customer_bk"});
    let down = client.request(
        "dbtS2/traceLevel",
        json!({"column": hub_bk, "direction": "downstream"}),
    );
    assert_eq!(down["stale"], true);
    let kept =
        down["items"].as_array().unwrap().iter().any(|item| {
            item["model"] == "dim_customer" && item["column"] == "customer_bk"
        });
    assert!(kept, "the last good lineage of dim_customer is kept");

    client.save(dim, &good);
    client.wait_for_status("ready");
    let found = client.diagnostics_for(dim);
    assert!(found.is_empty(), "{found:?}");
    client.shutdown();
}

/// Saves `broken`, expects one error at `at` (0-based line, character) naming
/// `mentions`, with the last good lineage kept and marked stale; then restores the
/// file and expects the error gone and the lineage fresh.
fn break_and_fix(
    client: &mut Client,
    relative: &str,
    broken: &str,
    at: (u64, u64),
    mentions: &str,
) {
    let good = client.text(relative);
    client.save(relative, broken);
    let stale = client.wait_for_status("stale");
    let stale_files = stale["staleFiles"].as_array().unwrap();
    assert!(stale_files.contains(&json!(relative)), "{stale}");
    let found = client.diagnostics_for(relative);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["severity"], 1, "an error: {found:?}");
    let start = &found[0]["range"]["start"];
    assert_eq!(
        (start["line"].as_u64(), start["character"].as_u64()),
        (Some(at.0), Some(at.1)),
        "{found:?}"
    );
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.contains(mentions), "{message}");

    client.save(relative, &good);
    client.wait_for_status("ready");
    let found = client.diagnostics_for(relative);
    assert!(found.is_empty(), "{found:?}");
}

fn template_syntax_errors_are_reported_where_dbt_found_them() {
    let mut client = Client::started_and_ready("template_syntax", &[]);
    let leaf = "models/marts/all_customers.sql";
    let stray_end = format!("select 1 as one\n{{% endfor %}}\n{}", client.text(leaf));
    break_and_fix(&mut client, leaf, &stray_end, (1, 0), "endfor");

    // Has a dependent, so dbt stops instead of dropping the file; without a position
    // from dbt, an unclosed block is reported on the last line.
    let dim = "models/marts/dim_customer.sql";
    let unclosed = format!("{{% if true %}}\n{}", client.text(dim));
    break_and_fix(&mut client, dim, &unclosed, (3, 0), "end of input");
    let hub_bk = json!({"node": "model.mini_vault.hub_customer", "display": "hub_customer",
                        "column": "customer_bk"});
    let down = client.request(
        "dbtS2/traceLevel",
        json!({"column": hub_bk, "direction": "downstream"}),
    );
    assert_eq!(down["stale"], false);
    client.shutdown();
}

fn undefined_macro_is_reported_at_the_call() {
    let mut client = Client::started_and_ready("undefined_macro", &[]);
    let dim = "models/marts/dim_customer.sql";
    let broken = client
        .text(dim)
        .replace("n.customer_name_uc", "{{ undefined_macro_x() }}");
    break_and_fix(&mut client, dim, &broken, (0, 46), "undefined_macro_x");
    client.shutdown();
}

fn ref_to_a_missing_model_is_reported_at_the_ref() {
    let mut client = Client::started_and_ready("missing_ref", &[]);
    let dim = "models/marts/dim_customer.sql";
    let broken = client
        .text(dim)
        .replace("ref('stg_customer_names')", "ref('no_such_model')");
    break_and_fix(&mut client, dim, &broken, (2, 10), "no_such_model");
    client.shutdown();
}

fn invalid_properties_yaml_is_reported_in_the_yaml_file() {
    let mut client = Client::started_and_ready("invalid_yaml", &[]);
    let sources = "models/sources.yml";
    let broken = client.text(sources).replacen(
        "  - name: raw\n",
        "  - name: raw\n   bad: [\n",
        1,
    );
    break_and_fix(&mut client, sources, &broken, (4, 3), "YAML error");
    client.shutdown();
}

fn a_project_that_does_not_load_shows_the_error_in_the_file() {
    let dim = "models/marts/dim_customer.sql";
    let good = std::fs::read_to_string(fixture().join(dim)).unwrap();
    let unclosed = format!("{{% if true %}}\n{good}");
    let mut client = Client::start("does_not_load", &[(dim, unclosed.as_str())]);
    let failed = client.wait_for_status("error");
    let message = failed["message"].as_str().unwrap();
    assert!(message.contains(dim), "{message}");
    let found = client.diagnostics_for(dim);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["range"]["start"]["line"], 3, "{found:?}");
    client.shutdown();
}

fn live_shop() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop")
}

fn lint_vault() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lint_vault")
}

/// A ready session on a copy of `lint_vault`.
fn start_lint_vault(
    name: &str,
    extra_files: &[(&str, &str)],
    more_options: Value,
) -> Client {
    let mut client = Client::start_on(&lint_vault(), name, extra_files, more_options);
    client.wait_for_status("ready");
    client
}

/// The fenced blocks of a section of the lint goldens.
fn lint_golden_blocks(name: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/lint/goldens/messages.md");
    let text = std::fs::read_to_string(path).unwrap();
    let section = text.split(&format!("\n## {name}\n")).nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

#[derive(Debug)]
struct GoldenFinding {
    file: String,
    line: u64,
    column: u64,
    severity: String,
    rule: String,
    message: String,
}

/// The findings of the golden `lint-output`.
fn golden_findings() -> Vec<GoldenFinding> {
    let block = lint_golden_blocks("lint-output").remove(0);
    let lines: Vec<&str> = block.lines().collect();
    let mut findings = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with(' ') || !line.contains(".yml:") && !line.contains(".sql:") {
            continue;
        }
        let parts: Vec<&str> = line.split("  ").collect();
        let mut place = parts[0].rsplitn(3, ':');
        let column = place.next().unwrap().parse().unwrap();
        let line_number = place.next().unwrap().parse().unwrap();
        findings.push(GoldenFinding {
            file: place.next().unwrap().to_string(),
            line: line_number,
            column,
            severity: parts[1].to_string(),
            rule: parts[2].to_string(),
            message: lines[index + 1].trim().to_string(),
        });
    }
    findings
}

fn is_lint_diagnostic(diagnostic: &Value) -> bool {
    diagnostic["code"]
        .as_str()
        .is_some_and(|code| s2_lint::Rule::parse(code).is_some())
}

/// The latest lint diagnostics of the file, waiting for them if needed.
fn lint_diagnostics(client: &mut Client, relative: &str) -> Vec<Value> {
    client
        .diagnostics_for(relative)
        .into_iter()
        .filter(is_lint_diagnostic)
        .collect()
}

fn start_position(diagnostic: &Value) -> (u64, u64) {
    let start = &diagnostic["range"]["start"];
    (
        start["line"].as_u64().unwrap(),
        start["character"].as_u64().unwrap(),
    )
}

fn find_rule<'a>(diagnostics: &'a [Value], rule: &str) -> Option<&'a Value> {
    diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == rule)
}

const LOST: &str = "models/marts/customer_orders_lost.sql";
const MARTS_YAML: &str = "models/marts/_marts.yml";
const SAT_ORDER_IN_FULL: &str = "sat_order as (select * from {{ ref('sat_order') }})";

/// Line 9 of `customer_orders_lost` reads `sat_order` in full.
fn fix_lost_model(client: &mut Client) {
    let text = client.text(LOST);
    let fixed = text.replace(
        "{{ import_chunked('sat_order', 'hub_order_hkey') }}",
        SAT_ORDER_IN_FULL,
    );
    assert_ne!(fixed, text);
    client.save(LOST, &fixed);
    client.wait_for_status("ready");
}

fn lint_findings_are_published_on_sql_and_yaml_files() {
    let mut client = start_lint_vault("lint-published", &[], json!({}));
    let goldens = golden_findings();
    assert_eq!(goldens.len(), 15);
    let mut files: Vec<&str> =
        goldens.iter().map(|golden| golden.file.as_str()).collect();
    files.dedup();
    for file in files {
        let found = lint_diagnostics(&mut client, file);
        let expected: Vec<&GoldenFinding> = goldens
            .iter()
            .filter(|golden| golden.file == file)
            .collect();
        assert_eq!(found.len(), expected.len(), "{file}: {found:#?}");
        for golden in expected {
            let at = (golden.line - 1, golden.column - 1);
            let diagnostic = found
                .iter()
                .find(|found| {
                    found["code"] == golden.rule.as_str() && start_position(found) == at
                })
                .unwrap_or_else(|| panic!("{golden:?} in {found:#?}"));
            assert_eq!(diagnostic["message"], golden.message.as_str());
            assert_eq!(diagnostic["source"], "dbt S2");
        }
    }
    client.shutdown();
}

fn hint_findings_are_published_as_information() {
    let mut client = start_lint_vault("lint-severity", &[], json!({}));
    for golden in golden_findings() {
        let expected = match golden.severity.as_str() {
            "error" => 1,
            "warning" => 2,
            _ => 3,
        };
        let found = lint_diagnostics(&mut client, &golden.file);
        let diagnostic = find_rule(&found, &golden.rule).unwrap();
        assert_eq!(diagnostic["severity"], expected, "{golden:?}");
    }
    client.shutdown();
}

fn related_places_become_related_information() {
    let mut client = start_lint_vault("lint-related", &[], json!({}));
    let found = lint_diagnostics(&mut client, LOST);
    let join = find_rule(&found, "chunk-join").unwrap();
    let line = client.text(LOST).lines().nth(15).unwrap().len() as u64;
    let end = &join["range"]["end"];
    assert_eq!(
        (end["line"].as_u64(), end["character"].as_u64()),
        (Some(15), Some(line))
    );
    let related: Vec<(String, u64, u64, String)> = join["relatedInformation"]
        .as_array()
        .unwrap()
        .iter()
        .map(|related| {
            let (uri, line, character) = start_of(&related["location"]);
            (
                uri,
                line,
                character,
                related["message"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let uri = client.uri(LOST);
    assert_eq!(
        related,
        [
            (
                uri.clone(),
                8,
                0,
                "`sat_order` is filtered here".to_string()
            ),
            (uri, 6, 4, "`links` is filtered here".to_string()),
        ]
    );
    client.shutdown();
}

fn a_fixed_model_clears_its_lint_diagnostic() {
    let mut client = start_lint_vault("lint-fixed-model", &[], json!({}));
    assert!(find_rule(&lint_diagnostics(&mut client, LOST), "chunk-join").is_some());
    fix_lost_model(&mut client);
    let found = client.diagnostics_for(LOST);
    assert!(found.is_empty(), "{found:#?}");
    client.shutdown();
}

fn a_fixed_setting_clears_the_diagnostic_on_the_yaml_file() {
    let mut client = start_lint_vault("lint-fixed-setting", &[], json!({}));
    assert_eq!(lint_diagnostics(&mut client, MARTS_YAML).len(), 6);
    let fixed = client
        .text(MARTS_YAML)
        .replace("shard_key: customer_hkey", "shard_key: hub_customer_hkey");
    client.save(MARTS_YAML, &fixed);
    client.wait_for_status("ready");
    let found = lint_diagnostics(&mut client, MARTS_YAML);
    assert!(find_rule(&found, "key-column").is_none(), "{found:#?}");
    assert_eq!(found.len(), 5, "{found:#?}");
    client.shutdown();
}

fn yaml_load_problems_and_lint_findings_share_a_file() {
    let mut client = start_lint_vault("lint-load-problem", &[], json!({}));
    let broken = format!(
        "{}  - name: broken_entry\n    bad: [\n",
        client.text(MARTS_YAML)
    );
    client.forget_diagnostics(MARTS_YAML);
    client.save(MARTS_YAML, &broken);
    client.wait_for_status("stale");
    let found = client.diagnostics_for(MARTS_YAML);
    assert!(
        found.iter().any(|diagnostic| diagnostic["code"] == "load"),
        "{found:#?}"
    );
    assert!(find_rule(&found, "key-column").is_some(), "{found:#?}");
    client.shutdown();
}

fn disabled_rules_are_not_published() {
    let disabled = json!({"dbtS2.lint.disabledRules": ["chunk-join", "no-such-rule"]});
    let options = json!({"rules": {"user": disabled, "workspace": {}}});
    let mut client = start_lint_vault("lint-disabled", &[], options);
    assert_eq!(lint_diagnostics(&mut client, MARTS_YAML).len(), 6);
    let lost = client.uri(LOST);
    let published_on_lost = client.notifications.iter().any(|note| {
        note.method == "textDocument/publishDiagnostics"
            && note.params["uri"] == lost.as_str()
    });
    assert!(!published_on_lost, "the file has nothing else to show");
    let named = client
        .notifications
        .iter()
        .filter(|note| note.method == "window/logMessage")
        .filter(|note| {
            note.params["message"]
                .as_str()
                .unwrap_or_default()
                .contains("no-such-rule")
        })
        .count();
    assert_eq!(named, 1);
    client.shutdown();
}

fn lint_options_change_without_a_restart() {
    let mut client = start_lint_vault("lint-options", &[], json!({}));
    assert!(find_rule(&lint_diagnostics(&mut client, LOST), "chunk-join").is_some());
    client.forget_diagnostics(LOST);
    client.notify(
        "dbtS2/rulesOptions",
        json!({"user": {}, "workspace": {"dbtS2.lint.disabledRules": ["chunk-join"]}}),
    );
    assert!(lint_diagnostics(&mut client, LOST).is_empty());
    client.forget_diagnostics(LOST);
    client.notify("dbtS2/rulesOptions", json!({"user": {}, "workspace": {}}));
    assert!(find_rule(&lint_diagnostics(&mut client, LOST), "chunk-join").is_some());
    let reindexed = client.notifications.iter().any(|note| {
        note.method == "dbtS2/status" && note.params["phase"] == "indexing"
    });
    assert!(!reindexed, "nothing is compiled again");
    client.shutdown();
}

fn chunk_plan_is_answered_for_a_chunked_model() {
    let mut client = start_lint_vault("chunk-plan", &[], json!({}));
    let uri = client.uri("models/marts/customer_orders.sql");
    let plan = client.request("dbtS2/chunkPlan", json!({"uri": uri}));
    assert_eq!(plan["model"], "customer_orders");
    assert_eq!(plan["notChunked"], Value::Null);
    let summary = lint_golden_blocks("chunk-plan").remove(0);
    assert_eq!(plan["summary"], summary.lines().next().unwrap());
    assert_eq!(plan["lens"], lint_golden_blocks("chunk-lens")[0].as_str());
    let pick = lint_golden_blocks("chunk-lens-pick").remove(0);
    let mut pick_lines = pick.lines();
    assert_eq!(plan["pickTitle"], pick_lines.next().unwrap());
    let checked = lint_golden_blocks("chunk-lens-pick-checked");
    assert_eq!(plan["checked"], checked[0].as_str());
    let inputs: Vec<String> = plan["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| {
            let name = input["name"].as_str().unwrap();
            format!("{name:<24}{}", input["detail"].as_str().unwrap())
        })
        .collect();
    assert_eq!(inputs, pick_lines.collect::<Vec<_>>());
    let first = &plan["inputs"][0];
    assert_eq!(first["uri"], uri.as_str());
    assert_eq!(first["range"]["start"], json!({"line": 1, "character": 26}));
    assert_eq!(first["range"]["end"], json!({"line": 1, "character": 38}));

    let lost = client.request("dbtS2/chunkPlan", json!({"uri": client.uri(LOST)}));
    assert_eq!(lost["checked"], checked[1].as_str());
    let macro_file = client.uri("macros/import_chunked.sql");
    let none = client.request("dbtS2/chunkPlan", json!({"uri": macro_file}));
    assert_eq!(none, Value::Null);
    client.shutdown();
}

fn chunk_plan_of_an_unchunked_model_says_so() {
    let mut client = start_lint_vault("chunk-plan-none", &[], json!({}));
    let uri = client.uri("models/marts/dim_customer.sql");
    let plan = client.request("dbtS2/chunkPlan", json!({"uri": uri}));
    let golden = lint_golden_blocks("chunk-plan-none").remove(0);
    assert_eq!(plan["notChunked"], golden.as_str());
    assert_eq!(plan["lens"], "");
    assert_eq!(plan["inputs"], json!([]));
    client.shutdown();
}

fn the_node_of_a_file_is_named_as_ref_takes_it() {
    let mut client = start_lint_vault("node-of-file", &[], json!({}));
    let model = client.uri("models/marts/dim_customer.sql");
    let found = client.request("dbtS2/nodeOfFile", json!({"uri": model}));
    assert_eq!(found["name"], "dim_customer");
    assert_eq!(found["kind"], "model");
    assert_eq!(found["node"], "model.lint_vault.dim_customer");
    let macro_file = client.uri("macros/import_chunked.sql");
    let none = client.request("dbtS2/nodeOfFile", json!({"uri": macro_file}));
    assert_eq!(none, Value::Null);
    let elsewhere =
        client.request("dbtS2/nodeOfFile", json!({"uri": "untitled:Untitled-1"}));
    assert_eq!(elsewhere, Value::Null);
    client.shutdown();
}

const INVOICES_MODEL: &str = "models/marts/invoice_totals.sql";
const SHOP_MACRO: &str = "macros/shop_orders.sql";

/// A model that reads a table by hand that no source declares, and a macro that calls a
/// source no YAML declares (a call in a model would stop the project from loading).
fn start_with_undeclared_sources(name: &str) -> Client {
    let reads = "select invoice_id, amount\nfrom raw_vault.invoices\n";
    let call = "{% macro read_shop_orders() %}select * from {{ source('shop', 'orders') }}{% endmacro %}\n";
    start_lint_vault(
        name,
        &[(INVOICES_MODEL, reads), (SHOP_MACRO, call)],
        json!({}),
    )
}

fn range_of_text(text: &str, needle: &str) -> Value {
    let start = text.find(needle).unwrap();
    let (line, character) = position_of(text, start);
    let (end_line, end_character) = position_of(text, start + needle.len());
    json!({"start": {"line": line, "character": character},
           "end": {"line": end_line, "character": end_character}})
}

fn the_sources_no_yaml_declares_are_listed_and_declared_in_a_preview() {
    let mut client = start_with_undeclared_sources("missing-sources");
    let found = client.request("dbtS2/missingSources", json!({}));
    let items = found["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{found}");
    let call = &items[0];
    assert_eq!(call["kind"], "undeclaredCall");
    assert_eq!(call["source"], "shop");
    assert_eq!(call["table"], "orders");
    assert_eq!(call["database"], Value::Null);
    assert_eq!(call["readers"], 1);
    assert_eq!(call["suggestedFile"], Value::Null);
    assert_eq!(call["knownColumns"], 0);
    assert_eq!(call["readBy"][0]["uri"], client.uri(SHOP_MACRO));
    assert_eq!(
        call["readBy"][0]["range"],
        range_of_text(&client.text(SHOP_MACRO), "source('shop', 'orders')")
    );
    let table = &items[1];
    assert_eq!(table["kind"], "handWrittenTable");
    assert_eq!(table["source"], "raw");
    assert_eq!(table["table"], "invoices");
    assert_eq!(table["database"], "raw_vault");
    assert_eq!(table["readers"], 1);
    assert_eq!(table["suggestedFile"], "models/sources.yml");
    assert_eq!(table["readBy"][0]["uri"], client.uri(INVOICES_MODEL));
    assert_eq!(
        table["readBy"][0]["range"],
        range_of_text(&client.text(INVOICES_MODEL), "raw_vault.invoices")
    );
    assert_eq!(
        found["sourceFiles"],
        json!([{"file": "models/sources.yml", "sources": ["raw"]}])
    );
    assert_eq!(found["newFile"], "models/sources.yml");

    let saved = client.text("models/sources.yml");
    let planned = client.request(
        "dbtS2/planSources",
        json!({"items": [
            {"source": "raw", "table": "invoices", "database": "raw_vault",
             "file": "models/sources.yml"},
            {"source": "shop", "table": "orders", "file": "models/shop.yml"},
        ]}),
    );
    assert_eq!(planned["outcome"], "changes");
    assert_eq!(planned["message"], "Declared 2 tables in 2 files.");
    assert_eq!(
        planned["files"],
        json!([
            client.uri("models/sources.yml"),
            client.uri("models/shop.yml")
        ])
    );
    let operations = planned["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 3, "{planned}");
    assert_eq!(
        operations[0]["textDocument"]["uri"],
        client.uri("models/sources.yml")
    );
    assert_eq!(operations[0]["edits"][0]["annotationId"], "dbt-s2-change");
    let written = operations[0]["edits"][0]["newText"].as_str().unwrap();
    assert!(written.ends_with("      - name: invoices\n"), "{written:?}");
    assert_eq!(operations[1]["kind"], "create");
    assert_eq!(operations[1]["uri"], client.uri("models/shop.yml"));
    let created = operations[2]["edits"][0]["newText"].as_str().unwrap();
    assert_eq!(
        created,
        "version: 2\n\nsources:\n  - name: shop\n    tables:\n      - name: orders\n"
    );
    assert_eq!(
        planned["edit"]["changeAnnotations"]["dbt-s2-change"]["needsConfirmation"],
        true
    );
    // Nothing is written: the editor makes the edit.
    assert_eq!(client.text("models/sources.yml"), saved);
    assert!(!client.root.join("models/shop.yml").exists());
    client.shutdown();
}

fn planning_sources_refuses_a_place_it_cannot_write_and_never_writes() {
    let mut client = start_with_undeclared_sources("plan-sources-refused");
    let outside = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "invoices", "file": "macros/sources.yml"}]}),
    );
    assert_eq!(outside["outcome"], "refused");
    assert_eq!(
        outside["message"],
        "macros/sources.yml is not in a folder of models, where sources are declared."
    );
    assert_eq!(outside["edit"], Value::Null);
    assert_eq!(outside["files"], json!([]));
    let escaping = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "invoices", "file": "models/../../x.yml"}]}),
    );
    assert_eq!(escaping["outcome"], "refused");
    let declared = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "hub_customer", "file": "models/sources.yml"}]}),
    );
    assert_eq!(declared["outcome"], "refused");
    assert_eq!(
        declared["message"],
        "raw.hub_customer is declared already in models/sources.yml."
    );
    let nothing = client.request("dbtS2/planSources", json!({"items": []}));
    assert_eq!(nothing["outcome"], "nothing");
    assert_eq!(
        nothing["message"],
        "There is no table to declare as a source."
    );
    let linked = client.root.join("models/linked.yml");
    let elsewhere = client.root.parent().unwrap().join("elsewhere.yml");
    std::fs::write(&elsewhere, "version: 2\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
    let through_a_link = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "invoices", "file": "models/linked.yml"}]}),
    );
    assert_eq!(through_a_link["outcome"], "refused");
    assert_eq!(
        through_a_link["message"],
        "models/linked.yml is a link to a file outside the project, and dbt S2 does not write there."
    );
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "version: 2\n");
    client.shutdown();
}

fn the_tables_of_a_model_and_of_scratch_sql_are_written_as_calls() {
    let by_hand = "select h.hub_customer_hkey, s.customer_name\nfrom raw_vault.hub_customer as h\njoin analytics.sat_customer as s on s.hub_customer_hkey = h.hub_customer_hkey\njoin archive.old_orders as o on true\n";
    let model = "models/marts/by_hand.sql";
    let mut client =
        start_lint_vault("convert-to-model", &[(model, by_hand)], json!({}));
    let result =
        client.request("dbtS2/convertToModel", json!({"uri": client.uri(model)}));
    assert_eq!(result["outcome"], "changes", "{result}");
    assert_eq!(result["message"], "Wrote 2 tables as ref() or source().");
    assert_eq!(result["replaced"], 2);
    assert_eq!(result["unknownTables"], json!(["archive.old_orders"]));
    assert_eq!(result["text"], Value::Null);
    let operations = result["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 1, "{result}");
    let edits: Vec<(&str, &str)> = operations[0]["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            (
                edit["newText"].as_str().unwrap(),
                edit["annotationId"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        edits,
        [
            ("{{ source('raw', 'hub_customer') }}", "dbt-s2-change"),
            ("{{ ref('sat_customer') }}", "dbt-s2-change"),
        ]
    );
    assert_eq!(client.text(model), by_hand);

    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": "untitled:Untitled-1", "languageId": "sql",
                                "version": 1,
                                "text": "select h.hub_customer_hkey\nfrom raw_vault.hub_customer as h;\n"}}),
    );
    let scratch = client.request(
        "dbtS2/convertToModel",
        json!({"uri": "untitled:Untitled-1"}),
    );
    assert_eq!(scratch["outcome"], "changes", "{scratch}");
    assert_eq!(
        scratch["text"],
        "select h.hub_customer_hkey\nfrom {{ source('raw', 'hub_customer') }} as h\n"
    );
    assert_eq!(scratch["edit"], Value::Null);
    assert_eq!(scratch["replaced"], 1);
    assert_eq!(scratch["unknownTables"], json!([]));

    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": "untitled:Untitled-2", "languageId": "sql",
                                "version": 1, "text": "select 1;\nselect 2;\n"}}),
    );
    let two = client.request(
        "dbtS2/convertToModel",
        json!({"uri": "untitled:Untitled-2"}),
    );
    assert_eq!(two["outcome"], "refused");
    assert_eq!(
        two["message"],
        "A model is one select, and this has 2 statements."
    );
    assert_eq!(two["text"], Value::Null);
    let macro_file = client.request(
        "dbtS2/convertToModel",
        json!({"uri": client.uri("macros/import_chunked.sql")}),
    );
    assert_eq!(macro_file["outcome"], "refused");
    assert_eq!(
        macro_file["message"],
        "macros/import_chunked.sql is not a model of the project: Convert to dbt Model works on a model, or on SQL outside the project."
    );
    let plain = client.request(
        "dbtS2/convertToModel",
        json!({"uri": client.uri("models/marts/dim_customer.sql")}),
    );
    assert_eq!(plain["outcome"], "nothing", "{plain}");
    assert_eq!(
        plain["message"],
        "No table is written as ref() or source()."
    );
    client.shutdown();
}

fn an_unknown_table_with_nothing_near_is_offered_as_a_source() {
    let reads = "select old_id\nfrom archive.old_orders\n";
    let model = "models/marts/old_orders_copy.sql";
    let mut client =
        start_lint_vault("add-source-action", &[(model, reads)], json!({}));
    let hint = client
        .diagnostics_for(model)
        .into_iter()
        .find(|diagnostic| diagnostic["code"] == "unknown-table")
        .expect("a hint for the unknown table");
    assert_eq!(hint["severity"], 4);
    let actions = client.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": client.uri(model)}, "range": hint["range"],
               "context": {"diagnostics": [hint]}}),
    );
    let actions = actions.as_array().unwrap();
    let titles: Vec<&str> = actions
        .iter()
        .map(|action| action["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles[0], "Add archive.old_orders as a source…",
        "{titles:?}"
    );
    let action = &actions[0];
    assert_eq!(action["kind"], "quickfix");
    assert_eq!(action["command"]["command"], "dbtS2.addSource");
    assert_eq!(
        action["command"]["arguments"],
        json!(["archive.old_orders"])
    );
    assert_eq!(action["edit"], Value::Null);
    client.shutdown();
}

fn chunk_lenses(client: &mut Client, relative: &str) -> Vec<(u64, String, Value)> {
    let uri = client.uri(relative);
    let lenses = client.request(
        "textDocument/codeLens",
        json!({"textDocument": {"uri": uri}}),
    );
    lenses
        .as_array()
        .unwrap()
        .iter()
        .filter(|lens| lens["command"]["command"] != "dbtS2.buildModel")
        .map(|lens| {
            let command = &lens["command"];
            assert_eq!(command["command"], "dbtS2.showChunkPlan");
            assert_eq!(command["arguments"], json!([uri]));
            (
                lens["range"]["start"]["line"].as_u64().unwrap(),
                command["title"].as_str().unwrap().to_string(),
                command["arguments"].clone(),
            )
        })
        .collect()
}

fn chunk_lens_shows_offline_and_matches_the_golden() {
    let mut client = start_lint_vault("chunk-lens", &[], json!({}));
    let lens = lint_golden_blocks("chunk-lens");
    for (relative, golden) in [
        ("models/marts/customer_orders.sql", &lens[0]),
        (LOST, &lens[1]),
        ("models/marts/order_amounts.sql", &lens[2]),
    ] {
        let found = chunk_lenses(&mut client, relative);
        assert_eq!(found.len(), 1, "{relative}");
        assert_eq!(
            (found[0].0, found[0].1.as_str()),
            (0, golden.as_str()),
            "{relative}"
        );
    }
    assert!(chunk_lenses(&mut client, "models/marts/dim_customer.sql").is_empty());
    client.shutdown();
}

fn chunk_lens_follows_an_edit() {
    let mut client = start_lint_vault("chunk-lens-edit", &[], json!({}));
    assert_eq!(
        chunk_lenses(&mut client, LOST)[0].1,
        lint_golden_blocks("chunk-lens")[1]
    );
    fix_lost_model(&mut client);
    assert_eq!(
        chunk_lenses(&mut client, LOST)[0].1,
        "4 chunks · 2 inputs filtered on hub_customer_hkey · 1 read in full"
    );
    client.shutdown();
}

fn code_action_offers_the_explanation_of_a_lint_rule() {
    let mut client = start_lint_vault("lint-action", &[], json!({}));
    let found = lint_diagnostics(&mut client, LOST);
    let join = find_rule(&found, "chunk-join").unwrap().clone();
    let syntax = json!({"range": join["range"], "message": "SQL syntax error", "code": "sql",
                        "source": "dbt S2"});
    let actions = client.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": client.uri(LOST)}, "range": join["range"],
               "context": {"diagnostics": [join, syntax]}}),
    );
    let actions = actions.as_array().unwrap();
    // The explanation, then the two ways to turn the rule off.
    let titles: Vec<&str> = actions
        .iter()
        .map(|action| action["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            lint_golden_blocks("explain-action")[0].as_str(),
            "Turn off chunk-join for this project (dbt_s2.yml)",
            "Turn off chunk-join in this workspace's settings"
        ],
        "{actions:#?}"
    );
    let action = &actions[0];
    assert_eq!(action["kind"], "quickfix");
    assert_eq!(action["command"]["command"], "dbtS2.explainRule");
    assert_eq!(action["command"]["arguments"], json!(["chunk-join"]));
    assert_eq!(action["edit"], Value::Null);
    client.shutdown();
}

fn explain_rule_answers_the_golden_text() {
    let mut client = start_lint_vault("lint-explain", &[], json!({}));
    let explained = client.request("dbtS2/explainRule", json!({"rule": "chunk-join"}));
    assert_eq!(explained["rule"], "chunk-join");
    // The explanation of the rule, then its state in the project and the place that named it.
    let ending = "In lint_vault, `chunk-join` is on, as built in: no place names it.";
    assert_eq!(
        explained["text"],
        format!("{}\n\n{ending}", lint_golden_blocks("explain")[0])
    );
    let error =
        client.request_error("dbtS2/explainRule", json!({"rule": "chunk-joins"}));
    assert!(
        error.contains("the rules are: chunk-join, chunk-repeat, chunk-group"),
        "{error}"
    );
    client.shutdown();
}

const CHUNK_WHERE_AFTER_WHERE: &str = "{{ config(materialized='table', chunks=4) }}
select hub_customer_hkey
from {{ ref('hub_customer') }}
where hub_customer_hkey is not null
{{ chunk_where('hub_customer_hkey') }}
";

/// Without an alias the parser takes the `and` for the table's alias and stumbles later.
const CHUNK_AND_WITHOUT_WHERE: &str = "{{ config(materialized='table', chunks=4) }}
select hub_customer_hkey
from {{ ref('hub_customer') }}
{{ chunk_and('hub_customer_hkey') }}
";

fn misplaced_chunk_where_gets_the_chunk_and_hint() {
    let extra = [
        ("models/marts/where_twice.sql", CHUNK_WHERE_AFTER_WHERE),
        ("models/marts/and_alone.sql", CHUNK_AND_WITHOUT_WHERE),
    ];
    let mut client = start_lint_vault("chunk-misplaced", &extra, json!({}));
    let hints = lint_golden_blocks("chunk-macro-misplaced");
    for (relative, hint, line) in [
        ("models/marts/where_twice.sql", &hints[0], 4),
        ("models/marts/and_alone.sql", &hints[1], 3),
    ] {
        let found = client.diagnostics_for(relative);
        let syntax = found
            .iter()
            .find(|diagnostic| diagnostic["code"] == "sql-syntax")
            .unwrap_or_else(|| panic!("{relative}: {found:#?}"));
        let message = syntax["message"].as_str().unwrap();
        assert!(message.ends_with(hint.as_str()), "{relative}: {message}");
        assert_eq!(start_position(syntax), (line, 0), "{relative}");
    }
    client.shutdown();
}

impl Client {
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

    fn close(&mut self, relative: &str) {
        let uri = self.uri(relative);
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        );
    }

    /// The diagnostics published for this version of the open file.
    fn diagnostics_of_version(&mut self, relative: &str, version: i32) -> Vec<Value> {
        let uri = self.uri(relative);
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let found = self.notifications.iter().rev().find(|note| {
                note.method == "textDocument/publishDiagnostics"
                    && note.params["uri"] == uri.as_str()
                    && note.params["version"] == version
            });
            if let Some(note) = found {
                return note.params["diagnostics"].as_array().unwrap().clone();
            }
            assert!(
                Instant::now() < deadline,
                "no diagnostics of version {version}"
            );
            if let Message::Notification(note) = self.receive() {
                self.notifications.push(note);
            }
        }
    }

    /// Diagnostics published for this version that `wanted` accepts: those of the
    /// last analysis, moved to this version, may come first.
    fn wait_for_diagnostics_of_version(
        &mut self,
        relative: &str,
        version: i32,
        wanted: impl Fn(&[Value]) -> bool,
    ) -> Vec<Value> {
        loop {
            let found = self.diagnostics_of_version(relative, version);
            if wanted(&found) {
                return found;
            }
            self.forget_diagnostics(relative);
        }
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
            if let Message::Notification(note) = self.receive() {
                self.notifications.push(note);
            }
        }
    }

    /// The versions of the diagnostics published for the file so far.
    fn published_versions(&self, relative: &str) -> Vec<Value> {
        let uri = self.uri(relative);
        self.notifications
            .iter()
            .filter(|note| {
                note.method == "textDocument/publishDiagnostics"
                    && note.params["uri"] == uri.as_str()
            })
            .map(|note| note.params["version"].clone())
            .collect()
    }

    /// The saved file's last published diagnostics; none when none were published.
    fn saved_diagnostics(&self, relative: &str) -> Vec<Value> {
        let uri = self.uri(relative);
        self.notifications
            .iter()
            .rev()
            .find(|note| {
                note.method == "textDocument/publishDiagnostics"
                    && note.params["uri"] == uri.as_str()
            })
            .map(|note| note.params["diagnostics"].as_array().unwrap().clone())
            .unwrap_or_default()
    }

    /// `{textDocument, position}` at `marker` (plus `shift`) in `text`, the text on
    /// screen of the file.
    fn at_text(&self, relative: &str, text: &str, marker: &str, shift: usize) -> Value {
        let offset = text
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} in {text}"));
        let (line, character) = position_of(text, offset + shift);
        json!({"textDocument": {"uri": self.uri(relative)},
               "position": {"line": line, "character": character}})
    }

    fn hover_text(&mut self, at: Value) -> Option<String> {
        let hover = self.request("textDocument/hover", at);
        hover["contents"]["value"].as_str().map(str::to_string)
    }

    /// Asks until the hover at `marker` in `text` answers.
    fn wait_for_hover(&mut self, relative: &str, text: &str, marker: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let at = self.at_text(relative, text, marker, 1);
            if let Some(found) = self.hover_text(at) {
                return found;
            }
            assert!(Instant::now() < deadline, "no hover on {marker}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

const DIM: &str = "models/marts/dim_customer.sql";
const JINJA_NOTE: &str =
    "_From before your last change: the Jinja of this file is not complete._";
const READING_NOTE: &str =
    "_From before your last change: the project is being read again._";

fn codes(diagnostics: &[Value]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn unsaved_text_is_analysed() {
    let mut client = Client::started_and_ready("typing-analysed", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    assert!(client.diagnostics_of_version(DIM, 1).is_empty());
    let typed = saved.replace("n.customer_name_uc", "n.customer_nmae_uc");
    client.change(DIM, 2, &typed);
    let found =
        client.wait_for_diagnostics_of_version(DIM, 2, |found| !found.is_empty());
    assert_eq!(codes(&found), ["unknown-column"], "{found:#?}");
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.contains("customer_nmae_uc"), "{message}");
    assert_eq!(client.text(DIM), saved, "nothing is saved");
    client.shutdown();
}

/// Every word of a file starts a hover.
fn gather_word_starts(text: &str) -> Vec<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut starts = Vec::new();
    let mut previous = ' ';
    for (offset, character) in text.char_indices() {
        if is_word(character) && !is_word(previous) {
            starts.push(offset);
        }
        previous = character;
    }
    starts
}

fn gather_model_files(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = vec![root.join("models")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "sql") {
                let relative = path.strip_prefix(root).unwrap();
                files.push(relative.display().to_string());
            }
        }
    }
    files.sort();
    files
}

/// Diagnostics, outline, lenses and every hover of each model file, saved and then
/// open with the same text.
fn answer_everything(client: &mut Client, relative: &str, text: &str) -> Vec<Value> {
    let uri = client.uri(relative);
    let mut answers = vec![
        client.request(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": uri}}),
        ),
        client.request(
            "textDocument/codeLens",
            json!({"textDocument": {"uri": uri}}),
        ),
    ];
    for offset in gather_word_starts(text) {
        let (line, character) = position_of(text, offset);
        let at = json!({"textDocument": {"uri": uri},
                        "position": {"line": line, "character": character}});
        answers.push(client.request("textDocument/hover", at.clone()));
        answers.push(client.request("textDocument/definition", at));
    }
    answers
}

/// What only an open model has: the findings of the house style, and its lens.
fn without_style_findings(diagnostics: Vec<Value>) -> Vec<Value> {
    diagnostics
        .into_iter()
        .filter(|diagnostic| {
            let code = diagnostic["code"].as_str().unwrap_or_default();
            s2_refactor::StyleRule::parse(code).is_none()
        })
        .collect()
}

fn without_style_lens(mut answers: Vec<Value>) -> Vec<Value> {
    if let Some(lenses) = answers.get_mut(1).and_then(Value::as_array_mut) {
        lenses.retain(|lens| {
            !lens["command"]["title"]
                .as_str()
                .is_some_and(|title| title.starts_with("House style"))
        });
    }
    answers
}

fn compare_open_with_saved(client: &mut Client) -> usize {
    let mut compared = 0;
    for relative in gather_model_files(&client.root) {
        let text = client.text(&relative);
        let saved_diagnostics = client.saved_diagnostics(&relative);
        let saved_answers = answer_everything(client, &relative, &text);
        client.open(&relative, &text);
        let open_diagnostics = client.diagnostics_of_version(&relative, 1);
        assert_eq!(
            without_style_findings(open_diagnostics),
            saved_diagnostics,
            "{relative}"
        );
        let open_answers = answer_everything(client, &relative, &text);
        assert_eq!(
            without_style_lens(open_answers),
            saved_answers,
            "{relative}"
        );
        client.close(&relative);
        compared += 1;
    }
    compared
}

fn a_buffer_equal_to_the_saved_file_answers_the_same() {
    let extra = [
        ("models/marts/broken_sql.sql", BROKEN_SQL),
        ("models/marts/broken_jinja.sql", BROKEN_JINJA),
        ("models/marts/customer_versions.sql", MACRO_STEP_MODEL),
    ];
    let mut client = Client::started_and_ready("typing-equal-mini", &extra);
    assert!(compare_open_with_saved(&mut client) >= 12);
    client.shutdown();
    let mut client = start_lint_vault("typing-equal-lint", &[], json!({}));
    assert!(compare_open_with_saved(&mut client) >= 18);
    client.shutdown();
    let live_shop =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop");
    let mut client = Client::start_on(&live_shop, "typing-equal-shop", &[], json!({}));
    client.wait_for_status("ready");
    assert!(compare_open_with_saved(&mut client) >= 9);
    client.shutdown();
}

fn hover_and_definition_answer_on_a_changed_line() {
    let mut client = Client::started_and_ready("typing-hover", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.diagnostics_of_version(DIM, 1);
    let typed = saved.replace(
        "n.customer_name_uc\n",
        "n.customer_name_uc as typed_name, h.customer_bk as typed_key\n",
    );
    client.change(DIM, 2, &typed);
    client.diagnostics_of_version(DIM, 2);
    let hover = client.wait_for_hover(DIM, &typed, "typed_key");
    assert!(hover.starts_with("**typed_key**"), "{hover}");
    let at = client.at_text(DIM, &typed, "n.customer_name_uc as typed_name", 2);
    let found = client.request("textDocument/definition", at);
    let stg = client.uri("models/staging/stg_customer_names.sql");
    assert_eq!(start_of(&found[0]).0, stg, "{found}");
    let at = client.at_text(DIM, &typed, "typed_name", 1);
    let mut references = at.clone();
    references["context"] = json!({"includeDeclaration": true});
    let found = client.request("textDocument/references", references);
    let line = typed
        .lines()
        .position(|line| line.contains("typed_name"))
        .unwrap();
    assert!(
        found.as_array().unwrap().iter().any(|location| {
            let (uri, at_line, _) = start_of(location);
            uri == client.uri(DIM) && at_line == line as u64
        }),
        "{found}"
    );
    client.shutdown();
}

const TYPED_CTE: &str = "with typed_cte as (
    select h.hub_customer_hkey, h.customer_bk
    from {{ ref('hub_customer') }} as h
)
select t.hub_customer_hkey, t.customer_bk
from typed_cte as t
";

fn a_cte_typed_but_not_saved_is_in_the_outline_and_reachable() {
    let mut client = Client::started_and_ready("typing-cte", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.diagnostics_of_version(DIM, 1);
    client.change(DIM, 2, TYPED_CTE);
    client.diagnostics_of_version(DIM, 2);
    let uri = client.uri(DIM);
    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": uri}}),
    );
    let names: Vec<&str> = symbols
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| symbol["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"typed_cte"), "{names:?}");
    let at = client.at_text(DIM, TYPED_CTE, "typed_cte as t", 2);
    let found = client.request("textDocument/definition", at);
    assert_eq!(start_of(&found[0]), (uri, 0, 5), "{found}");
    client.shutdown();
}

fn undo_to_the_saved_text_restores_the_saved_diagnostics() {
    let mut client = Client::started_and_ready("typing-undo", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    let at_open = client.diagnostics_of_version(DIM, 1);
    let typed = saved.replace("h.customer_bk", "h.customer_bkk");
    client.change(DIM, 2, &typed);
    let typed_diagnostics =
        client.wait_for_diagnostics_of_version(DIM, 2, |found| !found.is_empty());
    assert_ne!(typed_diagnostics, at_open);
    client.change(DIM, 3, &saved);
    assert_eq!(client.diagnostics_of_version(DIM, 3), at_open);
    client.shutdown();
}

fn closing_the_document_returns_to_the_saved_answers() {
    let mut client = Client::started_and_ready("typing-close", &[]);
    let saved = client.text(DIM);
    let at = client.at(DIM, "n.customer_name_uc", 2);
    let saved_hover = client.hover_text(at.clone());
    client.open(DIM, &saved);
    client.diagnostics_of_version(DIM, 1);
    let typed = saved.replace("n.customer_name_uc", "n.customer_nmae_uc");
    client.change(DIM, 2, &typed);
    client.wait_for_diagnostics_of_version(DIM, 2, |found| !found.is_empty());
    client.forget_diagnostics(DIM);
    client.close(DIM);
    assert_eq!(client.diagnostics_for(DIM), Vec::<Value>::new());
    assert_eq!(client.hover_text(at), saved_hover);
    client.shutdown();
}

fn incomplete_jinja_keeps_the_last_answers_outside_the_change() {
    let mut client = Client::started_and_ready("typing-jinja", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.diagnostics_of_version(DIM, 1);
    let hover_before = client
        .hover_text(client.at(DIM, "h.customer_bk", 2))
        .unwrap();
    let typed = saved.replace(" as h\n", " as h {{ ref('\n");
    client.change(DIM, 2, &typed);
    let found =
        client.wait_for_diagnostics_of_version(DIM, 2, |found| !found.is_empty());
    assert_eq!(codes(&found), ["jinja"], "{found:#?}");
    let line = start_position(&found[0]).0;
    assert!((1..=2).contains(&line), "{found:#?}");
    let hover = client
        .hover_text(client.at_text(DIM, &typed, "h.customer_bk", 2))
        .unwrap();
    assert_eq!(hover, format!("{hover_before}\n{JINJA_NOTE}\n"));
    let inside = client.at_text(DIM, &typed, "as h {{ ref('", 9);
    let ref_card = client.hover_text(inside).unwrap();
    assert!(
        ref_card.starts_with("**ref**(model_name) · macro · dbt"),
        "{ref_card}"
    );
    assert!(
        !ref_card.contains(JINJA_NOTE),
        "text alone is never from before"
    );
    let after = client.at_text(DIM, &typed, "n.customer_name_uc", 2);
    assert!(
        client
            .hover_text(after)
            .unwrap()
            .ends_with(&format!("{JINJA_NOTE}\n"))
    );
    client.change(DIM, 3, &saved);
    assert!(client.diagnostics_of_version(DIM, 3).is_empty());
    let hover = client
        .hover_text(client.at(DIM, "h.customer_bk", 2))
        .unwrap();
    assert_eq!(hover, hover_before);
    client.shutdown();
}

fn typing_during_a_reindex_is_analysed_when_the_index_ends() {
    let mut client = Client::started_and_ready("typing-reindex", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.diagnostics_of_version(DIM, 1);
    client.request("dbtS2/reindex", Value::Null);
    client.wait_for_status("indexing");
    let typed = saved.replace("n.customer_name_uc", "n.customer_nmae_uc");
    let changed = Instant::now();
    client.change(DIM, 2, &typed);
    let hover = client
        .hover_text(client.at_text(DIM, &typed, "h.customer_bk", 2))
        .unwrap();
    assert!(hover.ends_with(&format!("{READING_NOTE}\n")), "{hover}");
    let found =
        client.wait_for_diagnostics_of_version(DIM, 2, |found| !found.is_empty());
    assert_eq!(codes(&found), ["unknown-column"], "{found:#?}");
    println!(
        "    typed during a re-index: analysed {} ms after the change",
        changed.elapsed().as_millis()
    );
    client.shutdown();
}

fn only_the_newest_version_of_a_buffer_is_analysed() {
    let mut client = Client::started_and_ready("typing-newest", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.diagnostics_of_version(DIM, 1);
    client.forget_diagnostics(DIM);
    for version in 2..=10 {
        let typed = saved.replace("h.customer_bk", &format!("h.customer_bk_{version}"));
        client.change(DIM, version, &typed);
    }
    assert_eq!(client.text_analysed(DIM, 10), "current");
    let found =
        client.wait_for_diagnostics_of_version(DIM, 10, |found| !found.is_empty());
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .contains("customer_bk_10")
    );
    let analysed: Vec<Value> = client
        .notifications
        .iter()
        .filter(|note| note.method == "dbtS2/textAnalysed")
        .map(|note| note.params["version"].clone())
        .collect();
    assert_eq!(analysed, [json!(1), json!(10)]);
    client.shutdown();
}

fn diagnostics_of_other_files_are_untouched_by_typing() {
    let mut client = Client::started_and_ready(
        "typing-others",
        &[("models/marts/broken_sql.sql", BROKEN_SQL)],
    );
    let broken = client.diagnostics_for("models/marts/broken_sql.sql");
    assert!(!broken.is_empty());
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.diagnostics_of_version(DIM, 1);
    client.notifications.clear();
    let typed = saved.replace("n.customer_name_uc", "n.customer_nmae_uc");
    client.change(DIM, 2, &typed);
    client.diagnostics_of_version(DIM, 2);
    let dim_uri = client.uri(DIM);
    let others: Vec<&Notification> = client
        .notifications
        .iter()
        .filter(|note| note.method == "textDocument/publishDiagnostics")
        .filter(|note| note.params["uri"] != dim_uri.as_str())
        .collect();
    assert!(others.is_empty(), "{others:#?}");
    client.shutdown();
}

fn as_you_type_can_be_switched_off() {
    let options = json!({"diagnostics": {"asYouType": false}});
    let mut client = Client::start_on(&fixture(), "typing-off", &[], options);
    client.wait_for_status("ready");
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    let typed = saved.replace(
        "n.customer_name_uc\n",
        "n.customer_nmae_uc, h.customer_bk as typed_key\n",
    );
    client.change(DIM, 2, &typed);
    let hover = client.wait_for_hover(DIM, &typed, "typed_key");
    assert!(hover.starts_with("**typed_key**"), "{hover}");
    let versions = client.published_versions(DIM);
    assert!(
        versions.iter().all(|version| version.is_null()),
        "{versions:?}"
    );
    client.save(DIM, &typed);
    let found = client.diagnostics_for(DIM);
    assert_eq!(codes(&found), ["unknown-column"], "{found:#?}");
    client.shutdown();
}

fn a_crash_while_analysing_typed_text_keeps_the_project() {
    let mut client = Client::started_and_ready("typing-crash", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    assert_eq!(client.text_analysed(DIM, 1), "current");
    let hover_before = client
        .hover_text(client.at(DIM, "h.customer_bk", 2))
        .unwrap();
    s2_lsp::fail_analysis_of(Some("dim_customer"));
    let typed = saved.replace("n.customer_name_uc", "n.customer_nmae_uc");
    client.change(DIM, 2, &typed);
    let outcome = client.text_analysed(DIM, 2);
    s2_lsp::fail_analysis_of(None);
    assert_eq!(outcome, "failed");
    let logged = client.notifications.iter().any(|note| {
        note.method == "window/logMessage"
            && note.params["message"]
                .as_str()
                .is_some_and(|line| line.contains("models/marts/dim_customer.sql"))
    });
    assert!(logged, "a log line names the file");
    let errors = client
        .notifications
        .iter()
        .any(|note| note.method == "dbtS2/status" && note.params["phase"] == "error");
    assert!(!errors, "the project stays");
    let hover = client
        .hover_text(client.at_text(DIM, &typed, "h.customer_bk", 2))
        .unwrap();
    assert_eq!(hover, hover_before, "the last answers stay");
    let other = "models/marts/all_customers.sql";
    assert!(
        client
            .hover_text(client.at(other, "customer_bk", 0))
            .is_some()
    );
    client.change(DIM, 3, &typed);
    assert_eq!(client.text_analysed(DIM, 3), "current");
    let found = client.diagnostics_of_version(DIM, 3);
    assert_eq!(codes(&found), ["unknown-column"], "{found:#?}");
    client.shutdown();
}

fn text_analysed_is_sent_for_every_newest_version() {
    let mut client = Client::started_and_ready("typing-analysed-note", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    assert_eq!(client.text_analysed(DIM, 1), "current");
    client.change(DIM, 2, &format!("{saved}{{{{ ref('"));
    assert_eq!(client.text_analysed(DIM, 2), "jinjaIncomplete");
    client.change(DIM, 3, &saved);
    assert_eq!(client.text_analysed(DIM, 3), "current");
    client.shutdown();
}

/// The fenced blocks of one section of `fixtures/edit/goldens/errors.md`.
fn error_blocks(section: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/edit/goldens/errors.md");
    let text = std::fs::read_to_string(path).unwrap();
    let section = text.split(&format!("\n## {section}\n")).nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

/// One example of `errors.md`: a line of `customer_orders.sql` typed differently,
/// the problem it gives, and the titles of its fixes (blocks of its section).
struct Example {
    line: usize,
    typed: &'static str,
    code: &'static str,
    place: &'static str,
    message: (&'static str, usize),
    fixes: &'static [(&'static str, usize)],
}

const EXAMPLES: [Example; 15] = [
    Example {
        line: 34,
        typed: "    join links on links.hub_custmer_hkey = customers.hub_customer_hkey",
        code: "unknown-column",
        place: "34:25-34:41",
        message: ("unknown-column", 0),
        fixes: &[("unknown-column", 1)],
    },
    Example {
        line: 26,
        typed: "        amont,",
        code: "unknown-column",
        place: "26:9-26:14",
        message: ("unknown-column", 2),
        fixes: &[("unknown-column", 3)],
    },
    Example {
        line: 39,
        typed: "    customer_key,",
        code: "unknown-column",
        place: "39:5-39:17",
        message: ("unknown-column", 4),
        fixes: &[],
    },
    Example {
        line: 29,
        typed: "            partition by hub_customer_hkey",
        code: "ambiguous-column",
        place: "29:26-29:43",
        message: ("ambiguous-column", 0),
        fixes: &[("ambiguous-column", 1)],
    },
    Example {
        line: 32,
        typed: "    from custmers",
        code: "unknown-table",
        place: "32:10-32:18",
        message: ("unknown-table", 0),
        fixes: &[("unknown-table", 1)],
    },
    Example {
        line: 2,
        typed: "    select * from hub_customer",
        code: "not-a-ref",
        place: "2:19-2:31",
        message: ("not-a-ref", 0),
        fixes: &[("not-a-ref", 1)],
    },
    Example {
        line: 44,
        typed: "    sum(amount, 2) as total_amount,",
        code: "argument-count",
        place: "44:5-44:8",
        message: ("argument-count", 0),
        fixes: &[],
    },
    Example {
        line: 26,
        typed: "        orders.amount",
        code: "sql-syntax",
        place: "26:16-26:22",
        message: ("sql-syntax", 0),
        fixes: &[],
    },
    Example {
        line: 31,
        typed: "        ) as order_rank,",
        code: "sql-syntax",
        place: "31:24-31:25",
        message: ("sql-syntax", 1),
        fixes: &[],
    },
    Example {
        line: 36,
        typed: "    left join countries on",
        code: "sql-syntax",
        place: "36:25-36:27",
        message: ("sql-syntax", 2),
        fixes: &[],
    },
    Example {
        line: 37,
        typed: "",
        code: "sql-syntax",
        place: "38:1-38:7",
        message: ("sql-syntax", 3),
        fixes: &[],
    },
    Example {
        line: 37,
        typed: "))",
        code: "sql-syntax",
        place: "37:2-37:3",
        message: ("sql-syntax", 5),
        fixes: &[],
    },
    Example {
        line: 38,
        typed: "selct",
        code: "sql-syntax",
        place: "38:1-38:6",
        message: ("sql-syntax", 6),
        fixes: &[("sql-syntax", 7)],
    },
    Example {
        line: 2,
        typed: "    select * from {{ ref('hub_customer') ",
        code: "jinja",
        place: "2:19-2:21",
        message: ("jinja", 0),
        fixes: &[],
    },
    Example {
        line: 3,
        typed: "    {{ chunk_were('hub_customer_hkey') }}",
        code: "jinja",
        place: "3:8-3:18",
        message: ("jinja", 1),
        fixes: &[("jinja", 2)],
    },
];

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";
const ERROR_CODES: [&str; 9] = [
    "sql-syntax",
    "unknown-column",
    "ambiguous-column",
    "unknown-table",
    "not-a-ref",
    "not-a-source",
    "jinja",
    "unsupported-function",
    "argument-count",
];

fn change_line(text: &str, line: usize, new_text: &str) -> String {
    text.split_inclusive('\n')
        .enumerate()
        .map(|(index, old)| match index + 1 == line {
            true => format!("{new_text}\n"),
            false => old.to_string(),
        })
        .collect()
}

/// `customer_orders.sql` without its three chunk macros; the lines stay where they are.
fn customer_orders(client: &Client) -> String {
    [3, 7, 12]
        .iter()
        .fold(client.text(CUSTOMER_ORDERS), |text, line| {
            change_line(&text, *line, "")
        })
}

/// `line:column-line:column`, from 1.
fn place_of(diagnostic: &Value) -> String {
    let at = |position: &Value| {
        format!(
            "{}:{}",
            position["line"].as_u64().unwrap() + 1,
            position["character"].as_u64().unwrap() + 1
        )
    };
    let range = &diagnostic["range"];
    format!("{}-{}", at(&range["start"]), at(&range["end"]))
}

fn errors_of(found: &[Value]) -> Vec<Value> {
    found
        .iter()
        .filter(|diagnostic| {
            ERROR_CODES.contains(&diagnostic["code"].as_str().unwrap_or(""))
        })
        .cloned()
        .collect()
}

/// Types each example into the open `customer_orders.sql`; the problem it settles to.
fn type_example(
    client: &mut Client,
    version: &mut i32,
    text: &str,
    code: &str,
) -> Value {
    *version += 1;
    client.change(CUSTOMER_ORDERS, *version, text);
    let found =
        client.wait_for_diagnostics_of_version(CUSTOMER_ORDERS, *version, |found| {
            found.iter().any(|diagnostic| diagnostic["code"] == code)
        });
    let errors = errors_of(&found);
    assert_eq!(errors.len(), 1, "{errors:#?}");
    errors[0].clone()
}

fn every_golden_of_errors_md_is_published_at_its_place() {
    let mut client = start_lint_vault("golden-errors", &[], json!({}));
    let base = customer_orders(&client);
    client.open(CUSTOMER_ORDERS, &base);
    assert_eq!(client.text_analysed(CUSTOMER_ORDERS, 1), "current");
    assert_eq!(
        errors_of(&client.diagnostics_of_version(CUSTOMER_ORDERS, 1)),
        Vec::<Value>::new()
    );
    let mut version = 1;
    let started = Instant::now();
    version += 1;
    client.change(CUSTOMER_ORDERS, version, &format!("{base}-- typed\n"));
    client.diagnostics_of_version(CUSTOMER_ORDERS, version);
    println!(
        "    from the last key to the first problems of the largest model: {} ms",
        started.elapsed().as_millis()
    );
    for example in &EXAMPLES {
        let text = change_line(&base, example.line, example.typed);
        let found = type_example(&mut client, &mut version, &text, example.code);
        let (section, index) = example.message;
        assert_eq!(
            found["message"],
            error_blocks(section)[index],
            "line {}",
            example.line
        );
        assert_eq!(place_of(&found), example.place, "line {}", example.line);
        assert_eq!(found["source"], "dbt S2");
    }
    let unclosed = change_line(&base, 37, "");
    let found = type_example(&mut client, &mut version, &unclosed, "sql-syntax");
    let related = &found["relatedInformation"][0];
    assert_eq!(place_of(&related["location"]), "20:11-20:12");
    assert_eq!(related["message"], error_blocks("sql-syntax")[4]);
    let far = change_line(&base, 32, "    from archive.old_orders");
    let found = type_example(&mut client, &mut version, &far, "unknown-table");
    assert_eq!(found["message"], error_blocks("unknown-table")[2]);
    assert_eq!(found["severity"], 4, "a hint");
    client.shutdown();
}

/// The text with one quick fix's edit applied.
fn apply_edit(text: &str, action: &Value) -> String {
    let edit = &action["edit"]["documentChanges"][0]["edits"][0];
    let offset = |position: &Value| {
        let line = position["line"].as_u64().unwrap() as usize;
        let character = position["character"].as_u64().unwrap() as usize;
        let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        start + character
    };
    let start = offset(&edit["range"]["start"]);
    let end = offset(&edit["range"]["end"]);
    format!(
        "{}{}{}",
        &text[..start],
        edit["newText"].as_str().unwrap(),
        &text[end..]
    )
}

fn a_fix_is_a_code_action_and_applying_it_removes_the_problem() {
    let mut client = start_lint_vault("golden-fixes", &[], json!({}));
    let base = customer_orders(&client);
    client.open(CUSTOMER_ORDERS, &base);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let mut version = 1;
    let uri = client.uri(CUSTOMER_ORDERS);
    for example in EXAMPLES.iter().filter(|example| !example.fixes.is_empty()) {
        let text = change_line(&base, example.line, example.typed);
        let found = type_example(&mut client, &mut version, &text, example.code);
        let actions = client.request(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": uri}, "range": found["range"],
                   "context": {"diagnostics": [found]}}),
        );
        let fixes: Vec<&Value> = actions
            .as_array()
            .unwrap()
            .iter()
            .filter(|action| action["edit"].is_object())
            .collect();
        let (section, index) = example.fixes[0];
        assert_eq!(
            fixes[0]["title"],
            error_blocks(section)[index],
            "line {}",
            example.line
        );
        assert_eq!(fixes[0]["kind"], "quickfix");
        let edit = &fixes[0]["edit"]["documentChanges"][0];
        assert_eq!(edit["textDocument"]["version"], version);
        let preferred = match fixes.len() {
            1 => json!(true),
            _ => Value::Null,
        };
        assert_eq!(fixes[0]["isPreferred"], preferred);
        let fixed = apply_edit(&text, fixes[0]);
        version += 1;
        client.change(CUSTOMER_ORDERS, version, &fixed);
        assert_eq!(client.text_analysed(CUSTOMER_ORDERS, version), "current");
        let found =
            client.wait_for_diagnostics_of_version(CUSTOMER_ORDERS, version, |_| true);
        assert_eq!(
            errors_of(&found),
            Vec::<Value>::new(),
            "line {}",
            example.line
        );
    }
    client.shutdown();
}

fn a_problem_inside_a_macros_sql_sits_on_the_call_without_a_fix() {
    let extra = [
        ("macros/broken_expr.sql", BROKEN_MACRO),
        ("models/marts/broken_macro.sql", BROKEN_MACRO_MODEL),
    ];
    let mut client = Client::started_and_ready("macro-sql", &extra);
    let model = "models/marts/broken_macro.sql";
    let found = client.diagnostics_for(model);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0]["code"], "sql-syntax");
    assert_eq!(place_of(&found[0]), "2:5-2:24");
    assert!(found[0]["data"].is_null(), "no fix");
    let actions = client.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": client.uri(model)}, "range": found[0]["range"],
               "context": {"diagnostics": [found[0]]}}),
    );
    assert_eq!(actions, json!([]));
    client.shutdown();
}

fn a_form_singlestore_refuses_is_said_when_jinja_writes_it() {
    let extra = [
        (
            "macros/windowed.sql",
            "{% macro windowed() %}qualify row_number() over (order by hub_customer_hkey) = 1{% endmacro %}\n",
        ),
        (
            "macros/open_join.sql",
            "{% macro open_join() %}left join analytics.sat_order o{% endmacro %}\n",
        ),
        (
            "models/marts/jinja_ilike.sql",
            "select hub_customer_hkey\nfrom {{ ref('hub_customer') }}\nwhere {{ \"customer_bk ilike 'x'\" }}\n",
        ),
        (
            "models/marts/macro_qualify.sql",
            "select hub_customer_hkey\nfrom {{ ref('hub_customer') }}\n{{ windowed() }}\n",
        ),
        (
            "models/marts/macro_left_join.sql",
            "select h.hub_customer_hkey\nfrom {{ ref('hub_customer') }} h\n{{ open_join() }}\n",
        ),
        (
            "models/marts/ref_left_join.sql",
            "select h.hub_customer_hkey\nfrom {{ ref('hub_customer') }} h\nleft join {{ ref('hub_customer') }} o\n",
        ),
        (
            "models/marts/plain_ilike.sql",
            "select hub_customer_hkey\nfrom {{ ref('hub_customer') }}\nwhere customer_bk ilike 'x'\n",
        ),
    ];
    let mut client = Client::started_and_ready("jinja-forms", &extra);
    let blocks = error_blocks("unsupported-syntax-from-jinja");
    let said = |client: &mut Client, model: &str| -> Vec<(String, String)> {
        let saved = client.text(model);
        client.open(model, &saved);
        assert_eq!(client.text_analysed(model, 1), "current", "{model}");
        client
            .diagnostics_of_version(model, 1)
            .iter()
            .filter(|found| found["code"] == "unsupported-syntax")
            .map(|found| {
                assert!(found["data"].is_null(), "no fix: {found}");
                (
                    place_of(found),
                    found["message"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let mut all = Vec::new();
    let mut expected = Vec::new();
    for (model, place, block) in [
        ("jinja_ilike", "3:7-3:36", 0),
        ("macro_qualify", "3:1-3:17", 1),
        ("macro_left_join", "3:1-3:18", 2),
        ("ref_left_join", "3:11-3:36", 3),
    ] {
        all.push((
            model,
            said(&mut client, &format!("models/marts/{model}.sql")),
        ));
        expected.push((model, vec![(place.to_string(), blocks[block].clone())]));
    }
    assert_eq!(all, expected);
    let plain = said(&mut client, "models/marts/plain_ilike.sql");
    assert_eq!(
        plain,
        [(
            "3:19-3:24".to_string(),
            error_blocks("unsupported-syntax")[1].clone()
        )],
        "a form the person wrote is said on the form itself"
    );
    client.shutdown();
}

const SQL_NOTE: &str =
    "_From before your last change: the SQL of this file is not complete._";

fn broken_sql_keeps_the_last_answers_outside_the_change() {
    let cte_model = "models/marts/typed_cte.sql";
    let mut client = Client::started_and_ready("broken-sql", &[(cte_model, TYPED_CTE)]);
    let saved = client.text(cte_model);
    client.open(cte_model, &saved);
    client.text_analysed(cte_model, 1);
    let hover_before = client
        .hover_text(client.at(cte_model, "t.customer_bk", 2))
        .unwrap();
    let outline = |client: &mut Client| {
        let uri = client.uri(cte_model);
        client.request(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": uri}}),
        )
    };
    let outline_before = outline(&mut client);
    assert!(!outline_before.as_array().unwrap().is_empty());
    let typed = format!("{}\nwhere", saved.trim_end());
    client.change(cte_model, 2, &typed);
    let found = client.wait_for_diagnostics_of_version(cte_model, 2, |found| {
        codes(found).contains(&"sql-syntax".to_string())
    });
    // The house style's hints of the text before stay, as every last answer outside
    // the change does.
    assert_eq!(
        codes(&found),
        ["imports-first", "final-cte", "sql-syntax"],
        "{found:#?}"
    );
    let hover = client
        .hover_text(client.at_text(cte_model, &typed, "t.customer_bk", 2))
        .unwrap();
    assert_eq!(hover, format!("{hover_before}\n{SQL_NOTE}\n"));
    let inside = client.at_text(cte_model, &typed, "\nwhere", 3);
    assert_eq!(client.hover_text(inside), None);
    assert_eq!(
        outline(&mut client),
        outline_before,
        "the last outline stays"
    );
    client.shutdown();
}

const SCRATCH: &str = "scratch.sql";

fn a_scratch_file_gets_exactly_the_two_errors_of_the_golden() {
    let mut client = Client::started_and_ready("scratch-two", &[]);
    client.open(SCRATCH, "select 1; selct 2; select 3 from; select 4");
    let found =
        client.wait_for_diagnostics_of_version(SCRATCH, 1, |found| found.len() == 2);
    let places: Vec<String> = found.iter().map(place_of).collect();
    assert_eq!(places, ["1:11-1:16", "1:29-1:33"]);
    assert_eq!(found[1]["message"], error_blocks("sql-syntax")[9]);
    let hover = client.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": client.uri(SCRATCH)}, "position": {"line": 0, "character": 1}}),
    );
    assert!(hover.is_null());
    let at = json!({"textDocument": {"uri": client.uri(SCRATCH)},
                    "position": {"line": 0, "character": 1}});
    assert!(
        client.request("dbtS2/columnAt", at).is_null(),
        "empty, not an error"
    );
    client.shutdown();
}

fn a_scratch_file_reads_models_through_ref_and_by_table_name() {
    let mut client = start_lint_vault("scratch-names", &[], json!({}));
    let text = "select customer_bkk from {{ ref('hub_customer') }};\nselect customer_bkk from analytics.hub_customer";
    client.open(SCRATCH, text);
    let found =
        client.wait_for_diagnostics_of_version(SCRATCH, 1, |found| found.len() == 2);
    assert_eq!(
        codes(&found),
        ["unknown-column", "unknown-column"],
        "{found:#?}"
    );
    let places: Vec<String> = found.iter().map(place_of).collect();
    assert_eq!(places, ["1:8-1:20", "2:8-2:20"]);
    client.shutdown();
}

fn scratch_syntax_errors_do_not_wait_for_the_project() {
    let mut client = Client::start("scratch-early", &[]);
    client.open(SCRATCH, "selct 1");
    let found =
        client.wait_for_diagnostics_of_version(SCRATCH, 1, |found| !found.is_empty());
    let ready = client
        .notifications
        .iter()
        .any(|note| note.method == "dbtS2/status" && note.params["phase"] == "ready");
    assert!(!ready, "published before the project was read");
    assert_eq!(codes(&found), ["sql-syntax"]);
    client.wait_for_status("ready");
    client.shutdown();
}

fn saving_a_scratch_file_starts_no_reindex() {
    let mut client = Client::started_and_ready("scratch-save", &[]);
    client.open(SCRATCH, "select 1 as one");
    client.text_analysed(SCRATCH, 1);
    client.notifications.clear();
    client.save(SCRATCH, "select 1 as one");
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.text_analysed(DIM, 1);
    let refreshed = client.notifications.iter().any(|note| {
        note.method == "window/logMessage"
            && note.params["message"]
                .as_str()
                .is_some_and(|line| line.starts_with("refreshed"))
    });
    assert!(!refreshed, "{:#?}", client.notifications);
    client.shutdown();
}

fn a_macro_file_gets_jinja_errors_while_typing() {
    let mut client = Client::started_and_ready("macro-typing", &[]);
    let macro_file = "macros/row_rank.sql";
    let saved = client.text(macro_file);
    client.open(macro_file, &saved);
    client.text_analysed(macro_file, 1);
    let typed = format!("{saved}{{{{ x ");
    client.change(macro_file, 2, &typed);
    let found = client
        .wait_for_diagnostics_of_version(macro_file, 2, |found| !found.is_empty());
    assert_eq!(codes(&found), ["jinja"]);
    assert_eq!(found[0]["message"], error_blocks("jinja")[0]);
    let line = typed.lines().count() as u64 - 1;
    assert_eq!(start_position(&found[0]).0, line);
    client.shutdown();
}

fn compiled_sql_follows_the_text_on_screen() {
    let mut client = Client::started_and_ready("compiled-typed", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.text_analysed(DIM, 1);
    let typed = saved.replace(
        "n.customer_name_uc\n",
        "n.customer_name_uc, 1 as typed_one\n",
    );
    client.change(DIM, 2, &typed);
    assert_eq!(client.text_analysed(DIM, 2), "current");
    let compiled = client.request(
        "dbtS2/compiledSql",
        json!({"textDocument": {"uri": client.uri(DIM)}}),
    );
    assert!(
        compiled["sql"].as_str().unwrap().contains("1 as typed_one"),
        "{compiled}"
    );
    client.shutdown();
}

fn an_unknown_allow_name_is_published_at_its_yaml_place() {
    let yaml_path = "models/marts/_marts.yml";
    let yaml = std::fs::read_to_string(lint_vault().join(yaml_path))
        .unwrap()
        .replace("allow: [chunk-group]", "allow: [chunk-group, chunk-gruop]");
    let mut client =
        start_lint_vault("unknown-allow", &[(yaml_path, &yaml)], json!({}));
    let found = client.diagnostics_for(yaml_path);
    let unknown: Vec<&Value> = found
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "unknown-rule")
        .collect();
    assert_eq!(unknown.len(), 1, "{found:#?}");
    assert_eq!(unknown[0]["severity"], 2, "a warning");
    let offset = yaml.find("chunk-gruop").unwrap();
    let (line, character) = position_of(&yaml, offset);
    assert_eq!(
        start_position(unknown[0]),
        (u64::from(line), u64::from(character))
    );
    client.shutdown();
}

const DISABLED: &str = "models/marts/disabled_model.sql";

fn a_turned_off_model_keeps_its_hint_while_typing() {
    let mut client =
        Client::started_and_ready("turned-off-typing", &[(DISABLED, DISABLED_MODEL)]);
    let saved_hint = client.diagnostics_for(DISABLED);
    assert_eq!(codes(&saved_hint), ["turned-off"]);
    client.open(DISABLED, DISABLED_MODEL);
    assert_eq!(client.text_analysed(DISABLED, 1), "current");
    assert_eq!(client.diagnostics_of_version(DISABLED, 1), saved_hint);
    let typed = format!("{DISABLED_MODEL}union all select 2 as one\n");
    client.change(DISABLED, 2, &typed);
    assert_eq!(client.text_analysed(DISABLED, 2), "current");
    assert_eq!(client.diagnostics_of_version(DISABLED, 2), saved_hint);
    let broken = format!("{DISABLED_MODEL}{{{{ x ");
    client.change(DISABLED, 3, &broken);
    let found =
        client.wait_for_diagnostics_of_version(DISABLED, 3, |found| found.len() == 2);
    assert_eq!(codes(&found), ["turned-off", "jinja"]);
    client.shutdown();
}

fn a_turned_off_model_gets_no_scratch_hint() {
    let mut client =
        Client::started_and_ready("turned-off-tags", &[(DISABLED, DISABLED_MODEL)]);
    let saved_hint = client.diagnostics_for(DISABLED);
    let typed =
        format!("{DISABLED_MODEL}{{% set x = 1 %}}\nselect {{{{ var('y') }}}} as y\n");
    client.open(DISABLED, &typed);
    assert_eq!(client.text_analysed(DISABLED, 1), "current");
    assert_eq!(client.diagnostics_of_version(DISABLED, 1), saved_hint);
    client.shutdown();
}

/// `code message` per diagnostic, sorted: what changed, whatever moved.
fn problem_texts(found: &[Value]) -> Vec<String> {
    let mut texts: Vec<String> = found
        .iter()
        .map(|diagnostic| format!("{} {}", diagnostic["code"], diagnostic["message"]))
        .collect();
    texts.sort();
    texts
}

fn one_typo_gives_one_problem() {
    let mut client = start_lint_vault("one-typo", &[], json!({}));
    let saved = client.text(CUSTOMER_ORDERS);
    client.open(CUSTOMER_ORDERS, &saved);
    assert_eq!(client.text_analysed(CUSTOMER_ORDERS, 1), "current");
    let at_open = client.diagnostics_of_version(CUSTOMER_ORDERS, 1);
    let typed = saved.replacen("links.hub_customer_hkey", "links.hub_custmer_hkey", 1);
    assert_ne!(typed, saved);
    client.change(CUSTOMER_ORDERS, 2, &typed);
    let found = client.wait_for_diagnostics_of_version(CUSTOMER_ORDERS, 2, |found| {
        found
            .iter()
            .any(|diagnostic| diagnostic["code"] == "unknown-column")
    });
    let before = problem_texts(&at_open);
    let new: Vec<String> = problem_texts(&found)
        .into_iter()
        .filter(|text| !before.contains(text))
        .collect();
    assert_eq!(new.len(), 1, "{new:#?}");
    assert!(new[0].starts_with("\"unknown-column\""), "{new:#?}");
    client.shutdown();
}

fn a_fix_names_the_problem_it_fixes() {
    let mut client = start_lint_vault("fix-names", &[], json!({}));
    let base = customer_orders(&client);
    client.open(CUSTOMER_ORDERS, &base);
    client.text_analysed(CUSTOMER_ORDERS, 1);
    let mut version = 1;
    let typed = change_line(&base, 26, "        amont,");
    let unknown = type_example(&mut client, &mut version, &typed, "unknown-column");
    let uri = client.uri(CUSTOMER_ORDERS);
    let all = client.diagnostics_of_version(CUSTOMER_ORDERS, version);
    let lint = all
        .iter()
        .find(|diagnostic| {
            diagnostic["code"]
                .as_str()
                .is_some_and(|code| code.starts_with("chunk-"))
        })
        .cloned();
    for diagnostic in [Some(unknown), lint].into_iter().flatten() {
        let actions = client.request(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": uri}, "range": diagnostic["range"],
                   "context": {"diagnostics": [diagnostic]}}),
        );
        let actions = actions.as_array().unwrap();
        assert!(!actions.is_empty(), "{diagnostic}");
        for action in actions {
            assert_eq!(action["kind"], "quickfix", "{action}");
            assert_eq!(action["diagnostics"], json!([diagnostic]), "{action}");
        }
    }
    client.shutdown();
}

const OVERLONG_CHAIN: &str = "expression chains more than 5000 operators";

/// The texts that stood for the stack overflow: a chain of operators the parser reads
/// in a loop, and the same in a Jinja expression.
fn chains_too_long_to_read() -> Vec<(&'static str, String)> {
    let filter = "customer_bk = 'a' or ".repeat(12_000);
    vec![
        (
            "sql-syntax",
            format!(
                "select 1 from {{{{ ref('hub_customer') }}}} where {filter}customer_bk = 'a'\n"
            ),
        ),
        ("sql-syntax", format!("select 1{}\n", " + 1".repeat(10_000))),
        (
            "sql-syntax",
            format!("select 'a'{}\n", " || 'a'".repeat(20_000)),
        ),
        (
            "jinja",
            format!("select {{{{ 1{} }}}}\n", " + 1".repeat(20_000)),
        ),
    ]
}

fn a_chain_too_long_to_read_gets_a_sentence_and_the_server_lives() {
    let mut client = Client::started_and_ready("chain-too-long", &[]);
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    assert_eq!(client.text_analysed(DIM, 1), "current");
    let other = "models/marts/all_customers.sql";
    let mut version = 1;
    for (code, typed) in chains_too_long_to_read() {
        version += 1;
        client.change(DIM, version, &typed);
        let found = client.wait_for_diagnostics_of_version(DIM, version, |found| {
            found.iter().any(|diagnostic| {
                diagnostic["message"]
                    .as_str()
                    .is_some_and(|message| message.contains(OVERLONG_CHAIN))
            })
        });
        let sentences: Vec<&Value> = found
            .iter()
            .filter(|diagnostic| {
                diagnostic["message"]
                    .as_str()
                    .is_some_and(|message| message.contains(OVERLONG_CHAIN))
            })
            .collect();
        assert_eq!(sentences.len(), 1, "{found:#?}");
        assert_eq!(sentences[0]["code"], code, "{found:#?}");
        let on_the_line = sentences[0]["range"]["start"]["line"].as_u64();
        assert_eq!(on_the_line, Some(0), "{found:#?}");
        assert!(
            client
                .hover_text(client.at(other, "customer_bk", 0))
                .is_some(),
            "the server answers about other files"
        );
        let inside = json!({"textDocument": {"uri": client.uri(DIM)},
                            "position": {"line": 0, "character": 8}});
        client.request("textDocument/hover", inside.clone());
        client.request(
            "textDocument/completion",
            json!({"textDocument": inside["textDocument"],
                   "position": inside["position"]}),
        );
    }
    version += 1;
    client.change(DIM, version, &saved);
    assert_eq!(client.text_analysed(DIM, version), "current");
    client.shutdown();
}

fn a_project_holding_a_chain_too_long_to_read_starts_and_serves_the_rest() {
    let chains = chains_too_long_to_read();
    let sql_chain = chains[0].1.clone();
    let jinja_chain = chains[3].1.clone();
    let big_sql = "models/marts/big_chain_sql.sql";
    let big_jinja = "models/marts/big_chain_jinja.sql";
    let mut client = Client::started_and_ready(
        "chain-on-disk",
        &[(big_sql, &sql_chain), (big_jinja, &jinja_chain)],
    );
    let found = client.diagnostics_for(big_sql);
    assert!(
        found.iter().any(|diagnostic| diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.contains(OVERLONG_CHAIN))),
        "{found:#?}"
    );
    let other = "models/marts/all_customers.sql";
    assert!(
        client
            .hover_text(client.at(other, "customer_bk", 0))
            .is_some()
    );
    client.open(other, &client.text(other));
    assert_eq!(client.text_analysed(other, 1), "current");
    client.shutdown();
}

const NEW_MODEL: &str = "models/marts/new_model.sql";
const NEW_MODEL_TEXT: &str =
    "select hub_customer_hkey, customer_bk as bk\nfrom {{ ref('hub_customer') }}\n";

fn mentions(found: &[Value], words: &str) -> bool {
    found.iter().any(|diagnostic| {
        diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.contains(words))
    })
}

/// The file's diagnostics, of any version, once one of them mentions `words`.
fn wait_for_problem(client: &mut Client, relative: &str, words: &str) -> Vec<Value> {
    loop {
        let found = client.diagnostics_for(relative);
        if mentions(&found, words) {
            return found;
        }
        client.forget_diagnostics(relative);
    }
}

/// A file made in a folder of models is checked as scratch SQL only until the
/// project has read it.
fn a_new_model_file_shows_its_model_problems_once_the_project_reads_it() {
    let mut client = Client::started_and_ready("new-model-problems", &[]);
    client.open(NEW_MODEL, BROKEN_JINJA);
    let hinted =
        client.wait_for_diagnostics_of_version(NEW_MODEL, 1, |found| !found.is_empty());
    assert!(mentions(&hinted, "scratch file"), "{hinted:#?}");
    client.save(NEW_MODEL, BROKEN_JINJA);
    let found = wait_for_problem(&mut client, NEW_MODEL, "undefined_macro_x");
    assert!(!mentions(&found, "scratch file"), "{found:#?}");
    client.shutdown();
}

fn a_new_model_file_answers_and_saves_as_a_model_once_the_project_reads_it() {
    let mut client = Client::started_and_ready("new-model-requests", &[]);
    client.open(NEW_MODEL, NEW_MODEL_TEXT);
    assert_eq!(client.text_analysed(NEW_MODEL, 1), "current");
    client.save(NEW_MODEL, NEW_MODEL_TEXT);
    client.wait_for_status("ready");
    client.wait_for_hover(NEW_MODEL, NEW_MODEL_TEXT, "customer_bk");

    let edited = NEW_MODEL_TEXT.replace("as bk", "as bk_again");
    client.change(NEW_MODEL, 2, &edited);
    client.save(NEW_MODEL, &edited);
    client.wait_for_status("ready");
    client.close(NEW_MODEL);
    let at = client.at(NEW_MODEL, "bk_again", 0);
    let column = client.request("dbtS2/columnAt", at);
    assert_eq!(column["columns"][0]["column"], "bk_again", "{column}");
    client.shutdown();
}

const UNSET_VARIABLE_MODEL: &str =
    "select '{{ env_var('S2_SESSION_TEST_NOT_SET') }}' as x\n";

fn a_new_model_file_the_project_cannot_load_shows_why() {
    let mut client = Client::started_and_ready("new-model-not-loaded", &[]);
    client.open(NEW_MODEL, UNSET_VARIABLE_MODEL);
    let hinted =
        client.wait_for_diagnostics_of_version(NEW_MODEL, 1, |found| !found.is_empty());
    assert!(mentions(&hinted, "scratch file"), "{hinted:#?}");
    client.save(NEW_MODEL, UNSET_VARIABLE_MODEL);
    let found = wait_for_problem(&mut client, NEW_MODEL, "S2_SESSION_TEST_NOT_SET");
    assert!(!mentions(&found, "scratch file"), "{found:#?}");
    client.shutdown();
}

fn a_model_turned_on_again_loses_its_turned_off_hint() {
    let mut client =
        Client::started_and_ready("turned-on-again", &[(DISABLED, DISABLED_MODEL)]);
    client.open(DISABLED, DISABLED_MODEL);
    assert_eq!(
        codes(&client.diagnostics_of_version(DISABLED, 1)),
        ["turned-off"]
    );
    let turned_on = "select 1 as one\n";
    client.change(DISABLED, 2, turned_on);
    client.save(DISABLED, turned_on);
    let found = client.wait_for_diagnostics_of_version(DISABLED, 2, |found| {
        !codes(found).contains(&"turned-off".to_string())
    });
    assert!(!mentions(&found, "scratch file"), "{found:#?}");
    client.shutdown();
}

const ORDER_TOTALS: &str = "models/marts/order_totals.sql";
const ORDER_TOTALS_SQL: &str =
    "select hub_order_hkey, amount\nfrom {{ ref('dim_order') }}\n";

/// The properties file of the marts, with the entry of `dim_customer` as a person who has
/// documented it writes it: a description, tests, a column the model no longer returns.
fn documented_marts() -> String {
    let saved = std::fs::read_to_string(lint_vault().join(MARTS_YAML)).unwrap();
    let plain = "  - name: dim_customer\n    config:\n      materialized: table\n      shard_key: customer_hkey\n      sort_key: [customer_bk]\n    columns:\n      - name: hub_customer_hkey\n      - name: customer_bk\n      - name: customer_name\n      - name: customer_email\n      - name: country_code\n";
    assert!(saved.contains(plain), "the fixture changed");
    let documented = "  - name: dim_customer\n    description: One row per customer.\n    config:\n      materialized: table\n      shard_key: customer_hkey\n      sort_key: [customer_bk]\n    columns:\n      - name: hub_customer_hkey\n        description: The key.\n        data_tests:\n          - unique\n          - not_null\n      - name: customer_bk\n        description: |-\n          The customer number,\n          as the shop gives it.\n      - name: customer_name\n      - name: customer_email\n        description: No longer in the model.\n      - name: country_code\n";
    saved.replace(plain, documented)
}

fn start_documented(name: &str) -> Client {
    start_lint_vault(
        name,
        &[
            (MARTS_YAML, &documented_marts()),
            (ORDER_TOTALS, ORDER_TOTALS_SQL),
        ],
        json!({}),
    )
}

fn model_docs(client: &mut Client, relative: &str) -> Value {
    let uri = client.uri(relative);
    client.request("dbtS2/modelDocs", json!({"textDocument": {"uri": uri}}))
}

fn column_of<'a>(docs: &'a Value, name: &str) -> &'a Value {
    docs["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|column| column["name"] == name)
        .unwrap_or_else(|| panic!("no column {name} in {docs}"))
}

fn the_documentation_of_a_model_with_an_entry_is_read_from_its_sql_and_its_yaml() {
    let mut client = start_documented("docs-with-entry");
    let docs = model_docs(&mut client, DIM);
    assert_eq!(docs["node"], "model.lint_vault.dim_customer");
    assert_eq!(docs["name"], "dim_customer");
    assert_eq!(docs["kind"], "model");
    assert_eq!(docs["materialization"], "table");
    assert_eq!(docs["tags"], json!([]));
    assert_eq!(docs["uri"], client.uri(DIM));
    assert_eq!(docs["writesTo"], MARTS_YAML);
    assert_eq!(docs["createsFile"], false);
    assert_eq!(docs["description"], "One row per customer.");
    assert_eq!(docs["descriptionReadOnly"], false);
    assert_eq!(docs["notEditable"], Value::Null);
    assert_eq!(docs["stale"], false);
    assert_eq!(docs["tests"], json!([]));
    assert_eq!(docs["entry"]["uri"], client.uri(MARTS_YAML));
    let marts = client.text(MARTS_YAML);
    assert_eq!(
        docs["entry"]["range"],
        range_of_text(&marts, "dim_customer")
    );
    let names: Vec<&str> = docs["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["name"].as_str().unwrap())
        .collect();
    // What the model returns, in its order, then what only the file lists.
    assert_eq!(
        names,
        [
            "hub_customer_hkey",
            "customer_bk",
            "customer_name",
            "country_code",
            "customer_email"
        ]
    );
    let key = column_of(&docs, "hub_customer_hkey");
    assert_eq!(key["state"], "described");
    assert_eq!(key["description"], "The key.");
    assert_eq!(key["tests"], json!(["unique", "not_null"]));
    assert_eq!(key["readOnly"], false);
    assert_eq!(key["dataType"], "char(32)");
    let number = column_of(&docs, "customer_bk");
    assert_eq!(number["state"], "described");
    assert_eq!(
        number["description"],
        "The customer number,\nas the shop gives it."
    );
    let name = column_of(&docs, "customer_name");
    assert_eq!(name["state"], "listed");
    assert_eq!(name["description"], "");
    assert_eq!(name["dataType"], "varchar(120)");
    let gone = column_of(&docs, "customer_email");
    assert_eq!(gone["state"], "notReturned");
    assert_eq!(gone["description"], "No longer in the model.");
    // The neighbours: models and sources by the name `ref` or `source` takes, with a file.
    let parents: Vec<(&str, &str)> = docs["parents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|parent| {
            (
                parent["name"].as_str().unwrap(),
                parent["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        parents,
        [("hub_customer", "model"), ("sat_customer", "model")]
    );
    assert_eq!(
        docs["parents"][0]["uri"],
        client.uri("models/raw_vault/hub_customer.sql")
    );
    assert_eq!(docs["children"], json!([]));
    client.shutdown();
}

fn the_documentation_of_a_model_without_an_entry_says_where_one_would_be_written() {
    let mut client = start_documented("docs-without-entry");
    let docs = model_docs(&mut client, ORDER_TOTALS);
    assert_eq!(docs["node"], "model.lint_vault.order_totals");
    assert_eq!(docs["materialization"], "view");
    assert_eq!(docs["entry"], Value::Null);
    assert_eq!(docs["description"], "");
    // The one list of its folder takes the entry: no new file.
    assert_eq!(docs["writesTo"], MARTS_YAML);
    assert_eq!(docs["createsFile"], false);
    assert_eq!(docs["notEditable"], Value::Null);
    let states: Vec<(&str, &str)> = docs["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| {
            (
                column["name"].as_str().unwrap(),
                column["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [("hub_order_hkey", "notInYaml"), ("amount", "notInYaml")]
    );
    assert_eq!(docs["parents"][0]["name"], "dim_order");
    // A folder with no list: a file named like the model.
    let staging = model_docs(&mut client, "models/staging/stg_orders_stream.sql");
    assert_eq!(staging["writesTo"], "models/staging/stg_orders_stream.yml");
    assert_eq!(staging["createsFile"], true);
    assert_eq!(staging["parents"][0]["name"], "raw.orders_stream");
    assert_eq!(staging["parents"][0]["kind"], "source");
    assert_eq!(
        staging["parents"][0]["uri"],
        client.uri("models/sources.yml")
    );
    client.shutdown();
}

fn the_documentation_of_a_properties_file_follows_the_entry_under_the_position() {
    let mut client = start_documented("docs-from-yaml");
    let marts = client.text(MARTS_YAML);
    let uri = client.uri(MARTS_YAML);
    for (marker, model) in [
        ("One row per customer.", "dim_customer"),
        ("customer_email", "dim_customer"),
        ("name: customer_orders\n", "customer_orders"),
        ("name: fct_order_contract", "fct_order_contract"),
    ] {
        let at = client.at_text(MARTS_YAML, &marts, marker, 2);
        let docs = client.request("dbtS2/modelDocs", at);
        assert_eq!(docs["name"], model, "{marker}: {docs}");
        assert_eq!(
            docs["uri"],
            client.uri(&format!("models/marts/{model}.sql"))
        );
    }
    // Not in an entry: the first line, the blank line before `models:`.
    let nowhere = client.request(
        "dbtS2/modelDocs",
        json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 0}}),
    );
    assert_eq!(nowhere, Value::Null);
    let without =
        client.request("dbtS2/modelDocs", json!({"textDocument": {"uri": uri}}));
    assert_eq!(without, Value::Null);
    // The text on screen wins over the saved file: an entry typed and not saved.
    let typed = marts.replace("One row per customer.", "Typed, not saved.");
    client.open(MARTS_YAML, &typed);
    let at = client.at_text(MARTS_YAML, &typed, "Typed, not saved.", 2);
    let docs = client.request("dbtS2/modelDocs", at);
    assert_eq!(docs["description"], "Typed, not saved.");
    client.shutdown();
}

fn the_documentation_of_what_is_no_model_is_null() {
    let seed = "country_code,country_name\nBE,Belgium\n";
    let seeds =
        "version: 2\n\nseeds:\n  - name: countries\n    description: The countries.\n";
    let mut client = start_lint_vault(
        "docs-no-model",
        &[("seeds/countries.csv", seed), ("models/seeds.yml", seeds)],
        json!({}),
    );
    for relative in [
        "seeds/countries.csv",
        "macros/import_chunked.sql",
        "models/sources.yml",
    ] {
        assert_eq!(model_docs(&mut client, relative), Value::Null, "{relative}");
    }
    let seeds_text = client.text("models/seeds.yml");
    let in_seed = client.at_text("models/seeds.yml", &seeds_text, "The countries.", 2);
    assert_eq!(client.request("dbtS2/modelDocs", in_seed), Value::Null);
    let sources_text = client.text("models/sources.yml");
    let in_source =
        client.at_text("models/sources.yml", &sources_text, "hub_customer", 2);
    assert_eq!(client.request("dbtS2/modelDocs", in_source), Value::Null);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": "untitled:Untitled-1", "languageId": "sql",
                                "version": 1, "text": "select 1 as one\n"}}),
    );
    let scratch = client.request(
        "dbtS2/modelDocs",
        json!({"textDocument": {"uri": "untitled:Untitled-1"}}),
    );
    assert_eq!(scratch, Value::Null);
    let outside = client.request(
        "dbtS2/modelDocs",
        json!({"textDocument": {"uri": "file:///nowhere/at/all/model.sql"}}),
    );
    assert_eq!(outside, Value::Null);
    client.shutdown();
}

fn the_documentation_of_a_model_whose_text_cannot_be_read_is_stale() {
    let mut client = start_documented("docs-stale");
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.text_analysed(DIM, 1);
    let current = model_docs(&mut client, DIM);
    assert_eq!(current["stale"], false);
    // A column typed and analysed is a column of the tab, and a save may name it.
    let typed = saved.replace(
        "details.country_code",
        "details.country_code,\n    details.segment",
    );
    client.change(DIM, 2, &typed);
    assert_eq!(client.text_analysed(DIM, 2), "current");
    let analysed = model_docs(&mut client, DIM);
    assert_eq!(analysed["stale"], false, "{analysed}");
    assert_eq!(column_of(&analysed, "segment")["state"], "notInYaml");
    // Text that does not read keeps the last columns, and says they are older.
    let broken = saved.replace(" as customers\n", " as customers {{ ref('\n");
    client.change(DIM, 3, &broken);
    assert_eq!(client.text_analysed(DIM, 3), "jinjaIncomplete");
    let stale = model_docs(&mut client, DIM);
    assert_eq!(stale["stale"], true, "{stale}");
    assert_eq!(column_of(&stale, "customer_bk")["state"], "described");
    client.shutdown();
}

/// The text with the edits of a document change applied, as the editor makes them: all
/// positions are counted in the text before any edit.
fn apply_text_edits(text: &str, edits: &Value) -> String {
    let offset = |position: &Value| {
        let line = position["line"].as_u64().unwrap() as usize;
        let character = position["character"].as_u64().unwrap() as usize;
        let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        start + character
    };
    let mut ordered: Vec<(usize, usize, &str)> = edits
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            (
                offset(&edit["range"]["start"]),
                offset(&edit["range"]["end"]),
                edit["newText"].as_str().unwrap(),
            )
        })
        .collect();
    ordered.sort_by_key(|(start, ..)| *start);
    let mut written = String::new();
    let mut copied = 0;
    for (start, end, new_text) in ordered {
        written.push_str(&text[copied..start]);
        written.push_str(new_text);
        copied = end;
    }
    written.push_str(&text[copied..]);
    written
}

fn describe_answers_an_edit_that_applies_as_it_is_and_writes_nothing() {
    let mut client = start_documented("describe-edit");
    let saved = client.text(MARTS_YAML);
    let planned = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer",
        "description": "One row per customer,\nkeyed by hub_customer_hkey.",
        "columns": [
            {"name": "customer_name", "description": "Who the customer is."},
            {"name": "customer_bk", "description": "yes"},
            {"name": "country_code", "description": "Where they live."},
        ]}),
    );
    assert_eq!(planned["outcome"], "changes", "{planned}");
    assert_eq!(
        planned["message"],
        "Wrote 4 descriptions to models/marts/_marts.yml."
    );
    assert_eq!(planned["files"], json!([client.uri(MARTS_YAML)]));
    // Nothing to confirm: no annotation anywhere, so the edit applies as it is.
    let edit = &planned["edit"];
    assert!(edit["changeAnnotations"].is_null(), "{edit}");
    let operations = edit["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 1, "{edit}");
    assert_eq!(operations[0]["textDocument"]["uri"], client.uri(MARTS_YAML));
    let edits = &operations[0]["edits"];
    assert!(
        edits
            .as_array()
            .unwrap()
            .iter()
            .all(|each| each["annotationId"].is_null())
    );
    let written = apply_text_edits(&saved, edits);
    let expected = saved
        .replace(
            "    description: One row per customer.\n",
            "    description: |-\n      One row per customer,\n      keyed by hub_customer_hkey.\n",
        )
        .replace(
            "        description: |-\n          The customer number,\n          as the shop gives it.\n",
            "        description: \"yes\"\n",
        )
        .replace(
            "      - name: customer_name\n",
            "      - name: customer_name\n        description: Who the customer is.\n",
        )
        .replace(
            "      - name: country_code\n",
            "      - name: country_code\n        description: Where they live.\n",
        );
    assert_eq!(written, expected);
    // The server never writes: the editor makes the edit.
    assert_eq!(client.text(MARTS_YAML), saved);
    client.shutdown();
}

fn describe_creates_the_file_of_a_model_without_an_entry() {
    let mut client = start_documented("describe-new-file");
    let planned = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.stg_orders_stream",
               "description": "The orders as the stream gives them.", "columns": []}),
    );
    assert_eq!(planned["outcome"], "changes", "{planned}");
    assert_eq!(
        planned["message"],
        "Wrote 1 description to models/staging/stg_orders_stream.yml."
    );
    let created = client.uri("models/staging/stg_orders_stream.yml");
    assert_eq!(planned["files"], json!([created]));
    let operations = planned["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 2, "{planned}");
    assert_eq!(operations[0]["kind"], "create");
    assert_eq!(operations[0]["uri"], created);
    assert!(operations[0]["annotationId"].is_null());
    assert_eq!(
        operations[1]["edits"][0]["newText"],
        "version: 2\n\nmodels:\n  - name: stg_orders_stream\n    description: The orders as the stream gives them.\n"
    );
    assert!(operations[1]["edits"][0]["annotationId"].is_null());
    assert!(
        !client
            .root
            .join("models/staging/stg_orders_stream.yml")
            .exists()
    );
    // A model with columns known, in a folder whose one list takes the entry.
    let totals = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.order_totals",
               "columns": [{"name": "amount", "description": "The total."}]}),
    );
    assert_eq!(totals["outcome"], "changes", "{totals}");
    assert_eq!(
        totals["message"],
        "Wrote 1 description to models/marts/_marts.yml."
    );
    let written = apply_text_edits(
        &client.text(MARTS_YAML),
        &totals["edit"]["documentChanges"][0]["edits"],
    );
    assert!(
        written.ends_with("  - name: order_totals\n    description: \"\"\n    columns:\n      - name: hub_order_hkey\n        description: \"\"\n      - name: amount\n        description: The total.\n"),
        "{written}"
    );
    assert!(
        client
            .text(MARTS_YAML)
            .ends_with("data_type: decimal(18,2)\n")
    );
    client.shutdown();
}

fn describe_refuses_with_a_sentence_and_says_when_there_is_nothing_to_write() {
    let mut client = start_documented("describe-refused");
    let nothing = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer",
               "description": "One row per customer.",
               "columns": [{"name": "customer_bk", "description": "The customer number,\nas the shop gives it."}]}),
    );
    assert_eq!(nothing["outcome"], "nothing", "{nothing}");
    assert_eq!(
        nothing["message"],
        "Nothing to write: the descriptions are as the project has them already."
    );
    assert_eq!(nothing["edit"], Value::Null);
    assert_eq!(nothing["files"], json!([]));
    let unknown = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer",
               "columns": [{"name": "nobody", "description": "x"}]}),
    );
    assert_eq!(unknown["outcome"], "refused");
    assert_eq!(
        unknown["message"],
        "nobody is not a column of dim_customer: the model does not return it and its properties file does not list it."
    );
    assert_eq!(unknown["edit"], Value::Null);
    let no_model = client.request(
        "dbtS2/describe",
        json!({"node": "source.lint_vault.raw.hub_customer", "description": "x", "columns": []}),
    );
    assert_eq!(no_model["outcome"], "refused");
    assert_eq!(
        no_model["message"],
        "source.lint_vault.raw.hub_customer is not a model or snapshot of this project, so there is nothing to describe in it."
    );
    let long = "x".repeat(8193);
    let over = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer", "description": long, "columns": []}),
    );
    assert_eq!(over["outcome"], "refused");
    assert_eq!(
        over["message"],
        "The description of dim_customer is 8193 bytes long: a description is at most 8192 bytes."
    );
    // A file saved since the project was read is not what the columns come from.
    let saved = client.text(DIM);
    write_later(&client.root.join(DIM), &format!("{saved}\n"));
    let unread = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer", "description": "Changed.", "columns": []}),
    );
    assert_eq!(unread["outcome"], "refused", "{unread}");
    assert_eq!(
        unread["message"],
        "models/marts/dim_customer.sql changed since dbt S2 last read the project. Try again once it is read."
    );
    client.shutdown();
}
