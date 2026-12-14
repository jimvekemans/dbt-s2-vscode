//! Which files the gate reads, and in what order.

use super::support::Scratch;
use crate::discover::find_rust_files;

fn found_under(scratch: &Scratch) -> Vec<String> {
    let files = find_rust_files(scratch.path()).expect("the folder is read");
    files.iter().map(|file| file.rel.to_string()).collect()
}

#[test]
fn rust_files_are_found_at_any_depth_with_forward_slashes_in_path_order() {
    let scratch = Scratch::new();
    for path in [
        "b/src/lib.rs",
        "a/src/deep/er/mod.rs",
        "a/src/lib.rs",
        "a/README.md",
    ] {
        scratch.write(path, "");
    }
    assert_eq!(
        found_under(&scratch),
        ["a/src/deep/er/mod.rs", "a/src/lib.rs", "b/src/lib.rs"]
    );
}

#[test]
fn the_target_folder_of_a_crate_a_hidden_folder_and_node_modules_are_left_out() {
    let scratch = Scratch::new();
    scratch.write("Cargo.toml", "");
    for path in [
        "src/lib.rs",
        "target/debug/build.rs",
        ".git/hooks/x.rs",
        "node_modules/x/y.rs",
    ] {
        scratch.write(path, "");
    }
    assert_eq!(found_under(&scratch), ["src/lib.rs"]);
}

#[test]
fn a_folder_named_target_without_a_manifest_beside_it_is_a_module() {
    let scratch = Scratch::new();
    scratch.write("src/target/mod.rs", "");
    assert_eq!(found_under(&scratch), ["src/target/mod.rs"]);
}

#[test]
fn a_folder_that_cannot_be_read_is_an_error_that_names_it() {
    let scratch = Scratch::new();
    let error = find_rust_files(&scratch.path().join("none"))
        .expect_err("there is no such folder");
    assert!(error.to_string().contains("none"));
}
