//! `render_unsaved` (feature `spike`) on `fixtures/mini_vault`, offline.
//!
//! A plain `main`, as in `mini_vault.rs`: placeholders before any thread, one
//! project per process at a time.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use s2_engine::{EngineOptions, EngineProject, gather_offline_environment};
use s2_graph::index_project;
use s2_project::{
    NodeId, ProjectSnapshot, ProjectSource, RenderVariant, SourceColumns,
};
use s2_sourcemap::SourceMap;

type Test = (&'static str, fn());

const TESTS: [Test; 7] = [
    (
        "unsaved_text_equal_to_the_file_renders_the_stored_sql",
        unsaved_text_equal_to_the_file_renders_the_stored_sql,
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
        "broken_jinja_is_an_error_not_a_panic",
        broken_jinja_is_an_error_not_a_panic,
    ),
    (
        "rendering_unsaved_text_writes_nothing_into_the_project",
        rendering_unsaved_text_writes_nothing_into_the_project,
    ),
    (
        "the_loaded_project_is_unchanged_afterwards",
        the_loaded_project_is_unchanged_afterwards,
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

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mini_vault")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-unsaved-tests-{}", std::process::id()))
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
    let root = scratch_root().join(name);
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("project");
    let cache = root.join("cache");
    copy_directory(&fixture(), &project);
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
        .render_unsaved(&model_id(model), RenderVariant::Normal, text)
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

fn unsaved_text_equal_to_the_file_renders_the_stored_sql() {
    let loaded = load("equal");
    let mut compared = 0;
    for node in loaded.snapshot.enabled_nodes() {
        if !node.id.0.starts_with("model.") {
            continue;
        }
        let path = loaded.project.join(node.file_path.as_ref().unwrap());
        let text = std::fs::read_to_string(path).unwrap();
        for stored in &node.renders {
            let unsaved = loaded
                .engine
                .render_unsaved(&node.id, stored.variant, &text)
                .unwrap_or_else(|error| panic!("{}: {error}", node.name));
            assert_eq!(
                unsaved.sql, stored.sql,
                "{} {:?}",
                node.name, stored.variant
            );
            let source_map = SourceMap::from_render_spans(
                &unsaved.spans.unwrap(),
                &text,
                &unsaved.sql,
            );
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
    assert_eq!(compared, 10);
    let dim = stored_sql(&loaded.snapshot, "dim_customer", RenderVariant::Normal);
    assert!(dim.contains("__dbt__cte__stg_customer_names"), "{dim}");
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

fn broken_jinja_is_an_error_not_a_panic() {
    let loaded = load("broken");
    let saved = template(&loaded, "dim_customer");
    for broken in [
        format!("{saved}{{{{ ref('"),
        format!("{saved}{{{{ s2_no_such_macro() }}}}"),
        format!("{saved}{{% if true %}}"),
    ] {
        let result = loaded.engine.render_unsaved(
            &model_id("dim_customer"),
            RenderVariant::Normal,
            &broken,
        );
        assert!(result.is_err(), "{broken}");
    }
    let unknown = loaded.engine.render_unsaved(
        &NodeId("model.mini_vault.no_such_model".to_string()),
        RenderVariant::Normal,
        "select 1",
    );
    assert!(unknown.is_err());
    let fine = render(&loaded, "dim_customer", &saved);
    assert_eq!(
        fine,
        stored_sql(&loaded.snapshot, "dim_customer", RenderVariant::Normal)
    );
}

fn rendering_unsaved_text_writes_nothing_into_the_project() {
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
    let _ = loaded.engine.render_unsaved(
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
        .render_unsaved(
            &model_id("fct_orders"),
            RenderVariant::FullRefresh,
            &full_refresh_text,
        )
        .unwrap();
    assert!(full_refresh.sql.contains("'2020-01-01'"));
    for _ in 0..3 {
        render(&loaded, "customer_profile", "select 1 as one");
        render(&loaded, "hub_customer", "select 1 as one");
        let _ = loaded.engine.render_unsaved(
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
