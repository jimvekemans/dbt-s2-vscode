//! `dbt-s2 lint` on `fixtures/lost_notes`: a relation that a macro asks the columns of and
//! that no YAML lists has its line, whether the profile's user (the schema, so part of the
//! relation's name) comes from the environment or a placeholder, and whether the model that
//! asks reads the environment.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A copy of the fixture (the engine's loader adds a line to `.gitignore`) and a cache
/// directory beside it.
fn prepare_copy(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir()
        .join(format!("dbt-s2-lost-notes-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    copy_directory(&fixtures().join("lost_notes"), &root.join("project"));
    (root.join("project"), root.join("cache"))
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

/// What `dbt-s2 lint` printed, both streams, with the variables of the profile set to
/// `environment` and every other one of the fixture unset.
fn lint(name: &str, environment: &[(&str, &str)]) -> String {
    let (project, cache) = prepare_copy(name);
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbt-s2"));
    command
        .args(["lint", "--project"])
        .arg(&project)
        .arg("--cache-dir")
        .arg(&cache);
    for variable in ["LOST_HOST", "LOST_USER", "LOST_PASS", "LOST_TAG"] {
        command.env_remove(variable);
    }
    let output = command.envs(environment.iter().copied()).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    format!(
        "{}{}",
        String::from_utf8(output.stderr).unwrap(),
        String::from_utf8(output.stdout).unwrap()
    )
}

fn note(relation: &str) -> String {
    format!("No columns known for {relation}: the YAML lists none.")
}

const PROFILE: [(&str, &str); 3] = [
    ("LOST_HOST", "db-host-42.example"),
    ("LOST_USER", "lost_user_name"),
    ("LOST_PASS", "pw-0815-made-up"),
];

#[test]
fn a_relation_named_after_the_profile_user_has_its_note() {
    let printed = lint("user-set", &PROFILE);
    for table in ["undeclared_plain", "undeclared_reading"] {
        let line = note(&format!("lost_user_name.{table}"));
        assert!(printed.contains(&line), "{line}\n{printed}");
    }
}

#[test]
fn a_relation_named_after_a_placeholder_user_has_its_note() {
    let printed = lint("user-placeholder", &[]);
    for table in ["undeclared_plain", "undeclared_reading"] {
        let line = note(&format!("dbt_s2_offline.{table}"));
        assert!(printed.contains(&line), "{line}\n{printed}");
    }
}

#[test]
fn a_model_that_reads_the_environment_has_its_note_and_shows_no_value() {
    let mut environment = PROFILE.to_vec();
    environment.push(("LOST_TAG", "tag-4711-made-up"));
    let printed = lint("model-reads", &environment);
    let line = note("lost_user_name.undeclared_reading");
    assert!(printed.contains(&line), "{line}\n{printed}");
    assert!(!printed.contains("tag-4711-made-up"), "{printed}");
}
