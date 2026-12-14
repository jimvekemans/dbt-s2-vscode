//! Reads the sources under a root and turns each into the facts that the limits judge.

use std::fs;
use std::path::Path;

use proc_macro2::{Span, TokenStream};

use crate::discover::{SourceFile, find_rust_files};
use crate::errors::GateError;
use crate::facts::{AnalyzedFile, FileFacts};
use crate::lines::CodeLines;
use crate::model::Scope;
use crate::testfiles::mark_test_files;
use crate::walk::walk_file;

/// One file's facts, for a file called `name` in messages.
pub fn analyze_source(source: &str, name: &str) -> Result<FileFacts, GateError> {
    let tokens: TokenStream =
        source.parse().map_err(|error: proc_macro2::LexError| {
            unparsable(name, error.span(), error.to_string())
        })?;
    let file = syn::parse2::<syn::File>(tokens.clone())
        .map_err(|error| unparsable(name, error.span(), error.to_string()))?;
    let lines = CodeLines::of(source, &tokens);
    Ok(walk_file(&file, &lines, source.lines().count() as u32))
}

fn unparsable(name: &str, at: Span, message: String) -> GateError {
    GateError::Unparsable {
        file: name.to_string(),
        line: at.start().line,
        column: at.start().column + 1,
        message,
    }
}

/// Every Rust file under `root`, read and analyzed, with the test files marked.
pub fn analyze_tree(root: &Path) -> Result<Vec<AnalyzedFile>, GateError> {
    let sources = find_rust_files(root)?;
    if sources.is_empty() {
        return Err(GateError::NoRustFiles {
            root: root.to_path_buf(),
        });
    }
    let mut files = sources
        .iter()
        .filter_map(analyze_file)
        .collect::<Result<Vec<_>, _>>()?;
    mark_test_files(&mut files);
    Ok(files)
}

/// `None` for a file that says it is generated.
fn analyze_file(source: &SourceFile) -> Option<Result<AnalyzedFile, GateError>> {
    let text = match fs::read_to_string(&source.absolute) {
        Ok(text) => text,
        Err(error) => return Some(Err(unreadable(source, error))),
    };
    if says_generated(&text) {
        return None;
    }
    let analyzed =
        analyze_source(&text, source.rel.as_str()).map(|facts| AnalyzedFile {
            path: source.rel.clone(),
            scope: Scope::Production,
            facts,
        });
    Some(analyzed)
}

fn unreadable(source: &SourceFile, error: std::io::Error) -> GateError {
    GateError::Unreadable {
        path: source.absolute.clone(),
        source: error,
    }
}

/// A `@generated` marker in the first lines, as code generators write it.
fn says_generated(text: &str) -> bool {
    text.lines().take(5).any(|line| line.contains("@generated"))
}
