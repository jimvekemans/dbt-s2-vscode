//! `connection_details` on `fixtures/live_shop` when variables only got an offline
//! placeholder.
//!
//! A plain `main`: the environment is set before any thread exists, and the fork
//! allows one project per process.

use std::path::{Path, PathBuf};

use s2_engine::{
    ConnectionStatus, EngineOptions, EngineProject, gather_offline_environment,
};

fn main() {
    for (name, value) in [
        ("SINGLESTORE_HOST", None),
        ("SINGLESTORE_PORT", None),
        ("SINGLESTORE_USER", Some("alice")),
        ("SINGLESTORE_PASS", None),
        ("SINGLESTORE_DB", Some("shop")),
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
    placeholder_values_block_going_live_and_are_named();
    println!("test placeholder_values_block_going_live_and_are_named ... ok");
    println!("\ntest result: ok. 1 passed; 0 failed\n");
}

fn placeholder_values_block_going_live_and_are_named() {
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-placeholders-{}", std::process::id()));
    let project = copy_fixture(&scratch.join("project"));
    let options = EngineOptions::for_project(&project).cache_in(&scratch.join("cache"));
    for placeholder in gather_offline_environment(&options).expect("environment") {
        // SAFETY: still the only thread.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    let engine = EngineProject::open(options).expect("open");
    let status = engine.connection_details().expect("resolve");
    assert_eq!(
        status,
        ConnectionStatus::NeedsVariables(vec![
            "SINGLESTORE_HOST".to_string(),
            "SINGLESTORE_PASS".to_string()
        ])
    );
    assert!(
        status
            .describe_refusal()
            .unwrap()
            .starts_with("Cannot go live: the dbt profile needs SINGLESTORE_HOST and SINGLESTORE_PASS, which are not set.")
    );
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
