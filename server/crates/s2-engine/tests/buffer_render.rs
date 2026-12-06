//! `render_buffer` on `fixtures/mini_vault`, offline; the saved texts of
//! `lint_vault` and `live_shop` too, each in a process of its own.
//!
//! A plain `main`, as in `mini_vault.rs`: placeholders before any thread, one
//! project per process at a time.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use s2_engine::{
    CannotRender, EngineOptions, EngineProject, gather_offline_environment,
};
use s2_graph::index_project;
use s2_project::{
    NodeId, NodeKind, ProjectSnapshot, ProjectSource, RenderVariant, SourceColumns,
};
use s2_sourcemap::SourceMap;

type Test = (&'static str, fn());

const TESTS: [Test; 10] = [
    (
        "saved_text_renders_the_stored_sql",
        saved_text_renders_the_stored_sql,
    ),
    (
        "an_edit_in_literal_text_shows_in_the_render",
        an_edit_in_literal_text_shows_in_the_render,
    ),
    ("a_newly_typed_ref_resolves", a_newly_typed_ref_resolves),
    (
        "a_changed_macro_argument_renders_differently",
        a_changed_macro_argument_renders_differently,
    ),
    (
        "broken_jinja_is_an_error_with_its_place",
        broken_jinja_is_an_error_with_its_place,
    ),
    (
        "a_render_that_does_not_end_is_stopped",
        a_render_that_does_not_end_is_stopped,
    ),
    (
        "a_text_of_nothing_but_white_space_has_no_sql",
        a_text_of_nothing_but_white_space_has_no_sql,
    ),
    (
        "rendering_a_buffer_writes_nothing",
        rendering_a_buffer_writes_nothing,
    ),
    (
        "the_loaded_project_is_unchanged_afterwards",
        the_loaded_project_is_unchanged_afterwards,
    ),
    (
        "selected_resources_is_the_whole_selection_in_every_render",
        selected_resources_is_the_whole_selection_in_every_render,
    ),
];

/// Set for the child process that checks one other fixture.
const FIXTURE_VARIABLE: &str = "S2_BUFFER_RENDER_FIXTURE";
const OTHER_FIXTURES: [&str; 2] = ["lint_vault", "live_shop"];

fn main() {
    let fixture_name =
        std::env::var(FIXTURE_VARIABLE).unwrap_or_else(|_| "mini_vault".to_string());
    let placeholders = gather_offline_environment(&EngineOptions::for_project(
        &fixture(&fixture_name),
    ))
    .expect("fixture environment");
    for placeholder in &placeholders {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    if fixture_name != "mini_vault" {
        let outcome = catch_unwind(|| check_saved_texts(&fixture_name));
        let _ = std::fs::remove_dir_all(scratch_root());
        std::process::exit(if outcome.is_ok() { 0 } else { 101 });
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

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-buffer-tests-{}", std::process::id()))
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

struct Loaded {
    engine: EngineProject,
    snapshot: ProjectSnapshot,
    project: PathBuf,
    cache: PathBuf,
}

/// A fresh copy, indexed as the binary indexes it (introspection passes included).
fn load(name: &str) -> Loaded {
    load_fixture("mini_vault", name, |_| {})
}

fn load_fixture(fixture_name: &str, name: &str, prepare: impl FnOnce(&Path)) -> Loaded {
    let root = scratch_root().join(name);
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("project");
    let cache = root.join("cache");
    copy_directory(&fixture(fixture_name), &project);
    prepare(&project);
    let options = EngineOptions::for_project(&project).cache_in(&cache);
    let mut engine = EngineProject::open(options).unwrap();
    let indexed = index_project(&mut engine, SourceColumns::Complete).unwrap();
    Loaded {
        engine,
        snapshot: indexed.snapshot,
        project,
        cache,
    }
}

fn model_id(name: &str) -> NodeId {
    NodeId(format!("model.mini_vault.{name}"))
}

fn template(loaded: &Loaded, model: &str) -> String {
    let node = &loaded.snapshot.nodes[&model_id(model)];
    let path = loaded.project.join(node.file_path.as_ref().unwrap());
    std::fs::read_to_string(path).unwrap()
}

fn render(loaded: &Loaded, model: &str, text: &str) -> String {
    loaded
        .engine
        .render_buffer(&model_id(model), RenderVariant::Normal, text)
        .unwrap_or_else(|error| panic!("{model}: {error}"))
        .sql
}

fn stored_sql(
    snapshot: &ProjectSnapshot,
    model: &str,
    variant: RenderVariant,
) -> String {
    let node = &snapshot.nodes[&model_id(model)];
    node.find_render(variant).unwrap().sql.clone()
}

/// Every file and directory with its size and modification time.
fn list_tree(root: &Path) -> BTreeMap<PathBuf, (u64, SystemTime)> {
    let mut listing = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            let metadata = std::fs::metadata(&path).unwrap();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            listing.insert(relative, (metadata.len(), metadata.modified().unwrap()));
            if metadata.is_dir() {
                pending.push(path);
            }
        }
    }
    listing
}

/// Every model of the fixture, every variant it renders in: the saved text renders
/// to the stored SQL and source map. Returns how many renders were compared.
fn compare_saved_texts(loaded: &Loaded) -> usize {
    let mut compared = 0;
    for node in loaded.snapshot.enabled_nodes() {
        if node.kind != NodeKind::Model {
            continue;
        }
        let path = loaded.project.join(node.file_path.as_ref().unwrap());
        let text = std::fs::read_to_string(path).unwrap();
        for stored in &node.renders {
            let buffer = loaded
                .engine
                .render_buffer(&node.id, stored.variant, &text)
                .unwrap_or_else(|error| panic!("{}: {error}", node.name));
            assert_eq!(buffer.sql, stored.sql, "{} {:?}", node.name, stored.variant);
            let source_map =
                SourceMap::from_render_spans(&buffer.spans, &text, &buffer.sql);
            assert_eq!(
                Some(&source_map),
                stored.source_map.as_ref(),
                "{} {:?}",
                node.name,
                stored.variant
            );
            compared += 1;
        }
    }
    compared
}

fn check_saved_texts(fixture_name: &str) {
    let loaded = load_fixture(fixture_name, fixture_name, |_| {});
    let compared = compare_saved_texts(&loaded);
    assert!(compared > 5, "{fixture_name}: {compared}");
}

fn saved_text_renders_the_stored_sql() {
    let loaded = load("equal");
    assert_eq!(compare_saved_texts(&loaded), 10);
    let dim = stored_sql(&loaded.snapshot, "dim_customer", RenderVariant::Normal);
    assert!(dim.contains("__dbt__cte__stg_customer_names"), "{dim}");
    drop(loaded);
    let me = std::env::current_exe().unwrap();
    for other in OTHER_FIXTURES {
        let status = std::process::Command::new(&me)
            .env(FIXTURE_VARIABLE, other)
            .status()
            .unwrap();
        assert!(status.success(), "{other}");
    }
}

fn an_edit_in_literal_text_shows_in_the_render() {
    let loaded = load("literal");
    let text = template(&loaded, "dim_customer")
        .replace("n.customer_name_uc", "n.customer_name_uc, 1 as touched");
    let sql = render(&loaded, "dim_customer", &text);
    assert!(sql.contains("n.customer_name_uc, 1 as touched"), "{sql}");
    assert!(sql.contains("__dbt__cte__stg_customer_names"), "{sql}");
    let stored = stored_sql(&loaded.snapshot, "dim_customer", RenderVariant::Normal);
    assert!(!stored.contains("touched"));
}

fn a_newly_typed_ref_resolves() {
    let loaded = load("new_ref");
    let text = format!(
        "{}\nunion all\nselect hub_customer_hkey, customer_bk, 'dim' as origin from {{{{ ref('dim_customer') }}}}\n",
        template(&loaded, "all_customers").trim_end()
    );
    let node = &loaded.snapshot.nodes[&model_id("all_customers")];
    assert!(!node.depends_on.contains(&model_id("dim_customer")));
    let sql = render(&loaded, "all_customers", &text);
    assert!(sql.contains("from `analytics`.`dim_customer`"), "{sql}");
}

fn a_changed_macro_argument_renders_differently() {
    let loaded = load("macro_argument");
    let saved = template(&loaded, "sat_customer_details");
    let before = render(&loaded, "sat_customer_details", &saved);
    let text = saved.replace("'s.dv_cdc_ts'", "'s.customer_email'");
    let after = render(&loaded, "sat_customer_details", &text);
    assert!(before.contains("order by s.dv_cdc_ts desc"), "{before}");
    assert!(after.contains("order by s.customer_email desc"), "{after}");
}

fn expect_jinja(
    result: Result<s2_engine::BufferRender, CannotRender>,
) -> (String, Option<s2_engine::TemplatePlace>) {
    match result {
        Err(CannotRender::Jinja { message, at }) => (message, at),
        Err(other) => panic!("expected a Jinja error, got {other:?}"),
        Ok(render) => panic!("expected a Jinja error, got {}", render.sql),
    }
}

fn broken_jinja_is_an_error_with_its_place() {
    let loaded = load("broken");
    let saved = template(&loaded, "dim_customer");
    let file = PathBuf::from("models/marts/dim_customer.sql");
    let last_line = saved.lines().count() as u32 + 1;
    let render_broken = |broken: &str| {
        loaded.engine.render_buffer(
            &model_id("dim_customer"),
            RenderVariant::Normal,
            broken,
        )
    };

    let (message, at) = expect_jinja(render_broken(&format!("{saved}{{{{ ref('")));
    assert!(!message.contains("(in "), "{message}");
    assert!(!message.starts_with("Failed to render"), "{message}");
    let at = at.expect("an unclosed string has a place");
    assert_eq!((at.file.as_path(), at.line), (file.as_path(), last_line));

    let unknown = format!("{saved}select {{{{ s2_no_such_macro() }}}}");
    let (message, at) = expect_jinja(render_broken(&unknown));
    assert!(message.contains("s2_no_such_macro"), "{message}");
    let at = at.expect("an unknown macro has a place");
    assert_eq!((at.file.as_path(), at.line), (file.as_path(), last_line));
    assert!(at.column >= 1 && at.column <= 8, "{at:?}");

    let (message, _) = expect_jinja(render_broken(&format!("{saved}{{% if true %}}")));
    assert!(
        message.contains("end of input") || message.contains("endif"),
        "{message}"
    );

    let unknown_model = loaded.engine.render_buffer(
        &NodeId("model.mini_vault.no_such_model".to_string()),
        RenderVariant::Normal,
        "select 1",
    );
    assert!(matches!(unknown_model, Err(CannotRender::NotInProject)));
    let fine = render(&loaded, "dim_customer", &saved);
    assert_eq!(
        fine,
        stored_sql(&loaded.snapshot, "dim_customer", RenderVariant::Normal)
    );
}

fn a_text_of_nothing_but_white_space_has_no_sql() {
    let loaded = load("no_sql");
    for text in ["", "\n", "  \n\t\n"] {
        let result = loaded.engine.render_buffer(
            &model_id("dim_customer"),
            RenderVariant::Normal,
            text,
        );
        let (message, at) = expect_jinja(result);
        assert_eq!(message, "the engine produced no SQL for it", "{text:?}");
        assert_eq!(at, None);
    }
    let comment = loaded.engine.render_buffer(
        &model_id("dim_customer"),
        RenderVariant::Normal,
        "-- nothing yet\n",
    );
    assert!(comment.is_ok(), "{comment:?}");
}

fn a_render_that_does_not_end_is_stopped() {
    let loaded = load("endless");
    let endless = "{% for i in range(10000) %}{% for j in range(10000) %}x{% endfor %}{% endfor %}";
    let started = Instant::now();
    let result = loaded.engine.render_buffer(
        &model_id("dim_customer"),
        RenderVariant::Normal,
        endless,
    );
    let took = started.elapsed();
    assert!(
        matches!(result, Err(CannotRender::TookTooLong)),
        "{result:?}"
    );
    assert!(took < Duration::from_secs(10), "{took:?}");
    println!(
        "    an endless render stopped after {} ms",
        took.as_millis()
    );
    let saved = template(&loaded, "dim_customer");
    assert_eq!(
        render(&loaded, "dim_customer", &saved),
        stored_sql(&loaded.snapshot, "dim_customer", RenderVariant::Normal)
    );
}

fn rendering_a_buffer_writes_nothing() {
    let loaded = load("writes");
    let project_before = list_tree(&loaded.project);
    let cache_before = list_tree(&loaded.cache);
    for model in [
        "stg_customer_names",
        "dim_customer",
        "hub_customer",
        "customer_profile",
    ] {
        let text = format!("{}\n-- edited\n", template(&loaded, model));
        render(&loaded, model, &text);
    }
    let _ = loaded.engine.render_buffer(
        &model_id("stg_customer_names"),
        RenderVariant::Normal,
        "{{ ref('",
    );
    assert_eq!(list_tree(&loaded.project), project_before);
    assert_eq!(list_tree(&loaded.cache), cache_before);
}

fn the_loaded_project_is_unchanged_afterwards() {
    let mut loaded = load("unchanged");
    let asked_before = loaded.engine.gather_introspected_relations();
    assert!(
        asked_before
            .iter()
            .any(|relation| relation.asked_by.contains(&model_id("customer_profile"))),
        "{asked_before:?}"
    );
    let full_refresh_text = template(&loaded, "fct_orders");
    let full_refresh = loaded
        .engine
        .render_buffer(
            &model_id("fct_orders"),
            RenderVariant::FullRefresh,
            &full_refresh_text,
        )
        .unwrap();
    assert!(full_refresh.sql.contains("'2020-01-01'"));
    for _ in 0..3 {
        render(&loaded, "customer_profile", "select 1 as one");
        render(&loaded, "hub_customer", "select 1 as one");
        let _ = loaded.engine.render_buffer(
            &model_id("customer_profile"),
            RenderVariant::Normal,
            "{{ adapter.get_columns_in_relation(ref('dim_customer')) }}{{ ref('",
        );
    }
    assert_eq!(loaded.engine.gather_introspected_relations(), asked_before);
    let update = loaded.engine.refresh_changed_files(&[]).unwrap();
    assert!(update.changed_nodes.is_empty());
    assert_eq!(update.snapshot, loaded.snapshot);
    assert!(loaded.engine.last_rendered_files().is_empty());
    let normal = render(&loaded, "fct_orders", &full_refresh_text);
    assert!(normal.contains("max(order_ts)"), "{normal}");
    loaded.snapshot = update.snapshot;
}

const SELECTION_PROBE: &str = "models/marts/selection_probe.sql";

/// A model that loops over `selected_resources`: the same SQL at the full load,
/// after a save of it, and for the text on screen.
fn selected_resources_is_the_whole_selection_in_every_render() {
    let probe = "select\n{%- for id in selected_resources %}\n    '{{ id }}' as c{{ loop.index }},\n{%- endfor %}\n    {{ selected_resources | length }} as selected\n";
    let mut loaded = load_fixture("mini_vault", "selection", |project| {
        std::fs::write(project.join(SELECTION_PROBE), probe).unwrap();
    });
    let at_load =
        stored_sql(&loaded.snapshot, "selection_probe", RenderVariant::Normal);
    let rendered = loaded
        .snapshot
        .enabled_nodes()
        .filter(|node| matches!(node.kind, NodeKind::Model | NodeKind::Snapshot))
        .count();
    assert!(
        at_load.contains(&format!("{rendered} as selected")),
        "{at_load}"
    );

    let saved_again = format!("{{# saved again #}}{probe}");
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(loaded.project.join(SELECTION_PROBE), &saved_again).unwrap();
    let update = loaded
        .engine
        .refresh_changed_files(&[loaded.project.join(SELECTION_PROBE)])
        .unwrap();
    loaded.snapshot = update.snapshot;
    let after_save =
        stored_sql(&loaded.snapshot, "selection_probe", RenderVariant::Normal);
    assert_eq!(after_save, at_load);

    let other = "models/marts/dim_customer.sql";
    let edited = format!(
        "{}\n-- saved\n",
        std::fs::read_to_string(loaded.project.join(other)).unwrap()
    );
    std::fs::write(loaded.project.join(other), edited).unwrap();
    let update = loaded
        .engine
        .refresh_changed_files(&[loaded.project.join(other)])
        .unwrap();
    loaded.snapshot = update.snapshot;
    for text in [probe.to_string(), saved_again] {
        assert_eq!(render(&loaded, "selection_probe", &text), at_load);
    }
}
