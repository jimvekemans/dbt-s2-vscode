//! The wording rules and `case-over-if` on compiled SQL: what they rewrite, what they
//! leave, and that both spellings are one tree in the rule's house form.

use crate::StyleRule::{self, *};
use crate::style::candidates::{Candidate, Find, apply_rewrites, find_candidates};
use crate::style::file_style::WordCase;
use crate::style::house::{Likeness, compare_in_house_form, read_in_house_form};
use crate::style::options::{
    AliasAsSettings, AliasStyle, CasePreference, CountStarStyle, ElseNullStyle,
    JoinKeywordStyle, NotEqualSpelling, NullDefaultFunction, OrderDirectionStyle,
    OuterJoinStyle, UnionPreference,
};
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
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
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
    rewrite_with(rule, sql, words, &StyleSettings::default())
}

/// As [`rewrite_in`], with the options of the project.
fn rewrite_with(
    rule: StyleRule,
    sql: &str,
    words: WordCase,
    settings: &StyleSettings,
) -> String {
    let candidates = candidates_with(rule, sql, words, settings);
    let edits: Vec<_> = candidates
        .iter()
        .flat_map(|candidate| candidate.fixes.first())
        .flat_map(|fix| fix.edits.clone())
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

fn settings_with(change: impl FnOnce(&mut StyleSettings)) -> StyleSettings {
    let mut settings = StyleSettings::default();
    change(&mut settings);
    settings
}

/// Nothing is rewritten under these options.
fn leaves_with(rule: StyleRule, sql: &str, settings: &StyleSettings) {
    let found = candidates_with(rule, sql, WordCase::Lower, settings);
    assert!(
        found.iter().all(|candidate| candidate.fixes.is_empty()),
        "{sql}: {found:?}"
    );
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

// ---- the options of the wording rules --------------------------------------------------

#[test]
fn not_equal_rewrites_to_angle_brackets_when_configured() {
    let settings = settings_with(|s| s.not_equal = NotEqualSpelling::AngleBrackets);
    assert_eq!(
        rewrite_with(
            NotEqual,
            "select 1 from t where a != b and c!=d and e <> f",
            WordCase::Lower,
            &settings
        ),
        "select 1 from t where a <> b and c<>d and e <> f"
    );
    leaves_with(NotEqual, "select 1 from t where a <> b", &settings);
    leaves_with(NotEqual, "select '!=' as x from t -- a != b", &settings);
}

#[test]
fn alias_as_adds_as_on_columns_and_removes_as_on_tables_independently() {
    let settings = settings_with(|s| {
        s.alias_as = AliasAsSettings {
            columns: AliasStyle::Explicit,
            tables: AliasStyle::Implicit,
        }
    });
    assert_eq!(
        rewrite_with(
            AliasAs,
            "select c.name customer_name, count(*) as n from customers as c join orders o on o.id = c.id",
            WordCase::Lower,
            &settings
        ),
        "select c.name as customer_name, count(*) as n from customers c join orders o on o.id = c.id"
    );
    let the_other_way = settings_with(|s| {
        s.alias_as = AliasAsSettings {
            columns: AliasStyle::Implicit,
            tables: AliasStyle::Explicit,
        }
    });
    assert_eq!(
        rewrite_with(
            AliasAs,
            "select c.name as customer_name, count(*) n from customers c",
            WordCase::Lower,
            &the_other_way
        ),
        "select c.name customer_name, count(*) n from customers as c"
    );
    let keep = settings_with(|s| {
        s.alias_as = AliasAsSettings {
            columns: AliasStyle::Keep,
            tables: AliasStyle::Keep,
        }
    });
    leaves_with(
        AliasAs,
        "select a x, b as y from t u join v as w on 1 = 1",
        &keep,
    );
}

#[test]
fn alias_as_implicit_leaves_alias_that_would_parse_ambiguously_without_as() {
    let settings = settings_with(|s| {
        s.alias_as = AliasAsSettings {
            columns: AliasStyle::Implicit,
            tables: AliasStyle::Implicit,
        }
    });
    leaves_with(AliasAs, "select a as end from t", &settings);
    leaves_with(AliasAs, "select 1 from t as window", &settings);
    // A comment between the word and the alias would be lost.
    leaves_with(AliasAs, "select a as /* the name */ b from t", &settings);
    assert_eq!(
        rewrite_with(
            AliasAs,
            "select a as `end`, b as c from t as `window`",
            WordCase::Lower,
            &settings
        ),
        "select a `end`, b c from t `window`"
    );
}

#[test]
fn join_type_implicit_rewrites_inner_join_to_bare_join() {
    let settings = settings_with(|s| s.join_type = JoinKeywordStyle::Implicit);
    assert_eq!(
        rewrite_with(
            JoinType,
            "select 1 from a inner join b on a.x = b.x INNER JOIN c on c.x = a.x",
            WordCase::Lower,
            &settings
        ),
        "select 1 from a join b on a.x = b.x JOIN c on c.x = a.x"
    );
    for kind in ["left", "left outer", "right", "full outer", "cross"] {
        leaves_with(
            JoinType,
            &format!("select 1 from a {kind} join b on a.x = b.x"),
            &settings,
        );
    }
    leaves_with(JoinType, "select 1 from a join b on a.x = b.x", &settings);
}

#[test]
fn outer_join_rewrites_left_right_and_full_outer_join_in_both_directions() {
    let implicit = "select 1 from a left join b on 1 = 1 right join c on 1 = 1 full join d on 1 = 1";
    let explicit = "select 1 from a left outer join b on 1 = 1 right outer join c on 1 = 1 full outer join d on 1 = 1";
    assert_eq!(
        rewrite_with(
            OuterJoin,
            explicit,
            WordCase::Lower,
            &StyleSettings::default()
        ),
        implicit
    );
    let settings = settings_with(|s| s.outer_join = OuterJoinStyle::Explicit);
    assert_eq!(
        rewrite_with(OuterJoin, implicit, WordCase::Lower, &settings),
        explicit
    );
    assert_eq!(
        rewrite_with(
            OuterJoin,
            "SELECT 1 FROM a LEFT JOIN b ON 1 = 1",
            WordCase::Upper,
            &settings
        ),
        "SELECT 1 FROM a LEFT OUTER JOIN b ON 1 = 1"
    );
    leaves_with(OuterJoin, explicit, &settings);
    leaves_with(OuterJoin, implicit, &StyleSettings::default());
    for kind in ["inner", "cross", "left semi", "left anti"] {
        let sql = format!("select 1 from a {kind} join b on 1 = 1");
        leaves_with(OuterJoin, &sql, &settings);
        leaves_with(OuterJoin, &sql, &StyleSettings::default());
    }
}

#[test]
fn coalesce_in_ifnull_mode_rewrites_two_arg_calls_and_leaves_three_arg_calls() {
    let settings = settings_with(|s| s.coalesce = NullDefaultFunction::Ifnull);
    assert_eq!(
        rewrite_with(
            Coalesce,
            "select coalesce(a, 0), nvl(b, 1), ifnull(c, 2), coalesce(d, e, 3) from t",
            WordCase::Lower,
            &settings
        ),
        "select ifnull(a, 0), ifnull(b, 1), ifnull(c, 2), coalesce(d, e, 3) from t"
    );
    leaves_with(Coalesce, "select coalesce(a, b, c) from t", &settings);
    let nvl = settings_with(|s| s.coalesce = NullDefaultFunction::Nvl);
    assert_eq!(
        rewrite_with(
            Coalesce,
            "SELECT COALESCE(a, 0), ifnull(b, 1) FROM t",
            WordCase::Upper,
            &nvl
        ),
        "SELECT NVL(a, 0), NVL(b, 1) FROM t"
    );
}

#[test]
fn redundant_else_null_removes_else_null_and_proves_on_tree() {
    assert_eq!(
        rewrite_with(
            RedundantElseNull,
            "select case when a then 1 else null end, case a when 1 then 'x'\n    else NULL\nend, case when b then 2 else 3 end from t",
            WordCase::Lower,
            &StyleSettings::default()
        ),
        "select case when a then 1 end, case a when 1 then 'x'\n    end, case when b then 2 else 3 end from t"
    );
    // Nested, and an `else` that is not `else null`.
    assert_eq!(
        rewrite_with(
            RedundantElseNull,
            "select case when a then case when b then 1 else null end else null end from t",
            WordCase::Lower,
            &StyleSettings::default()
        ),
        "select case when a then case when b then 1 end end from t"
    );
    leaves_with(
        RedundantElseNull,
        "select case when a then 1 else null + 1 end, case when a then 1 end from t",
        &StyleSettings::default(),
    );
    // A comment would be lost with the `else`.
    leaves_with(
        RedundantElseNull,
        "select case when a then 1 else null /* why */ end from t",
        &StyleSettings::default(),
    );
    // The explicit spelling adds it.
    let explicit = settings_with(|s| s.else_null = ElseNullStyle::Explicit);
    assert_eq!(
        rewrite_with(
            RedundantElseNull,
            "select case when a then 1 end, case a when 1 then 2 else 3 end from t",
            WordCase::Lower,
            &explicit
        ),
        "select case when a then 1 else null end, case a when 1 then 2 else 3 end from t"
    );
    assert_eq!(
        rewrite_with(
            RedundantElseNull,
            "select case\n           when a then 1\n       end as x\nfrom t",
            WordCase::Lower,
            &explicit
        ),
        "select case\n           when a then 1\n           else null\n       end as x\nfrom t"
    );
    leaves_with(
        RedundantElseNull,
        "select case when a then 1 else null end from t",
        &explicit,
    );
}

#[test]
fn order_direction_removes_or_adds_asc_per_setting_without_touching_desc() {
    assert_eq!(
        rewrite_with(
            OrderDirection,
            "select row_number() over (partition by a order by b asc) from t order by a ASC, b desc, c",
            WordCase::Lower,
            &StyleSettings::default()
        ),
        "select row_number() over (partition by a order by b) from t order by a, b desc, c"
    );
    let explicit = settings_with(|s| s.order_direction = OrderDirectionStyle::Explicit);
    assert_eq!(
        rewrite_with(
            OrderDirection,
            "select row_number() over (partition by a order by b) from t order by a, b desc, f(c, d) limit 5",
            WordCase::Lower,
            &explicit
        ),
        "select row_number() over (partition by a order by b asc) from t order by a asc, b desc, f(c, d) asc limit 5"
    );
    assert_eq!(
        rewrite_with(
            OrderDirection,
            "SELECT a FROM t ORDER BY a",
            WordCase::Upper,
            &explicit
        ),
        "SELECT a FROM t ORDER BY a ASC"
    );
    leaves_with(
        OrderDirection,
        "select a from t order by a desc, b desc",
        &StyleSettings::default(),
    );
    leaves_with(OrderDirection, "select a from t order by a desc", &explicit);
    leaves_with(OrderDirection, "select a from t order by a asc", &explicit);
}

#[test]
fn count_star_rewrites_between_count_one_and_count_star() {
    assert_eq!(
        rewrite_with(
            CountStar,
            "select count(1), COUNT( 1 ) over (partition by a), count(*) from t",
            WordCase::Lower,
            &StyleSettings::default()
        ),
        "select count(*), COUNT( * ) over (partition by a), count(*) from t"
    );
    let one = settings_with(|s| s.count_star = CountStarStyle::One);
    assert_eq!(
        rewrite_with(
            CountStar,
            "select count(*), count(1), count(*) over (partition by a) from t",
            WordCase::Lower,
            &one
        ),
        "select count(1), count(1), count(1) over (partition by a) from t"
    );
    for sql in [
        "select count(distinct 1), count(a), count(2), sum(1), count(t.*) from t",
        "select count(1 + 1), s.count(1), count from t",
    ] {
        leaves_with(CountStar, sql, &StyleSettings::default());
        leaves_with(CountStar, sql, &one);
    }
}

#[test]
fn keyword_case_normalizes_sql_keywords_without_touching_strings_or_jinja() {
    let lower = settings_with(|s| s.sql_case.keywords = CasePreference::Lower);
    assert_eq!(
        rewrite_with(
            KeywordCase,
            "SELECT DISTINCT a, 'FROM x' AS \"WHERE\", `ORDER` FROM t WHERE b IN (1) AND c IS NOT NULL -- ORDER BY\nORDER BY a DESC LIMIT 5",
            WordCase::Lower,
            &lower
        ),
        "select distinct a, 'FROM x' as \"WHERE\", `ORDER` from t where b in (1) and c is not null -- ORDER BY\norder by a desc limit 5"
    );
    assert_eq!(
        rewrite_with(
            KeywordCase,
            "select a from t Where b = 1 And c Is Null",
            WordCase::Upper,
            &lower
        ),
        "SELECT a FROM t WHERE b = 1 AND c IS NULL"
    );
    // Names that are no keyword, a function that has the name of one, a column behind a
    // period and an alias after `as` are no keywords.
    leaves_with(
        KeywordCase,
        "select left(a, 1), t.order, count(*) as end_of from t",
        &lower,
    );
    leaves_with(KeywordCase, "select a from t where b = 1", &lower);
}

#[test]
fn is_null_operator_finds_equals_null_and_fixes_when_decided() {
    let sql = "select a from t where a = null or b <> NULL or c != null or null = d";
    let found = candidates_in(IsNullOperator, sql, WordCase::Lower);
    assert_eq!(found.len(), 4, "{found:?}");
    assert!(found.iter().all(|place| place.rule == IsNullOperator));
    let edits: Vec<_> = found
        .iter()
        .flat_map(|candidate| candidate.fixes.first())
        .flat_map(|fix| fix.edits.clone())
        .collect();
    let after = apply_rewrites(sql, &edits);
    assert_eq!(
        after,
        "select a from t where a is null or b is not null or c is not null or null = d"
    );
    // The reversed comparison is found and not rewritten.
    assert!(found[3].fixes.is_empty());
    assert_eq!(
        compare_in_house_form(IsNullOperator, sql, &after),
        Likeness::Same
    );
    assert_eq!(
        candidates_in(
            IsNullOperator,
            "select a from t where a is null and b = c",
            WordCase::Lower
        ),
        []
    );
}

#[test]
fn union_distinct_applies_configured_preference_when_set_to_fix() {
    let sql = "select a from t union select a from u union all select a from v";
    let none = candidates_in(UnionDistinct, sql, WordCase::Lower);
    assert_eq!(none.len(), 1);
    assert_eq!(
        none[0].fixes.len(),
        2,
        "both are offered without a preference"
    );
    let all = settings_with(|s| s.union_distinct = Some(UnionPreference::All));
    let found = candidates_with(UnionDistinct, sql, WordCase::Lower, &all);
    assert_eq!(found[0].fixes.len(), 1);
    assert_eq!(
        apply_rewrites(sql, &found[0].fixes[0].edits),
        "select a from t union all select a from u union all select a from v"
    );
    let distinct =
        settings_with(|s| s.union_distinct = Some(UnionPreference::Distinct));
    let found = candidates_with(UnionDistinct, sql, WordCase::Upper, &distinct);
    assert_eq!(
        apply_rewrites(sql, &found[0].fixes[0].edits),
        "select a from t union DISTINCT select a from u union all select a from v"
    );
}

#[test]
fn function_and_type_names_are_written_in_the_case_the_project_chose_not_the_files() {
    let upper = settings_with(|s| {
        s.sql_case.functions = CasePreference::Upper;
        s.sql_case.types = CasePreference::Upper;
    });
    assert_eq!(
        rewrite_with(
            Coalesce,
            "select nvl(a, 0), lcase(b) from t",
            WordCase::Lower,
            &upper
        ),
        "select COALESCE(a, 0), lcase(b) from t"
    );
    assert_eq!(
        rewrite_with(
            FunctionNames,
            "select lcase(a) from t",
            WordCase::Lower,
            &upper
        ),
        "select LOWER(a) from t"
    );
    assert_eq!(
        rewrite_with(
            TypeNames,
            "select cast(a as dec(5, 1)) from t",
            WordCase::Lower,
            &upper
        ),
        "select cast(a as DECIMAL(5, 1)) from t"
    );
    // What the project does not set follows the case of the file's words.
    assert_eq!(
        rewrite_in(Coalesce, "SELECT NVL(a, 0) FROM t", WordCase::Upper),
        "SELECT COALESCE(a, 0) FROM t"
    );
}
