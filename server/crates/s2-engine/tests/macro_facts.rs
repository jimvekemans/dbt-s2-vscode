//! The macros the engine knows, with their packages and parameters, from
//! `fixtures/lint_vault`.
//!
//! A plain `main`: the environment is set before any thread exists, and the fork
//! allows one project per process.

use std::path::{Path, PathBuf};

use s2_engine::{
    EngineMessages, EngineOptions, EngineProject, MacroFact, MacroFactKind,
};
use s2_project::ProjectSource;

fn main() {
    for (name, value) in [
        ("S2_HOST", "127.0.0.1"),
        ("S2_USER", "dbt_s2_dev"),
        ("S2_PASSWORD", "not-used"),
        ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true"),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    println!("\nrunning 2 tests");
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-macro-facts-{}", std::process::id()));
    let project = prepare_project(&scratch.join("project"));
    let options = EngineOptions::for_project(&project)
        .cache_in(&scratch.join("cache"))
        .messages(EngineMessages::Hidden);
    let mut engine = EngineProject::open(options).expect("open");
    assert!(
        engine.gather_macro_facts().is_empty(),
        "nothing before the load"
    );
    engine.load_project().expect("load");
    let facts = engine.gather_macro_facts();
    the_projects_macro_has_its_parameters(&facts);
    println!("test the_projects_macro_has_its_parameters ... ok");
    the_macros_of_the_fork_have_their_parameters_and_package(&facts);
    println!("test the_macros_of_the_fork_have_their_parameters_and_package ... ok");
    println!("\ntest result: ok. 2 passed; 0 failed\n");
    let _ = std::fs::remove_dir_all(&scratch);
}

fn find<'f>(facts: &'f [MacroFact], name: &str) -> &'f MacroFact {
    facts
        .iter()
        .find(|fact| fact.name == name)
        .unwrap_or_else(|| panic!("no macro {name}"))
}

fn the_projects_macro_has_its_parameters(facts: &[MacroFact]) {
    let found = find(facts, "import_chunked");
    assert_eq!(found.package, "lint_vault");
    assert_eq!(found.kind, MacroFactKind::Macro);
    assert_eq!(found.parameters, ["model_name", "chunk_key"]);
}

fn the_macros_of_the_fork_have_their_parameters_and_package(facts: &[MacroFact]) {
    let found = find(facts, "chunk_where");
    assert_eq!(found.package, "dbt");
    assert_eq!(found.parameters, ["column"]);
    assert_eq!(
        find(facts, "is_incremental").parameters,
        Vec::<String>::new()
    );
    assert!(
        facts
            .iter()
            .any(|fact| fact.kind == MacroFactKind::Materialization),
        "materializations are told apart"
    );
}

fn prepare_project(to: &Path) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lint_vault");
    copy_directory(&from, to);
    to.to_path_buf()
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
