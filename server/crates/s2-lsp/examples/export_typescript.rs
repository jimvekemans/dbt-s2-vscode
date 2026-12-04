//! Writes the protocol's TypeScript types into the extension:
//! `cargo run -p s2-lsp --example export_typescript [-- <out dir>]`.

use std::path::PathBuf;

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../extension/src/generated")
        });
    std::fs::create_dir_all(&out_dir).expect("create the output folder");
    s2_lsp::protocol::export_typescript(&out_dir).expect("export the TypeScript types");
    println!("wrote {}", out_dir.display());
}
