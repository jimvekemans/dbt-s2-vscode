//! `rename_vault` through a renderer that writes what the engine writes.

mod column;
mod convert;
mod describe;
mod downstream;
mod everything;
mod find;
mod golden;
mod inside;
mod other;
mod prove;
mod refuse;
pub(crate) mod renderer;
mod routines;
mod scalar;
mod sources;
mod star;
mod syntax;
pub(crate) mod vault;

use vault::{Vault, fixtures};

use crate::{describe_change_set, describe_refusal, find_column, plan_rename};

#[test]
fn the_test_renderer_writes_what_the_engine_writes() {
    let vault = Vault::rename_vault();
    let compiled = fixtures().join("edit/rename/compiled");
    let mut checked = 0;
    for node in vault.project.snapshot.enabled_nodes() {
        for render in &node.renders {
            let suffix = match render.variant {
                s2_project::RenderVariant::Normal => "",
                s2_project::RenderVariant::FullRefresh => ".full-refresh",
            };
            let file = compiled.join(format!("{}{suffix}.sql", node.name));
            let expected = std::fs::read_to_string(&file)
                .unwrap_or_else(|_| panic!("no {}", file.display()));
            assert_eq!(render.sql, expected, "{}{suffix}", node.name);
            checked += 1;
        }
    }
    let on_disk = std::fs::read_dir(&compiled).unwrap().count();
    assert_eq!(checked, on_disk);
}
