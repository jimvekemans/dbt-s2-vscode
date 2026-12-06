//! The type of each output column, from the declared types of what it reads.

use std::time::{Duration, Instant};

use s2_catalog::{Catalog, Column, DatabaseName, RelationSchema};
use s2_sql::parse_with_cursor_marker;
use s2_types::WhyNot;

use crate::*;

/// Each column is `name type`, or a bare `name` when it has no type.
fn typed_catalog(relations: &[(&str, &[&str])]) -> Catalog {
    let mut catalog = Catalog::new();
    for (name, columns) in relations {
        let (database, table) = name.split_once('.').unwrap();
        let columns = columns
            .iter()
            .map(|column| match column.split_once(' ') {
                Some((name, data_type)) => Column {
                    name: name.to_string(),
                    data_type: Some(data_type.to_string()),
                },
                None => Column::named(column),
            })
            .collect();
        let key = RelationKey::new(database, table);
        catalog.update_or_create_relation(key, RelationSchema::declared(columns));
    }
    catalog
}

const RELATIONS: &[(&str, &[&str])] = &[
    (
        "raw.t",
        &[
            "k char(32)",
            "amount decimal(18,2)",
            "order_ts datetime(6)",
            "name varchar(40)",
        ],
    ),
    (
        "raw.u",
        &["k char(32)", "amount decimal(10,2)", "name varchar(10)"],
    ),
    ("raw.v", &["x", "y int"]),
];

fn trace_typed(sql: &str) -> QueryLineage {
    let catalog = typed_catalog(RELATIONS);
    let parsed = s2_sql::parse_statements(sql);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let query = s2_sql::find_model_query(&parsed).unwrap();
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("dw".to_string()),
        model: None,
        injected_models: &[],
    };
    trace_query(query, &parsed.text, &context)
}

/// `name type` per output, `name` alone when it has none.
fn render_types(sql: &str) -> Vec<String> {
    trace_typed(sql)
        .outputs
        .iter()
        .map(|output| match &output.data_type {
            Some(data_type) => format!("{} {data_type}", output.name),
            None => output.name.clone(),
        })
        .collect()
}

fn reasons(sql: &str) -> Vec<Option<WhyNot>> {
    trace_typed(sql)
        .outputs
        .iter()
        .map(|output| output.type_not_known)
        .collect()
}

#[test]
fn a_copy_keeps_its_type_through_ctes_and_subqueries() {
    let sql = "with a as (select amount, k as key_copy from raw.t),
b as (select * from (select x.amount as amt, key_copy from a as x) as d)
select b.amt, key_copy, (amt) as again from b";
    assert_eq!(
        render_types(sql),
        [
            "amt decimal(18,2)",
            "key_copy char(32)",
            "again decimal(18,2)"
        ]
    );
    assert_eq!(
        trace_typed(sql).schema.columns[0].data_type.as_deref(),
        Some("decimal(18,2)")
    );
}

#[test]
fn a_copy_keeps_the_spelling_it_was_declared_with() {
    let catalog = typed_catalog(&[("raw.w", &["id BIGINT(20)", "code Enum('a','b')"])]);
    let parsed = s2_sql::parse_statements("select id, code from raw.w");
    let query = s2_sql::find_model_query(&parsed).unwrap();
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("dw".to_string()),
        model: None,
        injected_models: &[],
    };
    let lineage = trace_query(query, &parsed.text, &context);
    let types: Vec<Option<&str>> = lineage
        .outputs
        .iter()
        .map(|output| output.data_type.as_deref())
        .collect();
    assert_eq!(types, [Some("BIGINT(20)"), Some("Enum('a','b')")]);
}

#[test]
fn a_cast_has_the_type_it_casts_to() {
    let sql = "select cast(amount as decimal(10,2)) as a, amount :> bigint as b,
k !:> varchar(10) as c, cast(amount as char(10)) as d, (amount + 1) :> int as e,
missing :> datetime(6) as f, amount :> mediumint as g, cast(amount as double) as h
from raw.t";
    assert_eq!(
        render_types(sql),
        [
            "a decimal(10,2)",
            "b bigint",
            "c varchar(10)",
            "d varchar(10)",
            "e int",
            "f datetime(6)",
            "g",
            "h"
        ]
    );
    let lineage = trace_typed(sql);
    assert_eq!(lineage.outputs[1].transform, Transform::Cast);
    let why = &reasons(sql)[6..];
    assert_eq!(
        why,
        [
            Some(WhyNot::CastTargetNotMeasured),
            Some(WhyNot::CastTargetNotMeasured)
        ]
    );
}

#[test]
fn an_aggregate_has_the_measured_type() {
    let sql = "select sum(amount) as total, count(*) as n, count(distinct k) as keys,
max(order_ts) as last_ts, avg(amount) as mean, min(name) as first_name,
max(case when amount > 0 then order_ts end) as last_paid
from raw.t group by k";
    assert_eq!(
        render_types(sql),
        [
            "total decimal(40,2)",
            "n bigint",
            "keys bigint",
            "last_ts datetime(6)",
            "mean decimal(22,6)",
            "first_name varchar(40)",
            "last_paid datetime(6)"
        ]
    );
}

#[test]
fn a_window_function_has_the_measured_type() {
    let sql = "select row_number() over (partition by k order by order_ts) as rn,
rank() over (order by amount) as r, sum(amount) over (partition by k) as running,
lag(amount) over (order by order_ts) as previous, min(amount) over () as low
from raw.t";
    assert_eq!(
        render_types(sql),
        [
            "rn bigint",
            "r bigint",
            "running decimal(40,2)",
            "previous decimal(18,2)",
            "low"
        ]
    );
    assert_eq!(reasons(sql)[4], Some(WhyNot::WindowNotMeasured));
}

#[test]
fn a_case_has_a_type_when_its_branches_agree() {
    let sql = "select case when amount > 0 then amount else amount end as same,
case when amount > 0 then amount end as no_else,
case k when 'a' then name else name end as simple,
case when amount > 0 then amount else 0 end as differ
from raw.t";
    assert_eq!(
        render_types(sql),
        [
            "same decimal(18,2)",
            "no_else decimal(18,2)",
            "simple varchar(40)",
            "differ"
        ]
    );
    assert_eq!(reasons(sql)[3], Some(WhyNot::BranchesDiffer));
}

#[test]
fn a_scalar_function_arithmetic_and_a_literal_have_what_s2_types_says() {
    let sql =
        "select coalesce(amount, amount) as kept, coalesce(name, 'none') as mixed,
amount + amount as added, amount * 2 as doubled, md5(name) as hashed,
1 as one, 'a' as text, null as nothing, 1.5 as decimal_literal
from raw.t";
    assert_eq!(
        render_types(sql),
        [
            "kept decimal(18,2)",
            "mixed",
            "added decimal(19,2)",
            "doubled",
            "hashed varchar(32)",
            "one bigint",
            "text longtext",
            "nothing",
            "decimal_literal"
        ]
    );
    let why = reasons(sql);
    assert_eq!(why[1], Some(WhyNot::ArgumentsNotMeasured));
    assert_eq!(why[7], Some(WhyNot::LiteralNotMeasured));
}

#[test]
fn a_union_has_a_type_only_when_its_branches_agree() {
    let sql = "select k, amount, name from raw.t
union all
select k, amount, name from raw.u";
    assert_eq!(render_types(sql), ["k char(32)", "amount", "name"]);
    assert_eq!(reasons(sql)[1], Some(WhyNot::BranchesDiffer));

    let three = "select k, name from raw.u
union
select k, name from raw.u
union all
select k, x from raw.v join raw.u using (k)";
    assert_eq!(render_types(three), ["k", "name"]);

    let agreeing = "select k, amount from raw.u union select k, amount from raw.u";
    assert_eq!(
        render_types(agreeing),
        ["k char(32)", "amount decimal(10,2)"]
    );
    let except = "select k, amount from raw.u except select k, amount from raw.t";
    assert_eq!(render_types(except), ["k char(32)", "amount"]);
}

#[test]
fn a_star_keeps_each_columns_type() {
    let sql = "with s as (select k, sum(amount) as total from raw.t group by k)
select s.*, u.name, x.* from s join raw.u u on u.k = s.k join raw.v x on x.y = 1";
    assert_eq!(
        render_types(sql),
        [
            "k char(32)",
            "total decimal(40,2)",
            "name varchar(10)",
            "x",
            "y int"
        ]
    );
    assert_eq!(
        render_types("select * from raw.u"),
        ["k char(32)", "amount decimal(10,2)", "name varchar(10)"]
    );
}

#[test]
fn a_column_computed_from_an_untyped_one_has_no_type() {
    let sql = "with c as (select x + y as z, y from raw.v)
select v.x, sum(v.x) as total, v.x + v.y as added, coalesce(v.x, v.x) as kept,
max(case when v.y = 1 then v.x end) as m, c.z, c.z * 2 as w, c.y
from raw.v join c on c.y = v.y
group by v.x, c.z, c.y";
    assert_eq!(
        render_types(sql),
        ["x", "total", "added", "kept", "m", "z", "w", "y int"]
    );
    let why = reasons(sql);
    assert_eq!(why[0], Some(WhyNot::ColumnTypeNotKnown));
    assert_eq!(why[1], Some(WhyNot::ArgumentNotKnown));
    assert_eq!(why[5], Some(WhyNot::ArgumentNotKnown));

    let open = render_types("select s.a, sum(s.a) as total from raw.stream as s");
    assert_eq!(open, ["a", "total"]);
}

#[test]
fn an_unmeasured_function_gives_no_type() {
    let sql = "select reverse(name) as r, no_such_function(amount) as f,
sum(name) as s, round(amount, 5) as rd, now(3) as n, db.fn(amount) as q
from raw.t";
    assert_eq!(render_types(sql), ["r", "f", "s", "rd", "n", "q"]);
    assert_eq!(
        reasons(sql),
        [
            Some(WhyNot::NoRuleForFunction),
            Some(WhyNot::NotAFunction),
            Some(WhyNot::ArgumentsNotMeasured),
            Some(WhyNot::ArgumentsNotMeasured),
            Some(WhyNot::ArgumentsNotMeasured),
            Some(WhyNot::NotAFunction),
        ]
    );
}

#[test]
fn a_name_the_scope_does_not_resolve_has_no_type() {
    let sql = "select missing, missing + 1 as m, t.missing as q, nope.amount as r,
a.b.c.d as deep, k
from raw.t as t join raw.u as u on u.k = t.k";
    assert_eq!(render_types(sql), ["missing", "m", "q", "r", "deep", "k"]);
    let alias = "select amount as total, total + total as twice from raw.t";
    assert_eq!(
        render_types(alias),
        ["total decimal(18,2)", "twice decimal(19,2)"]
    );
}

#[test]
fn the_columns_a_cursor_sees_carry_their_types() {
    let text = "with s as (select k, sum(amount) as total, count(*) as n from raw.t group by k)
select ▮ from s";
    let cursor = text.find('▮').unwrap();
    let sql = text.replacen('▮', "", 1);
    let catalog = typed_catalog(RELATIONS);
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("dw".into()),
        model: None,
        injected_models: &[],
    };
    let visible =
        gather_visible_names(&parse_with_cursor_marker(&sql, cursor), &context);
    let types: Vec<(&str, Option<&str>)> = visible.inputs[0]
        .columns
        .iter()
        .map(|column| (column.name.as_str(), column.data_type.as_deref()))
        .collect();
    assert_eq!(
        types,
        [
            ("k", Some("char(32)")),
            ("total", Some("decimal(40,2)")),
            ("n", Some("bigint"))
        ]
    );
    assert_eq!(
        visible.ctes[0].columns[1].data_type.as_deref(),
        Some("decimal(40,2)")
    );
}

const SWEPT: &str = "with customers as (
    select * from raw.t
),
joined as (
    select
        customers.k,
        customers.name,
        u.amount :> decimal(12,2) as converted,
        row_number() over (partition by customers.k order by customers.order_ts desc) as order_rank,
        case when u.name is null then 'none' else u.name end as label
    from customers
    left join raw.u as u on u.k = customers.k
)
select k, count(*) as n, sum(converted) as total,
    max(case when order_rank = 1 then label end) as last_label
from joined
group by k
union all
select k, 1, amount, name from raw.u
order by 1";

#[test]
fn every_prefix_of_a_model_traces_types_without_panic() {
    let started = Instant::now();
    let catalog = typed_catalog(RELATIONS);
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("dw".into()),
        model: None,
        injected_models: &[],
    };
    let mut traced = 0;
    for (end, _) in SWEPT.char_indices().skip(1) {
        let prefix = &SWEPT[..end];
        let parsed = s2_sql::parse_statements(prefix);
        if let Some(query) = s2_sql::find_model_query(&parsed) {
            let _ = trace_query(query, &parsed.text, &context);
            traced += 1;
        }
        let _ = gather_visible_names(&parse_with_cursor_marker(SWEPT, end), &context);
    }
    assert!(traced > 10, "{traced}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}
