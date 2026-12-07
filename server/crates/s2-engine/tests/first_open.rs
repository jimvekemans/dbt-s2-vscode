//! Engines opened at the same moment by several threads, as the first opens of the
//! process.
//!
//! A plain `main`: the environment is set before any thread exists, and no engine may
//! be open before the threads start.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use s2_engine::{EngineMessages, EngineOptions, EngineProject};

const THREADS: usize = 8;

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
    println!("\nrunning 1 test");
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-first-open-{}", std::process::id()));
    let start = Arc::new(Barrier::new(THREADS));
    let opening: Vec<_> = (0..THREADS)
        .map(|index| {
            let project = prepare_project(&scratch.join(format!("project-{index}")));
            let options = EngineOptions::for_project(&project)
                .cache_in(&scratch.join(format!("cache-{index}")))
                .messages(EngineMessages::Hidden);
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                EngineProject::open(options)
                    .map(|_| ())
                    .map_err(|error| format!("{error:?}"))
            })
        })
        .collect();
    let failures: Vec<String> = opening
        .into_iter()
        .filter_map(|thread| thread.join().expect("no panic").err())
        .collect();
    assert!(failures.is_empty(), "every engine opens: {failures:#?}");
    println!("test engines_opened_at_the_same_moment_all_open ... ok");
    println!("\ntest result: ok. 1 passed; 0 failed\n");
    let _ = std::fs::remove_dir_all(&scratch);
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
