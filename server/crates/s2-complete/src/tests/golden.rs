//! Every list of `fixtures/edit/goldens/completions.md`, verbatim, through the public
//! functions on the `lint_vault` fixture.

use super::fixture::*;
use crate::*;

/// The fenced blocks of one section, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text = std::fs::read_to_string(fixtures().join("edit/goldens/completions.md"))
        .unwrap();
    let section_text = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section_text = section_text.split("\n## ").next().unwrap();
    section_text
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

/// The sections of the golden, each compared by a test below.
const SECTIONS: &[&str] = &[
    "from",
    "join-condition",
    "column-of-input",
    "select-item",
    "after-from",
    "group-by",
    "all-columns",
    "not-all-columns-known",
    "ref",
    "source",
    "jinja",
    "jinja-tag",
    "config",
    "yaml-columns",
    "signature-function",
    "signature-macro",
];

#[test]
fn the_golden_needs_no_exceptions() {
    let text = std::fs::read_to_string(fixtures().join("edit/goldens/completions.md"))
        .unwrap();
    let headings: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .collect();
    assert_eq!(headings, SECTIONS, "a section of the golden has no test");
}

fn template_lines(fixture: &Fixture, model: &str) -> Vec<String> {
    fixture.templates[model]
        .lines()
        .map(str::to_string)
        .collect()
}

/// Line numbers count from 1, as the golden does.
fn insert_after(mut lines: Vec<String>, line: usize, new: &[&str]) -> Vec<String> {
    for (offset, text) in new.iter().enumerate() {
        lines.insert(line + offset, text.to_string());
    }
    lines
}

fn replace_line(mut lines: Vec<String>, line: usize, text: &str) -> Vec<String> {
    lines[line - 1] = text.to_string();
    lines
}

fn candidates_at(
    fixture: &Fixture,
    lines: &[String],
    file: FileKind,
) -> CompletionList {
    let world = fixture.world(file);
    let cursor = locate_in_template(fixture, &lines.join("\n"), &world);
    gather_candidates(&cursor, &world)
}

fn edited(fixture: &Fixture) -> FileKind {
    fixture.model_file("customer_orders")
}

fn assert_whole(section: &str, block: usize, actual: &[String]) {
    let golden = &golden_blocks(section)[block];
    assert_eq!(actual.join("\n"), *golden, "{section}, block {block}");
}

fn assert_starts_with(section: &str, block: usize, actual: &[String]) {
    let golden = &golden_blocks(section)[block];
    let count = golden.lines().count();
    let head = &actual[..count.min(actual.len())];
    assert_eq!(head.join("\n"), *golden, "{section}, block {block}");
}

fn assert_ends_with(section: &str, block: usize, actual: &[String]) {
    let golden = &golden_blocks(section)[block];
    let count = golden.lines().count();
    let tail = &actual[actual.len().saturating_sub(count)..];
    assert_eq!(tail.join("\n"), *golden, "{section}, block {block}");
}

fn find_item<'l>(list: &'l CompletionList, label: &str) -> &'l Candidate {
    list.items
        .iter()
        .find(|item| item.label == label)
        .unwrap_or_else(|| panic!("no item {label} in {:?}", render_list(list)))
}

#[test]
fn every_completion_matches_its_golden_from() {
    let fixture = prepare_fixture();
    let lines = insert_after(
        template_lines(&fixture, "customer_orders"),
        19,
        &["recent as (", "    select * from ▮", "),"],
    );
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("from", 0, &render_list(&list));

    let named = insert_after(
        template_lines(&fixture, "customer_orders"),
        19,
        &["link_customer_order as (", "    select * from ▮", "),"],
    );
    let list = render_list(&candidates_at(&fixture, &named, edited(&fixture)));
    assert_starts_with("from", 1, &list);
    let repeated = list
        .iter()
        .filter(|line| line.starts_with("link_customer_order |"))
        .count();
    assert_eq!(repeated, 1, "{list:#?}");

    let scratch = candidates_at(&fixture, &lines, FileKind::Scratch);
    assert_whole("from", 2, &[render_item(find_item(&scratch, "sat_order"))]);

    let joined = insert_after(
        template_lines(&fixture, "customer_orders"),
        19,
        &[
            "pairs as (",
            "    select customers.customer_bk",
            "    from customers",
            "    join ▮",
            "),",
        ],
    );
    let list = render_list(&candidates_at(&fixture, &joined, edited(&fixture)));
    assert_starts_with("from", 3, &list);
}

#[test]
fn every_completion_matches_its_golden_join_condition() {
    let mut fixture = prepare_fixture();
    let lines = insert_after(
        template_lines(&fixture, "customer_orders"),
        19,
        &[
            "pairs as (",
            "    select customers.customer_bk, links.hub_order_hkey",
            "    from customers",
            "    join links on ▮",
            "),",
        ],
    );
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("join-condition", 0, &render_list(&list));

    fixture.usage = UsageCounts::default();
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("join-condition", 1, &[list.items[0].grey.clone()]);
}

#[test]
fn every_completion_matches_its_golden_column_of_input() {
    let fixture = prepare_fixture();
    let lines = replace_line(
        template_lines(&fixture, "customer_orders"),
        26,
        "        links.▮,",
    );
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("column-of-input", 0, &render_list(&list));
}

#[test]
fn every_completion_matches_its_golden_select_item() {
    let fixture = prepare_fixture();
    let lines = insert_after(
        template_lines(&fixture, "customer_orders"),
        27,
        &["        ▮"],
    );
    let list = render_list(&candidates_at(&fixture, &lines, edited(&fixture)));
    assert_starts_with("select-item", 0, &list);
    assert_ends_with("select-item", 1, &list);
}

#[test]
fn every_completion_matches_its_golden_after_from() {
    let fixture = prepare_fixture();
    let mut lines = template_lines(&fixture, "customer_orders");
    lines.truncate(45);
    lines.push("from joined ▮".into());
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("after-from", 0, &render_list(&list));
}

#[test]
fn every_completion_matches_its_golden_group_by() {
    let fixture = prepare_fixture();
    let lines = replace_line(
        template_lines(&fixture, "customer_orders"),
        47,
        "group by ▮",
    );
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("group-by", 0, &render_list(&list));
}

#[test]
fn every_completion_matches_its_golden_all_columns() {
    let fixture = prepare_fixture();
    let lines = replace_line(
        template_lines(&fixture, "customer_orders"),
        2,
        "    select ▮ from {{ ref('hub_customer') }}",
    );
    let list = render_list(&candidates_at(&fixture, &lines, edited(&fixture)));
    assert_starts_with("all-columns", 0, &list);
    let input = list
        .iter()
        .position(|line| line.starts_with("hub_customer | "));
    let first_function = list.iter().position(|line| line.starts_with("count | "));
    assert!(input.is_some() && input < first_function, "{list:#?}");
}

#[test]
fn every_completion_matches_its_golden_not_all_columns_known() {
    let shop = super::live_shop::prepare_live_shop();
    let payments =
        replace_line(template_lines(&shop, "order_payments"), 7, "    select ▮");
    let list = render_list(&candidates_at(
        &shop,
        &payments,
        shop.model_file("order_payments"),
    ));
    assert_starts_with("not-all-columns-known", 0, &list);
    assert!(
        list.contains(&"stg_payments | model · columns not all known".to_string()),
        "{list:#?}"
    );
    assert!(
        !list.iter().any(|line| line.contains("all 4 columns")),
        "{list:#?}"
    );

    let mut orders = template_lines(&shop, "stg_orders");
    orders.splice(1..6, ["    ▮".to_string()]);
    let list = render_list(&candidates_at(
        &shop,
        &orders,
        shop.model_file("stg_orders"),
    ));
    assert_starts_with("not-all-columns-known", 1, &list);
}

#[test]
fn every_completion_matches_its_golden_ref() {
    let fixture = prepare_fixture();
    let lines = replace_line(
        template_lines(&fixture, "customer_orders"),
        2,
        "    select * from {{ ref('▮') }}",
    );
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("ref", 0, &render_list(&list));
    assert_eq!(list.items[0].next, NextList::Stays);
}

#[test]
fn every_completion_matches_its_golden_source() {
    let fixture = prepare_fixture();
    let lines = template_lines(&fixture, "customer_orders");
    let names = replace_line(lines.clone(), 2, "    select * from {{ source('▮') }}");
    let list = candidates_at(&fixture, &names, edited(&fixture));
    assert_whole("source", 0, &render_list(&list));
    let tables = replace_line(lines, 2, "    select * from {{ source('raw', '▮') }}");
    let list = candidates_at(&fixture, &tables, edited(&fixture));
    assert_whole("source", 1, &render_list(&list));
}

#[test]
fn every_completion_matches_its_golden_jinja() {
    let fixture = prepare_fixture();
    let lines = replace_line(
        template_lines(&fixture, "customer_orders"),
        3,
        "    {{ ▮ }}",
    );
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    let rendered = render_list(&list);
    assert_starts_with("jinja", 0, &rendered);
    assert_eq!(list.items[0].next, NextList::Opens);
    let others: Vec<&str> = rendered[11..].iter().map(String::as_str).collect();
    assert_eq!(
        others,
        vec!["get_chunk_filter(column) | macro · dbt | get_chunk_filter($1)"]
    );
}

#[test]
fn every_completion_matches_its_golden_jinja_tag() {
    let fixture = prepare_fixture();
    let lines = insert_after(
        template_lines(&fixture, "customer_orders"),
        11,
        &["    {% if is_incremental() %}", "    {% ▮ %}"],
    );
    let list = candidates_at(&fixture, &lines, edited(&fixture));
    assert_whole("jinja-tag", 0, &render_list(&list));
}

#[test]
fn every_completion_matches_its_golden_config() {
    let fixture = prepare_fixture();
    let lines = template_lines(&fixture, "customer_orders");
    let keys = insert_after(lines.clone(), 0, &["{{ config(▮) }}"]);
    let list = render_list(&candidates_at(&fixture, &keys, edited(&fixture)));
    assert_starts_with("config", 0, &list);
    let brackets = insert_after(lines.clone(), 0, &["{{ config(shard_key=[▮]) }}"]);
    let list = candidates_at(&fixture, &brackets, edited(&fixture));
    assert_whole("config", 1, &render_list(&list));
    let values = insert_after(lines, 0, &["{{ config(materialized='▮') }}"]);
    let list = candidates_at(&fixture, &values, edited(&fixture));
    assert_whole("config", 2, &render_list(&list));
}

#[test]
fn every_completion_matches_its_golden_yaml_columns() {
    let fixture = prepare_fixture();
    let yaml =
        std::fs::read_to_string(fixtures().join("lint_vault/models/marts/_marts.yml"))
            .unwrap();
    let lines: Vec<String> = yaml.lines().map(str::to_string).collect();
    let world = fixture.world(FileKind::Scratch);

    let open = insert_after(lines.clone(), 9, &["    columns:", "      - name: ▮"]);
    let (text, offset) = split_cursor(&open.join("\n"));
    let list = gather_yaml_candidates(&text, offset, &world);
    assert_whole("yaml-columns", 0, &render_list(&list));

    let mut every: Vec<String> = vec!["    columns:".into()];
    for item in &list.items {
        every.push(format!("      - name: {}", item.label));
    }
    every.push("      - name: ▮".into());
    let every: Vec<&str> = every.iter().map(String::as_str).collect();
    let listed = insert_after(lines, 9, &every);
    let (text, offset) = split_cursor(&listed.join("\n"));
    let list = gather_yaml_candidates(&text, offset, &world);
    assert!(list.items.is_empty());
    assert_whole("yaml-columns", 1, &[list.empty_because.unwrap_or_default()]);
}

fn signature_at(fixture: &Fixture, text: &str, file: FileKind) -> SignatureHelp {
    let world = fixture.world(file);
    let cursor = locate_in_template(fixture, text, &world);
    prepare_signature_help(&cursor, &world).expect("a signature")
}

#[test]
fn every_completion_matches_its_golden_signature_function() {
    let fixture = prepare_fixture();
    let lines = replace_line(
        template_lines(&fixture, "customer_orders"),
        45,
        "    max(date_format(order_ts, ▮",
    );
    let help = signature_at(&fixture, &lines.join("\n"), edited(&fixture));
    assert_whole("signature-function", 0, &[help.describe()]);
    let active = help.parameters[help.active];
    assert_eq!(&help.label[active.start..active.end], "format");

    let help = signature_at(&fixture, "select nullif(a, ▮", FileKind::Scratch);
    assert_whole("signature-function", 1, &[help.describe()]);
    let help = signature_at(&fixture, "select coalesce(a, b, c, ▮", FileKind::Scratch);
    assert_whole("signature-function", 2, &[help.describe()]);
    assert_eq!(help.active, 1);
}

#[test]
fn every_completion_matches_its_golden_signature_macro() {
    let fixture = prepare_fixture();
    let lines = replace_line(
        template_lines(&fixture, "customer_orders"),
        3,
        "    {{ import_chunked('sat_order', ▮",
    );
    let help = signature_at(&fixture, &lines.join("\n"), edited(&fixture));
    assert_whole("signature-macro", 0, &[help.describe()]);
    let active = help.parameters[help.active];
    assert_eq!(&help.label[active.start..active.end], "chunk_key");
}
