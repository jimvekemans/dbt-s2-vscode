use std::path::{Path, PathBuf};

use s2_catalog::SchemaLookup;
use s2_sourcemap::{TemplateLocation, TextSpan};

use super::*;
use crate::artifacts::parse_relation_name;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/artifacts/shop")
}

fn load_fixture() -> ProjectSnapshot {
    ArtifactProject::open(&fixture().join("target"))
        .with_project_directory(&fixture())
        .with_full_refresh_artifacts(&fixture().join("target_full_refresh"))
        .load_project()
        .unwrap()
}

fn node<'a>(snapshot: &'a ProjectSnapshot, id: &str) -> &'a ProjectNode {
    &snapshot.nodes[&NodeId(id.to_string())]
}

fn names(columns: &[Column]) -> Vec<&str> {
    columns.iter().map(|column| column.name.as_str()).collect()
}

#[test]
fn reads_models_seeds_and_sources_but_not_tests() {
    let snapshot = load_fixture();
    let ids: Vec<&str> = snapshot.nodes.keys().map(|id| id.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "model.shop.customer_names",
            "model.shop.fct_orders",
            "model.shop.not_compiled",
            "model.shop.old_orders",
            "model.shop.stg_orders",
            "seed.shop.country_codes",
            "source.shop.raw.customers",
            "source.shop.raw.orders",
        ]
    );
    assert_eq!(snapshot.project_name, "shop");
    assert_eq!(
        snapshot.default_database,
        DatabaseName("analytics".to_string())
    );
}

#[test]
fn reads_relation_columns_and_config_of_a_model() {
    let snapshot = load_fixture();
    let fct = node(&snapshot, "model.shop.fct_orders");
    assert_eq!(fct.relation, RelationKey::new("analytics", "fct_orders"));
    assert_eq!(
        fct.file_path,
        Some(PathBuf::from("models/marts/fct_orders.sql"))
    );
    assert_eq!(fct.yaml_path, Some(PathBuf::from("models/marts/marts.yml")));
    let declared: Vec<&str> = fct
        .declared_columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(declared, ["order_id", "customer_name", "amount"]);
    assert_eq!(fct.declared_columns[0].data_type.as_deref(), Some("bigint"));
    assert_eq!(fct.declared_columns[0].description, "Order key");
    let config = &fct.config;
    assert_eq!(config.materialization, Materialization::Incremental);
    assert_eq!(config.shard_key, ["order_id"]);
    assert_eq!(config.sort_key, ["order_id"]);
    assert_eq!(config.chunks, Some(4));
    assert_eq!(config.full_refresh_strategy.as_deref(), Some("swap"));
    assert_eq!(config.tags, ["marts", "daily"]);
    assert_eq!(config.node_color.as_deref(), Some("#7D3C98"));
    assert_eq!(
        fct.depends_on,
        [
            NodeId("model.shop.stg_orders".to_string()),
            NodeId("model.shop.customer_names".to_string())
        ]
    );
}

#[test]
fn reads_both_render_variants_of_an_incremental_model() {
    let snapshot = load_fixture();
    let fct = node(&snapshot, "model.shop.fct_orders");
    let normal = fct.find_render(RenderVariant::Normal).unwrap();
    let full_refresh = fct.find_render(RenderVariant::FullRefresh).unwrap();
    assert!(normal.sql.contains("select max(order_id)"));
    assert!(!full_refresh.sql.contains("select max(order_id)"));
    let stg = node(&snapshot, "model.shop.stg_orders");
    assert_eq!(stg.renders.len(), 1);
}

#[test]
fn ephemeral_model_gets_database_and_alias_as_relation() {
    let snapshot = load_fixture();
    let ephemeral = node(&snapshot, "model.shop.customer_names");
    assert!(ephemeral.is_ephemeral());
    assert_eq!(
        ephemeral.relation,
        RelationKey::new("analytics", "customer_names")
    );
}

#[test]
fn model_without_compiled_sql_is_reported() {
    let snapshot = load_fixture();
    assert!(
        node(&snapshot, "model.shop.not_compiled")
            .renders
            .is_empty()
    );
    let problems: Vec<(&str, ProblemKind)> = snapshot
        .problems
        .iter()
        .map(|problem| (problem.node.0.as_str(), problem.kind))
        .collect();
    assert_eq!(
        problems,
        [("model.shop.not_compiled", ProblemKind::NotCompiled)]
    );
}

#[test]
fn disabled_models_are_kept_but_marked() {
    let snapshot = load_fixture();
    let old = node(&snapshot, "model.shop.old_orders");
    assert!(!old.config.enabled);
    assert!(snapshot.find_node("old_orders").is_none());
    assert_eq!(
        snapshot.find_node("fct_orders").unwrap().id.0,
        "model.shop.fct_orders"
    );
}

#[test]
fn macro_spans_sidecar_maps_compiled_text_back_to_the_template() {
    let snapshot = load_fixture();
    let render = &node(&snapshot, "model.shop.stg_orders").renders[0];
    let source_map = render.source_map.as_ref().unwrap();
    let compiled = &render.sql;
    let at = |needle: &str| {
        let start = compiled.find(needle).unwrap();
        TextSpan::new(start, start + needle.len())
    };
    let template =
        std::fs::read_to_string(fixture().join("models/staging/stg_orders.sql"))
            .unwrap();
    let TemplateLocation::Exact(found) = source_map.locate_in_template(at("status"))
    else {
        panic!("literal text should map exactly");
    };
    assert_eq!(&template[found.start..found.end], "status");
    assert!(matches!(
        source_map.locate_in_template(at("`orders`")),
        TemplateLocation::InsideMacroCall { .. } | TemplateLocation::Exact(_)
    ));
}

#[test]
fn without_a_project_directory_there_are_no_source_maps_or_csv_headers() {
    let snapshot = ArtifactProject::open(&fixture().join("target"))
        .load_project()
        .unwrap();
    assert!(
        node(&snapshot, "model.shop.stg_orders").renders[0]
            .source_map
            .is_none()
    );
    assert!(
        node(&snapshot, "seed.shop.country_codes")
            .csv_header
            .is_none()
    );
    let fct = node(&snapshot, "model.shop.fct_orders");
    assert!(fct.find_render(RenderVariant::FullRefresh).is_none());
}

#[test]
fn missing_manifest_names_the_path() {
    let error = ArtifactProject::open(&fixture().join("nowhere"))
        .load_project()
        .unwrap_err();
    assert!(error.to_string().contains("nowhere"), "{error}");
}

#[test]
fn refresh_reports_only_nodes_that_changed() {
    let mut project = ArtifactProject::open(&fixture().join("target"));
    project.load_project().unwrap();
    let update = project.refresh_changed_files(&[]).unwrap();
    assert!(update.changed_nodes.is_empty());
}

#[test]
fn declared_source_columns_are_complete_by_default() {
    let snapshot = load_fixture();
    let catalog = gather_declared_schemas(&snapshot, SourceColumns::Complete);
    let (_, orders) = catalog
        .find_relation(&RelationKey::new("raw", "orders"))
        .unwrap();
    assert_eq!(orders.completeness, Completeness::Closed);
    assert_eq!(orders.order, ColumnOrder::Untrusted);
    assert_eq!(
        names(&orders.columns),
        ["status", "order_id", "customer_id", "amount"]
    );

    let partial = gather_declared_schemas(&snapshot, SourceColumns::Partial);
    let (_, orders) = partial
        .find_relation(&RelationKey::new("raw", "orders"))
        .unwrap();
    assert_eq!(orders.completeness, Completeness::Open);

    let auto = gather_declared_schemas(&snapshot, SourceColumns::Auto);
    let (_, orders) = auto
        .find_relation(&RelationKey::new("raw", "orders"))
        .unwrap();
    assert_eq!(orders.completeness, Completeness::Closed);
}

#[test]
fn source_without_columns_is_open_and_models_are_left_out() {
    let snapshot = load_fixture();
    let catalog = gather_declared_schemas(&snapshot, SourceColumns::Complete);
    let (_, customers) = catalog
        .find_relation(&RelationKey::new("raw", "customers"))
        .unwrap();
    assert_eq!(customers.completeness, Completeness::Open);
    assert!(
        catalog
            .find_relation(&RelationKey::new("analytics", "stg_orders"))
            .is_none()
    );
}

#[test]
fn seed_columns_come_from_the_csv_header_in_order() {
    let snapshot = load_fixture();
    let catalog = gather_declared_schemas(&snapshot, SourceColumns::Complete);
    let (_, seed) = catalog
        .find_relation(&RelationKey::new("analytics", "country_codes"))
        .unwrap();
    assert_eq!(names(&seed.columns), ["code", "country_name"]);
    assert_eq!(seed.columns[0].data_type.as_deref(), Some("char(2)"));
    assert_eq!(seed.completeness, Completeness::Closed);
    assert_eq!(seed.order, ColumnOrder::Trusted);
}

#[test]
fn relation_names_lose_quotes_and_keep_the_last_two_parts() {
    assert_eq!(
        parse_relation_name("`raw`.`or.ders`"),
        Some(RelationKey::new("raw", "or.ders"))
    );
    assert_eq!(
        parse_relation_name("\"db\".\"schema\".\"t\""),
        Some(RelationKey::new("schema", "t"))
    );
    assert_eq!(parse_relation_name("orders"), None);
}

#[test]
fn manifest_text_gives_the_same_nodes_without_renders() {
    let from_artifacts = load_fixture();
    let manifest =
        std::fs::read_to_string(fixture().join("target/manifest.json")).unwrap();
    let from_text =
        prepare_snapshot_from_manifest(&manifest, Some(&fixture())).unwrap();
    assert_eq!(from_text.nodes.len(), from_artifacts.nodes.len());
    for (id, node) in &from_text.nodes {
        let expected = &from_artifacts.nodes[id];
        assert!(node.renders.is_empty(), "{id:?}");
        assert_eq!(node.declared_columns, expected.declared_columns, "{id:?}");
        assert_eq!(node.csv_header, expected.csv_header, "{id:?}");
        assert_eq!(node.relation, expected.relation, "{id:?}");
    }
    assert_eq!(from_text.default_database, from_artifacts.default_database);
}

#[test]
fn artifacts_never_change_under_a_new_catalog() {
    let mut project = ArtifactProject::open(&fixture().join("target"));
    project.load_project().unwrap();
    let catalog = Catalog::new();
    assert!(project.refresh_introspection(&catalog).unwrap().is_none());
}

#[test]
fn artifacts_report_no_introspected_relations() {
    let mut project = ArtifactProject::open(&fixture().join("target"));
    project.load_project().unwrap();
    assert!(project.gather_introspected_relations().is_empty());
}

fn manifest_with_model(config: &str, top: &str) -> String {
    format!(
        r#"{{"metadata": {{"project_name": "keys"}}, "nodes": {{"model.keys.m": {{
            "unique_id": "model.keys.m", "resource_type": "model", "name": "m",
            "database": "analytics", "schema": "analytics",
            "config": {config} {top} }}}}}}"#
    )
}

fn model_config(config: &str, top: &str) -> NodeConfig {
    let text = manifest_with_model(config, top);
    let snapshot = prepare_snapshot_from_manifest(&text, None).unwrap();
    node(&snapshot, "model.keys.m").config.clone()
}

#[test]
fn key_settings_are_read_as_lists_from_strings_or_lists() {
    let config = model_config(
        r#"{"materialized": "incremental", "primary_key": "id",
            "unique_table_key": ["id", "day"], "fulltext_key": "body",
            "unique_key": ["id"], "incremental_strategy": "merge",
            "chunk_output_by": "id",
            "indexes": [{"columns": ["a", "b"], "unique": true}, {"columns": "c"},
                        {"name": "clickhouse", "definition": "x"}]}"#,
        "",
    );
    assert_eq!(config.primary_key, ["id"]);
    assert_eq!(config.unique_table_key, ["id", "day"]);
    assert_eq!(config.fulltext_key, ["body"]);
    assert_eq!(config.unique_key, ["id"]);
    assert_eq!(config.incremental_strategy.as_deref(), Some("merge"));
    assert_eq!(config.chunk_output_by.as_deref(), Some("id"));
    assert_eq!(
        config.indexes,
        [
            IndexSetting {
                columns: vec!["a".to_string(), "b".to_string()],
                unique: Uniqueness::Unique,
            },
            IndexSetting {
                columns: vec!["c".to_string()],
                unique: Uniqueness::NotUnique,
            },
        ]
    );
}

#[test]
fn table_kind_storage_and_contract_have_their_defaults() {
    let plain = model_config(r#"{"materialized": "table"}"#, "");
    assert_eq!(plain.table_kind, TableKind::Sharded);
    assert_eq!(plain.storage, Storage::Columnstore);
    assert_eq!(plain.contract, Contract::NotEnforced);
    let set = model_config(
        r#"{"materialized": "table", "reference": "true", "storage_type": "ROWSTORE",
            "contract": {"enforced": true}}"#,
        "",
    );
    assert_eq!(set.table_kind, TableKind::Reference);
    assert_eq!(set.storage, Storage::Rowstore);
    assert_eq!(set.contract, Contract::Enforced);
}

#[test]
fn allowed_rules_come_from_meta_under_config_or_on_the_model() {
    let under_config = model_config(
        r#"{"meta": {"dbt_s2": {"allow": ["chunk-group", "shard-key"]}}}"#,
        "",
    );
    assert_eq!(under_config.allowed_rules, ["chunk-group", "shard-key"]);
    let on_the_model =
        model_config("{}", r#", "meta": {"dbt_s2": {"allow": "select-star"}}"#);
    assert_eq!(on_the_model.allowed_rules, ["select-star"]);
}

fn filled_config() -> NodeConfig {
    let words = |word: &str| vec![word.to_string()];
    NodeConfig {
        shard_key: words("a"),
        sort_key: words("b"),
        chunks: Some(4),
        full_refresh_strategy: Some("drop".to_string()),
        tags: words("c"),
        node_color: Some("red".to_string()),
        primary_key: words("d"),
        unique_table_key: words("e"),
        fulltext_key: words("f"),
        unique_key: words("g"),
        indexes: vec![IndexSetting {
            columns: words("h"),
            unique: Uniqueness::Unique,
        }],
        table_kind: TableKind::Reference,
        storage: Storage::Rowstore,
        incremental_strategy: Some("merge".to_string()),
        chunk_output_by: Some("i".to_string()),
        allowed_rules: words("j"),
        ..NodeConfig::default()
    }
}

#[test]
fn every_setting_holds_its_text_and_every_one_can_be_dropped() {
    let filled = filled_config();
    let settings = filled.settings();
    let defaults = NodeConfig::default().settings();
    assert_eq!(settings.len(), defaults.len());
    for setting in &settings {
        let default = defaults
            .iter()
            .find(|other| other.key == setting.key)
            .unwrap();
        assert_ne!(
            setting.texts, default.texts,
            "{} holds something",
            setting.key
        );
        let mut config = filled.clone();
        config.drop_setting(setting.key, Some("written".to_string()));
        let after = config.settings();
        let now = after.iter().find(|other| other.key == setting.key).unwrap();
        assert_eq!(now.texts, default.texts, "{} is cleared", setting.key);
        assert!(config.has_dropped(&[setting.key]), "{}", setting.key);
    }
}
