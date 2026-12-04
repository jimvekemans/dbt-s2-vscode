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

const TESTS: [Test; 18] = [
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
        let scratch = scratch_root().join(name);
        let _ = std::fs::remove_dir_all(&scratch);
        let project = scratch.join("project");
        copy_directory(&fixture(), &project);
        for (path, text) in extra_files {
            std::fs::write(project.join(path), text).unwrap();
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
        let options = json!({
            "projectDir": project.display().to_string(),
            "cacheDir": scratch.join("cache").display().to_string(),
            "debounceMs": 50,
        });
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
    assert!(text.starts_with("**version_nr** · window\n"), "{text}");
    assert!(
        text.contains("row_number() over (partition by hub_customer_hkey"),
        "{text}"
    );
    assert!(
        text.contains("- [sat_customer_details.dv_cdc_ts]("),
        "{text}"
    );
    assert!(text.contains("Feeds 1 column in 1 model"), "{text}");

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
    let at = client.at("models/marts/dim_customer.sql", "customer_name_uc", 2);
    let hover = client.request("textDocument/hover", at);
    let text = hover["contents"]["value"].as_str().unwrap().to_string();
    // `- [model.column](file:///...sql#L<line>,<character>)`, the first into a model file.
    let (name, link) = text
        .lines()
        .filter_map(|line| line.strip_prefix("- ["))
        .filter_map(|line| line.split_once("]("))
        .find(|(_, link)| link.contains(".sql#L"))
        .unwrap_or_else(|| panic!("no link into a model in {text}"));
    let (uri, place) = link.trim_end_matches(')').split_once("#L").unwrap();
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
        (Some(1), Some(17))
    );
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.starts_with("SQL syntax error"), "{message}");
    assert!(!message.contains("Line:"), "{message}");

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
        (Some(0), Some(26))
    );
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.contains("undefined_macro_x"), "{message}");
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
    break_and_fix(&mut client, dim, &broken, (0, 43), "undefined_macro_x");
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
