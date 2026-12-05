//! The argument of a macro call that names a table.

use crate::find_named_argument;

fn named<'a>(call: &'a str, name: &str) -> Option<&'a str> {
    find_named_argument(call, name).map(|found| &call[found.start..found.end])
}

#[test]
fn argument_that_names_the_table_is_found() {
    let call = "{{ import_chunked('sat_order', \"hub_order_hkey\") }}";
    let found = find_named_argument(call, "sat_order").unwrap();
    assert_eq!((found.start, found.end), (19, 28));
    assert_eq!(named(call, "hub_order_hkey"), Some("hub_order_hkey"));
    assert_eq!(
        named("{{ ref('Hub_Customer') }}", "hub_customer"),
        Some("Hub_Customer")
    );
}

#[test]
fn two_arguments_with_the_name_fall_back_to_the_call() {
    let call = "{{ imports([('sat_order', 'k'), ('sat_order', 'j')]) }}";
    assert_eq!(named(call, "sat_order"), None);
}

#[test]
fn a_longer_name_that_contains_it_does_not_count() {
    assert_eq!(named("{{ ref('sat_order_lines') }}", "sat_order"), None);
    assert_eq!(named("{{ ref('raw.sat_order') }}", "sat_order"), None);
    assert_eq!(named("{{ ref(sat_order) }}", "sat_order"), None);
}
