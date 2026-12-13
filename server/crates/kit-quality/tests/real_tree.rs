//! The analyzer on the real `server/` tree: it finishes, and it finds the long files.

use std::path::Path;

use kit_quality::analyze::analyze_tree;
use kit_quality::judge::gather_violations;
use kit_quality::model::Check;

#[test]
fn the_server_tree_is_analyzed_and_server_rs_is_among_its_long_files() {
    let server = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = analyze_tree(&server).expect("the server tree is analyzed");
    let violations = gather_violations(&files);
    let long_files: Vec<&str> = violations
        .iter()
        .filter(|violation| violation.key.check == Check::FileLength)
        .map(|violation| violation.key.file.as_str())
        .collect();
    assert!(
        long_files.contains(&"crates/s2-lsp/src/server.rs"),
        "{long_files:?}"
    );
    assert!(files.len() > 100, "only {} files were found", files.len());
}
