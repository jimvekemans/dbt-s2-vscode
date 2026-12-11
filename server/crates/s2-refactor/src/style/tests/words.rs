//! The wording rules and `case-over-if` on compiled SQL: what they rewrite, what they
//! leave, and that both spellings are one tree in the rule's house form.

use crate::StyleRule::{self, *};
use crate::style::candidates::{Candidate, Find, apply_rewrites, find_candidates};
use crate::style::file_style::WordCase;
use crate::style::house::{Likeness, compare_in_house_form, read_in_house_form};
use crate::style::sql::Compiled;
use crate::{RuleKind, StyleSettings};

pub(crate) fn candidates_in(
    rule: StyleRule,
    sql: &str,
    words: WordCase,
) -> Vec<Candidate> {
    candidates_with(rule, sql, words, &StyleSettings::default())
}

pub(crate) fn candidates_with(
    rule: StyleRule,
    sql: &str,
    words: WordCase,
    settings: &StyleSettings,
) -> Vec<Candidate> {
    let compiled =
        Compiled::read(sql).unwrap_or_else(|| panic!("does not read: {sql}"));
    let find = Find {
        compiled: &compiled,
        words,
        settings,
        types: None,
        source_map: None,
    };
    find_candidates(rule, &find)
}

/// The SQL with every place of the rule rewritten, and the proof that it is the same
/// tree in the rule's house form.
fn rewrite(rule: StyleRule, sql: &str) -> String {
    rewrite_in(rule, sql, WordCase::Lower)
}

fn rewrite_in(rule: StyleRule, sql: &str, words: WordCase) -> String {
    let candidates = candidates_in(rule, sql, words);
    let edits: Vec<_> = candidates
        .iter()
        .flat_map(|candidate| candidate.fixes[0].edits.clone())
        .collect();
    let after = apply_rewrites(sql, &edits);
    if !candidates.is_empty() && rule.kind() == RuleKind::Wording {
        assert_eq!(
            compare_in_house_form(rule, sql, &after),
            Likeness::Same,
            "{after}"
        );
    }
    after
}

/// Nothing is rewritten: no place, or a place with the reason it is not.
fn leaves(rule: StyleRule, sql: &str) {
    let found = candidates_in(rule, sql, WordCase::Lower);
    assert!(
        found.iter().all(|candidate| candidate.fixes.is_empty()),
        "{sql}: {found:?}"
    );
}

/// Why the rule leaves the place, in the report's words.
fn reason_for_leaving(rule: StyleRule, sql: &str) -> String {
    let found = candidates_in(rule, sql, WordCase::Lower);
    found
        .into_iter()
        .find_map(|candidate| candidate.refused)
        .unwrap_or_else(|| panic!("{sql} is left without a reason"))
}

#[test]
fn not_equal_rewrites_the_angle_brackets() {
    assert_eq!(
        rewrite(NotEqual, "select 1 from t where a <> b and c<>d"),
        "select 1 from t where a != b and c!=d"
    );
}

#[test]
fn not_equal_leaves_what_is_already_written_so_and_a_text_that_holds_them() {
    leaves(NotEqual, "select 1 from t where a != b");
    leaves(NotEqual, "select '<>' as x from t -- a <> b\nwhere 1 = 1");
}

#[test]
fn alias_as_rewrites_the_alias_of_a_column_and_of_a_table() {
    assert_eq!(
        rewrite(
            AliasAs,
            "select c.name customer_name, count(*) n from customers c join (select 1 id) o on o.id = c.id"
        ),
        "select c.name as customer_name, count(*) as n from customers as c join (select 1 id) as o on o.id = c.id"
            .replace("select 1 id", "select 1 as id")
    );
}

#[test]
fn alias_as_leaves_an_alias_that_has_as_and_the_name_of_a_cte() {
    leaves(
        AliasAs,
        "with a as (select 1 as x) select x as y from a as t",
    );
}

#[test]
fn join_type_rewrites_a_bare_join() {
    assert_eq!(
        rewrite(JoinType, "select 1 from a join b on a.x = b.x"),
        "select 1 from a inner join b on a.x = b.x"
    );
}

#[test]
fn join_type_leaves_the_other_kinds_of_join() {
    for kind in [
        "inner",
        "left",
        "left outer",
        "right",
        "full outer",
        "cross",
    ] {
        leaves(
            JoinType,
            &format!("select 1 from a {kind} join b on a.x = b.x"),
        );
    }
    leaves(JoinType, "select 1 from a natural join b");
}

#[test]
fn cast_operator_rewrites_cast_and_convert() {
    assert_eq!(
        rewrite(
            CastOperator,
            "select cast(a as date), convert(b, datetime(6)), cast( c.d  as  time ) from t"
        ),
        "select a :> date, b :> datetime(6), c.d :> time from t"
    );
}

#[test]
fn cast_of_an_expression_gets_parentheses() {
    assert_eq!(
        rewrite(
            CastOperator,
            "select cast(a + b as date), cast(-1 as date), cast((a) as date), cast(f(x) as date), cast('2024-01-01' as date), cast(case when a then 1 end as date), cast(t.a as date) from t"
        ),
        "select (a + b) :> date, (-1) :> date, (a) :> date, f(x) :> date, '2024-01-01' :> date, (case when a then 1 end) :> date, t.a :> date from t"
    );
}

#[test]
fn cast_of_a_cast_is_written_with_parentheses_around_the_inner_one() {
    assert_eq!(
        rewrite(
            CastOperator,
            "select cast(cast(a as date) as datetime) from t"
        ),
        "select (a :> date) :> datetime from t"
    );
}

#[test]
fn cast_operator_does_not_find_a_cast_that_has_no_spelling_after_the_operator() {
    for target in [
        "char(10)",
        "char",
        "binary(5)",
        "binary",
        "decimal(10, 2)",
        "dec",
        "signed",
        "unsigned integer",
        "double",
        "numeric(10, 2)",
        "int",
    ] {
        for call in [
            format!("select cast(a as {target}) from t"),
            format!("select convert(a, {target}) from t"),
        ] {
            assert_eq!(
                candidates_in(CastOperator, &call, WordCase::Lower),
                [],
                "{call}"
            );
        }
    }
}

#[test]
fn cast_operator_leaves_a_type_the_matrix_did_not_measure_and_says_so() {
    let sql = "select cast(f as foo(1)) from t";
    leaves(CastOperator, sql);
    assert_eq!(
        reason_for_leaving(CastOperator, sql),
        "`cast(… as foo(1))` is not known to be the same thing as `… :> foo(1)`"
    );
}

#[test]
fn convert_using_a_charset_is_left() {
    leaves(CastOperator, "select convert(a using utf8mb4) from t");
}

#[test]
fn cast_operator_leaves_what_is_written_as_an_operator_already() {
    leaves(CastOperator, "select a :> date from t");
}

#[test]
fn coalesce_rewrites_nvl_and_ifnull() {
    assert_eq!(
        rewrite(
            Coalesce,
            "select nvl(a, 0), ifnull(b, 'x'), NVL(c, 1) from t"
        ),
        "select coalesce(a, 0), coalesce(b, 'x'), coalesce(c, 1) from t"
    );
}

#[test]
fn coalesce_leaves_a_function_of_another_schema_and_a_column_of_that_name() {
    leaves(Coalesce, "select s.nvl(a, 0), nvl from t");
    leaves(Coalesce, "select coalesce(a, 0) from t");
}

#[test]
fn function_names_rewrites_the_names_it_lists() {
    assert_eq!(
        rewrite(
            FunctionNames,
            "select lcase(a), ucase(b), character_length(c), now(), curdate(), curtime() from t"
        ),
        "select lower(a), upper(b), char_length(c), current_timestamp(), current_date(), current_time() from t"
    );
}

#[test]
fn now_keeps_its_argument() {
    assert_eq!(
        rewrite(FunctionNames, "select now(6) from t"),
        "select current_timestamp(6) from t"
    );
}

#[test]
fn a_bare_current_timestamp_gets_its_parentheses() {
    assert_eq!(
        rewrite(
            FunctionNames,
            "select current_timestamp, current_date, current_time from t"
        ),
        "select current_timestamp(), current_date(), current_time() from t"
    );
}

#[test]
fn function_names_leaves_a_call_that_has_the_name_and_a_column_of_that_name() {
    leaves(
        FunctionNames,
        "select current_timestamp(), lower(a), t.now from t",
    );
    leaves(FunctionNames, "select a as current_date from t");
    leaves(FunctionNames, "select now, lcase from t");
}

#[test]
fn type_names_rewrites_the_type_of_a_cast() {
    assert_eq!(
        rewrite(
            TypeNames,
            "select cast(a as dec(10, 2)), convert(c, dec), d :> real, e :> numeric(8, 1), f :> fixed from t"
        ),
        "select cast(a as decimal(10, 2)), convert(c, decimal), d :> double, e :> decimal(8, 1), f :> decimal from t"
    );
}

#[test]
fn type_names_leaves_numeric_and_fixed_in_a_cast_that_singlestore_refuses_and_says_why()
{
    leaves(
        TypeNames,
        "select cast(b as numeric), convert(c, fixed(8, 1)) from t",
    );
    assert_eq!(
        reason_for_leaving(TypeNames, "select cast(b as numeric) from t"),
        "SingleStore refuses `numeric` in a cast, so it is no spelling of `decimal` there: the model does not run as it is"
    );
}

#[test]
fn type_names_leaves_a_cast_that_has_the_names_and_a_column_of_that_name() {
    leaves(
        TypeNames,
        "select cast(a as decimal(10, 2)), cast(b as double), real, numeric from t",
    );
}

#[test]
fn case_over_if_rewrites_the_call_and_keeps_what_it_holds() {
    assert_eq!(
        rewrite(
            CaseOverIf,
            "select if(a > 10, 'x', 'y'), if(b,if(c, 1, 2),3) from t"
        ),
        "select case when a > 10 then 'x' else 'y' end, case when b then case when c then 1 else 2 end else 3 end from t"
    );
}

#[test]
fn case_over_if_leaves_an_if_that_has_no_three_arguments_and_a_column_of_that_name() {
    leaves(CaseOverIf, "select if(a, b) from t");
    leaves(CaseOverIf, "select s.if(a, b, c), if from t");
}

#[test]
fn words_are_written_in_the_case_of_the_file() {
    assert_eq!(
        rewrite_in(Coalesce, "SELECT NVL(a, 0) FROM t", WordCase::Upper),
        "SELECT COALESCE(a, 0) FROM t"
    );
    assert_eq!(
        rewrite_in(
            JoinType,
            "SELECT 1 FROM a JOIN b ON a.x = b.x",
            WordCase::Upper
        ),
        "SELECT 1 FROM a INNER JOIN b ON a.x = b.x"
    );
    assert_eq!(
        rewrite_in(AliasAs, "SELECT a x FROM t", WordCase::Upper),
        "SELECT a AS x FROM t"
    );
    assert_eq!(
        rewrite_in(CaseOverIf, "SELECT IF(a, 1, 2) FROM t", WordCase::Upper),
        "SELECT CASE WHEN a THEN 1 ELSE 2 END FROM t"
    );
}

/// Both spellings of a rule, as the house form of the rule reads them.
const SPELLINGS: [(StyleRule, &str, &str); 8] = [
    (
        NotEqual,
        "select a from t where a <> b",
        "select a from t where a != b",
    ),
    (AliasAs, "select a x from t u", "select a as x from t as u"),
    (
        JoinType,
        "select 1 from a join b on a.x = b.x",
        "select 1 from a inner join b on a.x = b.x",
    ),
    (
        CastOperator,
        "select cast(a as date), convert(b, datetime(6)) from t",
        "select a :> date, b :> datetime(6) from t",
    ),
    (
        Coalesce,
        "select nvl(a, b), ifnull(a, b) from t",
        "select coalesce(a, b), coalesce(a, b) from t",
    ),
    (
        FunctionNames,
        "select lcase(a), now(6), now(), current_date from t",
        "select lower(a), current_timestamp(6), current_timestamp(), current_date() from t",
    ),
    (
        TypeNames,
        "select cast(a as dec(5, 1)), b :> numeric, cast(c as real), d :> fixed(4) from t",
        "select cast(a as decimal(5, 1)), b :> decimal, cast(c as double), d :> decimal(4) from t",
    ),
    (
        CommentRemove,
        "select a /* gone */ from t",
        "select a from t",
    ),
];

#[test]
fn the_house_form_of_both_spellings_is_one_tree() {
    for (rule, one, other) in SPELLINGS {
        if rule == CommentRemove {
            continue;
        }
        assert_eq!(
            read_in_house_form(rule, one),
            read_in_house_form(rule, other),
            "{}",
            rule.id()
        );
    }
}

/// What the rule must not make equal: the arguments in another order, another name.
const DIFFERENT_THINGS: [(StyleRule, &str, &str); 7] = [
    (
        NotEqual,
        "select a from t where a <> b",
        "select a from t where a = b",
    ),
    (
        JoinType,
        "select 1 from a join b on a.x = b.x",
        "select 1 from a left join b on a.x = b.x",
    ),
    (
        CastOperator,
        "select cast(a as date) from t",
        "select cast(a as datetime) from t",
    ),
    (
        Coalesce,
        "select nvl(a, b) from t",
        "select coalesce(b, a) from t",
    ),
    (
        FunctionNames,
        "select lcase(a) from t",
        "select upper(a) from t",
    ),
    (
        TypeNames,
        "select cast(a as dec(5, 1)) from t",
        "select cast(a as decimal(5, 2)) from t",
    ),
    (AliasAs, "select a x from t", "select a y from t"),
];

/// A cast and the operator that return something else.
const OTHER_THINGS_AFTER_THE_OPERATOR: [(&str, &str); 7] = [
    ("cast(a as char(10))", "a :> char(10)"),
    ("cast(a as char(10))", "a :> varchar(20)"),
    ("cast(a as char(10000))", "a :> varchar(10000)"),
    ("cast(a as decimal(10, 2))", "a :> decimal(10, 2)"),
    ("convert(a, binary(5))", "a :> binary(5)"),
    ("cast(a as signed)", "a :> bigint"),
    ("cast(a as double)", "a :> double"),
];

#[test]
fn the_house_form_keeps_a_cast_apart_from_the_operator_when_the_types_differ() {
    for (call, operator) in OTHER_THINGS_AFTER_THE_OPERATOR {
        assert_eq!(
            compare_in_house_form(
                CastOperator,
                &format!("select {call} from t"),
                &format!("select {operator} from t"),
            ),
            Likeness::Differs,
            "{call} and {operator}"
        );
    }
    // The pairs the matrix proves are one tree, whatever the case and the layout; a
    // `char(n)` only for a value that is no float or double, which the finder checks.
    for (call, operator) in [
        ("cast(a as date)", "a :> date"),
        ("convert(a, DATETIME(6))", "a :> datetime(6)"),
        ("cast((a) as time)", "a :> time"),
        ("cast(a as char(10))", "a :> varchar(10)"),
        ("convert(a, CHAR(8192))", "a :> varchar(8192)"),
    ] {
        assert_eq!(
            compare_in_house_form(
                CastOperator,
                &format!("select {call} from t"),
                &format!("select {operator} from t"),
            ),
            Likeness::Same,
            "{call} and {operator}"
        );
    }
}

#[test]
fn the_house_form_keeps_apart_what_is_not_the_same_thing() {
    for (rule, one, other) in DIFFERENT_THINGS {
        assert_eq!(
            compare_in_house_form(rule, one, other),
            Likeness::Differs,
            "{}",
            rule.id()
        );
    }
    assert_eq!(
        compare_in_house_form(NotEqual, "select a from", "select a from t"),
        Likeness::Unreadable
    );
}
