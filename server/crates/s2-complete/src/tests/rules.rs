//! The rules of the golden that hold for every list, one by one.

use s2_catalog::{Column, Completeness, RelationKey, RelationSchema};

use super::fixture::*;
use crate::*;

fn customer_orders_with(fixture: &Fixture, after_line: usize, new: &[&str]) -> String {
    let mut lines: Vec<String> = fixture.templates["customer_orders"]
        .lines()
        .map(str::to_string)
        .collect();
    for (offset, text) in new.iter().enumerate() {
        lines.insert(after_line + offset, text.to_string());
    }
    lines.join("\n")
}

fn list_at(fixture: &Fixture, text: &str, file: FileKind) -> CompletionList {
    let world = fixture.world(file);
    let cursor = locate_in_template(fixture, text, &world);
    gather_candidates(&cursor, &world)
}

fn labels(list: &CompletionList) -> Vec<&str> {
    list.items.iter().map(|item| item.label.as_str()).collect()
}

fn from_position(fixture: &Fixture) -> String {
    customer_orders_with(fixture, 19, &["recent as (", "    select * from ▮", "),"])
}

#[test]
fn the_model_being_edited_is_not_offered_to_itself() {
    let fixture = prepare_fixture();
    let edited = fixture.model_file("customer_orders");
    let list = list_at(&fixture, &from_position(&fixture), edited.clone());
    assert!(!labels(&list).contains(&"customer_orders"));
    let references = list_at(&fixture, "select * from {{ ref('▮') }}", edited);
    assert!(!labels(&references).contains(&"customer_orders"));
    let scratch = list_at(&fixture, &from_position(&fixture), FileKind::Scratch);
    assert!(labels(&scratch).contains(&"customer_orders"));
}

#[test]
fn ambiguous_columns_are_offered_qualified() {
    let fixture = prepare_fixture();
    let text = customer_orders_with(&fixture, 27, &["        ▮"]);
    let list = list_at(&fixture, &text, fixture.model_file("customer_orders"));
    let found = labels(&list);
    assert!(found.contains(&"customers.hub_customer_hkey"));
    assert!(found.contains(&"links.hub_customer_hkey"));
    assert!(!found.contains(&"hub_customer_hkey"));
    assert!(found.contains(&"customer_bk"));
}

#[test]
fn a_column_that_needs_backticks_is_written_with_them() {
    let mut fixture = prepare_fixture();
    let columns = ["order", "my col", "plain_name", "1st"]
        .iter()
        .map(|name| Column::named(name))
        .collect();
    fixture.catalog.update_or_create_relation(
        RelationKey::new("analytics", "odd"),
        RelationSchema::inferred(columns, Completeness::Closed),
    );
    let list = list_at(&fixture, "select ▮ from odd", FileKind::Scratch);
    let found = labels(&list);
    for written in ["`order`", "`my col`", "plain_name", "`1st`"] {
        assert!(found.contains(&written), "{written} in {found:?}");
    }
    let order = list
        .items
        .iter()
        .find(|item| item.label == "`order`")
        .unwrap();
    assert_eq!(order.filter, "order");
}

#[test]
fn nothing_is_offered_inside_a_string() {
    let fixture = prepare_fixture();
    for text in [
        "select 'ab▮c' from {{ ref('sat_order') }}",
        "select a -- a no▮te\nfrom t",
        "select a from t where a > 12▮",
    ] {
        let list = list_at(&fixture, text, FileKind::Scratch);
        assert!(list.items.is_empty(), "{text}: {:?}", labels(&list));
        assert_eq!(
            list.empty_because.as_deref(),
            Some("Nothing is offered inside a string, a comment or a number."),
            "{text}"
        );
    }
    let inside_ref = list_at(
        &fixture,
        "select * from {{ ref('sat_▮') }}",
        FileKind::Scratch,
    );
    assert!(!inside_ref.items.is_empty());
}

#[test]
fn order_is_nearest_then_most_used_then_name() {
    let fixture = prepare_fixture();
    let list = list_at(
        &fixture,
        &from_position(&fixture),
        fixture.model_file("customer_orders"),
    );
    let found = labels(&list);
    let at = |label: &str| found.iter().position(|known| *known == label).unwrap();
    assert!(at("countries") < at("customers"), "nearest CTE first");
    assert!(at("customers") < at("sat_order"), "CTEs before models");
    assert!(
        at("sat_order") < at("hub_customer"),
        "read by 7 before read by 6"
    );
    assert!(
        at("ref_country") < at("all_keys"),
        "read by 1 before read by none"
    );
    assert!(at("all_keys") < at("dim_order"), "then by name");
    assert!(
        at("stg_orders_stream") < at("raw.countries"),
        "models before sources"
    );
    let ranks: Vec<usize> = list.items.iter().map(|item| item.rank).collect();
    assert_eq!(ranks, (0..list.items.len()).collect::<Vec<_>>());
}

#[test]
fn join_condition_comes_from_the_projects_own_joins() {
    let fixture = prepare_fixture();
    let text = customer_orders_with(
        &fixture,
        19,
        &[
            "pairs as (",
            "    select 1",
            "    from customers",
            "    join details on ▮",
            "),",
        ],
    );
    let list = list_at(&fixture, &text, fixture.model_file("customer_orders"));
    assert_eq!(
        render_item(&list.items[0]),
        "details.hub_customer_hkey = customers.hub_customer_hkey | join used in 1 other model"
    );
}

#[test]
fn without_a_known_join_the_same_key_column_is_offered() {
    let fixture = prepare_fixture();
    // Only customer_orders, the file being edited, joins these two.
    let text = customer_orders_with(
        &fixture,
        19,
        &[
            "pairs as (",
            "    select 1",
            "    from details",
            "    join countries on ▮",
            "),",
        ],
    );
    let list = list_at(&fixture, &text, fixture.model_file("customer_orders"));
    assert_eq!(
        render_item(&list.items[0]),
        "countries.country_code = details.country_code | same key column in both"
    );
    assert_eq!(list.items[1].grey, "char(2) · countries");
}

#[test]
fn a_scratch_file_gets_table_names_not_refs() {
    let fixture = prepare_fixture();
    let list = list_at(&fixture, "select * from ▮", FileKind::Scratch);
    let inserted: Vec<&str> =
        list.items.iter().map(|item| item.insert.as_str()).collect();
    assert!(inserted.contains(&"analytics.sat_order"));
    assert!(inserted.contains(&"raw_vault.countries"));
    assert!(!inserted.iter().any(|insert| insert.contains("{{")));

    let jinja = list_at(&fixture, "select * from {{ ▮ }}", FileKind::Scratch);
    assert_eq!(labels(&jinja), vec!["ref", "source"]);
}

#[test]
fn an_empty_list_says_why() {
    let fixture = prepare_fixture();
    let cases = [
        (
            "select nothing.▮ from {{ ref('sat_order') }}",
            "Nothing named nothing can be read here.",
        ),
        (
            "select amount as ▮ from {{ ref('sat_order') }}",
            "A new name is written here.",
        ),
        (
            "select * from {{ ref('sat_order') }} limit ▮",
            "A number is written here.",
        ),
        (
            "select * from {{ source('nowhere', '▮') }}",
            "There is no source nowhere.",
        ),
        ("select {{ config(▮) }}", "Only a model has settings."),
    ];
    for (text, reason) in cases {
        let list = list_at(&fixture, text, FileKind::Scratch);
        assert!(list.items.is_empty(), "{text}: {:?}", labels(&list));
        assert_eq!(list.empty_because.as_deref(), Some(reason), "{text}");
    }
    let stream = list_at(
        &fixture,
        "select stream.▮ from {{ source('raw', 'orders_stream') }} as stream",
        FileKind::Scratch,
    );
    assert_eq!(
        stream.empty_because.as_deref(),
        Some("The columns of stream are not known yet.")
    );
}

#[test]
fn signature_help_marks_the_argument_under_the_cursor() {
    let fixture = prepare_fixture();
    let world = fixture.world(FileKind::Scratch);
    let active = |text: &str| {
        let cursor = locate_in_template(&fixture, text, &world);
        let help = prepare_signature_help(&cursor, &world).expect("a signature");
        let span = help.parameters[help.active];
        help.label[span.start..span.end].to_string()
    };
    assert_eq!(active("select date_format(▮"), "date");
    assert_eq!(active("select date_format(max(a), ▮"), "format");
    assert_eq!(active("select coalesce(a, b, c, d, ▮"), "…");
    let outside = locate_in_template(&fixture, "select date_format(a, b) ▮", &world);
    assert_eq!(prepare_signature_help(&outside, &world), None);
}

#[test]
fn macros_dbt_calls_itself_are_not_offered() {
    let fixture = prepare_fixture();
    let list = list_at(&fixture, "{{ ▮ }}", fixture.model_file("customer_orders"));
    let found = labels(&list);
    for hidden in [
        "default__get_chunk_predicate(column, chunks, chunk)",
        "singlestore__get_columns_in_relation(relation)",
        "materialization_table_singlestore()",
        "test_unique(model, column_name)",
        "is_incremental()",
    ] {
        let offered = found.iter().filter(|label| **label == hidden).count();
        let expected = usize::from(hidden == "is_incremental()");
        assert_eq!(offered, expected, "{hidden} in {found:?}");
    }
}

#[test]
fn every_prefix_of_every_fixture_completes_without_a_panic() {
    let fixture = prepare_fixture();
    let world = fixture.world(fixture.model_file("customer_orders"));
    let mut answered = 0;
    for template in fixture.templates.values() {
        let scratch = fixture.render(template);
        for offset in (0..=template.len()).filter(|&at| template.is_char_boundary(at)) {
            let cursor = match locate_jinja_cursor(template, offset) {
                Some(cursor) => Cursor::Jinja(cursor),
                None => {
                    let at = scratch
                        .map
                        .locate_in_sql(s2_sql::TextSpan::new(offset, offset))
                        .start;
                    Cursor::Sql(Box::new(locate_sql_cursor(&scratch.sql, at, &world)))
                }
            };
            let list = gather_candidates(&cursor, &world);
            assert!(list.empty_because.is_some() || !list.items.is_empty());
            if let Some(first) = list.items.first() {
                let _ = describe_candidate(first, &world);
            }
            let _ = prepare_signature_help(&cursor, &world);
            answered += 1;
        }
    }
    for name in [
        "marts/_marts.yml",
        "raw_vault/_raw_vault.yml",
        "sources.yml",
    ] {
        let yaml =
            std::fs::read_to_string(fixtures().join("lint_vault/models").join(name))
                .unwrap();
        for offset in (0..=yaml.len()).filter(|&at| yaml.is_char_boundary(at)) {
            let list = gather_yaml_candidates(&yaml, offset, &world);
            assert!(list.empty_because.is_some() || !list.items.is_empty());
        }
    }
    assert!(answered > 3000, "{answered}");
}
