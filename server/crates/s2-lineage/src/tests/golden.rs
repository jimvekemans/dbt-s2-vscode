//! One test per case in `fixtures/lineage/`: `<case>.sql` traced against
//! `<case>.schemas.json` must render to `<case>.expected.json`.

use std::path::PathBuf;

use s2_catalog::{Catalog, Column, ColumnOrder, Completeness, DatabaseName};
use serde_json::{Value, json};

use super::{render_column, render_input, render_key};
use crate::*;

fn fixtures_folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lineage")
}

fn read_json(path: PathBuf) -> Value {
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn parse_key(name: &str) -> RelationKey {
    let (database, table) = name.split_once('.').unwrap();
    RelationKey::new(database, table)
}

fn load_schemas(schemas: &Value) -> Catalog {
    let mut catalog = Catalog::new();
    for (name, relation) in schemas["relations"].as_object().unwrap() {
        let columns = relation["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|column| Column::named(column.as_str().unwrap()))
            .collect();
        let completeness = match relation["completeness"].as_str() {
            Some("Open") => Completeness::Open,
            _ => Completeness::Closed,
        };
        let order = match relation["order"].as_str() {
            Some("Untrusted") => ColumnOrder::Untrusted,
            _ => ColumnOrder::Trusted,
        };
        let mut schema = RelationSchema::inferred(columns, completeness);
        schema.order = order;
        catalog.update_or_create_relation(parse_key(name), schema);
    }
    catalog
}

fn sorted(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items.dedup();
    items
}

fn render_target(target: &SymbolTarget) -> String {
    match target {
        SymbolTarget::Definition(span) => {
            format!("def {}:{}", span.start.line, span.start.column)
        }
        SymbolTarget::Column(column) => render_column(column),
        SymbolTarget::Relation(key) => format!("relation {}", render_key(key)),
    }
}

fn render_symbol(symbol: &Symbol) -> String {
    let targets: Vec<String> = symbol.targets.iter().map(render_target).collect();
    let targets = match targets.is_empty() {
        true => "unresolved".to_string(),
        false => targets.join(" | "),
    };
    format!(
        "{}:{} {} {:?} -> {targets}",
        symbol.at.start.line, symbol.at.start.column, symbol.name, symbol.kind
    )
}

fn render_output(output: &OutputColumn) -> Value {
    let inputs = sorted(output.inputs.iter().map(render_input).collect());
    let mut rendered = json!({
        "name": output.name,
        "transform": format!("{:?}", output.transform),
        "inputs": inputs,
    });
    if let Some(data_type) = &output.data_type {
        rendered["type"] = json!(data_type);
    }
    rendered
}

fn snake_case(role: UsageRole) -> &'static str {
    match role {
        UsageRole::Filter => "filter",
        UsageRole::JoinKey => "join_key",
        UsageRole::GroupKey => "group_key",
        UsageRole::SortKey => "sort_key",
        UsageRole::Having => "having",
    }
}

fn render_lineage(lineage: &QueryLineage) -> Value {
    let usages = lineage.row_dependencies.iter().map(|usage| {
        format!(
            "{} {}",
            snake_case(usage.role),
            render_column(&usage.column)
        )
    });
    let reads = lineage.relations_read.iter().map(|read| match read.kind {
        ReadKind::Upstream => render_key(&read.relation),
        ReadKind::OwnRelation => format!("{} (itself)", render_key(&read.relation)),
    });
    let issues = lineage
        .issues
        .iter()
        .map(|issue| format!("{:?}: {}", issue.kind, issue.message));
    json!({
        "outputs": lineage.outputs.iter().map(render_output).collect::<Vec<_>>(),
        "schema": {
            "completeness": format!("{:?}", lineage.schema.completeness),
            "order": format!("{:?}", lineage.schema.order),
            "unknown_columns_from": sorted(
                lineage.schema.unknown_columns_from.iter().map(render_key).collect()
            ),
        },
        "row_dependencies": sorted(usages.collect()),
        "reads": sorted(reads.collect()),
        "issues": sorted(issues.collect()),
        "symbols": lineage.symbols.iter().map(render_symbol).collect::<Vec<_>>(),
    })
}

fn check_golden(case: &str) {
    let folder = fixtures_folder();
    let sql = std::fs::read_to_string(folder.join(format!("{case}.sql"))).unwrap();
    let schemas = read_json(folder.join(format!("{case}.schemas.json")));
    let expected = read_json(folder.join(format!("{case}.expected.json")));

    let parsed = s2_sql::parse_statements(&sql);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let query = s2_sql::find_model_query(&parsed).unwrap();
    let catalog = load_schemas(&schemas);
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName(
            schemas["default_database"].as_str().unwrap().into(),
        ),
        model: schemas["model"].as_str().map(parse_key),
        injected_models: &[],
    };
    let mut actual = render_lineage(&trace_query(query, &parsed.text, &context));
    if expected.get("symbols").is_none() {
        actual.as_object_mut().unwrap().remove("symbols");
    }
    assert!(
        actual == expected,
        "{case}: lineage differs from the golden.\nactual:\n{}",
        serde_json::to_string_pretty(&actual).unwrap()
    );
}

macro_rules! golden_tests {
    ($($case:ident),* $(,)?) => {
        $(
            #[test]
            fn $case() {
                check_golden(stringify!($case));
            }
        )*

        const GOLDEN_CASES: &[&str] = &[$(stringify!($case)),*];
    };
}

golden_tests!(
    ambiguous_column,
    ambiguous_open_relations,
    backticked_two_part_names,
    correlated_exists,
    group_by_alias_and_ordinal,
    hub_star_through_cte,
    import_ctes_window_valid_to,
    join_partition_hint,
    named_window,
    nested_row_number_filter,
    open_star_by_name,
    reads_own_relation,
    recursive_cte,
    star_over_join_shared_name,
    table_functions,
    union_two_streams,
);

#[test]
fn every_fixture_has_a_golden_test() {
    let mut cases: Vec<String> = std::fs::read_dir(fixtures_folder())
        .unwrap()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(".sql").map(str::to_string)
        })
        .collect();
    cases.sort();
    assert_eq!(cases, GOLDEN_CASES);
}
