//! The model settings the lints read, from `fixtures/lint_vault` through the engine.
//! All of them are written in YAML files, as in the projects the lints are for.
//!
//! A plain `main`: the environment is set before any thread exists, and the fork
//! allows one project per process.

use std::path::{Path, PathBuf};

use s2_engine::{EngineMessages, EngineOptions, EngineProject};
use s2_project::{
    Contract, NodeConfig, NodeId, ProjectSnapshot, ProjectSource, Storage, TableKind,
};

/// A test's name and body.
type Test = (&'static str, fn(&ProjectSnapshot));

fn main() {
    for (name, value) in [
        ("S2_HOST", "127.0.0.1"),
        ("S2_USER", "dbt_s2_dev"),
        ("S2_PASSWORD", "not-used"),
        ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true"),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    println!("\nrunning 5 tests");
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-lint-vault-{}", std::process::id()));
    let project = prepare_project(&scratch.join("project"));
    let options = EngineOptions::for_project(&project)
        .cache_in(&scratch.join("cache"))
        .messages(EngineMessages::Hidden);
    let mut engine = EngineProject::open(options).expect("open");
    let snapshot = engine.load_project().expect("load");
    let tests: [Test; 5] = [
        (
            "dim_order_carries_its_primary_and_shard_key",
            dim_order_carries_its_primary_and_shard_key,
        ),
        (
            "ref_segment_is_a_reference_table_with_a_shard_key",
            ref_segment_is_a_reference_table_with_a_shard_key,
        ),
        (
            "fct_order_contract_has_an_enforced_contract",
            fct_order_contract_has_an_enforced_contract,
        ),
        (
            "orders_per_customer_bk_allows_chunk_group_in_its_meta",
            orders_per_customer_bk_allows_chunk_group_in_its_meta,
        ),
        (
            "order_facts_has_a_two_column_unique_key_and_chunks",
            order_facts_has_a_two_column_unique_key_and_chunks,
        ),
    ];
    for (name, test) in tests {
        test(&snapshot);
        println!("test {name} ... ok");
    }
    println!("\ntest result: ok. 5 passed; 0 failed\n");
    let _ = std::fs::remove_dir_all(&scratch);
}

fn config<'a>(snapshot: &'a ProjectSnapshot, model: &str) -> &'a NodeConfig {
    let id = NodeId(format!("model.lint_vault.{model}"));
    &snapshot.nodes[&id].config
}

fn dim_order_carries_its_primary_and_shard_key(snapshot: &ProjectSnapshot) {
    let config = config(snapshot, "dim_order");
    assert_eq!(config.primary_key, ["hub_order_hkey"]);
    assert_eq!(config.shard_key, ["order_ts"]);
    assert_eq!(config.table_kind, TableKind::Sharded);
    assert_eq!(config.storage, Storage::Columnstore);
    assert!(config.unique_table_key.is_empty());
    assert!(config.indexes.is_empty());
}

fn ref_segment_is_a_reference_table_with_a_shard_key(snapshot: &ProjectSnapshot) {
    let config = config(snapshot, "ref_segment");
    assert_eq!(config.table_kind, TableKind::Reference);
    assert_eq!(config.shard_key, ["segment"]);
}

fn fct_order_contract_has_an_enforced_contract(snapshot: &ProjectSnapshot) {
    assert_eq!(
        config(snapshot, "fct_order_contract").contract,
        Contract::Enforced
    );
    assert_eq!(
        config(snapshot, "dim_order").contract,
        Contract::NotEnforced
    );
}

fn orders_per_customer_bk_allows_chunk_group_in_its_meta(snapshot: &ProjectSnapshot) {
    let config = config(snapshot, "orders_per_customer_bk");
    assert_eq!(config.allowed_rules, ["chunk-group"]);
    assert_eq!(config.chunks, Some(4));
}

fn order_facts_has_a_two_column_unique_key_and_chunks(snapshot: &ProjectSnapshot) {
    let facts = config(snapshot, "order_facts");
    assert_eq!(facts.unique_key, ["hub_order_hkey", "order_ts"]);
    assert_eq!(facts.chunks, Some(4));
    assert_eq!(facts.incremental_strategy, None);
    assert_eq!(facts.chunk_output_by, None);
    assert_eq!(
        config(snapshot, "order_amounts").unique_key,
        ["hub_order_hkey"]
    );
}

fn prepare_project(to: &Path) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lint_vault");
    copy_directory(&from, to);
    to.to_path_buf()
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
