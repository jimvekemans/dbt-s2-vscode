//! `connection_details` on `fixtures/live_shop`, with every variable set.
//!
//! A plain `main`: the environment is set before any thread exists, and the fork
//! allows one project per process.

use std::path::{Path, PathBuf};

use s2_engine::{ConnectionStatus, EngineOptions, EngineProject};
use s2_project::ProjectSource;
use s2_warehouse::SettingValue;

const PASSWORD: &str = "pw-from-the-profile-7c1e";

fn main() {
    for (name, value) in [
        ("SINGLESTORE_HOST", Some("db.test")),
        ("SINGLESTORE_PORT", None),
        ("SINGLESTORE_USER", Some("alice")),
        ("SINGLESTORE_PASS", Some(PASSWORD)),
        ("SINGLESTORE_DB", Some("shop")),
        ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", Some("true")),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        };
    }
    println!("\nrunning 1 test");
    connection_details_come_from_the_resolved_profile();
    println!("test connection_details_come_from_the_resolved_profile ... ok");
    println!("\ntest result: ok. 1 passed; 0 failed\n");
}

fn connection_details_come_from_the_resolved_profile() {
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-connection-{}", std::process::id()));
    let project = copy_fixture(&scratch.join("project"));
    let options = EngineOptions::for_project(&project).cache_in(&scratch.join("cache"));
    let mut engine = EngineProject::open(options).expect("open");
    let resolved_only = engine.connection_details().expect("resolve");
    engine.load_project().expect("load");
    let after_render = engine.connection_details().expect("resolve again");
    assert_eq!(
        resolved_only, after_render,
        "the mapping create_adapter received"
    );
    let ConnectionStatus::Ready(details) = after_render else {
        panic!("ready");
    };
    assert_eq!(
        (details.profile(), details.target()),
        ("live_shop", "default")
    );
    assert_eq!(details.address(), "db.test:3306");
    assert_eq!(details.user(), "alice");
    assert_eq!(details.database(), "shop");
    assert_eq!(details.text("schema").as_deref(), Some("alice"));
    assert_eq!(
        details.key_names(),
        [
            "database", "host", "password", "port", "schema", "threads", "user"
        ]
    );
    let port = details
        .settings()
        .find(|(key, _)| *key == "port")
        .unwrap()
        .1;
    assert_eq!(port, &SettingValue::Number("3306".to_string()));
    let shown = format!("{details:?}");
    assert!(!shown.contains(PASSWORD), "{shown}");
    let _ = std::fs::remove_dir_all(&scratch);
}

fn copy_fixture(to: &Path) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop");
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
