use crate::syntax::{Reader, read_syntax};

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
