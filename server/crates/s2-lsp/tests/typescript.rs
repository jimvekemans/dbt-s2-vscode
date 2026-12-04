//! The committed TypeScript types match the protocol.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn read_folder(folder: &Path) -> BTreeMap<String, String> {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            (name, std::fs::read_to_string(&path).unwrap())
        })
        .collect()
}

#[test]
fn generated_typescript_is_up_to_date() {
    let fresh = std::env::temp_dir().join(format!("dbt-s2-ts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&fresh);
    std::fs::create_dir_all(&fresh).unwrap();
    s2_lsp::protocol::export_typescript(&fresh).unwrap();
    let committed = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../extension/src/generated");
    let expected = read_folder(&fresh);
    let _ = std::fs::remove_dir_all(&fresh);
    assert_eq!(
        read_folder(&committed),
        expected,
        "run `cargo run -p s2-lsp --example export_typescript`"
    );
}
