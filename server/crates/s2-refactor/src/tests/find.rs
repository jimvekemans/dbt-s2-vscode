//! What F2 finds under the cursor.

use std::path::Path;

use s2_graph::ColumnId;
use s2_sql::{LineColumn, SqlText};

use super::vault::{Vault, model_id};
use crate::{Found, Thing, describe_refusal, find_thing};

/// The thing at `line:column` of a file, or its sentence.
pub(crate) fn find_at(
    vault: &Vault,
    file: &str,
    line: u64,
    column: u64,
) -> Result<Found, String> {
    let text = SqlText::new(vault.text(file));
    let offset = text.byte_offset(LineColumn { line, column }).unwrap();
    find_thing(&vault.world(), Path::new(file), offset)
        .map_err(|refusal| describe_refusal(&refusal))
}

fn column(model: &str, name: &str) -> Thing {
    Thing::Column(ColumnId::new(&model_id(model), name))
}

#[test]
fn a_column_is_found_where_it_is_named_and_where_it_is_read() {
    let vault = Vault::rename_vault();
    let hub = column("hub_customer", "hub_customer_hkey");
    for (file, line, column) in [
        ("models/raw_vault/hub_customer.sql", 4, 40),
        ("models/marts/dim_customer.sql", 7, 84),
        ("models/marts/customer_orders.sql", 22, 19),
        ("models/marts/customer_orders.sql", 33, 59),
        ("models/marts/all_keys.sql", 5, 8),
        ("models/marts/customers_current.yml", 9, 15),
    ] {
        let found = find_at(&vault, file, line, column)
            .unwrap_or_else(|why| panic!("{file}:{line}:{column}: {why}"));
        assert_eq!(found.thing, hub, "{file}:{line}:{column}");
    }
    // The item of a last select names the column of that model, whichever it reads.
    let own = [
        ("models/raw_vault/hub_customer.sql", 1, 8, "hub_customer"),
        ("models/marts/customer_orders.sql", 39, 5, "customer_orders"),
        (
            "models/marts/customer_orders.sql",
            43,
            20,
            "customer_orders",
        ),
    ];
    for (file, line, column_at, model) in own {
        let found = find_at(&vault, file, line, column_at).unwrap();
        let Thing::Column(found) = found.thing else {
            panic!("{file}:{line}")
        };
        assert_eq!(found.node, model_id(model));
    }
    // The yaml of a model that copies it through a star names the hub's column.
    let yaml = find_at(&vault, "models/marts/customers_current.yml", 9, 15).unwrap();
    assert_eq!(yaml.name, "hub_customer_hkey");
}

#[test]
fn a_name_that_is_not_a_column_is_found_for_what_it_is() {
    let vault = Vault::rename_vault();
    let orders = "models/marts/customer_orders.sql";
    let cte = |found: Result<Found, String>| match found.unwrap().thing {
        Thing::Cte { name, .. } => name,
        other => panic!("{other:?}"),
    };
    assert_eq!(cte(find_at(&vault, orders, 1, 6)), "customers");
    assert_eq!(cte(find_at(&vault, orders, 22, 9)), "customers");
    assert_eq!(cte(find_at(&vault, orders, 33, 21)), "details");
    let column = find_at(&vault, orders, 31, 14).unwrap();
    assert!(
        matches!(column.thing, Thing::FileColumn { ref name, .. } if name == "order_rank")
    );
    let read = find_at(&vault, orders, 45, 19).unwrap();
    assert_eq!(read.thing, column.thing);
    let model = find_at(&vault, orders, 15, 27).unwrap();
    assert_eq!(model.thing, Thing::Model(model_id("sat_order")));
    let called =
        find_at(&vault, "models/marts/customer_orders_lost.sql", 9, 4).unwrap();
    assert_eq!(called.thing, Thing::Macro("import_chunked".into()));
    let defined = find_at(&vault, "macros/import_chunked.sql", 2, 10).unwrap();
    assert_eq!(defined.thing, called.thing);
    let source = find_at(&vault, "models/sources.yml", 12, 19).unwrap();
    assert!(
        matches!(source.thing, Thing::Column(ref column) if column.node.0 == "source.rename_vault.raw.hub_customer")
    );
}

#[test]
fn a_name_that_cannot_be_renamed_says_why() {
    let vault = Vault::rename_vault();
    let orders = "models/marts/customer_orders.sql";
    assert_eq!(
        find_at(&vault, orders, 43, 10).unwrap_err(),
        "count is a function of SingleStore."
    );
    assert_eq!(
        find_at(&vault, orders, 1, 1).unwrap_err(),
        "There is no name here to rename."
    );
    assert_eq!(
        find_at(&vault, orders, 9, 9).unwrap_err(),
        "There is no name here to rename."
    );
    let chunk = find_at(&vault, orders, 3, 9).unwrap_err();
    assert_eq!(chunk, "chunk_where comes with dbt.");
    let ref_call = find_at(&vault, orders, 2, 27).unwrap();
    assert!(matches!(ref_call.thing, Thing::Model(_)));
}
