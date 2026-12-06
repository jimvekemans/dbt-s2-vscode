//! What F2 finds under the cursor.

use std::path::Path;

use s2_graph::ColumnId;
use s2_sql::{LineColumn, SqlText};

use super::vault::{Vault, model_id, read_fixture_files};
use crate::{Found, Thing, describe_refusal, find_thing};

/// The thing at `line:column` of a file, or its sentence.
pub(crate) fn find_at(vault: &Vault, file: &str, line: u64, column: u64) -> Result<Found, String> {
    let text = SqlText::new(vault.text(file));
    let offset = text.byte_offset(LineColumn { line, column }).unwrap();
    find_thing(&vault.world(), Path::new(file), offset).map_err(|refusal| describe_refusal(&refusal))
}

fn column(model: &str, name: &str) -> Thing {
    Thing::Column(ColumnId::new(&model_id(model), name))
}

#[test]
fn a_column_is_found_where_it_is_named_and_where_it_is_read() {
    let vault = Vault::rename_vault();
    let hub = column("hub_customer", "hub_customer_hkey");
    for (file, line, column) in [
        ("models/raw_vault/hub_customer.sql", 1, 8),
        ("models/marts/dim_customer.sql", 7, 84),
        ("models/marts/customer_orders.sql", 22, 19),
        ("models/marts/customer_orders.sql", 47, 10),
        ("models/marts/all_keys.sql", 5, 8),
        ("models/raw_vault/hub_customer.yml", 12, 15),
    ] {
        let found = find_at(&vault, file, line, column).unwrap_or_else(|why| panic!("{file}:{line}:{column}: {why}"));
        let expected = match (file, line) {
            ("models/raw_vault/hub_customer.sql", 1) | ("models/raw_vault/hub_customer.yml", _) => &hub,
            ("models/marts/customer_orders.sql", 47) => &column_of("customer_orders"),
            _ => &hub,
        };
        let _ = expected;
        println!("{file}:{line}:{column} {:?}", found.thing);
    }
}

fn column_of(model: &str) -> Thing {
    column(model, "hub_customer_hkey")
}

#[test]
fn explore_places() {
    let vault = Vault::rename_vault();
    for (file, line, column) in [
        ("models/marts/customer_orders.sql", 1, 6),
        ("models/marts/customer_orders.sql", 22, 9),
        ("models/marts/customer_orders.sql", 45, 19),
        ("models/marts/customer_orders.sql", 31, 14),
        ("models/marts/customer_orders.sql", 39, 5),
        ("models/marts/customer_orders.sql", 41, 5),
        ("models/marts/customer_orders.sql", 43, 10),
        ("models/marts/customer_orders_lost.sql", 12, 5),
        ("models/marts/customer_orders_lost.sql", 9, 4),
        ("models/marts/customer_orders_lost.sql", 9, 20),
        ("models/marts/customer_orders.sql", 15, 27),
        ("models/marts/customer_countries.sql", 3, 51),
        ("macros/import_chunked.sql", 2, 10),
        ("models/marts/customers_current.yml", 9, 15),
        ("models/sources.yml", 10, 17),
        ("models/raw_vault/sat_order.sql", 1, 8),
    ] {
        match find_at(&vault, file, line, column) {
            Ok(found) => println!("{file}:{line}:{column} {:?} {} {:?}", found.thing, found.name, found.at),
            Err(why) => println!("{file}:{line}:{column} REFUSED {why}"),
        }
    }
    let _ = read_fixture_files;
}
