use std::path::{Path, PathBuf};

use s2_catalog::{Catalog, Column, Completeness, RelationSchema};
use s2_draft::{
    ProjectNames, ScratchModel, ScratchSource, ScratchText, SqlReadiness,
    prepare_scratch_text,
};
use s2_sql::parse_statements_tolerantly;

use super::*;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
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

const MODELS: &[(&str, &[&str])] = &[
    (
        "hub_customer",
        &["hub_customer_hkey", "customer_bk", "dv_load_ts"],
    ),
    (
        "sat_customer",
        &[
            "hub_customer_hkey",
            "customer_name",
            "country_code",
            "segment",
            "dv_load_ts",
        ],
    ),
    (
        "link_customer_order",
        &[
            "link_customer_order_hkey",
            "hub_customer_hkey",
            "hub_order_hkey",
            "dv_load_ts",
        ],
    ),
    ("sat_order", &["hub_order_hkey", "amount", "order_ts"]),
    ("ref_country", &["country_code", "country_name"]),
    ("customer_orders", &[]),
];

const SOURCES: &[(&str, &[&str])] = &[
    (
        "hub_customer",
        &["hub_customer_hkey", "customer_bk", "dv_load_ts"],
    ),
    ("countries", &["country_code", "country_name"]),
    ("orders", &["hub_order_hkey", "amount"]),
    ("orders_stream", &[]),
];

/// `lint_vault` as the server would know it: models in `analytics`, sources in
/// `raw_vault`.
struct Project {
    catalog: Catalog,
    models: Vec<KnownModel>,
    sources: Vec<KnownSource>,
}

fn lint_vault() -> Project {
    let mut catalog = Catalog::new();
    let schema = |columns: &[&str]| {
        let columns: Vec<Column> =
            columns.iter().map(|name| Column::named(name)).collect();
        match columns.is_empty() {
            true => RelationSchema::open(),
            false => RelationSchema::inferred(columns, Completeness::Closed),
        }
    };
    let mut models = Vec::new();
    for (name, columns) in MODELS {
        let relation = RelationKey::new("analytics", name);
        catalog.update_or_create_relation(relation.clone(), schema(columns));
        models.push(KnownModel {
            name: name.to_string(),
            relation,
        });
    }
    let mut sources = Vec::new();
    for (table, columns) in SOURCES {
        let relation = RelationKey::new("raw_vault", table);
        catalog.update_or_create_relation(relation.clone(), schema(columns));
        sources.push(KnownSource {
            source: "raw".to_string(),
            table: table.to_string(),
            relation,
        });
    }
    Project {
        catalog,
        models,
        sources,
    }
}

impl Project {
    fn names(&self) -> ProjectNames {
        let sql = |key: &RelationKey| format!("{}.{}", key.database, key.table);
        ProjectNames {
            models: self
                .models
                .iter()
                .map(|model| ScratchModel {
                    name: model.name.clone(),
                    relation: sql(&model.relation),
                })
                .collect(),
            sources: self
                .sources
                .iter()
                .map(|source| ScratchSource {
                    source: source.source.clone(),
                    table: source.table.clone(),
                    relation: sql(&source.relation),
                })
                .collect(),
        }
    }
}

/// What a template gives, with places in the template.
struct Analysis {
    scratch: ScratchText,
    problems: Vec<Problem>,
}

fn analyse(template: &str, kind: TextKind) -> Analysis {
    let project = lint_vault();
    let scratch = prepare_scratch_text(template, &project.names());
    let produced = scratch.map.produced_spans();
    let world = World {
        schemas: &project.catalog,
        default_database: DatabaseName("analytics".to_string()),
        kind,
        models: &project.models,
        sources: &project.sources,
        produced_by_jinja: &produced,
    };
    let text = SqlText::new(&scratch.sql);
    let statements = match scratch.readiness {
        SqlReadiness::Ready => parse_statements_tolerantly(&scratch.sql),
        SqlReadiness::WaitsForJinja => Vec::new(),
    };
    let mut problems = gather_problems(&text, &statements, &world);
    for problem in &mut problems {
        problem.at = scratch.map.locate_in_original(problem.at);
        for related in &mut problem.related {
            related.at = scratch.map.locate_in_original(related.at);
        }
        for fix in &mut problem.fixes {
            fix.replace = scratch.map.locate_in_original(fix.replace);
        }
    }
    problems.extend(convert_jinja_problems(&scratch.problems));
    Analysis { scratch, problems }
}

fn model() -> TextKind {
    TextKind::Model {
        relation: RelationKey::new("analytics", "customer_orders"),
    }
}

/// `customer_orders.sql` without its three chunk macros; the lines stay where they are.
fn customer_orders() -> String {
    let text = std::fs::read_to_string(
        fixtures().join("lint_vault/models/marts/customer_orders.sql"),
    )
    .unwrap();
    [3, 7, 12]
        .iter()
        .fold(text, |text, line| change_line(&text, *line, ""))
}

fn change_line(text: &str, line: usize, new_text: &str) -> String {
    text.split_inclusive('\n')
        .enumerate()
        .map(|(index, old)| match index + 1 == line {
            true => format!("{new_text}\n"),
            false => old.to_string(),
        })
        .collect()
}

fn place(text: &str, span: TextSpan) -> String {
    let text = SqlText::new(text);
    let start = text.line_column(span.start);
    let end = text.line_column(span.end);
    format!(
        "{}:{}-{}:{}",
        start.line, start.column, end.line, end.column
    )
}

fn only_problem(template: &str) -> Problem {
    let mut problems = analyse(template, model()).problems;
    assert_eq!(problems.len(), 1, "{problems:#?}");
    problems.remove(0)
}

fn fix_titles(problem: &Problem) -> Vec<&str> {
    problem.fixes.iter().map(|fix| fix.title.as_str()).collect()
}

#[test]
fn the_unchanged_model_has_no_problem() {
    let analysis = analyse(&customer_orders(), model());
    assert!(analysis.problems.is_empty(), "{:#?}", analysis.problems);
    assert!(analysis.scratch.sql.contains("from analytics.hub_customer"));
}

#[test]
fn unknown_column_names_the_input_and_the_near_name() {
    let template = change_line(
        &customer_orders(),
        34,
        "    join links on links.hub_custmer_hkey = customers.hub_customer_hkey",
    );
    let problem = only_problem(&template);
    assert_eq!(problem.code, ProblemCode::UnknownColumn);
    assert_eq!(problem.severity, Severity::Warning);
    assert_eq!(
        problem.message,
        "`links` has no column `hub_custmer_hkey`. Did you mean `hub_customer_hkey`?"
    );
    assert_eq!(place(&template, problem.at), "34:25-34:41");
    assert_eq!(fix_titles(&problem), ["Change to `hub_customer_hkey`"]);
}

#[test]
fn unknown_column_among_several_inputs_says_where_the_near_name_is() {
    let template = change_line(&customer_orders(), 26, "        amont,");
    let problem = only_problem(&template);
    assert_eq!(
        problem.message,
        "No input of this select has a column `amont`. Did you mean `amount`, from `orders`?"
    );
    assert_eq!(place(&template, problem.at), "26:9-26:14");
    assert_eq!(fix_titles(&problem), ["Change to `amount`"]);
    let template = change_line(&customer_orders(), 26, "        hub_customer_hkeyy,");
    let problem = only_problem(&template);
    assert_eq!(problem.message, golden_blocks("also said")[1]);
    assert!(problem.fixes.is_empty());
}

#[test]
fn unknown_column_lists_up_to_eight_columns() {
    let template = change_line(&customer_orders(), 39, "    customer_key,");
    let problem = only_problem(&template);
    assert_eq!(
        problem.message,
        "`joined` has no column `customer_key`. Its columns: `hub_customer_hkey`, `customer_bk`, `customer_name`, `country_name`, `amount`, `order_ts`, `order_rank`."
    );
    assert_eq!(place(&template, problem.at), "39:5-39:17");
    assert!(problem.fixes.is_empty());
    let wide = "with wide as (select 1 as c1, 2 as c2, 3 as c3, 4 as c4, 5 as c5, \
                6 as c6, 7 as c7, 8 as c8, 9 as c9) select customer_key from wide";
    let problems = analyse(wide, model()).problems;
    assert_eq!(problems[0].message, "`wide` has no column `customer_key`.");
}

#[test]
fn nothing_is_said_when_an_input_has_unknown_columns() {
    let stream = "select no_such_column from {{ source('raw', 'orders_stream') }}";
    assert!(analyse(stream, model()).problems.is_empty());
    let unknown = "select no_such_column from {{ source('raw', 'not_declared') }}";
    let problems = analyse(unknown, model()).problems;
    let codes: Vec<ProblemCode> = problems.iter().map(|problem| problem.code).collect();
    assert_eq!(codes, [ProblemCode::Jinja]);
    let joined =
        "select x from analytics.sat_order join raw_vault.orders_stream on true";
    let problems = analyse(joined, TextKind::Scratch).problems;
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn ambiguous_column_lists_its_inputs_and_offers_to_qualify() {
    let template = change_line(
        &customer_orders(),
        29,
        "            partition by hub_customer_hkey",
    );
    let problem = only_problem(&template);
    assert_eq!(problem.code, ProblemCode::AmbiguousColumn);
    assert_eq!(
        problem.message,
        "`hub_customer_hkey` is a column of `customers`, `details` and `links`. Say which one."
    );
    assert_eq!(place(&template, problem.at), "29:26-29:43");
    assert_eq!(
        fix_titles(&problem),
        [
            "Qualify as `customers.hub_customer_hkey`",
            "Qualify as `details.hub_customer_hkey`",
            "Qualify as `links.hub_customer_hkey`",
        ]
    );
}

#[test]
fn unknown_table_suggests_a_cte_model_or_source() {
    let template = change_line(&customer_orders(), 32, "    from custmers");
    let problem = only_problem(&template);
    assert_eq!(problem.code, ProblemCode::UnknownTable);
    assert_eq!(problem.severity, Severity::Warning);
    assert_eq!(
        problem.message,
        "There is no CTE, model or source named `custmers` here. Did you mean the CTE `customers`?"
    );
    assert_eq!(place(&template, problem.at), "32:10-32:18");
    assert_eq!(fix_titles(&problem), ["Change to `customers`"]);
    let model_near = only_problem("select * from hub_custmer");
    assert_eq!(model_near.message, golden_blocks("also said")[2]);
    assert_eq!(model_near.fixes[0].with, "{{ ref('hub_customer') }}");
    let source_near = only_problem("select * from raw.ordrs");
    assert_eq!(source_near.message, golden_blocks("also said")[3]);
    assert_eq!(source_near.fixes[0].with, "{{ source('raw', 'orders') }}");
}

#[test]
fn a_table_nobody_knows_is_a_hint() {
    let template = change_line(&customer_orders(), 32, "    from archive.old_orders");
    let problem = only_problem(&template);
    assert_eq!(problem.severity, Severity::Hint);
    assert_eq!(
        problem.message,
        "`archive.old_orders` is no CTE, model or source of this project, so dbt does not know this model reads it."
    );
    assert!(problem.fixes.is_empty());
    let scratch = analyse("select * from archive.old_orders", TextKind::Scratch);
    assert!(scratch.problems.is_empty());
}

#[test]
fn a_model_read_by_its_table_name_is_not_a_ref() {
    let template = change_line(&customer_orders(), 2, "    select * from hub_customer");
    let problem = only_problem(&template);
    assert_eq!(problem.code, ProblemCode::NotARef);
    assert_eq!(
        problem.message,
        "`hub_customer` is a model of this project. Read it through `{{ ref('hub_customer') }}`, or dbt will not build it first."
    );
    assert_eq!(place(&template, problem.at), "2:19-2:31");
    assert_eq!(fix_titles(&problem), ["Wrap in ref()"]);
    assert_eq!(problem.fixes[0].with, "{{ ref('hub_customer') }}");
    let scratch = analyse("select * from hub_customer", TextKind::Scratch);
    assert!(scratch.problems.is_empty());
}

#[test]
fn a_source_table_read_by_its_table_name_is_not_a_source_call() {
    let template = change_line(
        &customer_orders(),
        2,
        "    select * from raw_vault.hub_customer",
    );
    let problem = only_problem(&template);
    assert_eq!(problem.code, ProblemCode::NotASource);
    assert_eq!(problem.severity, Severity::Warning);
    assert_eq!(problem.message, golden_blocks("not-a-source")[0]);
    assert_eq!(place(&template, problem.at), "2:19-2:41");
    assert_eq!(
        fix_titles(&problem),
        [golden_blocks("not-a-source")[1].as_str()]
    );
    assert_eq!(problem.fixes[0].with, "{{ source('raw', 'hub_customer') }}");
    let scratch = analyse("select * from raw_vault.hub_customer", TextKind::Scratch);
    assert!(scratch.problems.is_empty());
}

#[test]
fn a_source_table_the_fix_wraps_is_read_without_a_problem() {
    let template = change_line(
        &customer_orders(),
        2,
        "    select * from raw_vault.hub_customer",
    );
    let problem = only_problem(&template);
    let fixed = apply_fix(&template, &problem.fixes[0]);
    assert!(analyse(&fixed, model()).problems.is_empty());
}

#[test]
fn a_name_produced_by_jinja_is_never_not_a_source() {
    let read = "select * from {{ source('raw', 'hub_customer') }} join {{ ref('hub_customer') }} using (hub_customer_hkey)";
    let analysis = analyse(read, model());
    assert!(analysis.problems.is_empty(), "{:#?}", analysis.problems);
    let by_hand = "select * from {{ source('raw', 'hub_customer') }} join raw_vault.countries using (country_code)";
    let problems = analyse(by_hand, model()).problems;
    assert_eq!(problems.len(), 1, "{problems:#?}");
    assert_eq!(problems[0].code, ProblemCode::NotASource);
    assert_eq!(
        problems[0].fixes[0].with,
        "{{ source('raw', 'countries') }}"
    );
}

#[test]
fn a_model_and_a_source_of_another_database_are_told_apart_by_their_names() {
    let both = "select * from analytics.hub_customer join raw_vault.hub_customer using (hub_customer_hkey)";
    let problems = analyse(both, model()).problems;
    let codes: Vec<ProblemCode> = problems.iter().map(|problem| problem.code).collect();
    assert_eq!(codes, [ProblemCode::NotARef, ProblemCode::NotASource]);
    assert_eq!(problems[0].fixes[0].with, "{{ ref('hub_customer') }}");
    assert_eq!(
        problems[1].fixes[0].with,
        "{{ source('raw', 'hub_customer') }}"
    );
}

#[test]
fn a_name_produced_by_jinja_is_never_not_a_ref() {
    let analysis = analyse(&customer_orders(), model());
    assert!(analysis.problems.is_empty(), "{:#?}", analysis.problems);
    let produced = analysis.scratch.map.produced_spans();
    assert_eq!(produced.len(), 5);
    let read = "select * from {{ ref('hub_customer') }} join analytics.sat_customer using (hub_customer_hkey)";
    let problems = analyse(read, model()).problems;
    assert_eq!(problems.len(), 1, "{problems:#?}");
    assert_eq!(
        problems[0].message,
        "`analytics.sat_customer` is a model of this project. Read it through `{{ ref('sat_customer') }}`, or dbt will not build it first."
    );
}

/// The template with the fix applied.
fn apply_fix(template: &str, fix: &Fix) -> String {
    format!(
        "{}{}{}",
        &template[..fix.replace.start],
        fix.with,
        &template[fix.replace.end..]
    )
}

fn summarize(problems: &[Problem]) -> Vec<(ProblemCode, String)> {
    let mut summary: Vec<(ProblemCode, String)> = problems
        .iter()
        .map(|problem| (problem.code, problem.message.clone()))
        .collect();
    summary.sort();
    summary
}

#[test]
fn a_fix_applied_removes_its_problem() {
    let base = customer_orders();
    let templates = [
        change_line(
            &base,
            34,
            "    join links on links.hub_custmer_hkey = customers.hub_customer_hkey",
        ),
        change_line(&base, 26, "        amont,"),
        change_line(&base, 29, "            partition by hub_customer_hkey"),
        change_line(&base, 32, "    from custmers"),
        change_line(&base, 2, "    select * from hub_customer"),
        change_line(&base, 6, "    select * from sat_custmer"),
        change_line(
            &change_line(&base, 26, "        amont,"),
            2,
            "    select * from hub_customer",
        ),
        "select * from raw.ordrs".to_string(),
        "select hub_customer_hkey frm {{ ref('hub_customer') }}".to_string(),
    ];
    let mut applied = 0;
    for template in &templates {
        let before = analyse(template, model()).problems;
        for problem in &before {
            for fix in &problem.fixes {
                let fixed = apply_fix(template, fix);
                let after = analyse(&fixed, model()).problems;
                let mut expected = before.clone();
                expected.retain(|other| other != problem);
                assert_eq!(
                    summarize(&after),
                    summarize(&expected),
                    "after `{}`:\n{fixed}",
                    fix.title
                );
                applied += 1;
            }
        }
    }
    assert!(applied >= 10, "{applied}");
}

#[test]
fn the_scratch_example_has_exactly_two_errors() {
    let analysis = analyse(
        "select 1; selct 2; select 3 from; select 4",
        TextKind::Scratch,
    );
    let errors: Vec<&Problem> = analysis
        .problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 2, "{errors:#?}");
    assert_eq!(
        errors[0].message,
        "`selct` is not SQL here. Did you mean `select`?"
    );
    assert_eq!(errors[1].message, golden_blocks("sql-syntax")[9]);
    assert!(
        errors
            .iter()
            .all(|error| error.code == ProblemCode::SqlSyntax)
    );
}

#[test]
fn every_problem_matches_its_golden() {
    let codes: Vec<String> = ProblemCode::ALL
        .iter()
        .map(|code| {
            let severity = match code.severity() {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Hint => "hint",
            };
            format!("{:<22}{severity:<9}{}", code.id(), code.describe())
        })
        .collect();
    assert_eq!(codes.join("\n"), golden_blocks("codes")[0]);

    let base = customer_orders();
    let unknown = golden_blocks("unknown-column");
    let cases = [
        (
            change_line(
                &base,
                34,
                "    join links on links.hub_custmer_hkey = customers.hub_customer_hkey",
            ),
            0,
            Some(1),
        ),
        (change_line(&base, 26, "        amont,"), 2, Some(3)),
        (change_line(&base, 39, "    customer_key,"), 4, None),
    ];
    for (template, message, fix) in cases {
        let problem = only_problem(&template);
        assert_eq!(problem.message, unknown[message]);
        let titles: Vec<String> =
            problem.fixes.iter().map(|fix| fix.title.clone()).collect();
        let expected: Vec<String> = fix
            .map(|block| unknown[block].clone())
            .into_iter()
            .collect();
        assert_eq!(titles, expected);
    }
    let wide = "with joined as (select 1 as c1, 2 as c2, 3 as c3, 4 as c4, 5 as c5, \
                6 as c6, 7 as c7, 8 as c8, 9 as c9) select customer_key from joined";
    assert_eq!(analyse(wide, model()).problems[0].message, unknown[5]);

    let ambiguous = golden_blocks("ambiguous-column");
    let problem = only_problem(&change_line(
        &base,
        29,
        "            partition by hub_customer_hkey",
    ));
    assert_eq!(problem.message, ambiguous[0]);
    assert_eq!(problem.fixes[0].title, ambiguous[1]);

    let table = golden_blocks("unknown-table");
    let problem = only_problem(&change_line(&base, 32, "    from custmers"));
    assert_eq!(problem.message, table[0]);
    assert_eq!(problem.fixes[0].title, table[1]);
    let problem = only_problem(&change_line(&base, 32, "    from archive.old_orders"));
    assert_eq!(problem.message, table[2]);

    let not_a_ref = golden_blocks("not-a-ref");
    let problem =
        only_problem(&change_line(&base, 2, "    select * from hub_customer"));
    assert_eq!(problem.message, not_a_ref[0]);
    assert_eq!(problem.fixes[0].title, not_a_ref[1]);

    let not_a_source = golden_blocks("not-a-source");
    let problem = only_problem(&change_line(
        &base,
        2,
        "    select * from raw_vault.hub_customer",
    ));
    assert_eq!(problem.message, not_a_source[0]);
    assert_eq!(problem.fixes[0].title, not_a_source[1]);

    let jinja = golden_blocks("jinja");
    assert_eq!(SQL_WAITS_FOR_JINJA, jinja[3]);
}

/// Every name of the model with its last letter dropped, and every fix offered then.
#[test]
fn a_fix_applied_removes_its_problem_for_every_shortened_name() {
    let base = customer_orders();
    let word_ends: Vec<usize> = s2_sql::locate_tokens(&base)
        .unwrap()
        .into_iter()
        .filter(|located| {
            matches!(&located.token, s2_sql::sqlparser::tokenizer::Token::Word(word)
                if word.keyword == s2_sql::sqlparser::keywords::Keyword::NoKeyword
                    && word.value.len() > 4)
        })
        .map(|located| located.span.end)
        .collect();
    let mut applied = 0;
    let mut failures = Vec::new();
    for end in word_ends {
        let template = format!("{}{}", &base[..end - 1], &base[end..]);
        let before = analyse(&template, model()).problems;
        for problem in &before {
            for fix in &problem.fixes {
                let fixed = apply_fix(&template, fix);
                let after = analyse(&fixed, model()).problems;
                let mut expected = before.clone();
                expected.retain(|other| other != problem);
                if summarize(&after) != summarize(&expected) {
                    failures.push(format!(
                        "{}: {:?} -> {:?}",
                        fix.title,
                        summarize(&before),
                        summarize(&after)
                    ));
                }
                applied += 1;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(applied >= 20, "{applied}");
}

#[test]
fn every_prefix_of_the_model_is_analysed() {
    let template = std::fs::read_to_string(
        fixtures().join("lint_vault/models/marts/customer_orders.sql"),
    )
    .unwrap();
    let cuts: Vec<usize> = s2_sql::locate_tokens(&template)
        .unwrap()
        .iter()
        .map(|located| located.span.end)
        .collect();
    for cut in cuts {
        let problems = analyse(&template[..cut], model()).problems;
        let errors = problems
            .iter()
            .filter(|problem| problem.severity == Severity::Error)
            .count();
        assert!(errors <= 1, "{:#?}", problems);
    }
}

/// The two problems of the function catalogue, of a scratch text.
fn function_problems(template: &str) -> Vec<Problem> {
    analyse(template, TextKind::Scratch)
        .problems
        .into_iter()
        .filter(|problem| {
            matches!(
                problem.code,
                ProblemCode::UnsupportedFunction | ProblemCode::ArgumentCount
            )
        })
        .collect()
}

#[test]
fn an_unsupported_function_is_an_error_at_its_name() {
    let blocks = golden_blocks("unsupported-function");
    let template = "select cume_dist() over (order by amount) from analytics.sat_order";
    let found = function_problems(template);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, ProblemCode::UnsupportedFunction);
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(found[0].message, blocks[0]);
    assert_eq!(place(template, found[0].at), "1:8-1:17");
    assert!(found[0].fixes.is_empty());

    let found = function_problems("select collect(order_ts) from analytics.sat_order");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, blocks[1]);
    assert_eq!(found[0].severity, Severity::Error);

    // The same call in a subquery, a CTE and the second side of a union.
    for template in [
        "select * from (select collect(order_ts) as c from analytics.sat_order) s",
        "with c as (select collect(order_ts) as v from analytics.sat_order) select * from c",
        "select 1 as v union all select collect(order_ts) from analytics.sat_order",
    ] {
        assert_eq!(function_problems(template).len(), 1, "{template}");
    }

    // Inside the body of a stored procedure it is how the function is used.
    let procedure = "create or replace procedure p() as declare x array(int) = collect(1); \
                     begin echo select collect(order_ts) from analytics.sat_order; end";
    assert!(function_problems(procedure).is_empty());
    let insert = "insert into t select collect(order_ts) from analytics.sat_order";
    assert!(
        function_problems(insert).is_empty(),
        "only queries are read"
    );
}

#[test]
fn a_wrong_number_of_arguments_is_an_error_at_the_name() {
    let blocks = golden_blocks("argument-count");
    let base = customer_orders();
    let template = change_line(&base, 44, "    sum(amount, 2) as total_amount,");
    let found = function_problems(&template);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, ProblemCode::ArgumentCount);
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(found[0].message, blocks[0]);
    assert_eq!(place(&template, found[0].at), "44:5-44:8");
    assert!(
        only_problem(&template).code == ProblemCode::ArgumentCount,
        "and no other problem in a model"
    );

    let template = "select nullif(amount) from analytics.sat_order";
    let found = function_problems(template);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, blocks[1]);
    assert_eq!(place(template, found[0].at), "1:8-1:14");

    let template = "select substring(customer_bk, 1, 2, 3) from analytics.hub_customer";
    let found = function_problems(template);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, blocks[2]);

    // Too few, too many, and a count between two that are taken.
    for (template, message) in [
        (
            "select coalesce() from analytics.sat_order",
            "`coalesce` takes 1 or more arguments, not 0.",
        ),
        (
            "select upper(amount, amount) from analytics.sat_order",
            "`upper` takes 1 argument, not 2.",
        ),
        (
            "select sum(amount, 2) over (order by order_ts) from analytics.sat_order",
            "`sum` takes 1 argument, not 2.",
        ),
    ] {
        let found = function_problems(template);
        assert_eq!(found.len(), 1, "{template}: {found:#?}");
        assert_eq!(found[0].message, message, "{template}");
    }
}

#[test]
fn an_unknown_function_is_not_a_problem() {
    for template in [
        "select my_own_function(1, 2, 3) from analytics.sat_order",
        "select analytics.my_own_function(1) from analytics.sat_order",
        "select `sum`(amount, 2) from analytics.sat_order",
        "select \"collect\"(order_ts) from analytics.sat_order",
        "select nullif.nullif(amount) from analytics.sat_order",
    ] {
        assert!(function_problems(template).is_empty(), "{template}");
    }
}

#[test]
fn a_special_form_is_counted_as_measured_or_left_alone() {
    let left_alone = [
        "select count(*) from analytics.sat_order",
        "select count(distinct amount) from analytics.sat_order",
        "select count(distinct amount, order_ts) from analytics.sat_order",
        "select sum(distinct amount) from analytics.sat_order",
        "select group_concat(amount separator ',') from analytics.sat_order",
        "select group_concat(amount order by order_ts separator ',') from analytics.sat_order",
        "select trim(both ' ' from amount) from analytics.sat_order",
        "select trim(amount) from analytics.sat_order",
        "select extract(year from order_ts) from analytics.sat_order",
        "select cast(amount as decimal(10, 2)) from analytics.sat_order",
        "select convert(amount, char) from analytics.sat_order",
        "select position('a' in amount) from analytics.sat_order",
        "select substring(amount from 2 for 3) from analytics.sat_order",
        "select substr(amount, 2) from analytics.sat_order",
        "select percentile_cont(0.5) within group (order by amount) from analytics.sat_order",
        "select count(amount) filter (where amount > 1) from analytics.sat_order",
        "select date_add(order_ts, interval 1 day) from analytics.sat_order",
        "select timestampdiff(day, order_ts, order_ts) from analytics.sat_order",
        "select {fn concat('a', 'b')} from analytics.sat_order",
        "select row_number() over (order by order_ts) from analytics.sat_order",
        "select lag(amount, 1) over (order by order_ts) from analytics.sat_order",
        "select sum(amount) over (partition by order_ts) from analytics.sat_order",
        "select current_date, now(), current_timestamp from analytics.sat_order",
        "select concat_ws(',', amount, amount, amount) from analytics.sat_order",
        "select coalesce(amount, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13) from analytics.sat_order",
    ];
    for template in left_alone {
        let found = function_problems(template);
        assert!(found.is_empty(), "{template}: {found:#?}");
    }
    // The wildcard is one argument, as the catalogue counts `count(*)`.
    assert!(
        function_problems("select count(*) over () from analytics.sat_order")
            .is_empty()
    );
    // What the catalogue never measured stays silent.
    for template in [
        "select count(*, 1) from analytics.sat_order",
        "select sum(a => amount, b => 1) from analytics.sat_order",
    ] {
        assert!(function_problems(template).is_empty(), "{template}");
    }
}

#[test]
fn a_call_that_jinja_wrote_is_not_a_problem() {
    let project = lint_vault();
    let template = "select nullif(amount) from analytics.sat_order";
    let text = SqlText::new(template);
    let statements = parse_statements_tolerantly(template);
    let produced = [TextSpan::new(7, 21)];
    let world = World {
        schemas: &project.catalog,
        default_database: DatabaseName("analytics".to_string()),
        kind: TextKind::Scratch,
        models: &project.models,
        sources: &project.sources,
        produced_by_jinja: &produced,
    };
    let found = gather_problems(&text, &statements, &world);
    assert!(
        found
            .iter()
            .all(|problem| problem.code != ProblemCode::ArgumentCount),
        "{found:#?}"
    );
}

/// The problems of the forms SingleStore refuses, of a scratch text.
fn form_problems(template: &str) -> Vec<Problem> {
    analyse(template, TextKind::Scratch)
        .problems
        .into_iter()
        .filter(|problem| problem.code == ProblemCode::UnsupportedSyntax)
        .collect()
}

/// (text, place, golden block): the examples of `## unsupported-syntax`, one per form.
const REFUSED_FORMS: [(&str, &str, usize); 10] = [
    (
        "select hub_order_hkey, sum(amount) from analytics.sat_order group by hub_order_hkey with rollup",
        "1:85-1:96",
        0,
    ),
    (
        "select customer_bk from analytics.hub_customer where customer_bk ilike 'a%'",
        "1:66-1:71",
        1,
    ),
    (
        "select hub_order_hkey from analytics.sat_order qualify row_number() over (order by order_ts) = 1",
        "1:48-1:55",
        2,
    ),
    (
        "select customer_bk -> '$.name' from analytics.hub_customer",
        "1:20-1:22",
        3,
    ),
    (
        "select customer_bk ->> '$.name' from analytics.hub_customer",
        "1:20-1:23",
        4,
    ),
    (
        "create or replace table archive_orders (amount int)",
        "1:8-1:18",
        5,
    ),
    (
        "create or replace view archive_orders as select amount from analytics.sat_order",
        "1:8-1:18",
        6,
    ),
    (
        "select top 10 amount from analytics.sat_order",
        "1:8-1:11",
        7,
    ),
    (
        "select amount from analytics.sat_order fetch first 10 rows only",
        "1:40-1:45",
        8,
    ),
    (
        "select h.customer_bk from analytics.hub_customer h left join analytics.sat_order o",
        "1:62-1:83",
        9,
    ),
];

#[test]
fn a_form_in_text_jinja_wrote_is_found_by_its_own_gathering() {
    let project = lint_vault();
    let sql =
        "select customer_bk from analytics.hub_customer where customer_bk ilike 'x'";
    let wrote_it = [TextSpan::new(
        sql.find("customer_bk ilike").unwrap(),
        sql.len(),
    )];
    let wrote_nothing = [];
    let text = SqlText::new(sql);
    let statements = parse_statements_tolerantly(sql);
    let (plain, written): (Vec<_>, Vec<_>) = [&wrote_it[..], &wrote_nothing[..]]
        .into_iter()
        .map(|produced| {
            let world = World {
                schemas: &project.catalog,
                default_database: DatabaseName("analytics".to_string()),
                kind: TextKind::Scratch,
                models: &project.models,
                sources: &project.sources,
                produced_by_jinja: produced,
            };
            let problems = gather_problems(&text, &statements, &world);
            let from_jinja = gather_forms_written_by_jinja(&statements, &text, &world);
            (problems, from_jinja)
        })
        .unzip();
    let said = golden_blocks("unsupported-syntax")[1].clone();
    assert_eq!(plain[0], Vec::new(), "the plain gathering leaves it out");
    assert_eq!(written[0].len(), 1, "{:#?}", written[0]);
    assert_eq!(written[0][0].message, said);
    assert_eq!(place(sql, written[0][0].at), "1:66-1:71");
    assert!(written[0][0].fixes.is_empty());
    assert_eq!(
        plain[1].len(),
        1,
        "typed by hand: said by the plain gathering"
    );
    assert_eq!(plain[1][0].message, said);
    assert_eq!(written[1], Vec::new(), "and not said twice");
}

#[test]
fn a_form_singlestore_refuses_is_an_error_at_the_form() {
    let blocks = golden_blocks("unsupported-syntax");
    assert_eq!(blocks.len(), REFUSED_FORMS.len(), "one message per form");
    for (template, at, block) in REFUSED_FORMS {
        let found = form_problems(template);
        assert_eq!(found.len(), 1, "{template}: {found:#?}");
        assert_eq!(found[0].severity, Severity::Error, "{template}");
        assert_eq!(found[0].message, blocks[block], "{template}");
        assert_eq!(place(template, found[0].at), at, "{template}");
        assert!(found[0].fixes.is_empty(), "{template}");
    }
}

#[test]
fn the_forms_are_found_in_a_model_and_in_every_place_a_query_stands() {
    let blocks = golden_blocks("unsupported-syntax");
    let template = change_line(&customer_orders(), 36, "    left join countries");
    let found: Vec<Problem> = analyse(&template, model())
        .problems
        .into_iter()
        .filter(|problem| problem.code == ProblemCode::UnsupportedSyntax)
        .collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, blocks[9]);
    assert_eq!(place(&template, found[0].at), "36:15-36:24");

    for template in [
        "select * from (select top 1 amount from analytics.sat_order) s",
        "with c as (select top 1 amount from analytics.sat_order) select * from c",
        "select 1 as v union all select top 1 amount from analytics.sat_order",
        "select amount from analytics.sat_order where amount in (select top 1 amount from analytics.sat_order)",
        "insert into archive_orders select top 1 amount from analytics.sat_order",
        "create view archive_orders as select top 1 amount from analytics.sat_order",
        "create table archive_orders as select top 1 amount from analytics.sat_order",
    ] {
        let found = form_problems(template);
        assert_eq!(found.len(), 1, "{template}: {found:#?}");
        assert_eq!(found[0].message, blocks[7], "{template}");
        let word = &template[found[0].at.start..found[0].at.end];
        assert_eq!(word, "top", "{template}");
    }

    let template = "select top 1 amount from analytics.sat_order where order_ts ilike 'a' \
                    qualify row_number() over (order by order_ts) = 1";
    let found = form_problems(template);
    let words: Vec<&str> = found
        .iter()
        .map(|problem| &template[problem.at.start..problem.at.end])
        .collect();
    assert_eq!(words, ["top", "ilike", "qualify"]);

    let template = "select 1;\nselect top 1 amount from analytics.sat_order;\nselect 2";
    let found = form_problems(template);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(place(template, found[0].at), "2:8-2:11");

    let template =
        "select a ilike 'x' or b ilike 'y' or c ilike 'z' from analytics.sat_order";
    let found = form_problems(template);
    let places: Vec<String> = found
        .iter()
        .map(|problem| place(template, problem.at))
        .collect();
    assert_eq!(places, ["1:10-1:15", "1:25-1:30", "1:40-1:45"]);
}

#[test]
fn the_words_of_a_form_singlestore_accepts_are_no_problem() {
    for template in [
        "select hub_order_hkey, sum(amount) from analytics.sat_order group by rollup (hub_order_hkey)",
        "select hub_order_hkey, order_ts, sum(amount) from analytics.sat_order group by cube (hub_order_hkey, order_ts)",
        "select customer_bk from analytics.hub_customer where customer_bk like 'a%'",
        "select customer_bk from analytics.hub_customer where customer_bk not like 'a%'",
        "select customer_bk::name, customer_bk::%name from analytics.hub_customer",
        "select customer_bk from analytics.hub_customer limit 1, 2",
        "select customer_bk from analytics.hub_customer order by customer_bk limit 2 offset 1",
        "create view archive_orders as select amount from analytics.sat_order",
        "alter view archive_orders as select amount from analytics.sat_order",
        "create or replace procedure p() as begin echo select 1; end",
        "create or replace function f(a int) returns int as begin return a; end",
        "select h.customer_bk from analytics.hub_customer h join analytics.sat_order o",
        "select h.customer_bk from analytics.hub_customer h cross join analytics.sat_order o",
        "select h.customer_bk from analytics.hub_customer h left join analytics.sat_order o on o.hub_order_hkey = h.hub_customer_hkey",
        "select h.customer_bk from analytics.hub_customer h left join analytics.sat_order o using (hub_order_hkey)",
        "select h.customer_bk from analytics.hub_customer h natural left join analytics.sat_order o",
        "select h.customer_bk from analytics.hub_customer h left join (analytics.sat_order o join analytics.ref_country c on true) on true",
        "select 'top 1 ilike qualify with rollup -> fetch first' as words from analytics.sat_order",
        "select amount as `qualify`, amount as `top` from analytics.sat_order -- ilike qualify",
        "select amount /* ilike -> top fetch qualify */ from analytics.sat_order",
        "select t.amount from analytics.sat_order as t -- top 1",
    ] {
        let all = analyse(template, TextKind::Scratch).problems;
        assert!(
            all.iter()
                .all(|problem| problem.code != ProblemCode::SqlSyntax),
            "{template} is read: {all:#?}"
        );
        let found = form_problems(template);
        assert!(found.is_empty(), "{template}: {found:#?}");
    }
}

#[test]
fn a_form_that_jinja_wrote_is_not_a_problem() {
    let project = lint_vault();
    let template = "select top 1 amount from analytics.sat_order";
    let text = SqlText::new(template);
    let statements = parse_statements_tolerantly(template);
    let produced = [TextSpan::new(7, 10)];
    let world = World {
        schemas: &project.catalog,
        default_database: DatabaseName("analytics".to_string()),
        kind: TextKind::Scratch,
        models: &project.models,
        sources: &project.sources,
        produced_by_jinja: &produced,
    };
    let found = gather_problems(&text, &statements, &world);
    assert!(
        found
            .iter()
            .all(|problem| problem.code != ProblemCode::UnsupportedSyntax),
        "{found:#?}"
    );
}

/// The statements of one entry of `fixtures/dialect/*.sql`.
struct CorpusEntry {
    id: String,
    verdict: String,
    text: String,
}

fn corpus() -> Vec<CorpusEntry> {
    let mut entries = Vec::new();
    for family in [
        "dml",
        "pipelines",
        "queries",
        "routines",
        "session",
        "show",
        "tables",
    ] {
        let path = fixtures().join(format!("dialect/{family}.sql"));
        let text = std::fs::read_to_string(path).unwrap();
        for chunk in text.split("\n--@ ").skip(1) {
            let (header, statement) = chunk.split_once('\n').unwrap_or((chunk, ""));
            let mut fields = header.split(" | ");
            entries.push(CorpusEntry {
                id: fields.next().unwrap().to_string(),
                verdict: fields.next().unwrap().to_string(),
                text: statement.trim().to_string(),
            });
        }
    }
    entries
}

fn corpus_form_problems(text: &str) -> Vec<Problem> {
    let project = lint_vault();
    let statements = parse_statements_tolerantly(text);
    let world = World {
        schemas: &project.catalog,
        default_database: DatabaseName("analytics".to_string()),
        kind: TextKind::Scratch,
        models: &project.models,
        sources: &project.sources,
        produced_by_jinja: &[],
    };
    gather_problems(&SqlText::new(text), &statements, &world)
        .into_iter()
        .filter(|problem| problem.code == ProblemCode::UnsupportedSyntax)
        .collect()
}

#[test]
fn no_statement_singlestore_reads_gets_one_of_these_problems() {
    let entries = corpus();
    assert!(entries.len() > 1000, "{} entries", entries.len());
    let mut read = 0;
    for entry in &entries {
        // `syntax` was refused as syntax; `unread` and `documented` were not read whole.
        if matches!(entry.verdict.as_str(), "syntax" | "unread" | "documented") {
            continue;
        }
        read += 1;
        let found = corpus_form_problems(&entry.text);
        assert!(
            found.is_empty(),
            "{} ({}): {}\n{found:#?}",
            entry.id,
            entry.verdict,
            entry.text
        );
    }
    assert!(read > 700, "{read} statements read by SingleStore");
}

#[test]
fn each_form_is_found_in_the_entry_singlestore_refused_for_it() {
    let blocks = golden_blocks("unsupported-syntax");
    let entries = corpus();
    let refused = [
        ("query-036", 0),
        ("query-191", 1),
        ("query-190", 2),
        ("query-231", 3),
        ("query-230", 4),
        ("table-061", 5),
        ("table-062", 5),
        ("table-145", 6),
        ("query-194", 7),
        ("query-193", 8),
        ("query-183", 9),
    ];
    for (id, block) in refused {
        let entry = entries.iter().find(|entry| entry.id == id).unwrap();
        assert_eq!(entry.verdict, "syntax", "{id}");
        let found = corpus_form_problems(&entry.text);
        assert_eq!(found.len(), 1, "{id}: {}\n{found:#?}", entry.text);
        assert_eq!(found[0].message, blocks[block], "{id}");
    }
}

#[test]
fn a_variant_nobody_measured_is_left_alone() {
    for template in [
        "select h.customer_bk from analytics.hub_customer h left outer join analytics.sat_order o",
        "select h.customer_bk from analytics.hub_customer h right join analytics.sat_order o",
        "select h.customer_bk from analytics.hub_customer h full join analytics.sat_order o",
        "select h.customer_bk from analytics.hub_customer h left join (select 1 as x) o",
        "select h.customer_bk from analytics.hub_customer h left join table(json_to_array(h.customer_bk)) o",
        "select top (10) amount from analytics.sat_order",
        "create or replace reference table archive_orders (amount int)",
        "create or replace temporary table archive_orders (amount int)",
    ] {
        let all = analyse(template, TextKind::Scratch).problems;
        assert!(
            all.iter()
                .all(|problem| problem.code != ProblemCode::SqlSyntax),
            "{template} is read: {all:#?}"
        );
        let found = form_problems(template);
        assert!(found.is_empty(), "{template}: {found:#?}");
    }
}
