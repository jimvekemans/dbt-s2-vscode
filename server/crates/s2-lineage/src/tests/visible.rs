use s2_catalog::{Catalog, Column, Completeness, DatabaseName, RelationSchema};
use s2_sql::parse_with_cursor_marker;

use super::render_column;
use crate::*;

fn prepare_catalog() -> Catalog {
    let mut catalog = Catalog::new();
    let relations: &[(&str, &[(&str, &str)])] = &[
        (
            "hub_customer",
            &[
                ("hub_customer_hkey", "binary(16)"),
                ("customer_bk", "varchar(40)"),
            ],
        ),
        (
            "link_customer_order",
            &[
                ("hub_customer_hkey", "binary(16)"),
                ("hub_order_hkey", "binary(16)"),
            ],
        ),
        (
            "sat_order",
            &[
                ("hub_order_hkey", "binary(16)"),
                ("amount", "decimal(18,2)"),
            ],
        ),
    ];
    for (table, columns) in relations {
        let columns = columns
            .iter()
            .map(|(name, data_type)| Column {
                name: name.to_string(),
                data_type: Some(data_type.to_string()),
            })
            .collect();
        catalog.update_or_create_relation(
            RelationKey::new("dw", table),
            RelationSchema::inferred(columns, Completeness::Closed),
        );
    }
    catalog
}

/// `▮` marks the cursor.
fn visible_at(text: &str) -> VisibleNames {
    let cursor = text.find('▮').expect("a cursor");
    let sql = text.replacen('▮', "", 1);
    let catalog = prepare_catalog();
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("dw".into()),
        model: None,
        injected_models: &[],
    };
    gather_visible_names(&parse_with_cursor_marker(&sql, cursor), &context)
}

fn names(inputs: &[VisibleInput]) -> Vec<&str> {
    inputs.iter().map(|input| input.name.as_str()).collect()
}

fn cte_names(visible: &VisibleNames) -> Vec<&str> {
    visible.ctes.iter().map(|cte| cte.name.as_str()).collect()
}

const CTES: &str = "with customers as (select * from hub_customer),
links as (select * from link_customer_order)
";

#[test]
fn a_cte_defined_below_the_cursor_is_not_visible() {
    let visible = visible_at(&format!(
        "{CTES}, recent as (select * from ▮),
orders as (select * from sat_order)
select 1"
    ));
    assert_eq!(visible.reading, Reading::Traced);
    assert_eq!(visible.clause, s2_sql::Clause::From);
    assert_eq!(cte_names(&visible), vec!["links", "customers"]);
    assert_eq!(visible.ctes[0].columns.len(), 2);
}

#[test]
fn inputs_come_in_the_order_of_the_from() {
    let visible = visible_at(&format!(
        "{CTES}select ▮ from links join customers on links.hub_customer_hkey = customers.hub_customer_hkey"
    ));
    assert_eq!(names(&visible.inputs), vec!["links", "customers"]);
    assert_eq!(
        visible.inputs[1].origin,
        InputOrigin::Cte("customers".into())
    );
    let column = &visible.inputs[1].columns[0];
    assert_eq!(column.name, "hub_customer_hkey");
    assert_eq!(column.data_type.as_deref(), Some("binary(16)"));
    assert_eq!(
        render_column(&column.from[0]),
        "dw.hub_customer.hub_customer_hkey"
    );
}

#[test]
fn a_subquery_sees_the_inputs_around_it() {
    let visible = visible_at(
        "select (select max(amount) from sat_order where sat_order.hub_order_hkey = ▮) from link_customer_order as l",
    );
    assert_eq!(names(&visible.inputs), vec!["sat_order"]);
    assert_eq!(names(&visible.outer_inputs), vec!["l"]);

    let derived =
        visible_at("select * from hub_customer, (select ▮ from sat_order) as d");
    assert_eq!(names(&derived.inputs), vec!["sat_order"]);
    assert!(
        derived.outer_inputs.is_empty(),
        "{:?}",
        derived.outer_inputs
    );
}

#[test]
fn a_named_window_is_visible_in_its_select() {
    let visible =
        visible_at("select rank() over w from sat_order window w as (partition by ▮)");
    assert_eq!(visible.clause, s2_sql::Clause::Window);
    assert_eq!(visible.windows, vec!["w".to_string()]);
    assert_eq!(names(&visible.inputs), vec!["sat_order"]);

    let unused = visible_at("select 1 from sat_order window w as (order by ▮)");
    assert_eq!(names(&unused.inputs), vec!["sat_order"]);
}

#[test]
fn a_qualifier_before_the_from_exists_still_finds_its_columns() {
    let visible = visible_at(&format!("{CTES}, joined as (select links.▮"));
    let qualified = visible.qualified.expect("the CTE");
    assert_eq!(qualified.origin, InputOrigin::Cte("links".into()));
    assert_eq!(qualified.columns.len(), 2);

    let model = visible_at("select sat_order.▮");
    let qualified = model.qualified.expect("the relation");
    assert_eq!(
        qualified.origin,
        InputOrigin::Relation(RelationKey::new("dw", "sat_order"))
    );
    assert_eq!(qualified.columns[1].name, "amount");
}

#[test]
fn the_join_under_the_cursor_names_both_sides() {
    let visible = visible_at(&format!(
        "{CTES}select 1 from customers join links on ▮ join sat_order on 1 = 1"
    ));
    assert_eq!(visible.clause, s2_sql::Clause::JoinCondition);
    assert_eq!(names(&visible.inputs), vec!["customers", "links"]);
    assert_eq!(
        visible.join,
        Some(JoinUnderCursor {
            joined: 1,
            earlier: vec![0]
        })
    );
}

#[test]
fn select_aliases_are_given_with_how_they_are_made() {
    let visible = visible_at(
        "select hub_order_hkey, sum(amount) as total from sat_order group by hub_order_hkey order by ▮",
    );
    let aliases: Vec<(&str, Transform)> = visible
        .aliases
        .iter()
        .map(|alias| (alias.name.as_str(), alias.transform))
        .collect();
    assert!(
        aliases.contains(&("total", Transform::Aggregated)),
        "{aliases:?}"
    );
}

#[test]
fn broken_text_still_gives_its_tables() {
    let visible =
        visible_at("select a from sat_order as s where amount in in (▮) garbage");
    assert_eq!(visible.reading, Reading::Scanned);
    assert_eq!(names(&visible.inputs), vec!["s"]);
    assert_eq!(visible.inputs[0].columns.len(), 2);
}

#[test]
fn join_pairs_are_traced_to_their_relations() {
    let lineage = super::trace_with(
        &format!(
            "{CTES}select 1 from customers as c
join links on links.hub_customer_hkey = c.hub_customer_hkey and links.hub_order_hkey > 0
join sat_order on sat_order.hub_order_hkey = links.hub_order_hkey"
        ),
        &prepare_catalog(),
    );
    let pairs: Vec<String> = lineage
        .join_pairs
        .iter()
        .map(|pair| {
            format!(
                "{} = {}",
                render_column(&pair.left),
                render_column(&pair.right)
            )
        })
        .collect();
    assert_eq!(
        pairs,
        vec![
            "dw.link_customer_order.hub_customer_hkey = dw.hub_customer.hub_customer_hkey",
            "dw.sat_order.hub_order_hkey = dw.link_customer_order.hub_order_hkey",
        ]
    );
}
