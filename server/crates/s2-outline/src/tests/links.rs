use super::*;

fn describe_candidates(template: &str) -> Vec<(String, LinkTarget)> {
    gather_link_candidates(template)
        .into_iter()
        .map(|candidate| (place(template, candidate.at), candidate.target))
        .collect()
}

#[test]
fn ref_source_and_doc_are_link_candidates() {
    let model = describe_candidates(&customer_orders());
    assert_eq!(
        model[0],
        (
            "2:27-2:39".to_string(),
            LinkTarget::Model {
                package: None,
                name: "hub_customer".to_string()
            }
        )
    );
    assert_eq!(model.len(), 5);

    let hub = describe_candidates(&read_fixture(
        "lint_vault/models/raw_vault/hub_customer.sql",
    ));
    assert_eq!(
        hub,
        [
            (
                "1:67-1:70".to_string(),
                LinkTarget::Source {
                    source: "raw".to_string()
                }
            ),
            (
                "1:74-1:86".to_string(),
                LinkTarget::SourceTable {
                    source: "raw".to_string(),
                    table: "hub_customer".to_string()
                }
            ),
        ]
    );

    let other = describe_candidates(
        "{{ doc('orders') }} {{ ref('pkg', 'm') }} {{ ref(name) }}",
    );
    assert_eq!(
        other,
        [
            (
                "1:9-1:15".to_string(),
                LinkTarget::Doc {
                    package: None,
                    name: "orders".to_string()
                }
            ),
            (
                "1:36-1:37".to_string(),
                LinkTarget::Model {
                    package: Some("pkg".to_string()),
                    name: "m".to_string()
                }
            ),
        ]
    );
}

#[test]
fn a_link_says_what_it_opens() {
    let blocks = golden_blocks("links");
    assert_eq!(
        describe_link("models/raw_vault/hub_customer.sql", None),
        blocks[0]
    );
    assert_eq!(describe_link("models/sources.yml", Some(4)), blocks[1]);
    assert_eq!(describe_link("models/sources.yml", Some(8)), blocks[2]);
}

#[test]
fn a_star_hint_counts_its_columns() {
    let blocks = golden_blocks("hints");
    let hint =
        describe_star(&["hub_customer_hkey", "customer_bk", "dv_load_ts"]).unwrap();
    assert_eq!(hint.label, blocks[0]);
    assert_eq!(hint.tooltip, blocks[1]);
    assert_eq!(describe_star(&["a"]).unwrap().label, "1 column");
    assert_eq!(describe_star(&[]), None);
}
