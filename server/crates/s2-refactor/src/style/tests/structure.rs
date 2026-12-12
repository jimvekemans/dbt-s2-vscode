//! `subquery-to-cte`, `final-cte` and `qualify-columns`: what each writes, and each place
//! a rule leaves with its reason.

use super::imports::only;
use super::pipeline::{
    apply, refactor, settings_of, style_vault, with_options, with_values,
};
use crate::project_rules::RulesInForce;
use crate::style::pipeline::{FileOutcome, FileRefactoring};
use crate::tests::vault::Vault;
use crate::{
    CommaPreference, FinalCteWhen, IndentPreference, LayoutSettings, QualifyOrderBy,
    QualifyScope, QualifySettings, StyleRule,
};

const STG_ORDERS: &str =
    "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n)\n\n";

fn vault_with_cases() -> Vault {
    style_vault().with_files(&[
        (
            "macros/wrapped_orders.sql",
            "{% macro wrapped_orders() %}(select order_id from {{ ref('stg_orders') }}){% endmacro %}\n",
        ),
        (
            "macros/orders_query.sql",
            "{% macro orders_query() %}select order_id from {{ ref('stg_orders') }}{% endmacro %}\n",
        ),
        (
            "macros/bare_name.sql",
            "{% macro bare_name() %}name{% endmacro %}\n",
        ),
        (
            "models/marts/marts.yml",
            "version: 2\n\nmodels:\n  - name: in_a_block\n    config:\n      materialized: incremental\n",
        ),
    ])
}

/// The rule alone on a model made of `text`; the text it makes, and the answer.
fn run_rule(
    rule: StyleRule,
    name: &str,
    text: &str,
    settings: &RulesInForce,
) -> (String, FileRefactoring) {
    let vault = vault_with_cases();
    let path = format!("models/marts/{name}.sql");
    let vault = vault.with_files(&[(&path, text)]);
    let refactoring = refactor(&vault, &path, &only(rule, settings));
    let written = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => text.to_string(),
    };
    (written, refactoring)
}

fn rule_of(rule: StyleRule, name: &str, text: &str) -> (String, FileRefactoring) {
    run_rule(rule, name, text, &settings_of(&style_vault()))
}

fn left_lines(refactoring: &FileRefactoring) -> Vec<String> {
    refactoring
        .report
        .lines()
        .skip_while(|line| !line.starts_with("Left as it was"))
        .skip(1)
        .map(|line| line.trim().to_string())
        .take_while(|line| !line.is_empty())
        .collect()
}

// ---- subquery-to-cte ----------------------------------------------------------------

#[test]
fn subquery_to_cte_writes_the_cte_before_the_select_that_reads_it() {
    let before = format!(
        "{STG_ORDERS}select o.customer_id, t.total\nfrom stg_orders as o\ninner join (\n    select customer_id, sum(amount) as total\n    from stg_orders\n    group by customer_id\n) as t on t.customer_id = o.customer_id\n"
    );
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "reads_it", &before);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nt as (\n    select customer_id, sum(amount) as total\n    from stg_orders\n    group by customer_id\n)\n\nselect o.customer_id, t.total\nfrom stg_orders as o\ninner join t on t.customer_id = o.customer_id\n"
    );
    assert!(
        refactoring
            .report
            .contains("subquery-to-cte    1   a subquery became the CTE `t`"),
        "{}",
        refactoring.report
    );
}

#[test]
fn subquery_to_cte_writes_the_cte_before_the_cte_that_reads_it() {
    let before = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_customers as (\n    select * from {{ ref('stg_customers') }}\n),\n\npaid as (\n    select o.order_id\n    from stg_orders as o\n    inner join (select customer_id from stg_customers) as c on c.customer_id = o.customer_id\n)\n\nselect * from paid\n";
    let (after, _) = rule_of(StyleRule::SubqueryToCte, "before_a_cte", before);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_customers as (\n    select * from {{ ref('stg_customers') }}\n),\n\nc as (\n    select customer_id from stg_customers\n),\n\npaid as (\n    select o.order_id\n    from stg_orders as o\n    inner join c on c.customer_id = o.customer_id\n)\n\nselect * from paid\n"
    );
}

#[test]
fn subquery_to_cte_writes_a_cte_in_front_of_the_first_cte_and_a_with_when_there_is_none()
 {
    let before = "with paid as (\n    select o.order_id\n    from (select order_id from {{ ref('stg_orders') }}) as o\n)\n\nselect * from paid\n";
    let (after, _) = rule_of(StyleRule::SubqueryToCte, "first", before);
    assert_eq!(
        after,
        "with o as (\n    select order_id from {{ ref('stg_orders') }}\n),\n\npaid as (\n    select o.order_id\n    from o\n)\n\nselect * from paid\n"
    );
    let before =
        "select o.order_id\nfrom (select order_id from {{ ref('stg_orders') }}) as o\n";
    let (after, _) = rule_of(StyleRule::SubqueryToCte, "alone", before);
    assert_eq!(
        after,
        "with o as (\n    select order_id from {{ ref('stg_orders') }}\n)\n\nselect o.order_id\nfrom o\n"
    );
}

#[test]
fn subquery_to_cte_moves_a_subquery_in_a_subquery_inner_first() {
    let before = format!(
        "{STG_ORDERS}select o.order_id\nfrom (\n    select order_id\n    from (\n        select order_id from stg_orders where status = 'paid'\n    ) as inner_orders\n) as o\n"
    );
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "nested", &before);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\ninner_orders as (\n    select order_id from stg_orders where status = 'paid'\n),\n\no as (\n    select order_id\n    from inner_orders\n)\n\nselect o.order_id\nfrom o\n"
    );
    assert!(
        refactoring
            .report
            .contains("subqueries became the CTEs `inner_orders`, `o`"),
        "{}",
        refactoring.report
    );
}

#[test]
fn subquery_to_cte_moves_the_lines_of_a_subquery_by_the_same_amount() {
    let before = "with stg_orders as (\n  select * from {{ ref('stg_orders') }}\n)\n\nselect o.customer_id, t.total\nfrom stg_orders as o\ninner join (select customer_id,\n                   sum(amount) as total\n            from stg_orders\n            group by customer_id) as t on t.customer_id = o.customer_id\n";
    let (after, _) = rule_of(StyleRule::SubqueryToCte, "layout", before);
    assert_eq!(
        after,
        "with stg_orders as (\n  select * from {{ ref('stg_orders') }}\n),\n\nt as (\n  select customer_id,\n         sum(amount) as total\n  from stg_orders\n  group by customer_id\n)\n\nselect o.customer_id, t.total\nfrom stg_orders as o\ninner join t on t.customer_id = o.customer_id\n"
    );
}

#[test]
fn a_subquery_with_select_distinct_becomes_a_cte_before_its_reader() {
    let read = |part: &str| {
        super::golden::fixture(&format!(
            "edit/style/subquery/distinct_in_a_join.{part}.sql"
        ))
    };
    let path = "models/marts/call_join_probe.sql";
    let vault = style_vault().with_files(&[(path, &read("before"))]);
    let refactoring = refactor(&vault, path, &super::pipeline::macro_settings());
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, path, &refactoring),
        read("after"),
        "{}",
        refactoring.report
    );
}

#[test]
fn subquery_to_cte_leaves_a_subquery_that_reads_from_outside_itself() {
    let before = format!(
        "{STG_ORDERS}select o.customer_id,\n       (select max(t.amount) from (select amount from stg_orders as s where s.customer_id = o.customer_id) as t) as biggest\nfrom stg_orders as o\n"
    );
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "outside", &before);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.message
    );
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 6    subquery-to-cte   the subquery `t` reads from outside itself (`o`)"]
            .map(String::from)
    );
}

#[test]
fn subquery_to_cte_leaves_a_subquery_without_an_alias() {
    let before =
        format!("{STG_ORDERS}select order_id from (select order_id from stg_orders)\n");
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "no_alias", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 5    subquery-to-cte   the subquery has no alias, so it has no name to give a CTE"]
            .map(String::from)
    );
}

#[test]
fn subquery_to_cte_leaves_a_lateral_subquery() {
    let before = format!(
        "{STG_ORDERS}select o.order_id, t.n\nfrom stg_orders as o\ninner join lateral (select count(*) as n from stg_orders as s where s.customer_id = o.customer_id) as t on true\n"
    );
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "lateral", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 7    subquery-to-cte   the subquery `t` is `lateral`: it reads from the inputs before it"]
            .map(String::from)
    );
}

#[test]
fn subquery_to_cte_leaves_an_alias_that_names_the_columns() {
    let before = format!(
        "{STG_ORDERS}select t.a\nfrom (select order_id from stg_orders) as t(a)\n"
    );
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "named", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 6    subquery-to-cte   the alias `t` also names the columns of the subquery: dbt S2 keeps it"]
            .map(String::from)
    );
}

#[test]
fn subquery_to_cte_leaves_a_name_that_is_taken() {
    let before = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nt as (\n    select order_id from stg_orders\n)\n\nselect t.order_id, u.order_id as again\nfrom t\ninner join (select order_id from stg_orders) as t on t.order_id = 1\ninner join (select order_id from stg_orders) as u on u.order_id = t.order_id\n";
    let (_, refactoring) = rule_of(StyleRule::SubqueryToCte, "taken", before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 15   subquery-to-cte   the name `t` is taken: dbt S2 does not write a CTE with it"]
            .map(String::from)
    );
}

#[test]
fn a_name_that_two_subqueries_would_take_goes_to_the_first() {
    let before = format!(
        "{STG_ORDERS}select a.order_id, b.order_id as again\nfrom (select order_id from stg_orders where status = 'a') as a\ninner join (select order_id from stg_orders where status = 'b') as a2 on 1 = 1\ninner join (select order_id from stg_orders) as b on 1 = 1\n"
    );
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "two", &before);
    assert!(
        after.contains(
            "a as (\n    select order_id from stg_orders where status = 'a'\n)"
        ),
        "{after}"
    );
    assert!(after.contains("a2 as ("), "{after}");
    assert_eq!(refactoring.outcome, FileOutcome::Changes);
}

#[test]
fn a_place_in_a_macros_sql_is_left_with_the_reason_for_a_subquery() {
    let before = "select o.order_id\nfrom {{ wrapped_orders() }} as o\n";
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "macro_text", before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 2    subquery-to-cte   the subquery `o` is written by the macro call `{{ wrapped_orders() }}`, not in this file"]
            .map(String::from)
    );
}

#[test]
fn a_subquery_inside_a_jinja_block_is_left() {
    let before = format!(
        "{STG_ORDERS}select o.order_id\nfrom stg_orders as o\n{{% if is_incremental() %}}\ninner join (select order_id from stg_orders) as c on c.order_id = o.order_id\n{{% endif %}}\n"
    );
    let (after, refactoring) = rule_of(StyleRule::SubqueryToCte, "in_a_block", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 8    subquery-to-cte   the subquery `c` is inside a Jinja block (`{% if … %}`), which can render another text"]
            .map(String::from)
    );
}

// ---- final-cte ----------------------------------------------------------------------

#[test]
fn final_cte_writes_the_last_select_as_the_cte_final() {
    let before = format!(
        "{STG_ORDERS}select o.order_id,\n       o.amount\nfrom stg_orders as o\nwhere o.amount > 0\n"
    );
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "wraps", &before);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nfinal as (\n    select o.order_id,\n           o.amount\n    from stg_orders as o\n    where o.amount > 0\n)\n\nselect * from final\n"
    );
    assert!(
        refactoring
            .report
            .contains("final-cte          1   the model ends in `select * from final`"),
        "{}",
        refactoring.report
    );
}

#[test]
fn final_cte_wraps_a_whole_union_and_a_limit() {
    let before = format!(
        "{STG_ORDERS}select o.order_id from stg_orders as o where o.amount > 0\nunion all\nselect o.order_id from stg_orders as o where o.amount < 0\norder by order_id\nlimit 10\n"
    );
    let (after, _) = rule_of(StyleRule::FinalCte, "union", &before);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nfinal as (\n    select o.order_id from stg_orders as o where o.amount > 0\n    union all\n    select o.order_id from stg_orders as o where o.amount < 0\n    order by order_id\n    limit 10\n)\n\nselect * from final\n"
    );
}

#[test]
fn final_cte_writes_a_with_when_there_is_none_and_a_comma_where_the_file_leads_with_them()
 {
    let (after, _) = rule_of(
        StyleRule::FinalCte,
        "no_with",
        "select o.order_id\nfrom {{ ref('stg_orders') }} as o\n",
    );
    assert_eq!(
        after,
        "with final as (\n    select o.order_id\n    from {{ ref('stg_orders') }} as o\n)\n\nselect * from final\n"
    );
    let leading = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n)\n\n, paid as (\n    select order_id from stg_orders\n)\n\nselect p.order_id from paid as p\n";
    let (after, _) = rule_of(StyleRule::FinalCte, "leading", leading);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n)\n\n, paid as (\n    select order_id from stg_orders\n)\n\n, final as (\n    select p.order_id from paid as p\n)\n\nselect * from final\n"
    );
}

#[test]
fn final_cte_renames_the_last_cte() {
    let before = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\ntotals as (\n    select sum(o.amount) as total from stg_orders as o\n),\n\nextra as (\n    select t.total + 1 as plus from totals as t\n)\n\nselect * from totals\n";
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "renames", before);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nfinal as (\n    select sum(o.amount) as total from stg_orders as o\n),\n\nextra as (\n    select t.total + 1 as plus from final as t\n)\n\nselect * from final\n"
    );
    assert!(
        refactoring.report.contains(
            "final-cte          1   the CTE `totals` is now `final`, and the model ends in `select * from final`"
        ),
        "{}",
        refactoring.report
    );
}

#[test]
fn the_project_may_name_the_last_cte() {
    let settings = with_values(settings_of(&style_vault()), |values| {
        values.final_cte = "result".to_string()
    });
    let before = format!("{STG_ORDERS}select o.order_id from stg_orders as o\n");
    let (after, _) = run_rule(StyleRule::FinalCte, "named", &before, &settings);
    assert!(after.contains("result as (\n    select o.order_id from stg_orders as o\n)\n\nselect * from result\n"), "{after}");
    let renamed = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nfinal as (\n    select order_id from stg_orders\n)\n\nselect * from final\n";
    let (after, _) = run_rule(StyleRule::FinalCte, "renamed", renamed, &settings);
    assert!(after.contains("result as (\n    select order_id from stg_orders\n)\n\nselect * from result\n"), "{after}");
}

#[test]
fn final_cte_refuses_an_order_by_without_limit() {
    let before = format!(
        "{STG_ORDERS}select o.order_id from stg_orders as o order by o.order_id\n"
    );
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "ordered", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 5    final-cte         the last select has an `order by` without `limit`: the order would no longer be promised by `final`"]
            .map(String::from)
    );
}

#[test]
fn final_cte_leaves_a_name_that_something_else_has() {
    let before = "with final as (\n    select 1 as order_id\n)\n\nselect f.order_id, 2 as two from final as f\n";
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "taken_final", before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 5    final-cte         the name `final` is taken: dbt S2 does not write the last select as a CTE with it"]
            .map(String::from)
    );
    let renaming = "with final as (\n    select 1 as order_id\n),\n\nb as (\n    select order_id from final\n)\n\nselect * from b\n";
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "taken_rename", renaming);
    assert_eq!(after, renaming);
    assert_eq!(
        left_lines(&refactoring),
        ["line 5    final-cte         the name `final` is taken: dbt S2 does not rename the CTE `b` to it"]
            .map(String::from)
    );
}

#[test]
fn final_cte_leaves_the_sql_that_one_macro_call_writes() {
    let before = "{{ orders_query() }}\n";
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "one_macro", before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 1    final-cte         the last select is written by the macro call `{{ orders_query() }}`, not in this file"]
            .map(String::from)
    );
}

#[test]
fn a_last_select_that_holds_a_jinja_block_is_wrapped_with_the_block_inside() {
    let before = "select o.order_id\nfrom {{ ref('stg_orders') }} as o\n{% if is_incremental() %}\nwhere o.order_id > 0\n{% endif %}\n";
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "in_a_block", before);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        after,
        "with final as (\n    select o.order_id\n    from {{ ref('stg_orders') }} as o\n    {% if is_incremental() %}\n    where o.order_id > 0\n    {% endif %}\n)\n\nselect * from final\n"
    );
}

#[test]
fn a_last_select_inside_a_jinja_block_is_left() {
    let before = "{% if is_incremental() %}\nselect o.order_id from {{ ref('stg_orders') }} as o where o.order_id > 0\n{% else %}\nselect o.order_id from {{ ref('stg_orders') }} as o\n{% endif %}\n";
    let (after, refactoring) = rule_of(StyleRule::FinalCte, "in_a_block", before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 2    final-cte         the last select is inside a Jinja block (`{% if … %}`), which can render another text"]
            .map(String::from)
    );
}

// ---- qualify-columns ----------------------------------------------------------------

#[test]
fn qualify_columns_writes_the_name_of_the_input_before_each_column() {
    let before = format!(
        "{STG_ORDERS}select order_id, amount, c.name\nfrom stg_orders as o\ninner join {{{{ ref('stg_customers') }}}} as c on c.customer_id = o.customer_id\nwhere amount > 0\n"
    );
    let (after, refactoring) = rule_of(StyleRule::QualifyColumns, "qualified", &before);
    assert_eq!(
        after,
        format!(
            "{STG_ORDERS}select o.order_id, o.amount, c.name\nfrom stg_orders as o\ninner join {{{{ ref('stg_customers') }}}} as c on c.customer_id = o.customer_id\nwhere o.amount > 0\n"
        )
    );
    assert!(
        refactoring.report.contains(
            "qualify-columns    3   columns have their input's name before them"
        ),
        "{}",
        refactoring.report
    );
}

#[test]
fn qualify_columns_leaves_a_column_whose_input_is_not_known_for_certain() {
    let before = format!(
        "{STG_ORDERS}select customer_id, o.order_id\nfrom stg_orders as o\ninner join {{{{ ref('stg_customers') }}}} as c on c.customer_id = o.customer_id\n"
    );
    let (after, refactoring) = rule_of(StyleRule::QualifyColumns, "ambiguous", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 5    qualify-columns   `customer_id` could come from `o` or `c`"]
            .map(String::from)
    );
}

#[test]
fn qualify_columns_leaves_a_column_inside_a_jinja_block() {
    let before = format!(
        "{STG_ORDERS}select o.order_id, c.name\nfrom stg_orders as o\ninner join {{{{ ref('stg_customers') }}}} as c on c.customer_id = o.customer_id\n{{% if is_incremental() %}}\nwhere amount > 0\n{{% endif %}}\n"
    );
    let (after, refactoring) =
        rule_of(StyleRule::QualifyColumns, "in_a_block", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 9    qualify-columns   `amount` is inside a Jinja block (`{% if … %}`), which can render another text"]
            .map(String::from)
    );
}

#[test]
fn qualify_columns_leaves_a_column_that_a_macro_writes() {
    let before = format!(
        "{STG_ORDERS}select o.order_id, {{{{ bare_name() }}}} as customer_name\nfrom stg_orders as o\ninner join {{{{ ref('stg_customers') }}}} as c on c.customer_id = o.customer_id\n"
    );
    let (after, refactoring) =
        rule_of(StyleRule::QualifyColumns, "by_a_macro", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        ["line 5    qualify-columns   `name` is written by the macro call `{{ bare_name() }}`, not in this file"]
            .map(String::from)
    );
}

#[test]
fn qualify_columns_has_nothing_to_do_in_a_select_that_reads_one_input() {
    let before = format!("{STG_ORDERS}select order_id, amount from stg_orders\n");
    let (after, refactoring) = rule_of(StyleRule::QualifyColumns, "one_input", &before);
    assert_eq!(after, before);
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
}

// ---- qualify-columns: names it cannot place for certain ----------------------------------

const BOTH_IMPORTS: &str = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_customers as (\n    select * from {{ ref('stg_customers') }}\n)";

#[test]
fn a_name_that_is_also_a_select_alias_is_left_in_order_by_group_by_and_having() {
    let before = format!(
        "{BOTH_IMPORTS}\n\nselect o.status as name, c.customer_id\nfrom stg_orders as o\ninner join stg_customers as c on c.customer_id = o.customer_id\ngroup by name, c.customer_id\nhaving name <> 'x'\norder by name\n"
    );
    let (after, refactoring) = rule_of(StyleRule::QualifyColumns, "alias_too", &before);
    assert_eq!(after, before);
    assert_eq!(
        left_lines(&refactoring),
        [
            "line 12   qualify-columns   `name` is also a name this select gives a column",
            "line 13   qualify-columns   `name` is also a name this select gives a column",
        ]
        .map(String::from)
    );
}

/// A source whose columns are not declared: dbt S2 does not know all its columns.
fn vault_with_events() -> Vault {
    vault_with_cases().with_files(&[(
        "models/raw.yml",
        "version: 2\n\nsources:\n  - name: raw\n    database: raw_events\n    schema: raw_events\n    tables:\n      - name: events\n",
    )])
}

const EVENTS: &str = "events as (\n    select * from {{ source('raw', 'events') }}\n)";

#[test]
fn a_name_is_left_when_an_input_beside_it_has_columns_that_are_not_all_known() {
    let before = format!(
        "{BOTH_IMPORTS},\n\n{EVENTS}\n\nselect o.order_id, status\nfrom stg_orders as o\ninner join events as e on e.order_id = o.order_id\n"
    );
    let vault = vault_with_events();
    let path = "models/marts/beside_events.sql";
    let vault = vault.with_files(&[(path, &before)]);
    let refactoring = refactor(
        &vault,
        path,
        &only(StyleRule::QualifyColumns, &settings_of(&style_vault())),
    );
    assert_eq!(refactoring.changes, None, "{}", refactoring.report);
    assert_eq!(
        left_lines(&refactoring),
        ["line 13   qualify-columns   the columns of `e` are not all known"]
            .map(String::from)
    );
}

#[test]
fn a_name_in_a_subquery_that_may_belong_to_the_query_around_it_is_left() {
    let before = format!(
        "{BOTH_IMPORTS},\n\n{EVENTS}\n\nselect o.order_id\nfrom stg_orders as o\nwhere exists (\n    select 1\n    from stg_customers as c\n    inner join events as e on e.order_id = c.customer_id\n    where status = 'x'\n)\nand exists (\n    select 1\n    from stg_customers as c\n    inner join stg_customers as d on d.customer_id = c.customer_id\n    where amount > 0\n)\n"
    );
    let vault = vault_with_events();
    let path = "models/marts/around_it.sql";
    let vault = vault.with_files(&[(path, &before)]);
    let refactoring = refactor(
        &vault,
        path,
        &only(StyleRule::QualifyColumns, &settings_of(&style_vault())),
    );
    assert_eq!(refactoring.changes, None, "{}", refactoring.report);
    assert_eq!(
        left_lines(&refactoring),
        ["line 19   qualify-columns   the columns of `e` are not all known"]
            .map(String::from)
    );
}

#[test]
fn the_light_bulbs_table_names_leave_the_names_qualify_columns_leaves() {
    let alias = format!(
        "{BOTH_IMPORTS}\n\nselect o.status as name, c.customer_id\nfrom stg_orders as o\ninner join stg_customers as c on c.customer_id = o.customer_id\ngroup by name, c.customer_id\nhaving name <> 'x'\norder by name\n"
    );
    let beside = format!(
        "{BOTH_IMPORTS},\n\n{EVENTS}\n\nselect o.order_id, status\nfrom stg_orders as o\ninner join events as e on e.order_id = o.order_id\n"
    );
    let around = format!(
        "{BOTH_IMPORTS},\n\n{EVENTS}\n\nselect o.order_id\nfrom stg_orders as o\nwhere exists (\n    select 1\n    from stg_customers as c\n    inner join events as e on e.order_id = c.customer_id\n    where status = 'x'\n)\n"
    );
    for (name, text, at) in [
        ("alias_bulb", &alias, "group by name"),
        ("beside_bulb", &beside, "status\nfrom"),
        ("around_bulb", &around, "status = 'x'"),
    ] {
        let path = format!("models/marts/{name}.sql");
        let vault = vault_with_events().with_files(&[(&path, text)]);
        let offset = text.find(at).expect("the place");
        let planned =
            crate::plan_qualify(&vault.world(), std::path::Path::new(&path), offset);
        assert!(planned.is_err(), "{name}: {planned:?}");
    }
}

// ---- the options of the structure rules ---------------------------------------------------

#[test]
fn qualify_columns_always_mode_qualifies_single_input_selects_and_optional_order_by() {
    let before = format!(
        "{STG_ORDERS}select order_id, amount as total\nfrom stg_orders\nwhere amount > 0\ngroup by order_id, amount\norder by amount, total\n"
    );
    let default = settings_of(&style_vault());
    let (after, refactoring) =
        run_rule(StyleRule::QualifyColumns, "one_input", &before, &default);
    assert_eq!(after, before);
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);

    let always = with_options(default.clone(), |settings| {
        settings.qualify_columns.scope = QualifyScope::Always;
    });
    let (after, refactoring) =
        run_rule(StyleRule::QualifyColumns, "one_input", &before, &always);
    assert_eq!(
        after,
        format!(
            "{STG_ORDERS}select stg_orders.order_id, stg_orders.amount as total\nfrom stg_orders\nwhere stg_orders.amount > 0\ngroup by stg_orders.order_id, stg_orders.amount\norder by amount, total\n"
        ),
        "{}",
        refactoring.report
    );

    let with_order_by = with_options(default, |settings| {
        settings.qualify_columns = QualifySettings {
            scope: QualifyScope::Always,
            order_by: QualifyOrderBy::Qualify,
        };
    });
    let (after, refactoring) = run_rule(
        StyleRule::QualifyColumns,
        "one_input",
        &before,
        &with_order_by,
    );
    assert_eq!(
        after,
        format!(
            "{STG_ORDERS}select stg_orders.order_id, stg_orders.amount as total\nfrom stg_orders\nwhere stg_orders.amount > 0\ngroup by stg_orders.order_id, stg_orders.amount\norder by stg_orders.amount, total\n"
        ),
        "{}",
        refactoring.report
    );
    // Two inputs: the order by of a select is no concern of the default.
    let joined = format!(
        "{BOTH_IMPORTS}\n\nselect o.order_id, c.customer_id\nfrom stg_orders as o\ninner join stg_customers as c on c.customer_id = o.customer_id\norder by order_id\n"
    );
    let (after, _) = run_rule(
        StyleRule::QualifyColumns,
        "joined_order_by",
        &joined,
        &settings_of(&style_vault()),
    );
    assert_eq!(after, joined);
}

#[test]
fn final_cte_with_ctes_mode_skips_models_without_ctes() {
    let plain = "select order_id from {{ ref('stg_orders') }}\n";
    let default = settings_of(&style_vault());
    let (after, refactoring) =
        run_rule(StyleRule::FinalCte, "no_ctes", plain, &default);
    assert_eq!(refactoring.outcome, FileOutcome::Changes);
    assert!(after.contains("final as ("), "{after}");

    let with_ctes = with_options(default, |settings| {
        settings.final_cte_when = FinalCteWhen::WithCtes;
    });
    let (after, refactoring) =
        run_rule(StyleRule::FinalCte, "no_ctes", plain, &with_ctes);
    assert_eq!(after, plain);
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);

    let has_one = format!("{STG_ORDERS}select order_id from stg_orders\n");
    let (after, refactoring) =
        run_rule(StyleRule::FinalCte, "one_cte", &has_one, &with_ctes);
    assert_eq!(refactoring.outcome, FileOutcome::Changes);
    assert!(after.contains("final as ("), "{after}");
}

#[test]
fn the_layout_the_project_sets_wins_over_the_indent_and_commas_of_the_file() {
    let before = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n)\n\nselect order_id\nfrom stg_orders\n";
    let default = settings_of(&style_vault());
    let (after, _) = run_rule(StyleRule::FinalCte, "layout", before, &default);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nfinal as (\n    select order_id\n    from stg_orders\n)\n\nselect * from final\n"
    );
    let two_spaces_leading = with_options(default, |settings| {
        settings.layout = LayoutSettings {
            indent: IndentPreference::Spaces(2),
            commas: CommaPreference::Leading,
        };
    });
    let (after, refactoring) =
        run_rule(StyleRule::FinalCte, "layout", before, &two_spaces_leading);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n)\n\n, final as (\n  select order_id\n  from stg_orders\n)\n\nselect * from final\n",
        "{}",
        refactoring.report
    );
}
