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
fn order_is_unread_ctes_then_most_used_then_name() {
    let fixture = prepare_fixture();
    let list = list_at(
        &fixture,
        &from_position(&fixture),
        fixture.model_file("customer_orders"),
    );
    let found = labels(&list);
    let at = |label: &str| found.iter().position(|known| *known == label).unwrap();
    assert!(
        at("customers") < at("countries"),
        "not read yet: as defined"
    );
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

fn model_list(fixture: &Fixture, text: &str) -> Vec<String> {
    render_list(&list_at(
        fixture,
        text,
        fixture.model_file("customer_orders"),
    ))
}

#[test]
fn after_an_open_tag_the_closing_tag_comes_first() {
    let fixture = prepare_fixture();
    let list = model_list(
        &fixture,
        "{% for x in [1] %}\n{% if x %}\n  {% ▮ %}\n{% endif %}\n{% endfor %}",
    );
    assert_eq!(list[0], "endif | closes the if on line 2");
    assert_eq!(list[1], "elif | another condition | elif $1");
    let none_open = model_list(&fixture, "{% if a %}{% endif %}\n{% ▮ %}");
    assert_eq!(none_open[0], "if | condition | if $1");
}

#[test]
fn a_for_offers_else_but_no_elif() {
    let fixture = prepare_fixture();
    let list = model_list(&fixture, "{% for x in [1] %}\n{% ▮ %}");
    assert_eq!(list[0], "endfor | closes the for on line 1");
    assert_eq!(list[1], "else | when the loop runs no time");
    assert!(
        !list.iter().any(|line| line.starts_with("elif")),
        "{list:#?}"
    );
}

#[test]
fn an_unclosed_tag_gets_its_end_inserted() {
    let fixture = prepare_fixture();
    let list = model_list(&fixture, "{% if a %}\n    {% ▮\nselect 1");
    assert_eq!(list[0], "endif | closes the if on line 1 | endif %}");
    assert_eq!(list[1], "elif | another condition | elif $1 %}");
}

#[test]
fn inside_a_tag_the_jinja_list_is_offered() {
    let fixture = prepare_fixture();
    for text in [
        "{% if ▮ %}",
        "{% if a %}{% elif ▮ %}",
        "{% set x = ▮ %}",
        "{% do ▮ %}",
        "{% for x in ▮ %}",
        "{% if a and ▮ %}",
    ] {
        let list = model_list(&fixture, text);
        assert_eq!(
            list.first().map(String::as_str),
            Some("ref | model | ref('$1')"),
            "{text}"
        );
    }
    let list = list_at(
        &fixture,
        "{% set ▮ %}",
        fixture.model_file("customer_orders"),
    );
    assert!(list.items.is_empty(), "a new name");
}

#[test]
fn ref_quotes_work_in_a_statement_tag() {
    let fixture = prepare_fixture();
    let list = model_list(&fixture, "{% set rows = ref('sat▮') %}");
    assert_eq!(list.first().map(String::as_str), Some("sat_order | table"));
    let sources = model_list(&fixture, "{% if source('raw', '▮') %}");
    assert_eq!(
        sources.first().map(String::as_str),
        Some("countries | 2 columns")
    );
}

#[test]
fn a_column_setting_offers_columns_with_quotes() {
    let fixture = prepare_fixture();
    let brackets = model_list(&fixture, "{{ config(sort_key=['order_ts', ▮]) }}");
    assert_eq!(
        brackets[0],
        "hub_customer_hkey | char(32) | 'hub_customer_hkey'"
    );
    let quoted = model_list(&fixture, "{{ config(shard_key=['▮']) }}");
    assert_eq!(quoted[0], "hub_customer_hkey | char(32)");
    let one = model_list(&fixture, "{{ config(chunk_output_by='▮') }}");
    assert_eq!(one[0], "hub_customer_hkey | char(32)");
    let not_columns = list_at(
        &fixture,
        "{{ config(incremental_predicates=[▮]) }}",
        fixture.model_file("customer_orders"),
    );
    assert!(not_columns.items.is_empty());
}

#[test]
fn a_model_named_like_the_cte_comes_first() {
    let fixture = prepare_fixture();
    let in_cte = |name: &str| {
        let text = customer_orders_with(
            &fixture,
            19,
            &[&format!("{name} as ("), "    select * from ▮", "),"],
        );
        let list = list_at(&fixture, &text, fixture.model_file("customer_orders"));
        list.items
            .iter()
            .take(3)
            .map(|item| item.label.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(in_cte("sat_order")[..2], ["sat_order", "raw.sat_order"]);
    // Whole words in a row, either way round; models before sources.
    assert_eq!(
        in_cte("customer")[..3],
        ["hub_customer", "link_customer_order", "sat_customer"]
    );
    assert_eq!(in_cte("dim_customer_extra")[0], "dim_customer");
    // A part of a word is not a word.
    assert_eq!(in_cte("cust")[0], "customers");
}

/// Each kind of item says which thing it is, the same way everywhere.
fn assert_subject_fits(item: &Candidate) {
    let fits = match item.kind {
        CandidateKind::Cte => matches!(item.subject, Subject::Cte { .. }),
        CandidateKind::Model => matches!(item.subject, Subject::Model { .. }),
        CandidateKind::Source => {
            matches!(
                item.subject,
                Subject::Source { .. } | Subject::SourceName { .. }
            )
        }
        CandidateKind::Table => matches!(item.subject, Subject::Input { .. }),
        CandidateKind::Input => matches!(
            item.subject,
            Subject::Cte { .. }
                | Subject::Model { .. }
                | Subject::Source { .. }
                | Subject::Input { .. }
        ),
        CandidateKind::Column => matches!(
            item.subject,
            Subject::Column { .. }
                | Subject::ModelColumn { .. }
                | Subject::SelectAlias { .. }
        ),
        CandidateKind::Suggestion => matches!(item.subject, Subject::Written(_)),
        CandidateKind::Function => matches!(item.subject, Subject::Function { .. }),
        CandidateKind::Macro => {
            matches!(
                item.subject,
                Subject::Macro { .. } | Subject::DbtName { .. }
            )
        }
        CandidateKind::Keyword => matches!(item.subject, Subject::Keyword { .. }),
        CandidateKind::Setting => matches!(item.subject, Subject::Setting { .. }),
        CandidateKind::Value => matches!(item.subject, Subject::SettingValue { .. }),
        CandidateKind::Variable => matches!(item.subject, Subject::Variable { .. }),
        CandidateKind::Declared => matches!(item.subject, Subject::Declared { .. }),
        CandidateKind::JinjaTag => matches!(item.subject, Subject::JinjaTag { .. }),
    };
    assert!(
        fits,
        "{:?} item {} has {:?}",
        item.kind, item.label, item.subject
    );
}

#[test]
fn every_kind_of_item_names_its_subject() {
    let mut fixture = prepare_fixture();
    fixture.variables.push(ProjectVariable {
        name: "start_date".into(),
        value: "'2020-01-01'".into(),
    });
    let mut kinds = std::collections::BTreeSet::new();
    let texts = [
        customer_orders_with(&fixture, 27, &["        ▮"]),
        customer_orders_with(&fixture, 19, &["p as (", "select 1 from customers", "join links on ▮", "),"]),
        customer_orders_with(&fixture, 19, &["p as (", "select * from ▮", "),"]),
        "select hub_order_hkey, sum(amount) as total from {{ ref('sat_order') }} group by ▮".into(),
        "select hub_order_hkey, sum(amount) as total from {{ ref('sat_order') }} order by ▮".into(),
        "select ▮ from {{ ref('sat_order') }}".into(),
        "select * from {{ source('▮') }}".into(),
        "{{ ▮ }}".into(),
        "{% if a %}{% ▮ %}".into(),
        "{{ config(▮) }}".into(),
        "{{ config(materialized='▮') }}".into(),
        "{{ config(shard_key=[▮]) }}".into(),
        "{{ var('▮') }}".into(),
    ];
    for text in &texts {
        let list = list_at(&fixture, text, fixture.model_file("customer_orders"));
        for item in &list.items {
            assert_subject_fits(item);
            kinds.insert(format!("{:?}", item.kind));
        }
    }
    let scratch = list_at(
        &fixture,
        "select ▮ from odd_table, (select 1 as a) as d",
        FileKind::Scratch,
    );
    for item in &scratch.items {
        assert_subject_fits(item);
    }
    assert!(kinds.len() >= 12, "{kinds:?}");
}

#[test]
fn a_half_typed_statement_still_offers_its_columns() {
    let fixture = prepare_fixture();
    let from = "select hub_order_hkey from {{ ref('sat_order') }} as s";
    let cases = [
        format!("{from} where amount between 1 and ▮"),
        format!("{from} where hub_order_hkey in ('a', ▮"),
        format!(
            "{from} where exists (select 1 from {{{{ ref('hub_customer') }}}} as h where h.dv_load_ts = ▮"
        ),
        format!(
            "{from} join {{{{ ref('dim_order') }}}} as d on d.hub_order_hkey = coalesce(▮"
        ),
        format!("{from} where case when ▮"),
        format!("{from} group by hub_order_hkey having count(▮"),
        format!("{from} order by case when ▮"),
        format!("with x as ({from} where ▮"),
        format!("{from} where amount > 1 and order_ts like ▮"),
        format!("{from} where not ▮"),
        format!("{from} where amount > (select max(▮"),
        format!("{from} where hub_order_hkey in (select ▮"),
        format!("{from} where amount = 'x' and ▮"),
        format!("{from} where date(▮"),
        format!("{from} where amount :> decimal(10, 2) > ▮"),
        format!("{from} where amount in in (▮"),
        format!("{from} where s.▮"),
    ];
    let mut missed = Vec::new();
    for text in &cases {
        let list = list_at(&fixture, text, FileKind::Scratch);
        let offered = list.items.iter().any(|item| {
            matches!(&item.subject, Subject::Column { column, .. } if column.name == "amount" || column.name == "dv_load_ts")
        });
        if !offered {
            missed.push(format!(
                "{text}: {:?} {:?}",
                labels(&list),
                list.empty_because
            ));
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
    // Before its FROM is written nothing names `s`: the replay counts this "no FROM yet".
    let before_from = list_at(
        &fixture,
        "select max(s.amount) over (partition by s.▮",
        FileKind::Scratch,
    );
    assert_eq!(
        before_from.empty_because.as_deref(),
        Some("Nothing named s can be read here.")
    );
}

#[test]
fn ctes_already_read_come_after_the_others_nearest_first() {
    let fixture = prepare_fixture();
    let text = customer_orders_with(
        &fixture,
        19,
        &[
            "p as (",
            "    select 1 from customers join links on 1 = 1",
            "    join ▮",
            "),",
        ],
    );
    let list = list_at(&fixture, &text, fixture.model_file("customer_orders"));
    let ctes: Vec<&str> = list
        .items
        .iter()
        .filter(|item| item.kind == CandidateKind::Cte)
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(
        ctes,
        ["details", "orders", "countries", "links", "customers"]
    );
}

fn with_seed_and_snapshot() -> Fixture {
    let mut fixture = prepare_fixture();
    for (name, kind) in [
        ("country_codes", ModelKind::Seed),
        ("customers_snapshot", ModelKind::Snapshot),
    ] {
        let relation = RelationKey::new("analytics", name);
        fixture.catalog.update_or_create_relation(
            relation.clone(),
            RelationSchema::declared(vec![Column::named("code")]),
        );
        fixture.models.push(ModelInfo {
            name: name.into(),
            kind,
            relation,
            materialized: "table".into(),
            key_columns: Vec::new(),
            file: format!("seeds/{name}.csv"),
            columns: Vec::new(),
        });
    }
    fixture
}

fn assert_read_through_ref(name: &str, grey: &str) {
    let fixture = with_seed_and_snapshot();
    let edited = fixture.model_file("customer_orders");
    let from =
        render_list(&list_at(&fixture, &from_position(&fixture), edited.clone()));
    let line = format!("{name} | {grey} | {{{{ ref('{name}') }}}}");
    assert!(from.contains(&line), "{from:#?}");
    let joined = render_list(&list_at(
        &fixture,
        "select 1 from {{ ref('sat_order') }} as s join ▮",
        edited.clone(),
    ));
    assert!(joined.contains(&line), "{joined:#?}");
    let references = render_list(&list_at(
        &fixture,
        "select * from {{ ref('▮') }}",
        edited.clone(),
    ));
    assert!(
        references.contains(&format!("{name} | {grey}")),
        "{references:#?}"
    );
    let named = customer_orders_with(
        &fixture,
        19,
        &[&format!("{name} as ("), "    select * from ▮", "),"],
    );
    let first = render_list(&list_at(&fixture, &named, edited));
    assert_eq!(first[0], line, "named like the CTE");
    let input = render_list(&list_at(
        &fixture,
        &format!("select ▮ from {{{{ ref('{name}') }}}}"),
        FileKind::Scratch,
    ));
    assert!(
        input.contains(&format!("{name} | {grey} · 1 column")),
        "{input:#?}"
    );
}

#[test]
fn a_seed_is_offered_through_ref() {
    assert_read_through_ref("country_codes", "seed");
}

#[test]
fn a_snapshot_is_offered_through_ref() {
    assert_read_through_ref("customers_snapshot", "snapshot");
}

fn shop_list(model: &str, text: &str) -> Vec<String> {
    let shop = super::live_shop::prepare_live_shop();
    render_list(&list_at(&shop, text, shop.model_file(model)))
}

#[test]
fn a_source_that_lists_nothing_offers_what_models_read() {
    let list = shop_list(
        "daily_revenue",
        "select ▮ from {{ source('shop', 'raw_payments') }}",
    );
    assert_eq!(
        list[0], "* | every column, also future ones",
        "nobody reads raw_payments by name"
    );
    let list = shop_list(
        "daily_revenue",
        "select p.▮ from {{ ref('stg_payments') }} as p",
    );
    assert_eq!(
        list,
        [
            "paid_amount | p · read by 2 models",
            "order_id | p · read by 1 model",
            "paid_at | p · read by 1 model",
            "payment_id | p · read by 1 model",
        ]
    );
}

#[test]
fn declared_columns_come_before_the_ones_only_read() {
    let list = shop_list(
        "daily_revenue",
        "select ▮ from {{ source('shop', 'raw_orders') }}",
    );
    assert_eq!(
        list[..5],
        [
            "order_id | raw_orders",
            "customer_id | raw_orders",
            "amount | raw_orders",
            "ordered_at | raw_orders · read by 1 model",
            "status | raw_orders · read by 1 model",
        ]
    );
}

#[test]
fn an_input_not_fully_known_has_no_all_columns_item() {
    let list = shop_list("daily_revenue", "select ▮ from {{ ref('stg_payments') }}");
    assert!(
        !list.iter().any(|line| line.contains("| all ")),
        "{list:#?}"
    );
    assert!(list.contains(&"* | every column, also future ones".to_string()));
    assert!(list.contains(&"stg_payments | model · columns not all known".to_string()));
    let cte = shop_list(
        "daily_revenue",
        "with p as (select * from {{ ref('stg_payments') }}) select * from ▮",
    );
    assert_eq!(cte[0], "p | CTE · columns not all known");
}

#[test]
fn a_column_only_read_shows_how_many_models_read_it() {
    // Through a CTE that only imports: the reads of what it imports.
    let list = shop_list(
        "daily_revenue",
        "with p as (select * from {{ ref('stg_payments') }}) select ▮ from p",
    );
    assert_eq!(list[0], "paid_amount | p · read by 2 models");
    assert_eq!(list[1], "order_id | p · read by 1 model");
    // A column nobody declared is never called unknown.
    let shop = super::live_shop::prepare_live_shop();
    let world = shop.world(shop.model_file("daily_revenue"));
    let cursor = locate_in_template(
        &shop,
        "with p as (select * from {{ ref('stg_payments') }}) select p.▮ from p",
        &world,
    );
    assert!(!gather_candidates(&cursor, &world).items.is_empty());
}

#[test]
fn a_word_inside_a_call_offers_columns_not_tables() {
    let fixture = prepare_fixture();
    let from = "from {{ ref('sat_order') }} as s join {{ ref('dim_order') }} as d on d.hub_order_hkey = s.hub_order_hkey";
    let cases = [
        format!(
            "select md5(concat(trim(both ' ' from replace(coalesce(trim((▮) :> text), ''), 'x', 'y')), '|')) as k {from}"
        ),
        format!("select trim(both ' ' from ▮) {from}"),
        format!("select substring(s.amount from ▮ for 2) {from}"),
        format!("select substring(s.amount from 1 for ▮) {from}"),
        format!("select substring(s.amount from locate('-', ▮) + 1) {from}"),
        format!("select position('-' in ▮) {from}"),
        format!("select group_concat(s.amount order by ▮) {from}"),
        format!("select group_concat(s.amount separator ▮) {from}"),
        format!("select rank() over (partition by ▮ order by s.amount) {from}"),
        format!("select rank() over (partition by s.amount order by ▮) {from}"),
        format!("select 1 {from} where extract(year from ▮) = 2020"),
        "select 1 from {{ ref('sat_order') }} as s join {{ ref('dim_order') }} as d on extract(year from ▮) = 2020"
            .to_string(),
    ];
    for text in &cases {
        let list = list_at(&fixture, text, FileKind::Scratch);
        let kinds: Vec<CandidateKind> =
            list.items.iter().map(|item| item.kind).collect();
        assert!(
            !kinds.iter().any(|kind| matches!(
                kind,
                CandidateKind::Model | CandidateKind::Source
            )),
            "{text}: tables offered"
        );
        assert!(
            list.items.iter().any(|item| matches!(&item.subject,
                Subject::Column { column, .. } if column.name == "order_ts")),
            "{text}: {:?} {:?}",
            labels(&list),
            list.empty_because
        );
    }
}

const GROUP_CTES: &str =
    "with orders as (select 1 as id, 2 as customer_id, 3 as store_id),
customers as (select 1 as id, 'n' as name, 'be' as country, 'x' as segment),
countries as (select 'be' as code),
segments as (select 'x' as code),
stores as (select 1 as id)
";

/// The statement with the first `word` after `after` replaced by the cursor, in
/// place and cut at the cursor.
fn group_texts(statement: &str, after: &str, word: &str) -> [String; 2] {
    let text = format!("{GROUP_CTES}{statement}");
    let at = text.find(after).expect("the anchor") + after.len();
    let found = text[at..].find(word).expect("the word") + at;
    [
        format!("{}▮{}", &text[..found], &text[found + word.len()..]),
        format!("{}▮", &text[..found]),
    ]
}

#[test]
fn a_join_group_in_brackets_offers_tables_and_columns() {
    let fixture = prepare_fixture();
    let one = "select o.id, c.name\nfrom (orders as o inner join customers as c on o.customer_id = c.id)";
    let nested = "select o.id\nfrom (((orders as o left outer join customers as c on o.customer_id = c.id)\n    left join countries as k on c.country = k.code)\n    left join segments as s on c.segment = s.code)";
    let joined = "select o.id\nfrom stores as st\njoin (orders as o left outer join customers as c on o.customer_id = c.id) on st.id = o.store_id";
    let tables = [
        (one, "from (", "orders"),
        (one, "inner join ", "customers"),
        (nested, "from (((", "orders"),
        (nested, "outer join ", "customers"),
        (nested, "left join ", "countries"),
        (
            nested,
            "left join countries as k on c.country = k.code)\n    left join ",
            "segments",
        ),
        (joined, "join (", "orders"),
        (joined, "outer join ", "customers"),
    ];
    for (statement, after, word) in tables {
        for text in group_texts(statement, after, word) {
            let list = list_at(&fixture, &text, FileKind::Scratch);
            let found = labels(&list);
            assert!(
                found.contains(&"orders") && found.contains(&"sat_order"),
                "{text}: {found:?}"
            );
        }
    }
    let columns = [
        (one, " on ", "o.customer_id", "customer_id"),
        (nested, "c.country = ", "k.code", "code"),
        (nested, "c.segment = s.", "code", "code"),
        (joined, "c on ", "o.customer_id", "customer_id"),
        (joined, ") on ", "st.id", "store_id"),
    ];
    for (statement, after, word, wanted) in columns {
        for text in group_texts(statement, after, word) {
            let list = list_at(&fixture, &text, FileKind::Scratch);
            let offered = list.items.iter().any(|item| {
                matches!(&item.subject, Subject::Column { column, .. } if column.name == wanted)
            });
            let tables = list
                .items
                .iter()
                .any(|item| item.kind == CandidateKind::Model);
            assert!(
                offered && !tables,
                "{text}: {:?} {:?}",
                labels(&list),
                list.empty_because
            );
        }
    }
    // Nothing after the parenthesis yet: a subquery may start too.
    for text in ["from (▮", "from ((▮", "from stores join (▮"] {
        let list = list_at(
            &fixture,
            &format!("{GROUP_CTES}select 1 {text}"),
            FileKind::Scratch,
        );
        let found = labels(&list);
        for word in ["orders", "sat_order", "select", "with"] {
            assert!(found.contains(&word), "{text}: {found:?}");
        }
    }
    let followed = list_at(
        &fixture,
        &format!("{GROUP_CTES}select 1 from (▮)"),
        FileKind::Scratch,
    );
    assert!(
        !labels(&followed).contains(&"select"),
        "{:?}",
        labels(&followed)
    );
}

#[test]
fn a_use_made_from_kept_calls_is_the_use_made_from_the_query() {
    let fixture = prepare_fixture();
    let template = &fixture.templates["customer_orders"];
    let sql = fixture.render(template).sql;
    let parsed = s2_sql::parse_statements(&sql);
    let query = s2_sql::find_model_query(&parsed).unwrap();
    let context = s2_lineage::LineageContext {
        schemas: &fixture.catalog,
        default_database: s2_catalog::DatabaseName(MODEL_DATABASE_NAME.into()),
        model: Some(RelationKey::new(MODEL_DATABASE_NAME, "customer_orders")),
        injected_models: &[],
    };
    let lineage = s2_lineage::trace_query(query, &parsed.text, &context);
    let whole = prepare_model_use("customer_orders", template, query, &lineage);
    let kept = prepare_model_use_from(
        "customer_orders",
        &lineage,
        gather_function_calls(query),
        gather_macro_calls(template),
    );
    assert_eq!(whole, kept);
    assert!(
        whole.macros.contains(&"chunk_where".to_string()),
        "{whole:?}"
    );
    assert!(
        whole.functions.contains(&"row_number".to_string()),
        "{whole:?}"
    );
}

#[test]
fn a_wide_character_before_the_word_typed_is_not_a_panic() {
    let fixture = prepare_fixture();
    let world = fixture.world(FileKind::Scratch);
    for text in [
        "select x × y▮",
        "select x ×▮",
        "select €x▮",
        "select a, —b▮",
        "select naïve, coût▮",
        "select date_format(a, ×▮",
        "select coalesce(a, « ▮",
    ] {
        let cursor = locate_in_template(&fixture, text, &world);
        gather_candidates(&cursor, &world);
        prepare_signature_help(&cursor, &world);
    }
    let list = list_at(&fixture, "select x × ▮", FileKind::Scratch);
    assert!(!labels(&list).is_empty(), "{:?}", list.empty_because);
    let cursor = locate_in_template(&fixture, "select date_format(a, ×▮", &world);
    let help = prepare_signature_help(&cursor, &world).expect("a signature");
    let active = help.parameters[help.active];
    assert_eq!(&help.label[active.start..active.end], "format");
}

#[test]
fn every_prefix_of_a_text_with_wide_characters_completes_without_a_panic() {
    let fixture = prepare_fixture();
    let world = fixture.world(FileKind::Scratch);
    let template = "select x × y, «a», naïve, date_format(a, ×, 'é') from customers c \
        where ‘é’ = 'ü' and coût > 1 group by €, — order by 日本 limit 5";
    for offset in (0..=template.len()).filter(|&at| template.is_char_boundary(at)) {
        let text = format!("{}▮{}", &template[..offset], &template[offset..]);
        let cursor = locate_in_template(&fixture, &text, &world);
        gather_candidates(&cursor, &world);
        prepare_signature_help(&cursor, &world);
    }
}

#[test]
fn a_model_saved_a_moment_ago_is_offered_next_to_the_models_of_the_project() {
    let fixture = prepare_fixture();
    let fresh = [ModelInfo {
        name: "just_saved".to_string(),
        kind: ModelKind::Model,
        relation: RelationKey::new(MODEL_DATABASE_NAME, "just_saved"),
        materialized: "view".to_string(),
        key_columns: Vec::new(),
        file: "models/marts/just_saved.sql".to_string(),
        columns: Vec::new(),
    }];
    let mut world = fixture.world(FileKind::Scratch);
    world.unread_models = &fresh;
    for text in ["select * from ▮", "select * from {{ ref('▮') }}"] {
        let cursor = locate_in_template(&fixture, text, &world);
        let list = gather_candidates(&cursor, &world);
        let found = labels(&list);
        assert!(found.contains(&"just_saved"), "{text}: {found:?}");
        assert!(found.contains(&"customer_orders"), "{text}: {found:?}");
    }
    assert!(world.find_model("just_saved").is_some());
}

#[test]
fn a_name_with_a_dollar_and_a_digit_is_inserted_as_text_and_a_written_place_as_a_snippet()
 {
    let mut fixture = prepare_fixture();
    let columns = ["price$1", "plain"]
        .iter()
        .map(|name| Column::named(name))
        .collect();
    fixture.catalog.update_or_create_relation(
        RelationKey::new("analytics", "odd$2"),
        RelationSchema::inferred(columns, Completeness::Closed),
    );
    let list = list_at(&fixture, "select ▮ from odd$2", FileKind::Scratch);
    let find = |label: &str| {
        list.items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("{label} in {:?}", labels(&list)))
    };
    let price = find("price$1");
    assert_eq!(
        (price.insert.as_str(), price.format),
        ("price$1", InsertFormat::Text)
    );
    let count = find("count");
    assert!(count.insert.contains("$1"), "{}", count.insert);
    assert_eq!(count.format, InsertFormat::Snippet);
    let ctes = list_at(
        &fixture,
        "with cte$1 as (select 1 as one) select * from ▮",
        FileKind::Scratch,
    );
    let cte = ctes
        .items
        .iter()
        .find(|item| item.label == "cte$1")
        .unwrap();
    assert_eq!(cte.format, InsertFormat::Text, "{}", cte.insert);
}

#[test]
fn a_cursor_between_a_tag_opening_and_its_whitespace_sign_is_not_a_panic() {
    let fixture = prepare_fixture();
    let world = fixture.world(FileKind::Scratch);
    for text in [
        "{%▮- if x -%}",
        "{%▮+ if x %}",
        "{{▮- ref('a') -}}",
        "select 1 {{▮+ x }}",
        "{%- macro é(a) -%}\n{%▮- endmacro %}",
    ] {
        let cursor = locate_in_template(&fixture, text, &world);
        let Cursor::Jinja(jinja) = &cursor else {
            panic!("{text}: {cursor:?}");
        };
        assert_eq!(jinja.place, JinjaPlace::Elsewhere, "{text}");
        assert_eq!(jinja.typed.start, jinja.typed.end, "{text}");
        assert!(
            gather_candidates(&cursor, &world).items.is_empty(),
            "{text}"
        );
        assert_eq!(prepare_signature_help(&cursor, &world), None, "{text}");
    }
    // After the sign the tag reads as usual.
    let cursor = locate_in_template(&fixture, "{{-▮ x }}", &world);
    assert!(matches!(
        cursor,
        Cursor::Jinja(JinjaCursor {
            place: JinjaPlace::ExpressionStart,
            ..
        })
    ));
}

fn routine_list(text_with_cursor: &str) -> CompletionList {
    let fixture = prepare_fixture();
    let world = fixture.world(FileKind::Scratch);
    let offset = text_with_cursor.find('▮').unwrap();
    let text = text_with_cursor.replacen('▮', "", 1);
    let cursor = locate_routine_cursor(&text, offset, &world)
        .unwrap_or_else(|| panic!("no routine at {offset}"));
    gather_candidates(&Cursor::Routine(Box::new(cursor)), &world)
}

const ROUTINE: &str = "create procedure p(batch bigint) as
declare
    total int = 0;
begin
    for r in collect(q) loop
        ▮
    end loop;
end";

#[test]
fn the_names_of_a_routine_come_nearest_first_with_what_they_are() {
    let list = routine_list(ROUTINE);
    let found: Vec<(&str, &str)> = list
        .items
        .iter()
        .map(|item| (item.label.as_str(), item.grey.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("r", "loop variable"),
            ("total", "variable · int"),
            ("batch", "parameter · bigint")
        ]
    );
    for item in &list.items {
        assert_subject_fits(item);
    }
}

#[test]
fn no_name_of_a_routine_is_offered_where_it_cannot_be_written() {
    for text in [
        "create procedure p(a int) as begin x = r.▮; end",
        "create procedure p(a int) as begin x = a ▮; end",
        "create procedure p(a int) as begin x = 'a ▮'; end",
        "create procedure p(a int) as declare b ▮; begin end",
        "create procedure p(a int) as begin delete from ▮; end",
    ] {
        assert_eq!(labels(&routine_list(text)), Vec::<&str>::new(), "{text}");
    }
}

#[test]
fn in_a_query_the_names_of_the_routine_come_before_the_list_of_the_query() {
    let list = routine_list(
        "create procedure p(wanted bigint) as begin echo select amount from sat_order where amount > ▮; end",
    );
    let found = labels(&list);
    assert_eq!(found[0], "wanted");
    assert!(found.contains(&"amount"), "{found:?}");
    assert!(
        found.iter().position(|label| *label == "amount") > Some(0),
        "{found:?}"
    );
}

#[test]
fn every_prefix_of_a_routine_completes_without_a_panic() {
    let fixture = prepare_fixture();
    let world = fixture.world(FileKind::Scratch);
    let text = "create or replace procedure p(batch bigint) as
declare
    total int = 0;
    q query(a int) = select a from sat_order where a > batch;
begin
    for r in collect(q) loop
        total += r.a; if total > 1 then exit; end if;
        echo select 'é', amount from sat_order where amount > total;
    end loop;
exception when others then raise 'x';
end";
    for (end, _) in text.char_indices().chain([(text.len(), ' ')]) {
        let typed = &text[..end];
        if let Some(cursor) = locate_routine_cursor(typed, end, &world) {
            let _ = gather_candidates(&Cursor::Routine(Box::new(cursor)), &world);
        }
    }
}

#[test]
fn every_prefix_of_a_pipeline_completes_without_a_panic() {
    let fixture = prepare_fixture();
    let world = fixture.world(FileKind::Scratch);
    let text = "create or replace pipeline p as
load data kafka 'h:9/é' config '{}' credentials '{\"k\": \"v\"}'
batch_interval 2500 with transform ('a', 'b', '')
into table analytics.sat_order
format json (hub_order_hkey <- hub_order_hkey, amount <- amount)
set amount = 1;";
    for (end, _) in text.char_indices().chain([(text.len(), ' ')]) {
        let typed = &text[..end];
        if let Some(cursor) = locate_pipeline_cursor(typed, end) {
            let _ = gather_candidates(&Cursor::Pipeline(Box::new(cursor)), &world);
        }
    }
}
