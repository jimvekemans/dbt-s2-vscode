//! What the tests share: source in, facts out; a scratch folder that removes itself.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::analyze::analyze_source;
use crate::facts::{FileFacts, FunctionFacts};

pub fn facts_of(source: &str) -> FileFacts {
    analyze_source(source, "probe.rs").expect("the probe source parses")
}

/// The function whose item path is `item`.
pub fn function<'a>(facts: &'a FileFacts, item: &str) -> &'a FunctionFacts {
    let found = facts.functions.iter().find(|f| f.item.as_str() == item);
    found.unwrap_or_else(|| {
        let known: Vec<&str> =
            facts.functions.iter().map(|f| f.item.as_str()).collect();
        panic!("no function '{item}' among {known:?}")
    })
}

/// The facts of `fn probe() { <body> }`, the body on lines of its own.
pub fn probe(body: &str) -> FunctionFacts {
    let facts = facts_of(&format!("fn probe() {{\n{body}\n}}\n"));
    function(&facts, "fn probe").clone()
}

pub fn item_paths(source: &str) -> Vec<String> {
    let facts = facts_of(source);
    facts.functions.iter().map(|f| f.item.to_string()).collect()
}

/// A folder under the system's temporary folder that is removed when it is dropped.
pub struct Scratch {
    root: PathBuf,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

impl Scratch {
    pub fn new() -> Scratch {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("kit-quality-{}-{id}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(&root).expect("a scratch folder");
        Scratch { root }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().expect("a parent folder")).expect("folders");
        fs::write(&path, text).expect("a file");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A function of `lines` code lines, one statement each.
pub fn function_of_lines(name: &str, lines: u32) -> String {
    let body: String = (0..lines)
        .map(|n| format!("    let a{n} = {n};\n"))
        .collect();
    format!("fn {name}() {{\n{body}}}\n")
}
