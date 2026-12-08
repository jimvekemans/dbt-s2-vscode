use std::path::{Path, PathBuf};

use s2_sql::SqlText;

use super::*;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn customer_orders() -> String {
    std::fs::read_to_string(
        fixtures().join("lint_vault/models/marts/customer_orders.sql"),
    )
    .unwrap()
}

/// The template with line `line` (1-based) replaced.
fn change_line(text: &str, line: usize, new_text: &str) -> String {
    text.split_inclusive('\n')
        .enumerate()
        .map(|(index, old)| match index + 1 == line {
            true => format!("{new_text}\n"),
            false => old.to_string(),
        })
        .collect()
}

/// `line:column-line:column`, 1-based, end exclusive.
fn place(text: &str, span: TextSpan) -> String {
    let text = SqlText::new(text);
    let start = text.line_column(span.start);
    let end = text.line_column(span.end);
    format!(
        "{}:{}-{}:{}",
        start.line, start.column, end.line, end.column
    )
}

fn slice(text: &str, span: TextSpan) -> &str {
    &text[span.start..span.end]
}

/// The fenced blocks of one section of `fixtures/edit/goldens/errors.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/errors.md")).unwrap();
    let section = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[test]
fn tags_are_found_with_their_spans() {
    let text = "select {{- ref('a') }} {# note }} #}\n{%+ if x -%}{{ y.z(1, 'b', k=2) }}{% endif %}";
    let scan = scan_jinja(text);
    let kinds: Vec<TagKind> = scan.tags.iter().map(|tag| tag.kind).collect();
    assert_eq!(
        kinds,
        [
            TagKind::Expression,
            TagKind::Comment,
            TagKind::Statement,
            TagKind::Expression,
            TagKind::Statement
        ]
    );
    let spans: Vec<&str> = scan.tags.iter().map(|tag| slice(text, tag.span)).collect();
    assert_eq!(
        spans,
        [
            "{{- ref('a') }}",
            "{# note }} #}",
            "{%+ if x -%}",
            "{{ y.z(1, 'b', k=2) }}",
            "{% endif %}"
        ]
    );
    assert_eq!(slice(text, scan.tags[0].inner), " ref('a') ");
    assert_eq!(slice(text, scan.tags[2].inner), " if x ");
    assert_eq!(scan.tags[2].block_word.as_deref(), Some("if"));
    assert_eq!(scan.tags[2].block_role, BlockRole::Opens);
    assert_eq!(scan.tags[4].block_role, BlockRole::Closes);
    let call = &scan.tags[3].calls[0];
    assert_eq!(call.name, "y.z");
    assert_eq!(slice(text, call.at), "y.z");
    assert_eq!(slice(text, call.call), "y.z(1, 'b', k=2)");
    assert_eq!(call.arguments.len(), 2);
    let CallArgument::Text { value, at } = &call.arguments[1] else {
        panic!("{call:?}");
    };
    assert_eq!((value.as_str(), slice(text, *at)), ("b", "b"));
    assert!(check_jinja(&scan).is_empty());
}

#[test]
fn quotes_inside_a_tag_do_not_end_it() {
    let text =
        r#"{{ log("a }} b", info=true) }} {% set x = '%}' %} {{ {'k': {'v': 1}} }}"#;
    let scan = scan_jinja(text);
    let spans: Vec<&str> = scan.tags.iter().map(|tag| slice(text, tag.span)).collect();
    assert_eq!(
        spans,
        [
            r#"{{ log("a }} b", info=true) }}"#,
            "{% set x = '%}' %}",
            "{{ {'k': {'v': 1}} }}"
        ]
    );
    assert_eq!(scan.tags[1].block_role, BlockRole::None);
    assert!(check_jinja(&scan).is_empty());
}

#[test]
fn an_unclosed_tag_is_reported_at_its_opening() {
    let template = customer_orders();
    let text = change_line(&template, 2, "    select * from {{ ref('hub_customer') ");
    let problems = check_jinja(&scan_jinja(&text));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].message, golden_blocks("jinja")[0]);
    assert_eq!(place(&text, problems[0].at), "2:19-2:21");
    let problems = check_jinja(&scan_jinja("select 1 {% if x %} {# open"));
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].message, golden_blocks("also said")[6]);
}

#[test]
fn a_block_without_its_end_is_reported() {
    let text = "{% if a %}{% for x in y %}{{ x }}{% endif %}{% endfor %}{% set s %}v";
    let problems = check_jinja(&scan_jinja(text));
    let messages: Vec<&str> = problems
        .iter()
        .map(|problem| problem.message.as_str())
        .collect();
    let also_said = golden_blocks("also said");
    assert_eq!(
        messages,
        [
            also_said[4].as_str(),
            also_said[5].as_str(),
            "This `{% set %}` has no `{% endset %}`.",
        ]
    );
    assert_eq!(slice(text, problems[0].at), "{% for x in y %}");
    let balanced =
        "{% macro m(a) %}{% call statement('x') %}s{% endcall %}{% endmacro %}";
    assert!(check_jinja(&scan_jinja(balanced)).is_empty());
}

#[test]
fn raw_bodies_are_not_scanned() {
    let text = "{% raw %}{{ not a tag {% if %}{%- endraw %} {{ after }}";
    let scan = scan_jinja(text);
    let spans: Vec<&str> = scan.tags.iter().map(|tag| slice(text, tag.span)).collect();
    assert_eq!(spans, ["{% raw %}", "{%- endraw %}", "{{ after }}"]);
    assert!(check_jinja(&scan).is_empty());
    let problems = check_jinja(&scan_jinja("{% raw %} {{ x"));
    assert_eq!(
        problems[0].message,
        "This `{% raw %}` has no `{% endraw %}`."
    );
}

fn fixture_templates() -> Vec<String> {
    let mut found = Vec::new();
    let mut directories = vec![fixtures()];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|extension| extension == "sql") {
                found.push(std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    found
}

#[test]
fn every_prefix_of_every_template_scans() {
    let templates = fixture_templates();
    assert!(templates.iter().any(|text| text.contains("{%")));
    let names = project_names();
    for text in &templates {
        for (cut, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let prefix = &text[..cut];
            let scan = scan_jinja(prefix);
            for tag in &scan.tags {
                assert!(tag.span.end <= prefix.len() && tag.inner.end <= prefix.len());
            }
            check_jinja(&scan);
            let scratch = prepare_scratch_text(prefix, &names);
            let whole = TextSpan::new(0, scratch.sql.len());
            assert_eq!(
                scratch.map.locate_in_original(whole).end,
                prefix.len(),
                "{prefix}"
            );
        }
    }
}

#[test]
fn a_character_wider_than_a_byte_inside_a_tag_scans() {
    let text = "{% set café = 1 %}select {{ ref(‘hub_customer’) ×}}, '日本' {{ 🙂";
    let scan = scan_jinja(text);
    let spans: Vec<&str> = scan.tags.iter().map(|tag| slice(text, tag.span)).collect();
    assert_eq!(
        spans,
        ["{% set café = 1 %}", "{{ ref(‘hub_customer’) ×}}", "{{ 🙂"]
    );
    assert_eq!(scan.tags[2].closing, Closing::Unclosed);
    let names = project_names();
    for (cut, _) in text.char_indices().chain([(text.len(), ' ')]) {
        let prefix = &text[..cut];
        for tag in &scan_jinja(prefix).tags {
            assert!(prefix.is_char_boundary(tag.inner.end), "{prefix}");
            assert!(prefix.is_char_boundary(tag.span.end), "{prefix}");
        }
        prepare_scratch_text(prefix, &names);
    }
}

fn project_names() -> ProjectNames {
    ProjectNames {
        models: ["hub_customer", "sat_customer"]
            .iter()
            .map(|name| ScratchModel {
                name: name.to_string(),
                relation: format!("`analytics`.`{name}`"),
            })
            .collect(),
        sources: ["orders", "customers"]
            .iter()
            .map(|table| ScratchSource {
                source: "raw".to_string(),
                table: table.to_string(),
                relation: format!("`raw_vault`.`{table}`"),
            })
            .collect(),
    }
}

#[test]
fn scratch_ref_and_source_become_relation_names_with_positions() {
    let text = "select *\nfrom {{ ref('hub_customer') }} h\njoin {{ source('raw', 'orders') }} o on 1 = 1";
    let scratch = prepare_scratch_text(text, &project_names());
    assert_eq!(
        scratch.sql,
        "select *\nfrom `analytics`.`hub_customer` h\njoin `raw_vault`.`orders` o on 1 = 1"
    );
    assert!(scratch.problems.is_empty(), "{:?}", scratch.problems);
    assert_eq!(scratch.readiness, SqlReadiness::Ready);
    let map = &scratch.map;
    let name_start = scratch.sql.find("hub_customer").unwrap();
    let name_in_sql = TextSpan::new(name_start, name_start + "hub_customer".len());
    assert_eq!(
        slice(text, map.locate_in_original(name_in_sql)),
        "{{ ref('hub_customer') }}"
    );
    let o = scratch.sql.rfind(" o ").unwrap() + 1;
    assert_eq!(
        slice(text, map.locate_in_original(TextSpan::new(o, o + 1))),
        "o"
    );
    let h = text.find(" h\n").unwrap() + 1;
    assert_eq!(
        slice(&scratch.sql, map.locate_in_sql(TextSpan::new(h, h + 1))),
        "h"
    );
    let tag =
        TextSpan::new(text.find("{{ source").unwrap(), text.find(" o on").unwrap());
    assert_eq!(
        slice(&scratch.sql, map.locate_in_sql(tag)),
        "`raw_vault`.`orders`"
    );
    assert_eq!(map.produced_spans().len(), 2);
}

#[test]
fn an_unknown_model_in_a_scratch_file_gets_a_near_name() {
    let text = "select * from {{ ref('hub_custmer') }} join {{ source('raw', 'ordrs') }} on true";
    let scratch = prepare_scratch_text(text, &project_names());
    let messages: Vec<&str> = scratch
        .problems
        .iter()
        .map(|problem| problem.message.as_str())
        .collect();
    let also_said = golden_blocks("also said");
    assert_eq!(messages, [also_said[8].as_str(), also_said[9].as_str()]);
    let model = &scratch.problems[0];
    assert_eq!(model.severity, Severity::Error);
    assert_eq!(slice(text, model.at), "hub_custmer");
    let fix = model.fix.as_ref().unwrap();
    assert_eq!(fix.title, "Change to `hub_customer`");
    assert_eq!(
        (slice(text, fix.replace), fix.with.as_str()),
        ("hub_custmer", "hub_customer")
    );
    let source = &scratch.problems[1];
    assert_eq!(slice(text, source.at), "ordrs");
    assert_eq!(source.fix.as_ref().unwrap().with, "orders");
    let far = prepare_scratch_text("select * from {{ ref('zzz') }}", &project_names());
    assert_eq!(far.problems[0].message, "There is no model `zzz`.");
    assert!(far.problems[0].fix.is_none());
}

#[test]
fn other_jinja_in_a_scratch_file_is_a_hint() {
    let text = "select {{ var('x') }} from t {# a comment #}\n{% if true %}where 1 = 1{% endif %}";
    let scratch = prepare_scratch_text(text, &project_names());
    assert_eq!(scratch.problems.len(), 1, "said once");
    let also_said = golden_blocks("also said");
    let counted = also_said
        .last()
        .unwrap()
        .replace("and 3 more", "and 2 more");
    assert_eq!(scratch.problems[0].severity, Severity::Hint);
    assert_eq!(scratch.problems[0].message, counted);
    assert_eq!(slice(text, scratch.problems[0].at), "{{ var('x') }}");
    assert_eq!(scratch.placeholders.len(), 3);
    assert!(scratch.sql.starts_with("select s2_jinja_value from t "));
    let outcomes = s2_sql::parse_statements_tolerantly(&scratch.sql);
    assert!(
        outcomes
            .iter()
            .all(|outcome| matches!(outcome, s2_sql::StatementOutcome::Parsed { .. }))
    );
    let unclosed =
        prepare_scratch_text("select * from {{ ref('hub_customer')", &project_names());
    assert_eq!(unclosed.readiness, SqlReadiness::WaitsForJinja);
    assert_eq!(unclosed.problems[0].message, "This `{{` is not closed.");
}

#[test]
fn a_near_macro_name_is_suggested() {
    let template = customer_orders();
    let text = change_line(&template, 3, "    {{ chunk_were('hub_customer_hkey') }}");
    let scan = scan_jinja(&text);
    let call = scan
        .tags
        .iter()
        .flat_map(|tag| &tag.calls)
        .find(|call| call.name == "chunk_were")
        .unwrap();
    assert_eq!(place(&text, call.at), "3:8-3:18");
    let known = strings(&["chunk_where", "chunk_and", "import_chunked"]);
    assert_eq!(suggest_name("chunk_were", &known), Some("chunk_where"));
    let problem = describe_unknown_macro(call, &known);
    let blocks = golden_blocks("jinja");
    assert_eq!(problem.message, blocks[1]);
    assert_eq!(problem.fix.as_ref().unwrap().title, blocks[2]);
    assert_eq!(problem.at, call.at);
    assert_eq!(suggest_name("zzz", &known), None);
    let far = scan_jinja("{{ zzz() }}");
    let far = describe_unknown_macro(&far.tags[0].calls[0], &known);
    assert_eq!(far.message, golden_blocks("also said")[7]);
    assert!(far.fix.is_none());
}

#[test]
fn calls_of_the_fixture_model_are_found() {
    let template = customer_orders();
    let scan = scan_jinja(&template);
    let names: Vec<&str> = scan
        .tags
        .iter()
        .flat_map(|tag| &tag.calls)
        .map(|call| call.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "ref",
            "chunk_where",
            "ref",
            "chunk_where",
            "ref",
            "chunk_and",
            "ref",
            "ref"
        ]
    );
    let macro_file = "{% macro import_chunked(model_name, chunk_key) -%}\n{{ ref(model_name) }}\n{%- endmacro %}";
    let scan = scan_jinja(macro_file);
    assert!(scan.tags[0].calls.is_empty());
    assert!(matches!(
        scan.tags[1].calls[0].arguments[0],
        CallArgument::Other { .. }
    ));
}

#[test]
fn a_tag_that_chains_too_many_operators_is_named_at_the_operator() {
    let chain = "1 + ".repeat(s2_sql::MAX_CHAIN + 1);
    for tag in [
        format!("select {{{{ {chain}1 }}}}"),
        format!("select {{% set x = {chain}1 %}}"),
        format!("select {{{{ x{} }}}}", ".y".repeat(s2_sql::MAX_CHAIN + 1)),
        format!("select {{{{ x{} }}}}", " | f".repeat(s2_sql::MAX_CHAIN + 1)),
        format!("select {{{{ {} 1 }}}}", "1 ~".repeat(s2_sql::MAX_CHAIN + 1)),
    ] {
        let problems = check_chains(&tag, &scan_jinja(&tag));
        let [problem] = problems.as_slice() else {
            panic!("{problems:?}");
        };
        assert_eq!(problem.message, s2_sql::OVERLONG_CHAIN);
        assert_eq!(problem.severity, Severity::Error);
        assert!(problem.at.start > tag.len() / 2, "{:?}", problem.at);
        assert_eq!(problem.at.len(), 1);
    }
}

#[test]
fn a_chain_the_engine_reads_is_not_named() {
    let chain = "1 + ".repeat(s2_sql::MAX_CHAIN);
    let many_tags = "{{ 1 + 1 }}".repeat(s2_sql::MAX_CHAIN);
    let commas = format!("{{{{ f({}1) }}}}", "g(1), ".repeat(s2_sql::MAX_CHAIN));
    let text = format!("{{{{ {chain}1 }}}} {many_tags} {commas}");
    assert_eq!(check_chains(&text, &scan_jinja(&text)), Vec::new());
    let raw = format!("{{% raw %}}{{{{ {chain}{chain}1 }}}}{{% endraw %}}");
    assert_eq!(check_chains(&raw, &scan_jinja(&raw)), Vec::new());
    let comment = format!("{{# {chain}{chain}1 #}}");
    assert_eq!(check_chains(&comment, &scan_jinja(&comment)), Vec::new());
}

#[test]
fn a_filled_in_ref_or_source_is_recorded_with_what_it_named() {
    let text = "select * from {{ ref('hub_customer') }} h, {{ source('raw', 'Orders') }}, \
                {{ ref('nope') }}, {{ var('x') }}, `analytics`.`sat_customer`";
    let scratch = prepare_scratch_text(text, &project_names());
    let found: Vec<(&str, &FilledCall)> = scratch
        .filled
        .iter()
        .map(|name| (&scratch.sql[name.sql.start..name.sql.end], &name.call))
        .collect();
    assert_eq!(
        found,
        [
            (
                "`analytics`.`hub_customer`",
                &FilledCall::Ref {
                    model: "hub_customer".to_string()
                }
            ),
            (
                "`raw_vault`.`orders`",
                &FilledCall::Source {
                    source: "raw".to_string(),
                    table: "orders".to_string()
                }
            ),
        ],
        "a name that is no model, another tag and a relation typed out are not recorded"
    );
}
