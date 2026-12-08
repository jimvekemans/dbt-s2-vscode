use crate::syntax::{ItemShape, Reader, read_syntax};

fn readers_of(sql: &str) -> Vec<Reader> {
    let syntax = read_syntax(sql).syntax;
    syntax.items.into_iter().map(|item| item.reader).collect()
}

#[test]
fn only_the_first_branch_of_a_set_operation_is_read_by_name() {
    assert_eq!(
        readers_of(
            "select a from t union all select b from u union all select c from v"
        ),
        [Reader::Model, Reader::Position, Reader::Position]
    );
}

#[test]
fn a_cte_of_a_set_operation_is_read_by_its_name_in_its_first_branch_only() {
    assert_eq!(
        readers_of("with x as (select a from t union select b from u) select a from x"),
        [
            Reader::Named("x".to_string()),
            Reader::Position,
            Reader::Model
        ]
    );
}

/// The text of each item that has no name of its own, as the item's extent has it.
fn extents_of(sql: &str) -> Vec<String> {
    let syntax = read_syntax(sql).syntax;
    syntax
        .items
        .iter()
        .filter(|item| item.shape == ItemShape::Computed)
        .map(|item| {
            sql[item.find_extent(sql).start..item.find_extent(sql).end].to_string()
        })
        .collect()
}

#[test]
fn an_item_with_no_name_of_its_own_is_found_whole_where_the_parser_stops_short() {
    let items = [
        "upper(c)",
        "c is null",
        "c is not null",
        "cast(c as char)",
        "c || 'x'",
        "c in (1, 2)",
        "c between 1 and 2",
        "case when c then 'a, b' else \"from\" end",
        "count(*) over (partition by c order by d)",
        "concat(c, (1 + 2), '(')",
        "upper(c) /* note, from here */",
    ];
    for item in items {
        let written = item.split(" /*").next().unwrap();
        for sql in [
            format!("select {item}, d from t"),
            format!("select d, {item}\nfrom t where d = 1"),
            format!("select * from (select {item} from t) as s"),
        ] {
            assert_eq!(extents_of(&sql), [written], "{sql}");
        }
    }
}
