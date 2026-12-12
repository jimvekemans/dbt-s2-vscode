//! The engine on `fixtures/mini_vault`, offline.
//!
//! A plain `main` instead of the test harness: the offline placeholders must be in
//! the environment before any thread exists, as in the `dbt-s2` binary, and the fork
//! allows one project at a time per process, so the tests run one after another.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use s2_engine::{
    EngineError, EngineOptions, EngineProject, EnvPlaceholder, PackageInstall,
    gather_offline_environment,
};
use s2_graph::index_project;
use s2_project::{
    NodeId, ProjectSnapshot, ProjectSource, RenderVariant, SourceColumns,
};

static PLACEHOLDERS: OnceLock<Vec<EnvPlaceholder>> = OnceLock::new();

type Test = (&'static str, fn());

const TESTS: [Test; 11] = [
    (
        "compiles_mini_vault_without_a_connection",
        compiles_mini_vault_without_a_connection,
    ),
    (
        "answers_get_columns_in_relation_from_the_catalog",
        answers_get_columns_in_relation_from_the_catalog,
    ),
    (
        "renders_incremental_models_in_both_variants",
        renders_incremental_models_in_both_variants,
    ),
    (
        "writes_nothing_in_the_project_except_the_gitignore_line",
        writes_nothing_in_the_project_except_the_gitignore_line,
    ),
    (
        "never_runs_on_run_start_or_on_run_end_hooks",
        never_runs_on_run_start_or_on_run_end_hooks,
    ),
    (
        "does_not_install_packages_until_asked",
        does_not_install_packages_until_asked,
    ),
    (
        "names_the_missing_env_var_it_replaced",
        names_the_missing_env_var_it_replaced,
    ),
    (
        "recompiles_only_the_changed_model",
        recompiles_only_the_changed_model,
    ),
    (
        "falls_back_to_a_full_compile_when_a_file_is_added_or_deleted",
        falls_back_to_a_full_compile_when_a_file_is_added_or_deleted,
    ),
    (
        "re_renders_a_model_when_its_introspection_answer_changes",
        re_renders_a_model_when_its_introspection_answer_changes,
    ),
    (
        "compiles_models_the_default_selector_leaves_out",
        compiles_models_the_default_selector_leaves_out,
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

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mini_vault")
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-engine-tests-{}", std::process::id()))
}

/// A fresh copy of the fixture, and a cache directory outside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = scratch_root().join(name);
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("project");
    copy_directory(&fixture(), &project);
    (project, root.join("cache"))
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

fn open(project: &Path, cache: &Path) -> EngineProject {
    EngineProject::open(EngineOptions::for_project(project).cache_in(cache)).unwrap()
}

fn load(name: &str) -> (EngineProject, ProjectSnapshot, PathBuf) {
    let (project, cache) = prepare_copy(name);
    let mut engine = open(&project, &cache);
    let snapshot = engine.load_project().unwrap();
    (engine, snapshot, project)
}

fn model_id(name: &str) -> NodeId {
    NodeId(format!("model.mini_vault.{name}"))
}

fn sql(snapshot: &ProjectSnapshot, model: &str, variant: RenderVariant) -> String {
    let node = &snapshot.nodes[&model_id(model)];
    node.find_render(variant)
        .unwrap_or_else(|| panic!("{model} has no {variant:?} render"))
        .sql
        .clone()
}

/// Bumps the modification time: the fork detects changes by it.
fn write_later(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(2))
        .unwrap();
}

fn rendered_files(engine: &EngineProject) -> Vec<String> {
    let mut files: Vec<String> = engine
        .last_rendered_files()
        .iter()
        .map(|(_, file)| file.display().to_string())
        .collect();
    files.sort();
    files
}

fn tree_hash(root: &Path) -> BTreeMap<PathBuf, u64> {
    let mut hashes = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                hashes.insert(relative, 0);
                pending.push(path);
            } else {
                let mut hasher = DefaultHasher::new();
                std::fs::read(&path).unwrap().hash(&mut hasher);
                hashes.insert(relative, hasher.finish());
            }
        }
    }
    hashes
}

fn compiles_mini_vault_without_a_connection() {
    let (_, snapshot, _) = load("compiles");
    assert!(snapshot.problems.is_empty(), "{:?}", snapshot.problems);
    let models: Vec<&str> = snapshot
        .enabled_nodes()
        .filter(|node| node.id.0.starts_with("model."))
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(models.len(), 9, "{models:?}");
    for node in snapshot
        .enabled_nodes()
        .filter(|node| node.id.0.starts_with("model."))
    {
        assert!(
            node.find_render(RenderVariant::Normal).is_some(),
            "{}",
            node.name
        );
    }
    let details = &snapshot.nodes[&model_id("sat_customer_details")];
    let render = details.find_render(RenderVariant::Normal).unwrap();
    assert!(render.source_map.is_some());
}

fn answers_get_columns_in_relation_from_the_catalog() {
    let (engine, snapshot, _) = load("columns");
    let hub = sql(&snapshot, "hub_customer", RenderVariant::Normal);
    assert!(
        hub.contains("substring_index(customer_bk, '|', 1) as customer_bk_system"),
        "{hub}"
    );
    assert!(engine.stats().questions_answered > 0);
}

fn renders_incremental_models_in_both_variants() {
    let (_, snapshot, _) = load("incremental");
    let normal = sql(&snapshot, "fct_orders", RenderVariant::Normal);
    let full_refresh = sql(&snapshot, "fct_orders", RenderVariant::FullRefresh);
    assert!(
        normal.contains("select max(order_ts) from `analytics`.`fct_orders`"),
        "{normal}"
    );
    assert!(!normal.contains("2020-01-01"), "{normal}");
    assert!(full_refresh.contains("'2020-01-01'"), "{full_refresh}");
    assert!(!full_refresh.contains("max(order_ts)"), "{full_refresh}");
    let view = &snapshot.nodes[&model_id("dim_customer")];
    assert!(view.find_render(RenderVariant::FullRefresh).is_none());
}

fn writes_nothing_in_the_project_except_the_gitignore_line() {
    let (project, cache) = prepare_copy("writes");
    // The fixture ignores `dbt_internal_packages/` already, so that compiling it in place
    // leaves nothing modified; this copy does not, for dbt to add the line.
    std::fs::write(
        project.join(".gitignore"),
        "target/\nlogs/\ndbt_packages/\n",
    )
    .unwrap();
    let before = tree_hash(&project);
    let gitignore_before = std::fs::read_to_string(project.join(".gitignore")).unwrap();
    let mut engine = open(&project, &cache);
    let mut indexed = index_project(&mut engine, SourceColumns::Complete).unwrap();
    indexed.refresh_changed_files(&mut engine, &[]).unwrap();
    let after = tree_hash(&project);
    let changed: BTreeSet<&PathBuf> = before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .collect();
    assert_eq!(changed, BTreeSet::from([&PathBuf::from(".gitignore")]));
    let gitignore_after = std::fs::read_to_string(project.join(".gitignore")).unwrap();
    assert_eq!(
        gitignore_after,
        format!("{gitignore_before}dbt_internal_packages/\n")
    );
    assert!(cache.join("target/compiled").is_dir());
}

fn never_runs_on_run_start_or_on_run_end_hooks() {
    let (engine, _, project) = load("hooks");
    let project_yml = std::fs::read_to_string(project.join("dbt_project.yml")).unwrap();
    assert!(
        project_yml.contains("on-run-start:") && project_yml.contains("on-run-end:")
    );
    assert_eq!(engine.stats().statements_received, 0);
}

fn does_not_install_packages_until_asked() {
    let (project, cache) = prepare_copy("packages");
    let packages = "packages:\n  - package: dbt-labs/dbt_utils\n    version: 1.4.2\n";
    std::fs::write(project.join("packages.yml"), packages).unwrap();
    let error =
        EngineProject::open(EngineOptions::for_project(&project).cache_in(&cache))
            .err()
            .expect("packages are missing");
    let EngineError::PackagesMissing { missing, .. } = &error else {
        panic!("{error}");
    };
    assert_eq!(missing, &["dbt-labs/dbt_utils"]);
    assert!(error.to_string().contains("dbt-labs/dbt_utils"), "{error}");
    assert!(!project.join("dbt_packages").exists());
    let allowed = EngineOptions::for_project(&project)
        .cache_in(&cache)
        .install_packages(PackageInstall::WhenMissing);
    assert!(EngineProject::open(allowed).is_ok());
}

fn names_the_missing_env_var_it_replaced() {
    let replaced: Vec<&str> = PLACEHOLDERS
        .get()
        .unwrap()
        .iter()
        .map(|placeholder| placeholder.name.as_str())
        .filter(|name| name.starts_with("S2_"))
        .collect();
    assert_eq!(replaced, ["S2_HOST", "S2_USER", "S2_PASSWORD"]);

    let (project, cache) = prepare_copy("env");
    let profiles = std::fs::read_to_string(project.join("profiles.yml")).unwrap();
    let profiles = profiles.replace(
        "database: analytics",
        "database: \"{{ env_var('S2_NEVER_SET_IN_TESTS') }}\"",
    );
    std::fs::write(project.join("profiles.yml"), profiles).unwrap();
    let options = EngineOptions::for_project(&project).cache_in(&cache);
    let missing = gather_offline_environment(&options).unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].name, "S2_NEVER_SET_IN_TESTS");
    assert!(missing[0].needed_by.ends_with("profiles.yml"));
    let error = EngineProject::open(options)
        .err()
        .expect("variable is missing");
    assert!(
        error.to_string().contains("S2_NEVER_SET_IN_TESTS"),
        "{error}"
    );
}

fn recompiles_only_the_changed_model() {
    let (mut engine, _, project) = load("recompile");
    let idle = engine.refresh_changed_files(&[]).unwrap();
    assert!(idle.changed_nodes.is_empty());
    assert!(rendered_files(&engine).is_empty());

    let dim = project.join("models/marts/dim_customer.sql");
    let text = std::fs::read_to_string(&dim).unwrap();
    write_later(
        &dim,
        &text.replace("n.customer_name_uc", "n.customer_name_uc, 1 as touched"),
    );
    let update = engine.refresh_changed_files(&[dim]).unwrap();
    assert_eq!(update.changed_nodes, [model_id("dim_customer")]);
    assert_eq!(rendered_files(&engine), ["models/marts/dim_customer.sql"]);
    assert!(
        sql(&update.snapshot, "dim_customer", RenderVariant::Normal)
            .contains("1 as touched")
    );
    assert_eq!(engine.stats().full_loads, 1);
    assert_eq!(engine.stats().incremental_compiles, 1);
}

fn falls_back_to_a_full_compile_when_a_file_is_added_or_deleted() {
    let (mut engine, _, project) = load("added");
    let added = project.join("models/marts/zz_added.sql");
    write_later(&added, "select 1 as one\n");
    let update = engine
        .refresh_changed_files(std::slice::from_ref(&added))
        .unwrap();
    assert_eq!(update.changed_nodes, [model_id("zz_added")]);
    assert_eq!(engine.stats().full_loads, 2);
    assert_eq!(
        sql(&update.snapshot, "zz_added", RenderVariant::Normal).trim(),
        "select 1 as one"
    );

    std::fs::remove_file(&added).unwrap();
    let update = engine.refresh_changed_files(&[added]).unwrap();
    assert_eq!(update.changed_nodes, [model_id("zz_added")]);
    assert!(!update.snapshot.nodes.contains_key(&model_id("zz_added")));
    assert_eq!(engine.stats().full_loads, 3);
}

fn re_renders_a_model_when_its_introspection_answer_changes() {
    let (project, cache) = prepare_copy("introspection");
    let mut engine = open(&project, &cache);
    let indexed = index_project(&mut engine, SourceColumns::Complete).unwrap();
    assert_eq!(
        indexed.introspection.passes, 1,
        "{:?}",
        indexed.introspection
    );
    assert_eq!(
        indexed.introspection.re_rendered,
        [model_id("customer_profile")]
    );
    let profile = sql(&indexed.snapshot, "customer_profile", RenderVariant::Normal);
    assert!(
        profile.contains("customer_bk as profile_customer_bk"),
        "{profile}"
    );
    let lineage = indexed
        .lineage
        .find_node(&model_id("customer_profile"))
        .unwrap();
    let columns: Vec<&str> = lineage
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(
        columns,
        [
            "profile_hub_customer_hkey",
            "profile_customer_bk",
            "profile_customer_name_uc",
            "profiled_on"
        ]
    );
    assert_eq!(
        rendered_files(&engine),
        ["models/marts/customer_profile.sql"]
    );
}

fn compiles_models_the_default_selector_leaves_out() {
    let (_, snapshot, project) = load("selector");
    let selectors = std::fs::read_to_string(project.join("selectors.yml")).unwrap();
    assert!(selectors.contains("default: true"));
    let legacy = &snapshot.nodes[&model_id("stg_customer_legacy")];
    assert!(legacy.config.tags.contains(&"on_demand".to_string()));
    assert!(legacy.find_render(RenderVariant::Normal).is_some());
}
