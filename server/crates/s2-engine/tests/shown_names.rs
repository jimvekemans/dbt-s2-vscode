//! A setting that holds a name dbt S2 shows is kept, whatever variable has that value; one
//! that holds any other value of a variable the project names is not.
//!
//! A plain `main`, as in `environment_reads.rs`: the values are set before any thread
//! exists, and the fork allows one project per process.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use s2_engine::{EngineMessages, EngineOptions, EngineProject};
use s2_project::{NodeId, ProjectSnapshot, ProjectSource};

/// Made up; set in this process only.
const VARIABLES: [(&str, &str); 8] = [
    ("SHOWN_HOST", "db-host-42.example"),
    ("SHOWN_USER", "shown_user_name"),
    ("SHOWN_PASS", "pw-0815-made-up"),
    ("SHOWN_DB", "shown_db_name"),
    ("SHOWN_RELATION", "kind_relation"),
    ("SHOWN_ALIAS", "the_alias"),
    ("SHOWN_SECRET", "zz-not-a-name-7733"),
    ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true"),
];

/// The test, the model whose `tags` hold the value, and what is kept: the value, or
/// nothing and a note that the environment set it.
const KINDS: [(&str, &str, Option<&str>); 6] = [
    ("a_schema_is_kept", "kind_schema", Some("shown_user_name")),
    ("a_database_is_kept", "kind_database", Some("shown_db_name")),
    (
        "a_target_setting_is_kept",
        "kind_target",
        Some("db-host-42.example"),
    ),
    (
        "a_relation_name_is_kept",
        "kind_relation",
        Some("kind_relation"),
    ),
    ("an_alias_is_kept", "kind_alias", Some("the_alias")),
    ("a_value_that_is_no_name_is_dropped", "kind_secret", None),
];

fn main() {
    for (name, value) in VARIABLES {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    println!("\nrunning {} tests", KINDS.len());
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-shown-names-{}", std::process::id()));
    let project = copy_fixture(&scratch.join("project"));
    let options = EngineOptions::for_project(&project)
        .cache_in(&scratch.join("cache"))
        .messages(EngineMessages::Hidden);
    let mut engine = EngineProject::open(options).expect("open");
    let snapshot = engine.load_project().expect("load");
    let mut failed = Vec::new();
    for (name, model, kept) in KINDS {
        let outcome =
            catch_unwind(AssertUnwindSafe(|| check_tags(&snapshot, model, kept)));
        println!(
            "test {name} ... {}",
            if outcome.is_ok() { "ok" } else { "FAILED" }
        );
        if outcome.is_err() {
            failed.push(name);
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    let verdict = if failed.is_empty() { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {verdict}. {} passed; {} failed\n",
        KINDS.len() - failed.len(),
        failed.len()
    );
    if !failed.is_empty() {
        println!("failures: {failed:?}");
        std::process::exit(101);
    }
}

/// The `tags` of `model` are `kept`, and the environment set nothing; or they are gone,
/// and the snapshot says the environment set them.
fn check_tags(snapshot: &ProjectSnapshot, model: &str, kept: Option<&str>) {
    let node = &snapshot.nodes[&NodeId(format!("model.shown_names.{model}"))];
    let dropped = node.config.from_environment.contains_key("tags");
    let expected: Vec<String> = kept.iter().map(|name| name.to_string()).collect();
    assert_eq!(
        (&node.config.tags, dropped),
        (&expected, kept.is_none()),
        "{model}"
    );
}

fn copy_fixture(to: &Path) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/shown_names");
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
