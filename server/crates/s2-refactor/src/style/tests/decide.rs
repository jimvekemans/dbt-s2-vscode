//! The rules to decide: what they find, the fix each offers where it is one edit, and
//! what they leave alone.

use super::words::{candidates_in, candidates_with};
use crate::StyleRule::*;
use crate::style::candidates::{Candidate, apply_rewrites};
use crate::style::file_style::WordCase;
use crate::{AvoidedFunction, StyleRule, StyleSettings};

/// The SQL with the fix of the candidate made.
fn fixed(sql: &str, candidate: &Candidate, fix: usize) -> String {
    apply_rewrites(sql, &candidate.fixes[fix].edits)
}

fn find(rule: StyleRule, sql: &str) -> Vec<Candidate> {
    candidates_in(rule, sql, WordCase::Lower)
}

#[test]
fn length_bytes_finds_length_and_offers_char_length() {
    let sql = "select length(a), char_length(b), length(a, b) from t";
    let found = find(LengthBytes, sql);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].what,
        "`length()` counts bytes; `char_length()` counts characters"
    );
    assert_eq!(
        found[0].fixes[0].title,
        "Use char_length (counts characters)"
    );
    assert_eq!(
        fixed(sql, &found[0], 0),
        "select char_length(a), char_length(b), length(a, b) from t"
    );
}

#[test]
fn pipes_concat_offers_concat_for_plain_operands() {
    let sql = "select a || b, t.c || 'x' || f(d), (a + 1) || e from t";
    let found = find(PipesConcat, sql);
    assert_eq!(found.len(), 3);
    assert_eq!(found[0].fixes[0].title, "Write concat(a, b)");
    assert_eq!(
        fixed(sql, &found[0], 0),
        "select concat(a, b), t.c || 'x' || f(d), (a + 1) || e from t"
    );
    assert_eq!(
        fixed(sql, &found[1], 0),
        "select a || b, concat(t.c, 'x', f(d)), (a + 1) || e from t"
    );
    assert_eq!(
        fixed(sql, &found[2], 0),
        "select a || b, t.c || 'x' || f(d), concat((a + 1), e) from t"
    );
}

#[test]
fn pipes_concat_finds_but_does_not_fix_what_it_cannot_write_as_one_edit() {
    for sql in [
        "select a * b || c from t",
        "select a || b + 1 from t",
        "select case when a then b end || c from t",
        "select a || not b from t",
    ] {
        let found = find(PipesConcat, sql);
        assert_eq!(found.len(), 1, "{sql}");
        assert!(found[0].fixes.is_empty(), "{sql}: {:?}", found[0].fixes);
    }
}

#[test]
fn comma_join_finds_the_comma_between_tables_and_offers_cross_join() {
    let sql = "select 1 from a, b as x, (select 1 from c, d) as e where a.k = x.k";
    let found = find(CommaJoin, sql);
    assert_eq!(found.len(), 3);
    assert_eq!(
        fixed(sql, &found[0], 0),
        "select 1 from a cross join b as x, (select 1 from c, d) as e where a.k = x.k"
    );
}

#[test]
fn comma_join_leaves_the_commas_that_are_no_join() {
    for sql in [
        "select a, b from t where c in (1, 2) order by a, b limit 5, 10",
        "select extract(year from d), f(a, b) from t group by a, b",
        "select a is distinct from b, c from t",
    ] {
        assert_eq!(find(CommaJoin, sql), [], "{sql}");
    }
}

#[test]
fn union_distinct_offers_all_and_distinct() {
    let sql = "select 1 union select 2 union all select 3 union distinct select 4";
    let found = find(UnionDistinct, sql);
    assert_eq!(found.len(), 1);
    let titles: Vec<&str> = found[0]
        .fixes
        .iter()
        .map(|fix| fix.title.as_str())
        .collect();
    assert_eq!(
        titles,
        [
            "union all (keeps duplicate rows)",
            "union distinct (says what it does)"
        ]
    );
    assert_eq!(
        fixed(sql, &found[0], 0),
        "select 1 union all select 2 union all select 3 union distinct select 4"
    );
    assert_eq!(
        fixed(sql, &found[0], 1),
        "select 1 union distinct select 2 union all select 3 union distinct select 4"
    );
}

#[test]
fn join_using_offers_on_where_one_join_stands_between_two_named_inputs() {
    let sql = "select 1 from a as l join b as r using (id, kind)";
    let found = find(JoinUsing, sql);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].what,
        "`using (id, kind)` returns those columns once, and `select *` shows them once; `on` names both sides"
    );
    assert_eq!(found[0].fixes[0].title, "Write `on`");
    assert_eq!(
        fixed(sql, &found[0], 0),
        "select 1 from a as l join b as r on l.id = r.id and l.kind = r.kind"
    );
}

#[test]
fn join_using_does_not_offer_on_where_it_cannot_say_which_input_the_column_is_of() {
    let sql = "select 1 from a join b using (id) join c using (id)";
    let found = find(JoinUsing, sql);
    assert_eq!(found.len(), 2);
    assert_eq!(
        fixed(sql, &found[0], 0),
        "select 1 from a join b on a.id = b.id join c using (id)"
    );
    assert!(found[1].fixes.is_empty(), "the second join reads a and b");
    for sql in [
        "select 1 from a, b join c using (id)",
        "select 1 from a join (select 1 as id) using (id)",
    ] {
        let found = find(JoinUsing, sql);
        assert_eq!(found.len(), 1, "{sql}");
        assert!(found[0].fixes.is_empty(), "{sql}");
    }
}

#[test]
fn avoid_function_names_the_projects_reason_and_replacement_and_offers_no_edit() {
    let settings = StyleSettings {
        avoid_functions: vec![
            AvoidedFunction {
                name: "str_to_date".to_string(),
                replacement: Some("to_date".to_string()),
                reason: Some("its result is a binary type".to_string()),
            },
            AvoidedFunction {
                name: "sysdate".to_string(),
                replacement: None,
                reason: None,
            },
        ],
        ..StyleSettings::default()
    };
    let sql = "select STR_TO_DATE(a, '%Y'), sysdate(), to_date(b) from t";
    let found = candidates_with(AvoidFunction, sql, WordCase::Lower, &settings);
    assert_eq!(found.len(), 2);
    assert_eq!(
        found[0].what,
        "`str_to_date` is on this project's list of functions to avoid: use `to_date`, because its result is a binary type"
    );
    assert_eq!(
        found[1].what,
        "`sysdate` is on this project's list of functions to avoid"
    );
    assert!(found.iter().all(|candidate| candidate.fixes.is_empty()));
}

#[test]
fn a_reason_the_project_wrote_cannot_make_markup_in_a_finding() {
    let settings = StyleSettings {
        avoid_functions: vec![AvoidedFunction {
            name: "f".to_string(),
            replacement: Some("g".to_string()),
            reason: Some("it is `bad`\n[click](x)".to_string()),
        }],
        ..StyleSettings::default()
    };
    let found = candidates_with(
        AvoidFunction,
        "select f(a) from t",
        WordCase::Lower,
        &settings,
    );
    assert_eq!(
        found[0].what,
        "`f` is on this project's list of functions to avoid: use `g`, because it is 'bad' [click](x)"
    );
}

#[test]
fn the_rules_to_decide_leave_what_they_do_not_find() {
    assert_eq!(find(LengthBytes, "select char_length(a) from t"), []);
    assert_eq!(find(PipesConcat, "select concat(a, b), a or b from t"), []);
    assert_eq!(find(JoinUsing, "select 1 from a join b on a.id = b.id"), []);
    assert_eq!(find(UnionDistinct, "select 1 union all select 2"), []);
}
