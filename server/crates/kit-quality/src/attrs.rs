//! Which attributes make code test code.

use syn::punctuated::Punctuated;
use syn::{Attribute, Meta, MetaList, Token};

/// `#[cfg(test)]`, and `#[cfg(all(test, ...))]`; not `any(test, ...)` and not `not(test)`.
pub fn is_cfg_test(attribute: &Attribute) -> bool {
    attribute.path().is_ident("cfg")
        && attribute
            .parse_args::<Meta>()
            .is_ok_and(|condition| requires_test(&condition))
}

/// `#[test]`, `#[tokio::test]`, `#[bench]`: a function that a test runner calls.
pub fn is_test_function(attribute: &Attribute) -> bool {
    let last = attribute.path().segments.last();
    last.is_some_and(|segment| segment.ident == "test" || segment.ident == "bench")
}

/// Whether the code under this condition exists only when testing.
fn requires_test(condition: &Meta) -> bool {
    match condition {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) => list_requires_test(list),
        Meta::NameValue(_) => false,
    }
}

fn list_requires_test(list: &MetaList) -> bool {
    let parse = Punctuated::<Meta, Token![,]>::parse_terminated;
    let Ok(parts) = list.parse_args_with(parse) else {
        return false;
    };
    if list.path.is_ident("all") {
        parts.iter().any(requires_test)
    } else if list.path.is_ident("any") {
        !parts.is_empty() && parts.iter().all(requires_test)
    } else {
        false
    }
}
