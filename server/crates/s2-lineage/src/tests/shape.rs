//! The shape of a query, as the tracer records it.

use super::trace;
use crate::*;

const TABLES: &[(&str, &[&str])] = &[
    ("dw.a", &["k", "m", "v"]),
    ("dw.b", &["k", "p", "w"]),
    ("dw.c", &["k", "x"]),
];

fn shape_of(sql: &str) -> QueryShape {
    trace(sql, TABLES).shape
}

fn select(shape: &QueryShape, id: BlockId) -> &SelectBlock {
    match shape.block(id) {
        Some(Block::Select(select)) => select,
        other => panic!("block {id:?} is not a select: {other:?}"),
    }
}

fn root(shape: &QueryShape) -> &SelectBlock {
    select(shape, shape.root)
}

fn render_column(select: &SelectBlock, column: &ColumnRef) -> String {
    format!("{}.{}", select.inputs[column.input].name, column.column)
}

fn render_condition(select: &SelectBlock, condition: &Condition) -> String {
    match condition {
        Condition::Equality { left, right, .. } => format!(
            "{} = {}",
            render_column(select, left),
            render_column(select, right)
        ),
        Condition::Other { columns, nulls, .. } => {
            let columns: Vec<String> = columns
                .iter()
                .map(|column| render_column(select, column))
                .collect();
            format!("other [{}] {nulls:?}", columns.join(", "))
        }
    }
}

fn render_key(select: &SelectBlock, key: &GroupKey) -> String {
    match key {
        GroupKey::Column(column) => render_column(select, column),
        GroupKey::Expression(_) => "expression".to_string(),
    }
}

fn render_source(source: &InputSource) -> String {
    match source {
        InputSource::Relation(key) => format!("{}.{}", key.database, key.table),
        InputSource::Block(id) => format!("block {}", id.0),
        InputSource::Opaque => "opaque".to_string(),
    }
}

#[test]
fn shape_lists_inputs_and_joins_in_order() {
    let shape = shape_of(
        "select a.v from dw.a as a left join dw.b on b.k = a.k, dw.c \
         full join dw.b as b2 on b2.k = c.k cross join dw.a a3",
    );
    let root = root(&shape);
    let inputs: Vec<String> = root
        .inputs
        .iter()
        .map(|input| format!("{} {}", input.name, render_source(&input.source)))
        .collect();
    assert_eq!(inputs, ["a dw.a", "b dw.b", "c dw.c", "b2 dw.b", "a3 dw.a"]);
    let joins: Vec<(JoinKind, usize)> = root
        .joins
        .iter()
        .map(|join| (join.kind, join.input))
        .collect();
    assert_eq!(
        joins,
        [
            (JoinKind::Left, 1),
            (JoinKind::Cross, 2),
            (JoinKind::Full, 3),
            (JoinKind::Cross, 4)
        ]
    );
    assert_eq!(root.at.start.column, 1);
}

#[test]
fn shape_resolves_join_equalities_to_inputs() {
    let shape = shape_of(
        "select a.v from dw.a a join dw.b b on b.k = a.k and b.p <=> m and b.w > 1",
    );
    let root = root(&shape);
    let conditions: Vec<String> = root.joins[0]
        .conditions
        .iter()
        .map(|condition| render_condition(root, condition))
        .collect();
    assert_eq!(
        conditions,
        ["b.k = a.k", "b.p = a.m", "other [b.w] Rejects"]
    );
    assert_eq!(root.joins[0].at.start.column, 39);
}

#[test]
fn shape_keeps_using_columns_as_equalities() {
    let shape = shape_of("select v from dw.a join dw.b using (k) join dw.c using (k)");
    let root = root(&shape);
    let conditions: Vec<Vec<String>> = root
        .joins
        .iter()
        .map(|join| {
            join.conditions
                .iter()
                .map(|condition| render_condition(root, condition))
                .collect()
        })
        .collect();
    assert_eq!(conditions, [["a.k = b.k"], ["b.k = c.k"]]);
}

#[test]
fn shape_reads_where_equalities_and_other_conditions() {
    let shape = shape_of(
        "select a.v from dw.a a, dw.b b \
         where a.k = b.k and (a.m = 1 or b.p = 2) and a.v = b.w + 1 and nope = 1",
    );
    let root = root(&shape);
    let conditions: Vec<String> = root
        .conditions
        .iter()
        .map(|condition| render_condition(root, condition))
        .collect();
    assert_eq!(
        conditions,
        [
            "a.k = b.k",
            "other [a.m, b.p] Keeps",
            "other [a.v, b.w] Rejects",
            "other [] Rejects"
        ]
    );
}

#[test]
fn shape_marks_conditions_that_reject_null() {
    let shape = shape_of(
        "select a.v from dw.a a where a.k is not null and a.m like 'x%' \
         and a.v in (1, 2) and a.v between 1 and 2 and a.k is null \
         and coalesce(a.m, 1) = 1 and (a.k is null or crc32(a.k) % 4 = 0)",
    );
    let nulls: Vec<NullHandling> = root(&shape)
        .conditions
        .iter()
        .map(|condition| match condition {
            Condition::Other { nulls, .. } => *nulls,
            Condition::Equality { .. } => panic!("no equality here"),
        })
        .collect();
    use NullHandling::*;
    assert_eq!(
        nulls,
        [Rejects, Rejects, Rejects, Rejects, Keeps, Keeps, Keeps]
    );
}

#[test]
fn shape_resolves_group_keys_aliases_and_ordinals() {
    let shape = shape_of(
        "select a.k as key, b.p, upper(a.m) as label, count(*) \
         from dw.a a join dw.b b on b.k = a.k group by key, 2, label, a.v + 1",
    );
    let root = root(&shape);
    let Grouping::Keys { keys, at } = &root.grouping else {
        panic!("{:?}", root.grouping);
    };
    let keys: Vec<String> = keys.iter().map(|key| render_key(root, key)).collect();
    assert_eq!(keys, ["a.k", "b.p", "expression", "expression"]);
    assert_eq!((at.start.column, at.end.column), (101, 123));
    let whole = shape_of("select 1 as one, max(a.v) from dw.a a");
    let Grouping::WholeResult { at } = root_grouping(&whole) else {
        panic!("{:?}", root_grouping(&whole));
    };
    assert_eq!(at.start.column, 18);
    let windowed = shape_of("select count(*) over () from dw.a");
    assert_eq!(root_grouping(&windowed), Grouping::None);
}

fn root_grouping(shape: &QueryShape) -> Grouping {
    root(shape).grouping.clone()
}

#[test]
fn shape_lists_windows_with_their_partition_columns() {
    let shape = shape_of(
        "select row_number() over (partition by a.k, a.m + 1 order by a.v) as n, \
         rank() over w as r, sum(a.v) over () as s \
         from dw.a a window w as (partition by a.m order by a.v)",
    );
    let root = root(&shape);
    let windows: Vec<(u64, Vec<String>)> = root
        .windows
        .iter()
        .map(|window| {
            let keys = window
                .partition_by
                .iter()
                .map(|key| render_key(root, key))
                .collect();
            (window.at.start.column, keys)
        })
        .collect();
    assert_eq!(
        windows,
        [
            (8, vec!["a.k".to_string(), "expression".to_string()]),
            (73, vec!["a.m".to_string()]),
            (93, Vec::new()),
        ]
    );
}

#[test]
fn shape_outputs_say_which_column_they_copy() {
    let shape = shape_of("select a.k as id, (a.m), a.v + 1 as w, k from dw.a a");
    let root = root(&shape);
    let outputs: Vec<String> = root
        .outputs
        .iter()
        .map(|output| match output {
            BlockOutput::Column {
                name,
                from: OutputSource::Copy(column),
                ..
            } => format!("{name} <- {}", render_column(root, column)),
            BlockOutput::Column { name, .. } => format!("{name} computed"),
            BlockOutput::Star { input, .. } => format!("star {input}"),
        })
        .collect();
    assert_eq!(outputs, ["id <- a.k", "m <- a.m", "w computed", "k <- a.k"]);
}

#[test]
fn shape_keeps_stars_per_input() {
    let shape = shape_of("select *, b.* from dw.a a join dw.b b on b.k = a.k");
    let stars: Vec<usize> = root(&shape)
        .outputs
        .iter()
        .map(|output| match output {
            BlockOutput::Star { input, .. } => *input,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(stars, [0, 1, 1]);
}

#[test]
fn shape_links_cte_references_to_one_block() {
    let shape = shape_of(
        "with base as (select k, v from dw.a) \
         select x.v from base x join base y on y.k = x.k \
         join (select k from dw.c) d on d.k = x.k",
    );
    let root = root(&shape);
    let sources: Vec<&InputSource> =
        root.inputs.iter().map(|input| &input.source).collect();
    let InputSource::Block(base) = sources[0] else {
        panic!("{sources:?}");
    };
    assert_eq!(sources[1], sources[0]);
    assert_eq!(
        render_source(&select(&shape, *base).inputs[0].source),
        "dw.a"
    );
    let InputSource::Block(derived) = sources[2] else {
        panic!("{sources:?}");
    };
    assert_ne!(derived, base);
    assert_eq!(root.inputs[2].name, "d");
}

#[test]
fn shape_of_a_set_operation_lists_its_branches() {
    let shape = shape_of(
        "select k from dw.a union all select k from dw.b union all \
         (select k from dw.c union select k from dw.a) limit 5",
    );
    let Some(Block::SetOperation(operation)) = shape.block(shape.root) else {
        panic!("{shape:?}");
    };
    assert_eq!(operation.kind, SetKind::UnionAll);
    assert_eq!(operation.branches.len(), 3);
    assert_eq!(operation.at.start.column, 20);
    assert!(operation.limit.is_some());
    let Some(Block::SetOperation(inner)) = shape.block(operation.branches[2]) else {
        panic!("{shape:?}");
    };
    assert_eq!(inner.kind, SetKind::Union);
    let first = shape.block(operation.branches[1]).unwrap();
    assert_eq!(first.first_token(&shape).start.column, 30);
}

#[test]
fn shape_marks_recursive_ctes_and_table_functions_opaque() {
    let shape = shape_of(
        "with recursive r as (select 1 as n union all select n + 1 from r where n < 3) \
         select r.n, t.table_col from r join table(json_to_array('[1]')) t",
    );
    let root = root(&shape);
    let InputSource::Block(recursive) = &root.inputs[0].source else {
        panic!("{root:?}");
    };
    assert!(matches!(
        shape.block(*recursive),
        Some(Block::Opaque { .. })
    ));
    assert_eq!(root.inputs[1].source, InputSource::Opaque);
    let values = shape_of("select * from (values row(1), row(2)) v");
    let InputSource::Block(id) = &root_of(&values).inputs[0].source else {
        panic!("{values:?}");
    };
    assert!(matches!(values.block(*id), Some(Block::Opaque { .. })));
}

fn root_of(shape: &QueryShape) -> &SelectBlock {
    root(shape)
}

#[test]
fn shape_lists_subqueries_of_a_select() {
    let shape = shape_of(
        "select a.v, (select max(c.x) from dw.c c) as top from dw.a a \
         where a.k in (select b.k from dw.b b where exists (select 1 from dw.c))",
    );
    let root = root(&shape);
    assert_eq!(root.subqueries.len(), 2);
    let in_list = select(&shape, root.subqueries[1].block);
    assert_eq!(in_list.inputs[0].name, "b");
    assert_eq!(in_list.subqueries.len(), 1);
}

#[test]
fn shape_rolls_back_with_a_speculative_trace() {
    let shape = shape_of(
        "with recursive r as (select 1 as n union all select n + 1 from r where n < 3) \
         select n from r",
    );
    // The last pass: two selects and their union; the opaque CTE; the main select.
    assert_eq!(shape.blocks.len(), 5, "{:#?}", shape.blocks);
    let reachable = |id: &BlockId| id.0 < shape.blocks.len();
    for block in &shape.blocks {
        if let Block::Select(select) = block {
            for input in &select.inputs {
                if let InputSource::Block(id) = &input.source {
                    assert!(reachable(id));
                }
            }
        }
    }
}
