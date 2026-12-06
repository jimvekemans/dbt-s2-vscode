//! Column types from the sources' declarations through every model, and the warehouse's
//! types over the inferred ones.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use s2_catalog::{Catalog, Column, DatabaseName, RelationKey, RelationSchema};
use s2_lineage::{LineageContext, gather_visible_names};
use s2_project::{
    CompiledRender, DeclaredColumn, Materialization, ProjectNode, ProjectSnapshot,
    RenderVariant, SourceColumns, gather_declared_schemas,
};

use super::{build, index_auto, model, model_id, snapshot};
use crate::*;

fn typed_source(name: &str, columns: &[(&str, &str)]) -> ProjectNode {
    let mut node = super::source(name, &[]);
    node.declared_columns = columns
        .iter()
        .map(|(name, data_type)| DeclaredColumn {
            name: name.to_string(),
            data_type: Some(data_type.to_string()),
            description: String::new(),
        })
        .collect();
    node
}

/// `name type, …` as the hover of a table lists them; a column without a type by its
/// name alone.
fn render_columns(lineage: &ProjectLineage, id: &NodeId) -> String {
    let node = lineage
        .find_node(id)
        .unwrap_or_else(|| panic!("no node {id:?}"));
    let columns: Vec<String> = node
        .columns
        .iter()
        .map(|column| match &column.data_type {
            Some(data_type) => format!("{} {data_type}", column.name),
            None => column.name.clone(),
        })
        .collect();
    columns.join(", ")
}

fn render_schema(catalog: &Catalog, key: &RelationKey) -> String {
    use s2_catalog::SchemaLookup;
    let (_, schema) = catalog.find_relation(key).unwrap();
    let columns: Vec<String> = schema
        .columns
        .iter()
        .map(|column| match &column.data_type {
            Some(data_type) => format!("{} {data_type}", column.name),
            None => column.name.clone(),
        })
        .collect();
    columns.join(", ")
}

/// A source, a model that aggregates it, an ephemeral model over that one, a reader of
/// the ephemeral model, and a reader through an import CTE (what `import_chunked`
/// renders).
fn typed_chain(amount_type: &str) -> ProjectSnapshot {
    let mut ephemeral = model("e", "select id, total from dw.a", &["model.shop.a"]);
    ephemeral.config.materialization = Materialization::Ephemeral;
    snapshot(vec![
        typed_source("orders", &[("id", "bigint"), ("amount", amount_type)]),
        model(
            "a",
            "select id, sum(amount) as total, count(*) as n from raw.orders group by id",
            &["source.shop.raw.orders"],
        ),
        ephemeral,
        model(
            "b",
            "with __dbt__cte__e as (select id, total from dw.a) \
             select id, total from __dbt__cte__e",
            &["model.shop.e"],
        ),
        model(
            "c",
            "with a as (\n    select * from dw.a\n) select n, total + total as twice from a",
            &["model.shop.a"],
        ),
    ])
}

#[test]
fn inferred_types_reach_the_model_downstream() {
    let start = typed_chain("decimal(18,2)");
    let (mut catalog, mut lineage) = build(&start);
    assert_eq!(
        render_columns(&lineage, &model_id("a")),
        "id bigint, total decimal(40,2), n bigint"
    );
    assert_eq!(
        render_columns(&lineage, &model_id("e")),
        "id bigint, total decimal(40,2)"
    );
    assert_eq!(
        render_columns(&lineage, &model_id("b")),
        "id bigint, total decimal(40,2)"
    );
    assert_eq!(
        render_columns(&lineage, &model_id("c")),
        "n bigint, twice decimal(41,2)"
    );
    assert_eq!(
        render_schema(&catalog, &RelationKey::new("dw", "b")),
        "id bigint, total decimal(40,2)"
    );

    let retyped = typed_chain("decimal(10,2)");
    for (key, schema) in
        gather_declared_schemas(&retyped, SourceColumns::Complete).relations()
    {
        catalog.update_or_create_relation(key.clone(), schema.clone());
    }
    let source = [NodeId("source.shop.raw.orders".to_string())];
    super::assert_same_retrace(lineage.retrace_both_ways(&source, &retyped, &catalog));
    let report = lineage.refresh_nodes(&source, &retyped, &mut catalog);
    assert!(report.retraced.contains(&model_id("b")), "{report:?}");
    assert_eq!(
        render_columns(&lineage, &model_id("b")),
        "id bigint, total decimal(32,2)"
    );
    assert_eq!(
        render_columns(&lineage, &model_id("c")),
        "n bigint, twice decimal(33,2)"
    );
}

/// The warehouse's columns of `dw.a`: two of its three, typed as the engine reports.
fn warehouse_a() -> Catalog {
    let mut warehouse = Catalog::new();
    warehouse.update_or_create_relation(
        RelationKey::new("dw", "a"),
        RelationSchema::from_warehouse(vec![
            Column {
                name: "id".to_string(),
                data_type: Some("bigint(20)".to_string()),
            },
            Column {
                name: "n".to_string(),
                data_type: Some("bigint(21)".to_string()),
            },
        ]),
    );
    warehouse
}

#[test]
fn a_warehouse_type_wins_over_an_inferred_one() {
    let start = typed_chain("decimal(18,2)");
    let mut catalog = gather_declared_schemas(&start, SourceColumns::Complete);
    for (key, schema) in warehouse_a().relations() {
        catalog.update_or_create_relation(key.clone(), schema.clone());
    }
    let lineage = build_project_lineage(&start, &mut catalog);
    assert_eq!(
        render_columns(&lineage, &model_id("a")),
        "id bigint(20), total decimal(40,2), n bigint(21)"
    );
    assert_eq!(
        render_columns(&lineage, &model_id("c")),
        "n bigint(21), twice decimal(41,2)"
    );

    let (mut project, mut source) = index_auto(vec![start]);
    let warehouse = warehouse_a();
    project
        .apply_warehouse_schemas(&mut source, warehouse)
        .unwrap();
    assert_eq!(
        render_columns(&project.lineage, &model_id("a")),
        "id bigint(20), total decimal(40,2), n bigint(21)"
    );
    assert_eq!(
        render_schema(&project.catalog, &RelationKey::new("dw", "a")),
        "id bigint(20), total decimal(40,2), n bigint(21)"
    );
    assert_eq!(
        render_columns(&project.lineage, &model_id("c")),
        "n bigint(21), twice decimal(41,2)"
    );

    project
        .apply_warehouse_schemas(&mut source, Catalog::new())
        .unwrap();
    assert_eq!(
        render_columns(&project.lineage, &model_id("a")),
        "id bigint, total decimal(40,2), n bigint"
    );
    assert_eq!(
        render_columns(&project.lineage, &model_id("c")),
        "n bigint, twice decimal(41,2)"
    );
}

fn lint_vault() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lint_vault")
}

/// The source tables of `models/sources.yml` with their declared columns.
fn read_lint_vault_sources() -> Vec<ProjectNode> {
    let text =
        std::fs::read_to_string(lint_vault().join("models/sources.yml")).unwrap();
    let mut tables: Vec<(String, Vec<DeclaredColumn>)> = Vec::new();
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim_start();
        if let Some(name) = trimmed.strip_prefix("- name: ") {
            match indent {
                6 => tables.push((name.to_string(), Vec::new())),
                10 => tables.last_mut().unwrap().1.push(DeclaredColumn {
                    name: name.to_string(),
                    data_type: None,
                    description: String::new(),
                }),
                _ => {}
            }
        } else if let Some(data_type) = trimmed.strip_prefix("data_type: ") {
            let column = tables.last_mut().unwrap().1.last_mut().unwrap();
            column.data_type = Some(data_type.to_string());
        }
    }
    tables
        .into_iter()
        .map(|(table, columns)| ProjectNode {
            id: NodeId(format!("source.lint_vault.raw.{table}")),
            kind: NodeKind::Source,
            name: table.clone(),
            relation: RelationKey::new("raw_vault", &table),
            file_path: None,
            yaml_path: None,
            depends_on: Vec::new(),
            declared_columns: columns,
            config: Default::default(),
            renders: Vec::new(),
            csv_header: None,
        })
        .collect()
}

/// What the fixture compiles to outside a chunked rebuild, by hand: `ref` and `source`
/// to relation names, the chunk macros to nothing, `import_chunked` to its CTE, an
/// `is_incremental()` block left out. Returns the SQL and the parents.
fn render_lint_vault_model(template: &str) -> (String, Vec<NodeId>) {
    let mut sql = String::new();
    let mut parents = Vec::new();
    let mut rest = template;
    let mut skipping = false;
    loop {
        let next = ["{{", "{%"]
            .into_iter()
            .filter_map(|open| Some((rest.find(open)?, open)))
            .min();
        let Some((at, open)) = next else {
            if !skipping {
                sql.push_str(rest);
            }
            break;
        };
        if !skipping {
            sql.push_str(&rest[..at]);
        }
        let close = match open {
            "{{" => "}}",
            _ => "%}",
        };
        let end = at + rest[at..].find(close).unwrap() + 2;
        let tag = rest[at + 2..end - 2].trim();
        rest = &rest[end..];
        if open == "{%" {
            skipping = tag.starts_with("if ");
            continue;
        }
        if skipping {
            continue;
        }
        let (name, arguments) = tag.split_once('(').unwrap_or((tag, ""));
        let arguments: Vec<&str> = arguments
            .trim_end_matches(')')
            .split(',')
            .map(|argument| argument.trim().trim_matches('\''))
            .collect();
        let model_parent = |name: &str| NodeId(format!("model.lint_vault.{name}"));
        match name.trim() {
            "ref" => {
                sql.push_str(&format!("analytics.{}", arguments[0]));
                parents.push(model_parent(arguments[0]));
            }
            "source" => {
                sql.push_str(&format!("raw_vault.{}", arguments[1]));
                parents.push(NodeId(format!(
                    "source.lint_vault.{}.{}",
                    arguments[0], arguments[1]
                )));
            }
            "import_chunked" => {
                let model = arguments[0];
                sql.push_str(&format!(
                    "{model} as (\n    select * from analytics.{model}\n)"
                ));
                parents.push(model_parent(model));
            }
            "chunk_where" | "chunk_and" => {}
            other => {
                panic!("the fixture calls `{other}`, which this test does not render")
            }
        }
    }
    (sql, parents)
}

fn gather_model_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            gather_model_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "sql") {
            found.push(path);
        }
    }
}

/// `lint_vault` without the engine: its sources as declared, its models rendered by
/// `render_lint_vault_model`.
fn lint_vault_snapshot() -> ProjectSnapshot {
    let mut nodes = read_lint_vault_sources();
    let mut files = Vec::new();
    gather_model_files(&lint_vault().join("models"), &mut files);
    for path in files {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let (sql, parents) =
            render_lint_vault_model(&std::fs::read_to_string(&path).unwrap());
        nodes.push(ProjectNode {
            id: NodeId(format!("model.lint_vault.{name}")),
            kind: NodeKind::Model,
            relation: RelationKey::new("analytics", &name),
            file_path: None,
            yaml_path: None,
            depends_on: parents,
            declared_columns: Vec::new(),
            config: Default::default(),
            renders: vec![CompiledRender {
                variant: RenderVariant::Normal,
                sql,
                compiled_path: None,
                source_map: None,
            }],
            csv_header: None,
            name,
        });
    }
    ProjectSnapshot {
        project_name: "lint_vault".to_string(),
        project_root: None,
        default_database: DatabaseName("analytics".to_string()),
        nodes: nodes
            .into_iter()
            .map(|node| (node.id.clone(), node))
            .collect::<BTreeMap<_, _>>(),
        problems: Vec::new(),
        load_problems: Vec::new(),
    }
}

/// From `fixtures/edit/goldens/hovers.md`. Every type is proven by a rule of `s2-types`:
/// copies keep the declared type, `count(*)` is `bigint`, `sum` of `decimal(18,2)` is
/// `decimal(40,2)`, `max` of a `case` whose one branch is `datetime(6)` is `datetime(6)`,
/// `row_number()` is `bigint`.
const CUSTOMER_ORDERS: &str = "hub_customer_hkey char(32), customer_bk varchar(40), customer_name varchar(120), country_name varchar(80), order_count bigint, total_amount decimal(40,2), last_order_ts datetime(6)";

#[test]
fn the_columns_of_customer_orders_are_the_goldens() {
    let snapshot = lint_vault_snapshot();
    let (catalog, lineage) = build(&snapshot);
    let id = |name: &str| NodeId(format!("model.lint_vault.{name}"));
    assert_eq!(
        render_columns(&lineage, &id("customer_orders")),
        CUSTOMER_ORDERS
    );
    assert_eq!(
        render_columns(&lineage, &id("hub_customer")),
        "hub_customer_hkey char(32), customer_bk varchar(40), dv_load_ts datetime(6)"
    );
    assert_eq!(
        render_columns(
            &lineage,
            &NodeId("source.lint_vault.raw.sat_order".to_string())
        ),
        "hub_order_hkey char(32), amount decimal(18,2), order_ts datetime(6)"
    );
    assert_eq!(
        render_columns(&lineage, &id("customer_orders_lost")),
        "hub_customer_hkey char(32), hub_order_hkey char(32), amount decimal(18,2)"
    );

    let sql = &snapshot.nodes[&id("customer_orders")].renders[0].sql;
    let marked =
        sql.replacen("from joined\ngroup by", "from joined\nwhere ▮\ngroup by", 1);
    let cursor = marked.find('▮').expect("the final select reads joined");
    let context = LineageContext {
        schemas: &catalog,
        default_database: snapshot.default_database.clone(),
        model: Some(RelationKey::new("analytics", "customer_orders")),
        injected_models: &[],
    };
    let parse = s2_sql::parse_with_cursor_marker(&marked.replacen('▮', "", 1), cursor);
    let visible = gather_visible_names(&parse, &context);
    let joined: Vec<String> = visible.inputs[0]
        .columns
        .iter()
        .map(|column| {
            format!(
                "{} {}",
                column.name,
                column.data_type.as_deref().unwrap_or("?")
            )
        })
        .collect();
    assert_eq!(
        joined,
        [
            "hub_customer_hkey char(32)",
            "customer_bk varchar(40)",
            "customer_name varchar(120)",
            "country_name varchar(80)",
            "amount decimal(18,2)",
            "order_ts datetime(6)",
            "order_rank bigint"
        ]
    );
}
