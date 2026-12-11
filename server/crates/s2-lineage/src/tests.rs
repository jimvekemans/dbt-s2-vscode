mod golden;
mod shape;
mod typing;
mod visible;

use s2_catalog::{Catalog, Column, ColumnOrder, Completeness, DatabaseName};

use super::*;

pub(crate) fn render_input(input: &ColumnInput) -> String {
    let mut notes = Vec::new();
    if input.role == InputRole::Condition {
        notes.push("condition");
    }
    match input.confidence {
        Confidence::Certain => {}
        Confidence::ThroughUnknownColumns => notes.push("through unknown columns"),
        Confidence::Ambiguous => notes.push("ambiguous"),
    }
    let column = render_column(&input.column);
    match notes.is_empty() {
        true => column,
        false => format!("{column} ({})", notes.join(", ")),
    }
}

pub(crate) fn render_column(column: &BaseColumn) -> String {
    format!("{}.{}", render_key(&column.relation), column.column)
}

pub(crate) fn render_key(key: &RelationKey) -> String {
    format!("{}.{}", key.database, key.table)
}

fn catalog(relations: &[(&str, &[&str])]) -> Catalog {
    let mut catalog = Catalog::new();
    for (name, columns) in relations {
        let (database, table) = name.split_once('.').unwrap();
        let columns = columns.iter().map(|column| Column::named(column)).collect();
        let schema = RelationSchema::inferred(columns, Completeness::Closed);
        catalog.update_or_create_relation(RelationKey::new(database, table), schema);
    }
    catalog
}

fn trace_with(sql: &str, catalog: &Catalog) -> QueryLineage {
    let parsed = s2_sql::parse_statements(sql);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let query = s2_sql::find_model_query(&parsed).unwrap();
    let context = LineageContext {
        schemas: catalog,
        default_database: DatabaseName("dw".to_string()),
        model: None,
        injected_models: &[],
    };
    trace_query(query, &parsed.text, &context)
}

fn trace(sql: &str, relations: &[(&str, &[&str])]) -> QueryLineage {
    trace_with(sql, &catalog(relations))
}

fn output<'a>(lineage: &'a QueryLineage, name: &str) -> &'a OutputColumn {
    lineage
        .outputs
        .iter()
        .find(|output| output.name == name)
        .unwrap_or_else(|| panic!("no output `{name}` in {:#?}", lineage.outputs))
}

fn inputs(lineage: &QueryLineage, name: &str) -> Vec<String> {
    let mut rendered: Vec<String> = output(lineage, name)
        .inputs
        .iter()
        .map(render_input)
        .collect();
    rendered.sort();
    rendered
}

fn names(lineage: &QueryLineage) -> Vec<&str> {
    lineage
        .outputs
        .iter()
        .map(|output| output.name.as_str())
        .collect()
}

fn usages(lineage: &QueryLineage) -> Vec<String> {
    let mut rendered: Vec<String> = lineage
        .row_dependencies
        .iter()
        .map(|usage| format!("{:?} {}", usage.role, render_column(&usage.column)))
        .collect();
    rendered.sort();
    rendered
}

fn issue_kinds(lineage: &QueryLineage) -> Vec<IssueKind> {
    lineage.issues.iter().map(|issue| issue.kind).collect()
}

#[test]
fn copies_columns_through_a_cte_chain() {
    let lineage = trace(
        "with a as (select id, name from raw.t), \
         b as (select id, name as label from a) \
         select id, label from b",
        &[("raw.t", &["id", "name"])],
    );
    assert_eq!(inputs(&lineage, "id"), ["raw.t.id"]);
    assert_eq!(output(&lineage, "id").transform, Transform::Copied);
    assert_eq!(inputs(&lineage, "label"), ["raw.t.name"]);
    assert_eq!(output(&lineage, "label").transform, Transform::Renamed);
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn expands_star_in_declared_order() {
    let lineage = trace("select * from raw.t", &[("raw.t", &["c", "a", "b"])]);
    assert_eq!(names(&lineage), ["c", "a", "b"]);
    let schema_names: Vec<&str> = lineage
        .schema
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(schema_names, ["c", "a", "b"]);
    assert_eq!(lineage.schema.completeness, Completeness::Closed);
}

#[test]
fn expands_qualified_star_only_for_that_alias() {
    let lineage = trace(
        "select y.* from raw.x x join raw.y y on y.k = x.k",
        &[("raw.x", &["k", "a"]), ("raw.y", &["k", "b"])],
    );
    assert_eq!(names(&lineage), ["k", "b"]);
    assert_eq!(inputs(&lineage, "k"), ["raw.y.k"]);
}

#[test]
fn passes_unknown_column_through_an_open_star() {
    let mut catalog = Catalog::new();
    catalog.update_or_create_relation(
        RelationKey::new("raw", "o"),
        RelationSchema::open(),
    );
    let lineage = trace_with(
        "with c as (select * from raw.o) select c.anything from c",
        &catalog,
    );
    assert_eq!(
        inputs(&lineage, "anything"),
        ["raw.o.anything (through unknown columns)"]
    );
    let lineage =
        trace_with("with c as (select * from raw.o) select * from c", &catalog);
    assert_eq!(lineage.schema.completeness, Completeness::Open);
    assert_eq!(
        lineage.schema.unknown_columns_from,
        [RelationKey::new("raw", "o")]
    );
}

#[test]
fn reports_ambiguous_column_when_two_relations_have_it() {
    let lineage = trace(
        "select v from raw.x x join raw.y y on y.k = x.k",
        &[("raw.x", &["k", "v"]), ("raw.y", &["k", "v"])],
    );
    assert_eq!(
        inputs(&lineage, "v"),
        ["raw.x.v (ambiguous)", "raw.y.v (ambiguous)"]
    );
    assert_eq!(issue_kinds(&lineage), [IssueKind::AmbiguousColumn]);
}

#[test]
fn aligns_union_branches_by_position() {
    let lineage = trace(
        "select a, b from raw.x union all select d, c from raw.y",
        &[("raw.x", &["a", "b"]), ("raw.y", &["c", "d"])],
    );
    assert_eq!(names(&lineage), ["a", "b"]);
    assert_eq!(inputs(&lineage, "a"), ["raw.x.a", "raw.y.d"]);
    assert_eq!(inputs(&lineage, "b"), ["raw.x.b", "raw.y.c"]);
}

#[test]
fn aligns_union_by_name_when_column_order_is_untrusted() {
    let mut catalog = catalog(&[("raw.x", &["a", "b"])]);
    let declared =
        RelationSchema::declared(vec![Column::named("b"), Column::named("a")]);
    catalog.update_or_create_relation(RelationKey::new("raw", "y"), declared);
    let lineage = trace_with(
        "select a, b from raw.x union all select * from raw.y",
        &catalog,
    );
    assert_eq!(inputs(&lineage, "a"), ["raw.x.a", "raw.y.a"]);
    assert_eq!(inputs(&lineage, "b"), ["raw.x.b", "raw.y.b"]);
    assert_eq!(issue_kinds(&lineage), [IssueKind::UnionAlignedByName]);
}

#[test]
fn marks_aggregates_and_window_functions() {
    let lineage = trace(
        "select k, count(*) as n, sum(v) as total, \
         rank() over (order by v) as position, \
         max(v) over (partition by k) as top, \
         v + 1 as next_v, 42 as answer \
         from raw.t group by k",
        &[("raw.t", &["k", "v"])],
    );
    let transform = |name| output(&lineage, name).transform;
    assert_eq!(transform("k"), Transform::Copied);
    assert_eq!(transform("n"), Transform::Aggregated);
    assert!(output(&lineage, "n").inputs.is_empty());
    assert_eq!(transform("total"), Transform::Aggregated);
    assert_eq!(transform("position"), Transform::Windowed);
    assert_eq!(transform("top"), Transform::Windowed);
    assert_eq!(transform("next_v"), Transform::Computed);
    assert_eq!(transform("answer"), Transform::Constant);
    assert_eq!(lineage.relations_read.len(), 1);
}

#[test]
fn records_join_keys_and_filters_as_row_dependencies() {
    let lineage = trace(
        "select x.a from raw.x x left join raw.y y on y.k = x.k \
         where y.flag = 1 group by x.a order by x.a limit 5",
        &[("raw.x", &["k", "a"]), ("raw.y", &["k", "flag"])],
    );
    assert_eq!(
        usages(&lineage),
        [
            "Filter raw.y.flag",
            "GroupKey raw.x.a",
            "JoinKey raw.x.k",
            "JoinKey raw.y.k",
            "SortKey raw.x.a",
        ]
    );
    assert_eq!(inputs(&lineage, "a"), ["raw.x.a"]);
}

#[test]
fn resolves_correlated_subquery_from_outer_scope() {
    let lineage = trace(
        "select x.a, (select max(y.v) from raw.y y where y.k = x.k) as top \
         from raw.x x",
        &[("raw.x", &["k", "a"]), ("raw.y", &["k", "v"])],
    );
    assert_eq!(
        inputs(&lineage, "top"),
        ["raw.x.k (condition)", "raw.y.k (condition)", "raw.y.v"]
    );
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn treats_double_colon_as_json_access() {
    let lineage = trace(
        "select doc::name as person, doc::$city as city, doc::%age as age from raw.t",
        &[("raw.t", &["doc"])],
    );
    for name in ["person", "city", "age"] {
        assert_eq!(inputs(&lineage, name), ["raw.t.doc"]);
        assert_eq!(output(&lineage, name).transform, Transform::Computed);
    }
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn merges_using_columns() {
    let relations: &[(&str, &[&str])] =
        &[("raw.x", &["k", "a"]), ("raw.y", &["k", "b"])];
    let lineage = trace(
        "select k, x.a, b from raw.x x join raw.y y using (k)",
        relations,
    );
    assert_eq!(inputs(&lineage, "k"), ["raw.x.k", "raw.y.k"]);
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
    assert_eq!(usages(&lineage), ["JoinKey raw.x.k", "JoinKey raw.y.k"]);
    let lineage = trace("select * from raw.x x join raw.y y using (k)", relations);
    assert_eq!(names(&lineage), ["k", "a", "b"]);
}

#[test]
fn keeps_going_after_unsupported_syntax() {
    let lineage = trace(
        "select t.a, q.b, m.c from raw.t t \
         join one.two.three q on q.k = t.a \
         join raw.missing m on m.k = t.a",
        &[("raw.t", &["a"])],
    );
    assert_eq!(names(&lineage), ["a", "b", "c"]);
    assert_eq!(inputs(&lineage, "a"), ["raw.t.a"]);
    assert!(output(&lineage, "b").inputs.is_empty());
    assert_eq!(
        inputs(&lineage, "c"),
        ["raw.missing.c (through unknown columns)"]
    );
    let kinds = issue_kinds(&lineage);
    assert!(kinds.contains(&IssueKind::UnsupportedSyntax), "{kinds:?}");
    assert!(kinds.contains(&IssueKind::UnknownRelation), "{kinds:?}");
}

#[test]
fn marks_window_partition_and_case_conditions_as_condition_inputs() {
    let lineage = trace(
        "select case when s = 'x' then a else b end as picked, \
         sum(a) over (partition by k order by ts) as running \
         from raw.t",
        &[("raw.t", &["a", "b", "s", "k", "ts"])],
    );
    assert_eq!(
        inputs(&lineage, "picked"),
        ["raw.t.a", "raw.t.b", "raw.t.s (condition)"]
    );
    assert_eq!(
        inputs(&lineage, "running"),
        ["raw.t.a", "raw.t.k (condition)", "raw.t.ts (condition)"]
    );
}

#[test]
fn table_function_reads_columns_of_relations_to_its_left() {
    let lineage = trace(
        "select t.id, j.table_col as item, s.table_col as tag \
         from raw.t t join table(json_to_array(t.items)) j, \
         table(split(t.tags, ',')) s",
        &[("raw.t", &["id", "items", "tags"])],
    );
    assert_eq!(inputs(&lineage, "item"), ["raw.t.items"]);
    assert_eq!(inputs(&lineage, "tag"), ["raw.t.tags"]);
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn seeds_recursive_cte_from_its_anchor() {
    let lineage = trace(
        "with recursive r as ( \
           select id, name as trail from raw.n where parent is null \
           union all \
           select n.id, concat(r.trail, '>', n.name) from raw.n n join r on r.id = n.parent \
         ) select id, trail from r",
        &[("raw.n", &["id", "parent", "name"])],
    );
    assert_eq!(inputs(&lineage, "id"), ["raw.n.id"]);
    assert_eq!(inputs(&lineage, "trail"), ["raw.n.name"]);
    assert_eq!(output(&lineage, "trail").transform, Transform::Computed);
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
    assert_eq!(
        usages(&lineage),
        [
            "Filter raw.n.parent",
            "JoinKey raw.n.id",
            "JoinKey raw.n.parent"
        ]
    );
}

#[test]
fn output_schema_records_types_from_outermost_casts() {
    let lineage = trace(
        "with c as (select a :> int as a, b from raw.t) select a, b from c",
        &[("raw.t", &["a", "b"])],
    );
    let types: Vec<Option<&str>> = lineage
        .schema
        .columns
        .iter()
        .map(|column| column.data_type.as_deref())
        .collect();
    assert_eq!(types, [Some("int"), None]);
    assert_eq!(output(&lineage, "a").transform, Transform::Cast);
    assert_eq!(lineage.schema.order, ColumnOrder::Trusted);
}

#[test]
fn records_reading_its_own_relation() {
    let catalog = catalog(&[("dw.m", &["id"]), ("raw.t", &["id"])]);
    let parsed = s2_sql::parse_statements(
        "select id from raw.t where id > (select max(id) from m)",
    );
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("dw".to_string()),
        model: Some(RelationKey::new("dw", "m")),
        injected_models: &[],
    };
    let lineage = trace_query(
        s2_sql::find_model_query(&parsed).unwrap(),
        &parsed.text,
        &context,
    );
    let reads: Vec<(String, ReadKind)> = lineage
        .relations_read
        .iter()
        .map(|read| (render_key(&read.relation), read.kind))
        .collect();
    assert_eq!(
        reads,
        [
            ("raw.t".to_string(), ReadKind::Upstream),
            ("dw.m".to_string(), ReadKind::OwnRelation)
        ]
    );
}

#[test]
fn resolves_an_earlier_select_alias_when_no_input_column_has_the_name() {
    let lineage = trace(
        "select a as first_a, max(first_a) as top, b as a, a as again from raw.t",
        &[("raw.t", &["a", "b"])],
    );
    assert_eq!(inputs(&lineage, "top"), ["raw.t.a"]);
    assert_eq!(inputs(&lineage, "again"), ["raw.t.a"]);
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn skips_the_unit_word_of_timestampdiff() {
    let lineage = trace(
        "select timestampdiff(second, started_at, ended_at) as seconds from raw.t",
        &[("raw.t", &["started_at", "ended_at"])],
    );
    assert_eq!(
        inputs(&lineage, "seconds"),
        ["raw.t.ended_at", "raw.t.started_at"]
    );
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn order_by_prefers_a_select_item_over_ambiguous_input_columns() {
    let lineage = trace(
        "select x.k, x.v from raw.x x join raw.y y on y.k = x.k order by k limit 3",
        &[("raw.x", &["k", "v"]), ("raw.y", &["k"])],
    );
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
    assert!(usages(&lineage).contains(&"SortKey raw.x.k".to_string()));
}

#[test]
fn reports_duplicate_names_only_where_the_names_are_used() {
    let lineage = trace(
        "select a, b from raw.t union all select 1, 1 from raw.t",
        &[("raw.t", &["a", "b"])],
    );
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
    let lineage = trace(
        "with c as (select a, a from raw.t) select 1 as one from c",
        &[("raw.t", &["a", "b"])],
    );
    assert_eq!(issue_kinds(&lineage), [IssueKind::DuplicateOutputName]);
}

#[test]
fn injected_model_cte_reads_as_the_model_relation() {
    let catalog = catalog(&[("dw.names", &["id", "name"]), ("raw.t", &["id"])]);
    let parsed = s2_sql::parse_statements(
        "with __dbt__cte__names as (select id, upper(n) as name from raw.t) \
         select n.name from __DBT__CTE__names as n",
    );
    let injected = [InjectedModel {
        cte_name: "__dbt__cte__names".to_string(),
        relation: RelationKey::new("dw", "names"),
    }];
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("dw".to_string()),
        model: None,
        injected_models: &injected,
    };
    let lineage = trace_query(
        s2_sql::find_model_query(&parsed).unwrap(),
        &parsed.text,
        &context,
    );
    let inputs: Vec<String> = output(&lineage, "name")
        .inputs
        .iter()
        .map(render_input)
        .collect();
    assert_eq!(inputs, ["dw.names.name"]);
    assert_eq!(output(&lineage, "name").transform, Transform::Copied);
    let reads: Vec<String> = lineage
        .relations_read
        .iter()
        .map(|read| render_key(&read.relation))
        .collect();
    assert_eq!(reads, ["dw.names"]);
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn where_falls_back_to_a_select_alias_when_no_column_has_the_name() {
    let lineage = trace(
        "select code as short_code, label from dw.t \
         where short_code <> 'x' and label is not null",
        &[("dw.t", &["code", "label", "short_code_unused"])],
    );
    let filters: Vec<String> = lineage
        .row_dependencies
        .iter()
        .map(|usage| render_column(&usage.column))
        .collect();
    assert_eq!(filters, ["dw.t.code", "dw.t.label"]);
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);

    let column_wins = trace(
        "select code as label from dw.t where label is not null",
        &[("dw.t", &["code", "label"])],
    );
    let filter = &column_wins.row_dependencies[0];
    assert_eq!(render_column(&filter.column), "dw.t.label");
}

// The tests below state rules measured on SingleStore 10.10 (fixtures/oracle_probe).

#[test]
fn names_unaliased_items_as_singlestore_does() {
    let lineage = trace(
        "select l.code, `Mixed`, upper(code), Upper( code ), qty+1, \
         code :> varchar(10), 'a literal', \"dq\", 'it''s', 42, 1.50, -7, null, true, \
         (qty), ( qty + 2 ), +id, (-1), qty /* inline */ - 1, /* lead */ qty * 3, \
         qty * 4 -- trailing\n, case\n  when qty > 5 then 'x'\n  else 'y'\nend \
         from dw.t as l",
        &[("dw.t", &["id", "code", "qty", "Mixed"])],
    );
    assert_eq!(
        names(&lineage),
        [
            "code",
            "Mixed",
            "upper(code)",
            "Upper( code )",
            "qty+1",
            "code :> varchar(10)",
            "a literal",
            "dq",
            "it's",
            "42",
            "1.50",
            "-7",
            "NULL",
            "TRUE",
            "qty",
            "( qty + 2 )",
            "id",
            "(-1)",
            "qty /* inline */ - 1",
            "qty * 3",
            "qty * 4 -- trailing",
            "case\n  when qty > 5 then 'x'\n  else 'y'\nend",
        ]
    );
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
}

#[test]
fn a_word_before_a_string_is_a_column_with_that_string_as_its_alias() {
    let relations: &[(&str, &[&str])] = &[("dw.t", &["id", "date", "n", "_utf8mb4"])];
    let lineage = trace(
        "select id, date '2026-01-01', n'nat', N 'label', _utf8mb4'u', _binary 'b' \
         from dw.t",
        relations,
    );
    assert_eq!(
        names(&lineage),
        ["id", "2026-01-01", "nat", "label", "u", "_binary 'b'"]
    );
    assert_eq!(inputs(&lineage, "2026-01-01"), ["dw.t.date"]);
    assert_eq!(inputs(&lineage, "nat"), ["dw.t.n"]);
    assert_eq!(inputs(&lineage, "label"), ["dw.t.n"]);
    assert_eq!(inputs(&lineage, "u"), ["dw.t._utf8mb4"]);
    assert!(inputs(&lineage, "_binary 'b'").is_empty());
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
    let missing = trace("select date '2026-01-01' from dw.t", &[("dw.t", &["id"])]);
    assert_eq!(issue_kinds(&missing), [IssueKind::UnknownColumn]);
}

#[test]
fn names_after_select_modifiers_and_cuts_long_names_at_256_bytes() {
    let long_literal = "é".repeat(200);
    let sql = format!(
        "select with (materialize = off) distinct -qty, concat(code, '{long_literal}') \
         from dw.t"
    );
    let lineage = trace(&sql, &[("dw.t", &["code", "qty"])]);
    let long_name = format!("concat(code, '{long_literal}')");
    let mut cut = 256;
    while !long_name.is_char_boundary(cut) {
        cut -= 1;
    }
    assert_eq!(names(&lineage), ["-qty", &long_name[..cut]]);
}

#[test]
fn using_columns_come_first_in_the_first_relation_order_and_names() {
    let relations: &[(&str, &[&str])] =
        &[("dw.x", &["k1", "a", "K2"]), ("dw.y", &["k2", "b", "k1"])];
    let inner = trace("select * from dw.x join dw.y using (k2, K1)", relations);
    assert_eq!(names(&inner), ["k1", "K2", "a", "b"]);
    let right = trace(
        "select * from dw.x right join dw.y using (k2, K1)",
        relations,
    );
    assert_eq!(names(&right), ["k2", "k1", "b", "a"]);
    let natural = trace("select * from dw.y natural join dw.x", relations);
    assert_eq!(names(&natural), ["k2", "k1", "b", "a"]);
    let on = trace(
        "select * from dw.x right join dw.y on x.k1 = y.k1",
        &[("dw.x", &["k1", "a"]), ("dw.y", &["k1_ref", "b"])],
    );
    assert_eq!(names(&on), ["k1", "a", "k1_ref", "b"]);
}

#[test]
fn chained_using_joins_reorder_by_the_joined_result() {
    let lineage = trace(
        "select * from dw.x join dw.y using (c) join dw.z using (d, a)",
        &[
            ("dw.x", &["a", "b", "c"]),
            ("dw.y", &["c", "d"]),
            ("dw.z", &["d", "a", "e"]),
        ],
    );
    assert_eq!(names(&lineage), ["a", "d", "c", "b", "e"]);
    assert_eq!(inputs(&lineage, "a"), ["dw.x.a", "dw.z.a"]);
}

#[test]
fn union_order_by_and_limit_bind_to_the_last_select() {
    let lineage = trace(
        "select id as k from dw.t union all select id from dw.u order by id limit 2",
        &[("dw.t", &["id"]), ("dw.u", &["id"])],
    );
    assert!(lineage.issues.is_empty(), "{:?}", lineage.issues);
    assert_eq!(usages(&lineage), ["SortKey dw.u.id"]);
}

#[test]
fn group_by_prefers_the_input_column_over_a_select_alias() {
    let relations: &[(&str, &[&str])] = &[("dw.t", &["code", "qty"])];
    let shadowed = trace(
        "select code as qty, count(*) as n from dw.t group by qty",
        relations,
    );
    assert_eq!(usages(&shadowed), ["GroupKey dw.t.qty"]);
    let fallback = trace(
        "select upper(code) as code_upper from dw.t group by code_upper",
        relations,
    );
    assert_eq!(usages(&fallback), ["GroupKey dw.t.code"]);
}

#[test]
fn having_prefers_the_select_alias_over_the_input_column() {
    let lineage = trace(
        "select id, code as qty from dw.t having qty > 'a' and qty + 0 > 1",
        &[("dw.t", &["id", "code", "qty"])],
    );
    assert_eq!(usages(&lineage), ["Having dw.t.code"]);
}

#[test]
fn order_by_prefers_the_alias_for_a_bare_name_and_the_column_in_an_expression() {
    let relations: &[(&str, &[&str])] = &[("dw.t", &["id", "code", "qty"])];
    let bare = trace(
        "select id, code as qty from dw.t order by (qty) limit 1",
        relations,
    );
    assert_eq!(usages(&bare), ["SortKey dw.t.code"]);
    let expression = trace(
        "select id, code as qty from dw.t order by qty + 0 limit 1",
        relations,
    );
    assert_eq!(usages(&expression), ["SortKey dw.t.qty"]);
    let fallback = trace(
        "select qty * 2 as dbl from dw.t order by 0 - dbl limit 1",
        relations,
    );
    assert_eq!(usages(&fallback), ["SortKey dw.t.qty"]);
}

/// Probes SingleStore refuses to create, with its error; kept out of the probe project.
#[test]
fn probes_singlestore_rejects() {
    let relations: &[(&str, &[&str])] = &[
        ("dw.l", &["id", "code", "qty"]),
        ("dw.r", &["id", "code", "label"]),
    ];
    // Error 1110 (table) / 1060 (view): column specified twice, case-insensitively.
    let duplicate = trace("select l.*, l.ID from dw.l as l", relations);
    assert_eq!(issue_kinds(&duplicate), [IssueKind::DuplicateOutputName]);
    // Error 1060: `code` is not merged by `using (id)`, so `*` repeats it.
    let using = trace("select * from dw.l join dw.r using (id)", relations);
    assert_eq!(issue_kinds(&using), [IssueKind::DuplicateOutputName]);
    // Error 1149: each union query must have the same number of columns.
    let widths = trace(
        "select id from dw.l union all select id, code from dw.l",
        relations,
    );
    assert_eq!(issue_kinds(&widths), [IssueKind::UnionWidthMismatch]);
    // Error 1064 for both: column aliases on a derived table, and an `order by` after
    // parenthesized union branches. Traced without an issue.
    let derived = trace(
        "select * from (select id, qty from dw.l) as d (a, b)",
        relations,
    );
    assert_eq!(names(&derived), ["a", "b"]);
    let parenthesized = trace(
        "(select qty as amount from dw.l) union all (select id from dw.r) order by amount",
        relations,
    );
    assert!(
        parenthesized.issues.is_empty(),
        "{:?}",
        parenthesized.issues
    );
}

#[test]
fn records_unknown_column_reads_in_every_scope() {
    let mut catalog = Catalog::new();
    catalog.update_or_create_relation(
        RelationKey::new("raw", "o"),
        RelationSchema::open(),
    );
    let sql = "with c as (select * from raw.o), \
               unused as (select c.dropped from c) \
               select c.kept from c where c.flag = 1 and c.kept > 0";
    let lineage = trace_with(sql, &catalog);
    let reads: Vec<String> = lineage
        .unknown_column_reads
        .iter()
        .map(render_column)
        .collect();
    assert_eq!(reads, ["raw.o.dropped", "raw.o.flag", "raw.o.kept"]);
}

#[test]
fn lookups_name_the_inputs_a_column_could_come_from() {
    let relations: &[(&str, &[&str])] =
        &[("dw.a", &["id", "x"]), ("dw.b", &["id", "y"])];
    let sql = "with c as (select * from dw.a) \
               select id, c.z, w from c join dw.b on c.id = b.id join no_such on 1 = 1";
    let lineage = trace(sql, relations);
    let lookups: Vec<(&str, Option<&str>, LookupOutcome, Vec<&str>)> = lineage
        .column_lookups
        .iter()
        .map(|lookup| {
            let inputs = lookup
                .inputs
                .iter()
                .map(|input| input.name.as_str())
                .collect();
            (
                lookup.name.as_str(),
                lookup.qualifier.as_deref(),
                lookup.outcome,
                inputs,
            )
        })
        .collect();
    assert_eq!(
        lookups,
        [
            ("id", None, LookupOutcome::Ambiguous, vec!["c", "b"]),
            ("z", Some("c"), LookupOutcome::Unknown, vec!["c"]),
        ]
    );
    assert_eq!(lineage.column_lookups[0].inputs[0].columns, ["id", "x"]);
    assert_eq!(lineage.relation_lookups.len(), 1);
    assert_eq!(lineage.relation_lookups[0].written, "no_such");
    assert_eq!(lineage.relation_lookups[0].visible_ctes, ["c"]);
    let closed = trace("select w from dw.a join dw.b on a.id = b.id", relations);
    assert_eq!(closed.column_lookups[0].outcome, LookupOutcome::Unknown);
    let names: Vec<&str> = closed.column_lookups[0]
        .inputs
        .iter()
        .map(|input| input.name.as_str())
        .collect();
    assert_eq!(names, ["a", "b"]);
}

#[test]
fn a_convert_to_a_type_is_a_cast_of_its_column_as_cast_and_the_operator_are() {
    let lineage = trace(
        "select convert(a, char(10)) as a, cast(b as date) as b, c :> date as c, \
         convert(d using utf8mb4) as d from raw.t",
        &[("raw.t", &["a", "b", "c", "d"])],
    );
    let transforms: Vec<Transform> = ["a", "b", "c", "d"]
        .iter()
        .map(|name| output(&lineage, name).transform)
        .collect();
    assert_eq!(
        transforms,
        [
            Transform::Cast,
            Transform::Cast,
            Transform::Cast,
            Transform::Computed
        ]
    );
}

#[test]
fn decode_reads_its_value_and_search_values_as_conditions_as_case_does() {
    let lineage = trace(
        "select decode(a, b, c, 'x', d, e) as by_decode, \
         case a when b then c when 'x' then d else e end as by_case, \
         decode(a, 'x', c, d) as no_default from raw.t",
        &[("raw.t", &["a", "b", "c", "d", "e"])],
    );
    let inputs = |name: &str| -> Vec<String> {
        let mut inputs: Vec<String> = output(&lineage, name)
            .inputs
            .iter()
            .map(render_input)
            .collect();
        inputs.sort();
        inputs
    };
    assert_eq!(
        inputs("by_decode"),
        [
            "raw.t.a (condition)",
            "raw.t.b (condition)",
            "raw.t.c",
            "raw.t.d",
            "raw.t.e"
        ]
    );
    assert_eq!(inputs("by_decode"), inputs("by_case"));
    assert_eq!(
        inputs("no_default"),
        ["raw.t.a (condition)", "raw.t.c", "raw.t.d"]
    );
}
