//! A hand-built project shaped like `fixtures/live_shop`, and a fake warehouse holding
//! the tables of `fixtures/live/warehouse/20_shop.sql`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use arrow::array::{StringArray, UInt64Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use chrono::{FixedOffset, TimeZone};
use s2_catalog::{
    Catalog, ColumnOrder, Completeness, ConversionLevel, DatabaseName, RelationKey,
    RelationSchema, SchemaLookup, SchemaOrigin,
};
use s2_graph::{ProjectLineage, build_project_lineage, index_project};
use s2_project::{
    CompiledRender, DeclaredColumn, IntrospectedRelation, Materialization, NodeConfig,
    NodeId, NodeKind, ProjectError, ProjectNode, ProjectSnapshot, ProjectSource,
    RenderVariant, SnapshotUpdate, SourceColumns, gather_declared_schemas,
};
use s2_warehouse::{Channel, FakeAnswer, FakeWarehouse, list_columns_statement};

use super::*;

const DATABASE: &str = "dbt_s2_fixture";

/// Name, `column_type`, nullable.
type ColumnRow = (&'static str, &'static str, bool);
type TableRows = (&'static str, &'static [ColumnRow]);
/// Schema, table, column, position, type, nullable.
type InformationRow = (String, String, String, u64, String, String);

/// The warehouse tables, as `information_schema.columns` reports them.
const WAREHOUSE: [TableRows; 4] = [
    (
        "raw_customers",
        &[
            ("customer_id", "bigint(20)", false),
            ("name", "varchar(100)", true),
            ("region", "varchar(20)", true),
            ("signed_up", "date", true),
            ("updated_at", "datetime(6)", true),
        ],
    ),
    (
        "raw_orders",
        &[
            ("order_id", "bigint(20)", false),
            ("customer_id", "bigint(20)", false),
            ("amount", "decimal(18,2)", true),
            ("status", "varchar(20)", true),
            ("ordered_at", "datetime(6)", true),
            ("note", "text", true),
        ],
    ),
    (
        "raw_payments",
        &[
            ("payment_id", "bigint(20)", false),
            ("order_id", "bigint(20)", false),
            ("paid_amount", "decimal(18,2)", true),
            ("method", "varchar(20)", true),
            ("paid_at", "datetime(6)", true),
        ],
    ),
    (
        "raw_payments_archive",
        &[
            ("payment_id", "bigint(20)", false),
            ("order_id", "bigint(20)", false),
            ("paid_amount", "decimal(18,2)", true),
            ("method", "varchar(20)", true),
            ("paid_at", "datetime(6)", true),
            ("archived_at", "datetime(6)", true),
        ],
    ),
];

fn key(table: &str) -> RelationKey {
    RelationKey::new(DATABASE, table)
}

fn config(materialization: Materialization) -> NodeConfig {
    NodeConfig {
        materialization,
        ..NodeConfig::default()
    }
}

fn source(table: &str, columns: &[&str]) -> ProjectNode {
    ProjectNode {
        id: source_id(table),
        kind: NodeKind::Source,
        name: table.to_string(),
        relation: key(table),
        file_path: Some(PathBuf::from("models/sources.yml")),
        yaml_path: Some(PathBuf::from("models/sources.yml")),
        depends_on: Vec::new(),
        declared_columns: columns
            .iter()
            .map(|name| DeclaredColumn {
                name: name.to_string(),
                data_type: None,
                description: String::new(),
            })
            .collect(),
        config: config(Materialization::Other),
        renders: Vec::new(),
        csv_header: None,
    }
}

fn source_id(table: &str) -> NodeId {
    NodeId(format!("source.live_shop.shop.{table}"))
}

fn model_id(name: &str) -> NodeId {
    NodeId(format!("model.live_shop.{name}"))
}

fn model(name: &str, sql: &str, parents: &[NodeId]) -> ProjectNode {
    ProjectNode {
        id: model_id(name),
        kind: NodeKind::Model,
        name: name.to_string(),
        relation: RelationKey::new("dbt_s2_dev", name),
        file_path: Some(PathBuf::from(format!("models/{name}.sql"))),
        yaml_path: None,
        depends_on: parents.to_vec(),
        declared_columns: Vec::new(),
        config: config(Materialization::View),
        renders: vec![CompiledRender {
            variant: RenderVariant::Normal,
            sql: sql.to_string(),
            compiled_path: None,
            source_map: None,
        }],
        csv_header: None,
    }
}

fn shop_project() -> ProjectSnapshot {
    let nodes = vec![
        source(
            "raw_customers",
            &[
                "customer_id",
                "name",
                "region",
                "signed_up",
                "updated_at",
                "email",
            ],
        ),
        source("raw_orders", &["order_id", "customer_id", "amount"]),
        source("raw_payments", &[]),
        source("raw_regions", &["region", "country"]),
        model(
            "stg_customers",
            "select customer_id, name as customer_name, region, signed_up, updated_at \
             from dbt_s2_fixture.raw_customers",
            &[source_id("raw_customers")],
        ),
        model(
            "stg_orders",
            "select order_id, customer_id, amount, status, ordered_at \
             from dbt_s2_fixture.raw_orders",
            &[source_id("raw_orders")],
        ),
        model(
            "stg_payments",
            "select * from dbt_s2_fixture.raw_payments",
            &[source_id("raw_payments")],
        ),
        model(
            "payment_columns",
            "select payment_id, paid_amount, 5 as columns_shared_with_archive \
             from dbt_s2_dev.stg_payments",
            &[model_id("stg_payments")],
        ),
    ];
    ProjectSnapshot {
        project_name: "live_shop".to_string(),
        project_root: None,
        default_database: DatabaseName("dbt_s2_dev".to_string()),
        nodes: nodes
            .into_iter()
            .map(|node| (node.id.clone(), node))
            .collect::<BTreeMap<_, _>>(),
        problems: Vec::new(),
        load_problems: Vec::new(),
    }
}

/// What the macro of `payment_columns` asks about, plus a model it also asks about.
fn asked_by_macros() -> Vec<IntrospectedRelation> {
    let asked = |relation: RelationKey| IntrospectedRelation {
        relation,
        asked_by: vec![model_id("payment_columns")],
    };
    vec![
        asked(key("raw_payments")),
        asked(key("raw_payments_archive")),
        asked(RelationKey::new("dbt_s2_dev", "stg_orders")),
    ]
}

fn columns_batch(tables: &[TableRows]) -> RecordBatch {
    let mut rows: Vec<InformationRow> = Vec::new();
    for (table, columns) in tables {
        for (position, (name, column_type, nullable)) in columns.iter().enumerate() {
            rows.push((
                DATABASE.to_string(),
                table.to_string(),
                name.to_string(),
                position as u64 + 1,
                column_type.to_string(),
                if *nullable { "YES" } else { "NO" }.to_string(),
            ));
        }
    }
    rows.reverse();
    let text = |name: &str| Field::new(name, DataType::Utf8, false);
    let schema = Schema::new(vec![
        text("TABLE_SCHEMA"),
        text("TABLE_NAME"),
        text("COLUMN_NAME"),
        Field::new("ORDINAL_POSITION", DataType::UInt64, false),
        text("COLUMN_TYPE"),
        text("IS_NULLABLE"),
    ]);
    let strings = |pick: fn(&InformationRow) -> &str| {
        Arc::new(StringArray::from(
            rows.iter()
                .map(pick)
                .map(str::to_string)
                .collect::<Vec<_>>(),
        ))
    };
    RecordBatch::try_new(
        Arc::new(schema),
        vec![
            strings(|row| &row.0),
            strings(|row| &row.1),
            strings(|row| &row.2),
            Arc::new(UInt64Array::from(
                rows.iter().map(|row| row.3).collect::<Vec<_>>(),
            )),
            strings(|row| &row.4),
            strings(|row| &row.5),
        ],
    )
    .unwrap()
}

/// Knows the column list of exactly these relations.
fn shop_warehouse(relations: &[RelationKey]) -> FakeWarehouse {
    let statements = list_columns_statement(relations);
    assert_eq!(statements.len(), 1);
    FakeWarehouse::new().answer(
        statements[0].as_str(),
        FakeAnswer::Rows(vec![columns_batch(&WAREHOUSE)]),
    )
}

fn relation_keys(relations: &[RelationToSync]) -> Vec<RelationKey> {
    relations
        .iter()
        .map(|asked| asked.relation.clone())
        .collect()
}

fn synced_shop() -> (ProjectSnapshot, Vec<RelationToSync>, WarehouseSnapshot) {
    let project = shop_project();
    let relations = gather_relations_to_sync(&project, &asked_by_macros());
    let keys = relation_keys(&relations);
    let snapshot = sync_catalog(&shop_warehouse(&keys), &keys).unwrap();
    (project, relations, snapshot)
}

fn trace_with(
    project: &ProjectSnapshot,
    snapshot: Option<&WarehouseSnapshot>,
) -> ProjectLineage {
    let mut catalog = gather_declared_schemas(project, SourceColumns::Complete);
    if let Some(snapshot) = snapshot {
        apply_warehouse_snapshot(&mut catalog, snapshot);
    }
    build_project_lineage(project, &mut catalog)
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir()
        .join(format!("dbt-s2-live-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

#[test]
fn sync_asks_only_for_relations_the_project_reads() {
    let project = shop_project();
    let relations = gather_relations_to_sync(&project, &asked_by_macros());
    let keys = relation_keys(&relations);
    assert_eq!(
        keys,
        [
            key("raw_customers"),
            key("raw_orders"),
            key("raw_payments"),
            key("raw_payments_archive"),
            key("raw_regions"),
        ],
        "every source, and what a macro asked about outside the project"
    );
    let payments = &relations[2];
    assert_eq!(
        payments.source.as_ref().unwrap().display(),
        "shop.raw_payments"
    );
    assert_eq!(payments.asked_by, [model_id("payment_columns")]);
    assert!(relations[3].source.is_none());

    let warehouse = shop_warehouse(&keys);
    sync_catalog(&warehouse, &keys).unwrap();
    let expected = list_columns_statement(&keys);
    assert_eq!(
        warehouse.sent(),
        [(Channel::Metadata, expected[0].as_str().to_string())]
    );
}

#[test]
fn warehouse_columns_replace_declared_source_columns() {
    let (project, _, snapshot) = synced_shop();
    let mut catalog = gather_declared_schemas(&project, SourceColumns::Complete);
    let changes = apply_warehouse_snapshot(&mut catalog, &snapshot);
    assert_eq!(
        changes.replaced,
        [
            key("raw_customers"),
            key("raw_orders"),
            key("raw_payments"),
            key("raw_payments_archive"),
        ]
    );
    assert_eq!(changes.not_found, [key("raw_regions")]);
    let (_, orders) = catalog.find_relation(&key("raw_orders")).unwrap();
    assert_eq!(orders.origin, SchemaOrigin::Warehouse);
    assert_eq!(orders.completeness, Completeness::Closed);
    assert_eq!(orders.order, ColumnOrder::Trusted);
    let names: Vec<&str> = orders.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "order_id",
            "customer_id",
            "amount",
            "status",
            "ordered_at",
            "note"
        ]
    );
    assert_eq!(
        orders.columns[2].data_type.as_deref(),
        Some("decimal(18,2)")
    );
    let (_, regions) = catalog.find_relation(&key("raw_regions")).unwrap();
    assert_eq!(
        regions.origin,
        SchemaOrigin::Declared,
        "not found: YAML stays"
    );

    let again = apply_warehouse_snapshot(&mut catalog, &snapshot);
    assert!(again.replaced.is_empty(), "nothing differs the second time");
}

#[test]
fn inferred_model_schemas_are_never_replaced() {
    let model = RelationKey::new(DATABASE, "stg_orders");
    let mut catalog = Catalog::new();
    let inferred = RelationSchema::inferred(
        vec![s2_catalog::Column::named("order_id")],
        Completeness::Closed,
    );
    catalog.update_or_create_relation(model.clone(), inferred.clone());
    let snapshot = WarehouseSnapshot {
        read_at: UNIX_EPOCH,
        relations: BTreeMap::from([(
            model.clone(),
            WarehouseRelation::Found(vec![WarehouseColumn {
                name: "other".to_string(),
                column_type: "int(11)".to_string(),
                nullable: true,
            }]),
        )]),
        conversion_level: None,
    };
    let changes = apply_warehouse_snapshot(&mut catalog, &snapshot);
    assert_eq!(changes.kept_inferred, std::slice::from_ref(&model));
    assert!(changes.replaced.is_empty());
    assert_eq!(catalog.find_relation(&model).unwrap().1, &inferred);
}

#[test]
fn relation_missing_in_the_warehouse_is_reported_not_guessed() {
    let (_, _, snapshot) = synced_shop();
    assert_eq!(
        snapshot.relations[&key("raw_regions")],
        WarehouseRelation::NotFound(NotFoundReason::NoColumns)
    );
    assert_eq!(snapshot.count_found(), 4);

    let hostile = RelationKey::new(DATABASE, "raw\u{1}orders");
    let relations = [key("raw_orders"), hostile.clone()];
    let only_orders = list_columns_statement(&[key("raw_orders")]);
    let warehouse = FakeWarehouse::new().answer(
        only_orders[0].as_str(),
        FakeAnswer::Rows(vec![columns_batch(&WAREHOUSE[1..2])]),
    );
    let snapshot = sync_catalog(&warehouse, &relations).unwrap();
    assert_eq!(
        snapshot.relations[&hostile],
        WarehouseRelation::NotFound(NotFoundReason::NameNotSent)
    );
    let sent = warehouse.sent();
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].1.contains('\u{1}'));
}

#[test]
fn drift_lists_declared_but_absent_and_present_but_undeclared() {
    let (project, relations, snapshot) = synced_shop();
    let declared = gather_declared_schemas(&project, SourceColumns::Complete);
    let lineage = trace_with(&project, Some(&snapshot));
    let report =
        compare_declared_with_warehouse(&relations, &declared, &snapshot, &lineage);

    assert_eq!((report.asked, report.found), (5, 4));
    assert_eq!(report.not_found.len(), 1);
    assert_eq!(report.not_found[0].relation, key("raw_regions"));
    let absent: Vec<(String, &str)> = report
        .declared_but_absent
        .iter()
        .map(|absent| (absent.source.display(), absent.column.as_str()))
        .collect();
    assert_eq!(absent, [("shop.raw_customers".to_string(), "email")]);
    let undeclared: Vec<(String, &str, String)> = report
        .undeclared
        .iter()
        .map(|entry| {
            (
                entry.source.display(),
                entry.column.name.as_str(),
                entry.read_by.join(","),
            )
        })
        .collect();
    let row = |table: &str, column: &'static str, read_by: &str| {
        (format!("shop.{table}"), column, read_by.to_string())
    };
    assert_eq!(
        undeclared,
        [
            row("raw_orders", "status", "stg_orders"),
            row("raw_orders", "ordered_at", "stg_orders"),
            row("raw_payments", "payment_id", "stg_payments"),
            row("raw_payments", "order_id", "stg_payments"),
            row("raw_payments", "paid_amount", "stg_payments"),
            row("raw_payments", "method", "stg_payments"),
            row("raw_payments", "paid_at", "stg_payments"),
            row("raw_orders", "note", ""),
        ]
    );
    assert_eq!(
        report.not_a_source,
        [OutsideRelation {
            relation: key("raw_payments_archive"),
            columns: 6,
            asked_by: vec!["payment_columns".to_string()],
        }]
    );
}

#[test]
fn report_matches_the_golden_text() {
    let (project, relations, snapshot) = synced_shop();
    let declared = gather_declared_schemas(&project, SourceColumns::Complete);
    let lineage = trace_with(&project, Some(&snapshot));
    let report =
        compare_declared_with_warehouse(&relations, &declared, &snapshot, &lineage);
    let read_at = FixedOffset::east_opt(3600)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 7, 9, 12, 30)
        .unwrap();
    let context = ReportContext {
        project: "live_shop".to_string(),
        address: "127.0.0.1:3306".to_string(),
        user: "dbt_s2_dev".to_string(),
        target: "default".to_string(),
        read_at,
        from_yaml: GOLDEN_FROM_YAML,
        with_warehouse: GOLDEN_WITH_WAREHOUSE,
    };
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/sync_report.md");
    let expected = std::fs::read_to_string(golden).unwrap();
    assert_eq!(render_sync_report(&report, &context), expected);
}

/// The shares of the real `live_shop` run (`s2-lsp`'s live session checks them).
const GOLDEN_FROM_YAML: CertainShare = CertainShare {
    certain: 27,
    total: 34,
};
const GOLDEN_WITH_WAREHOUSE: CertainShare = CertainShare {
    certain: 39,
    total: 39,
};

#[test]
fn report_leaves_out_empty_sections_and_never_rounds_up_to_all() {
    let report = DriftReport {
        asked: 1,
        found: 1,
        ..DriftReport::default()
    };
    let context = ReportContext {
        project: "p".to_string(),
        address: "h:1".to_string(),
        user: "u".to_string(),
        target: "t".to_string(),
        read_at: FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
            .unwrap(),
        from_yaml: CertainShare {
            certain: 9_999,
            total: 10_000,
        },
        with_warehouse: CertainShare {
            certain: 0,
            total: 0,
        },
    };
    let text = render_sync_report(&report, &context);
    assert!(
        text.contains("| Columns traced with certainty, from YAML alone | 99.9% |"),
        "{text}"
    );
    assert!(
        text.contains("| With the warehouse's columns | 100.0% |"),
        "{text}"
    );
    assert!(!text.contains("## "), "{text}");
}

#[test]
fn snapshot_round_trips_through_its_file() {
    let (_, _, snapshot) = synced_shop();
    let snapshot = WarehouseSnapshot {
        read_at: UNIX_EPOCH + Duration::from_secs(1_796_634_720),
        ..snapshot
    };
    let address = WarehouseAddress {
        host: "127.0.0.1".to_string(),
        port: "3306".to_string(),
        user: "dbt_s2_dev".to_string(),
        database: DATABASE.to_string(),
    };
    let cache = scratch("round-trip");
    let path = prepare_snapshot_path(&cache, &address);
    assert_eq!(
        path,
        cache.join("warehouse/dbt_s2_dev@127.0.0.1-3306-dbt_s2_fixture.json")
    );
    write_warehouse_snapshot(&path, &address, &snapshot).unwrap();
    assert_eq!(read_warehouse_snapshot(&path, &address).unwrap(), snapshot);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let other_user = WarehouseAddress {
        user: "dbt_s2_ro".to_string(),
        ..address.clone()
    };
    let refused = read_warehouse_snapshot(&path, &other_user).unwrap_err();
    assert!(matches!(refused, SnapshotFileError::OtherAddress { .. }));
    let odd = WarehouseAddress {
        host: "db/../x".to_string(),
        ..address
    };
    let odd_path = prepare_snapshot_path(&cache, &odd);
    assert_eq!(odd_path.parent().unwrap(), cache.join("warehouse"));
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn address_of_connection_details_is_the_file_key() {
    use s2_warehouse::{ConnectionDetails, SettingValue};
    let details = ConnectionDetails::for_target("live_shop", "default")
        .with_setting("host", SettingValue::Text("db.test".to_string()))
        .with_setting("user", SettingValue::Text("alice".to_string()))
        .with_setting("password", SettingValue::Text("secret-4d1".to_string()))
        .with_setting("database", SettingValue::Text("shop".to_string()));
    let address = WarehouseAddress::of(&details);
    assert_eq!(
        address,
        WarehouseAddress {
            host: "db.test".to_string(),
            port: "3306".to_string(),
            user: "alice".to_string(),
            database: "shop".to_string(),
        }
    );
    assert!(!format!("{address:?}").contains("secret-4d1"));
}

#[test]
fn certain_share_counts_model_columns_only() {
    let (project, _, snapshot) = synced_shop();
    let before = measure_certain_share(&trace_with(&project, None));
    let after = measure_certain_share(&trace_with(&project, Some(&snapshot)));
    assert!(before.certain < before.total, "{before:?}");
    assert_eq!(after.certain, after.total);
    assert_eq!(after.total, 5 + 5 + 5 + 3, "four models, no source columns");
}

/// One fixed snapshot; nothing ever re-renders.
struct StaticSource(ProjectSnapshot);

impl ProjectSource for StaticSource {
    fn load_project(&mut self) -> Result<ProjectSnapshot, ProjectError> {
        Ok(self.0.clone())
    }

    fn refresh_changed_files(
        &mut self,
        _changed_files: &[PathBuf],
    ) -> Result<SnapshotUpdate, ProjectError> {
        Ok(SnapshotUpdate {
            snapshot: self.0.clone(),
            changed_nodes: Vec::new(),
        })
    }

    fn refresh_introspection(
        &mut self,
        _catalog: &Catalog,
    ) -> Result<Option<SnapshotUpdate>, ProjectError> {
        Ok(None)
    }
}

#[test]
fn snapshot_applied_to_a_project_makes_its_models_certain() {
    let (project, _, snapshot) = synced_shop();
    let mut source = StaticSource(project);
    let mut indexed = index_project(&mut source, SourceColumns::Auto).unwrap();
    let before = measure_certain_share(&indexed.lineage);
    assert!(before.certain < before.total);

    let report =
        apply_snapshot_to_project(&mut indexed, &mut source, &snapshot).unwrap();
    assert!(report.retraced.contains(&model_id("stg_orders")));
    assert!(report.retraced.contains(&model_id("payment_columns")));
    let after = measure_certain_share(&indexed.lineage);
    assert_eq!(after.certain, after.total);
    assert!(indexed.summarize_coverage().partial_sources.is_empty());
}

#[test]
fn relations_without_columns_are_named_once_in_our_words() {
    let project = shop_project();
    let mut catalog = gather_declared_schemas(&project, SourceColumns::Complete);
    build_project_lineage(&project, &mut catalog);
    let mut asked = asked_by_macros();
    asked.extend(asked_by_macros());
    let unknown = gather_relations_without_columns(&catalog, &asked);
    assert_eq!(
        unknown,
        [key("raw_payments"), key("raw_payments_archive")],
        "raw_payments lists no columns; stg_orders is the project's own"
    );
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/messages.md");
    let goldens = std::fs::read_to_string(path).unwrap();
    let golden = goldens
        .split("\n## columns-unknown\n")
        .nth(1)
        .and_then(|section| section.split("```\n").nth(1))
        .unwrap()
        .trim_end();
    assert_eq!(describe_relation_without_columns(&unknown[1]), golden);
}

#[test]
fn the_goldens_keep_the_words_their_header_promises() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/live/goldens/messages.md");
    let goldens = std::fs::read_to_string(path).unwrap();
    let header = goldens.split("\n## ").next().unwrap().replace('\n', " ");
    let never: Vec<&str> = header
        .split_once("Words that never appear in any of them: ")
        .unwrap()
        .1
        .split_once('.')
        .unwrap()
        .0
        .split(", ")
        .collect();
    let mut says_snapshot = Vec::new();
    for section in goldens.split("\n## ").skip(1) {
        let name = section.lines().next().unwrap();
        let blocks = section.split("```\n").skip(1).step_by(2);
        for block in blocks {
            // `{kind}` is a model or a snapshot of the project.
            let printed =
                block.replace("{kind}", "model") + &block.replace("{kind}", "snapshot");
            for word in &never {
                assert!(!printed.contains(word), "{name} says {word}");
            }
            if printed.contains("snapshot") {
                says_snapshot.push(name);
            }
        }
    }
    assert_eq!(
        says_snapshot,
        ["run-statement-model"],
        "the word snapshot is for a dbt snapshot only"
    );
}

fn address_of_the_shop() -> WarehouseAddress {
    WarehouseAddress {
        host: "127.0.0.1".to_string(),
        port: "3306".to_string(),
        user: "dbt_s2_dev".to_string(),
        database: DATABASE.to_string(),
    }
}

#[test]
fn the_level_is_kept_with_the_columns_and_read_back() {
    let (_, _, snapshot) = synced_shop();
    assert_eq!(snapshot.conversion_level, Some(ConversionLevel::new(8, 0)));
    let snapshot = WarehouseSnapshot {
        read_at: UNIX_EPOCH + Duration::from_secs(1_796_634_720),
        ..snapshot
    };
    let cache = scratch("level-kept");
    let address = address_of_the_shop();
    let path = prepare_snapshot_path(&cache, &address);
    write_warehouse_snapshot(&path, &address, &snapshot).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(r#""conversion_level": "8.0""#), "{text}");
    let kept = read_warehouse_snapshot(&path, &address).unwrap();
    assert_eq!(kept.conversion_level, Some(ConversionLevel::new(8, 0)));
    assert_eq!(kept, snapshot);

    let older = WarehouseSnapshot {
        conversion_level: Some(ConversionLevel::new(6, 5)),
        ..snapshot
    };
    write_warehouse_snapshot(&path, &address, &older).unwrap();
    let again = read_warehouse_snapshot(&path, &address).unwrap();
    assert_eq!(again.conversion_level, Some(ConversionLevel::new(6, 5)));
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn a_kept_snapshot_without_a_level_still_loads() {
    let (_, _, snapshot) = synced_shop();
    let cache = scratch("level-absent");
    let address = address_of_the_shop();
    let path = prepare_snapshot_path(&cache, &address);
    let unknown = WarehouseSnapshot {
        conversion_level: None,
        ..snapshot.clone()
    };
    write_warehouse_snapshot(&path, &address, &unknown).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("conversion_level"), "{text}");
    let kept = read_warehouse_snapshot(&path, &address).unwrap();
    assert_eq!(kept.conversion_level, None);
    assert_eq!(kept.relations, snapshot.relations);

    let unreadable = text.replacen(
        "\"read_at\"",
        "\"conversion_level\": \"high\",\n  \"read_at\"",
        1,
    );
    assert_ne!(unreadable, text);
    std::fs::write(&path, unreadable).unwrap();
    let kept = read_warehouse_snapshot(&path, &address).unwrap();
    assert_eq!(kept.conversion_level, None);
    assert_eq!(kept.relations, snapshot.relations);
    let _ = std::fs::remove_dir_all(&cache);
}
