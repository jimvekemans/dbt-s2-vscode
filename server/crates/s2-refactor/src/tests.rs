//! `rename_vault` through a renderer that writes what the engine writes.

mod column;
mod everything;
mod find;
mod golden;
mod inside;
mod other;
mod prove;
mod refuse;
mod renderer;
mod vault;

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

#[test]
#[ignore]
fn explore() {
    let vault = Vault::rename_vault();
    let name = std::env::var("MODEL").unwrap_or("customer_orders".into());
    let lineage = vault.lineage(&name);
    for variant in &lineage.variants {
        println!("== {:?}", variant.variant);
        let l = &variant.lineage;
        for s in &l.symbols {
            println!("{:?} {:?} at {}:{}-{}:{} {:?}", s.kind, s.name, s.at.start.line, s.at.start.column, s.at.end.line, s.at.end.column, s.targets);
        }
        for o in &l.outputs {
            println!("OUT {} def {:?} comp {:?} {:?}", o.name, o.defined_at, o.computed_at, o.transform);
        }
        println!("{:#?}", l.shape);
        println!("issues {:?}", l.issues);
        println!("usages {:?}", l.row_dependencies);
    }
}
