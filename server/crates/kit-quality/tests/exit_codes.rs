//! The program, as a person runs it: what its exit code says.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A folder with one crate in it, removed when it is dropped.
struct Tree(PathBuf);

impl Tree {
    fn with_source(source: &str) -> Tree {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir()
            .join(format!("kit-quality-exit-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).expect("a folder");
        fs::write(root.join("src/lib.rs"), source).expect("a source file");
        Tree(root)
    }

    fn run(&self, flags: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_quality-gate"))
            .arg("--root")
            .arg(&self.0)
            .args(flags)
            .output()
            .expect("the program runs")
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn long_function() -> String {
    let body: String = (0..100).map(|n| format!("    let a{n} = {n};\n")).collect();
    format!("//! A crate.\nfn long() {{\n{body}}}\n")
}

#[test]
fn a_clean_tree_with_its_baseline_exits_with_zero() {
    let tree = Tree::with_source("//! A crate.\nfn short() {}\n");
    assert_eq!(tree.run(&["--update-baseline"]).status.code(), Some(0));
    assert_eq!(tree.run(&[]).status.code(), Some(0));
}

#[test]
fn a_worse_tree_exits_with_one_and_says_which_function() {
    let tree = Tree::with_source("//! A crate.\nfn short() {}\n");
    assert_eq!(tree.run(&["--update-baseline"]).status.code(), Some(0));
    fs::write(tree.0.join("src/lib.rs"), long_function())
        .expect("a longer source file");
    let output = tree.run(&[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("src/lib.rs:2  fn long"));
}

#[test]
fn a_run_without_a_verdict_exits_with_two_and_says_why_on_standard_error() {
    let tree = Tree::with_source("//! A crate.\n");
    let output = tree.run(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        output.stdout.is_empty()
            && String::from_utf8_lossy(&output.stderr).contains("--update-baseline")
    );
    assert_eq!(tree.run(&["--no-such-flag"]).status.code(), Some(2));
}

#[test]
fn help_exits_with_zero() {
    let output = Command::new(env!("CARGO_BIN_EXE_quality-gate"))
        .arg("--help")
        .output()
        .expect("the program runs");
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Exit codes"));
}
