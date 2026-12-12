//! The rules to decide: what they find, the fix each offers where it is one edit, and
//! what they leave alone.

use super::golden::golden;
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
fn join_using_is_paired_with_its_own_join_when_a_select_stands_inside_another() {
    // The tokens `using (k)`, `using (id)` come in that order; the tree has the outer
    // select first.
    for (sql, inner, outer) in [
        (
            "select 1 from (select 1 from c join d using (k)) as a join b using (id)",
            "select 1 from (select 1 from c join d on c.k = d.k) as a join b using (id)",
            "select 1 from (select 1 from c join d using (k)) as a join b on a.id = b.id",
        ),
        (
            "select 1 from x join (select 1 from c join d using (k)) as y using (id)",
            "select 1 from x join (select 1 from c join d on c.k = d.k) as y using (id)",
            "select 1 from x join (select 1 from c join d using (k)) as y on x.id = y.id",
        ),
        (
            "select (select 1 from c join d using (k)), 2 from a join b using (id)",
            "select (select 1 from c join d on c.k = d.k), 2 from a join b using (id)",
            "select (select 1 from c join d using (k)), 2 from a join b on a.id = b.id",
        ),
    ] {
        let found = find(JoinUsing, sql);
        assert_eq!(found.len(), 2, "{sql}");
        assert!(
            found[0].what.contains("`using (k)`"),
            "{sql}: {}",
            found[0].what
        );
        assert!(
            found[1].what.contains("`using (id)`"),
            "{sql}: {}",
            found[1].what
        );
        assert_eq!(fixed(sql, &found[0], 0), inner);
        assert_eq!(fixed(sql, &found[1], 0), outer);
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

/// The casts the golden section `casts` lists, in its order.
const CASTS: [&str; 13] = [
    "char(10)",
    "char",
    "binary(5)",
    "binary",
    "signed",
    "unsigned integer",
    "decimal(10, 2)",
    "numeric(10, 2)",
    "double",
    "real",
    "int",
    "varchar(5)",
    "char(10000)",
];

#[test]
fn cast_function_says_for_each_target_what_differs_and_offers_the_one_edit_where_it_is_worth_it()
 {
    let mut lines = Vec::new();
    for target in CASTS {
        let sql = format!("select cast(a as {target}) from t");
        let found = find(CastFunction, &sql);
        assert_eq!(found.len(), 1, "{target}");
        lines.push(format!("cast(a as {target})\n  {}", found[0].what));
        match found[0].fixes.first() {
            Some(fix) => lines.push(format!("  {}", fix.title)),
            None => lines.push("  (no fix)".to_string()),
        }
    }
    assert_eq!(lines.join("\n"), golden("casts", 0));
}

#[test]
fn cast_function_writes_the_type_after_the_operator_where_it_offers_a_fix() {
    for (target, written) in [
        ("char(10)", "a :> varchar(10)"),
        ("signed", "a :> bigint"),
        ("signed integer", "a :> bigint"),
        ("unsigned", "a :> bigint unsigned"),
        ("decimal(10, 2)", "a :> decimal(10, 2)"),
        ("dec(10, 2)", "a :> decimal(10, 2)"),
        ("numeric(10,2)", "a :> decimal(10,2)"),
        ("fixed", "a :> decimal"),
        ("real", "a :> double"),
        ("json", "a :> json"),
        ("bigint", "a :> bigint"),
    ] {
        for call in [
            format!("select cast(a as {target}) from t"),
            format!("select convert(a, {target}) from t"),
        ] {
            let found = find(CastFunction, &call);
            assert_eq!(found.len(), 1, "{call}");
            assert_eq!(
                fixed(&call, &found[0], 0),
                format!("select {written} from t"),
                "{call}"
            );
        }
    }
}

#[test]
fn cast_function_puts_parentheses_around_an_operand_that_needs_them_and_follows_the_case_of_the_file()
 {
    let found = candidates_in(
        CastFunction,
        "select cast(a + b as signed) from t",
        WordCase::Upper,
    );
    assert_eq!(
        fixed("select cast(a + b as signed) from t", &found[0], 0),
        "select (a + b) :> BIGINT from t"
    );
    assert_eq!(
        found[0].fixes[0].title,
        "Write `:> BIGINT` (a value of 2^63 or more gives the largest bigint)"
    );
}

#[test]
fn cast_function_finds_nothing_where_the_cast_operator_writes_the_same_thing() {
    for sql in [
        "select a :> char(10), b :> decimal(10, 2) from t",
        "select convert(a using utf8mb4), convert(a, char(10) character set utf8mb4) from t",
        "select cast(a as foo) from t",
    ] {
        assert_eq!(find(CastFunction, sql), [], "{sql}");
    }
}

// ---- the rules the project has decided ----------------------------------------------

fn decided_settings(rules: &[StyleRule]) -> crate::RulesInForce {
    let vault = super::pipeline::style_vault();
    let decided = rules.iter().map(|rule| (*rule, crate::RuleState::Fix));
    super::pipeline::with_states(super::types::one_rule_settings(&vault), decided)
}

#[test]
fn a_decided_rule_is_made_after_the_structure_rules_and_before_the_wording_rules() {
    use super::pipeline::{apply, refactor, style_vault};
    let vault = style_vault();
    let settings = decided_settings(&[LengthBytes, PipesConcat, CommaJoin]);
    let path = "models/marts/order_checks.sql";
    let refactoring = refactor(&vault, path, &settings);
    let steps: Vec<(StyleRule, usize)> = refactoring
        .changed_by_rule
        .iter()
        .map(|rule| (rule.rule.expect_built_in(), rule.places))
        .collect();
    assert_eq!(
        steps,
        [
            (LengthBytes, 1),
            (PipesConcat, 1),
            (CommaJoin, 1),
            (Coalesce, 1)
        ],
        "{}",
        refactoring.report
    );
    let after = apply(&vault, path, &refactoring);
    assert!(
        after.contains("char_length(o.status) as status_length"),
        "{after}"
    );
    assert!(
        after.contains("concat(o.status, '_checked') as status_tag"),
        "{after}"
    );
    assert!(
        after.contains("as o cross join {{ ref('stg_customers') }} as c"),
        "{after}"
    );
    assert_eq!(
        refactoring.report,
        golden("report of a project's decision", 0)
    );
    assert_eq!(
        refactoring.message,
        golden("report of a project's decision", 1)
    );
    let decide: Vec<StyleRule> = refactoring
        .decide_places
        .iter()
        .map(|place| place.rule.expect_built_in())
        .collect();
    assert_eq!(decide, [AvoidFunction, UnionDistinct, JoinUsing]);
}

#[test]
fn a_decided_step_whose_proof_fails_is_dropped_with_its_reason() {
    use super::pipeline::{refactor, style_vault, with_model};
    use crate::style::pipeline::FileOutcome;
    let (vault, path) = with_model(
        &style_vault(),
        "joined",
        "select *\nfrom {{ ref('stg_orders') }} as o\ninner join {{ ref('stg_customers') }} as c using (customer_id)\n",
    );
    let refactoring = refactor(&vault, &path, &decided_settings(&[JoinUsing]));
    assert_eq!(refactoring.outcome, FileOutcome::NothingProven);
    let left: Vec<(Option<StyleRule>, u64, &str)> = refactoring
        .left_places
        .iter()
        .map(|place| {
            (
                place
                    .rule
                    .as_ref()
                    .map(crate::StyleRuleRef::expect_built_in),
                place.line,
                place.reason.as_str(),
            )
        })
        .collect();
    assert_eq!(
        left,
        [(
            Some(JoinUsing),
            3,
            "this place was not changed: the model would not return the same columns: \
             two columns are named `customer_id`"
        )]
    );
    assert_eq!(refactoring.decide_places, []);
}

// ---- a comma and the joins that follow it -----------------------------------------------

const REGROUPED: &str =
    "`cross join` would group the tables another way and return other rows";

#[test]
fn a_comma_before_a_right_join_has_no_fix_and_says_the_tables_would_group_another_way()
{
    for kind in ["right join", "right outer join"] {
        let sql = format!("select 1 from a, b {kind} c on b.k = c.k");
        let found = find(CommaJoin, &sql);
        assert_eq!(found.len(), 1, "{sql}");
        assert!(found[0].fixes.is_empty(), "{sql}: {:?}", found[0].fixes);
        assert_eq!(
            found[0].what,
            format!("a `right join` follows this comma: {REGROUPED}")
        );
    }
    let sql = "select 1 from a, b, c right join d on c.k = d.k";
    let found = find(CommaJoin, sql);
    assert_eq!(found.len(), 2);
    for place in &found {
        assert!(place.fixes.is_empty(), "every comma of the from: {place:?}");
    }
    let sql = "select 1 from a, b right join c on b.k = c.k where a.k = 1";
    assert_eq!(find(CommaJoin, sql).len(), 1);
}

#[test]
fn a_comma_before_a_full_join_a_natural_join_or_a_join_with_using_has_no_fix() {
    for (sql, words) in [
        (
            "select 1 from a, b full outer join c on b.k = c.k",
            "full join",
        ),
        ("select 1 from a, b natural join c", "natural join"),
        ("select 1 from a, b natural left join c", "natural join"),
        ("select 1 from a, b join c using (k)", "join … using"),
        ("select 1 from a, b left join c using (k)", "join … using"),
        ("select 1 from a, b inner join c using (k)", "join … using"),
    ] {
        let found = find(CommaJoin, sql);
        assert_eq!(found.len(), 1, "{sql}");
        assert!(found[0].fixes.is_empty(), "{sql}: {:?}", found[0].fixes);
        assert_eq!(
            found[0].what,
            format!("a `{words}` follows this comma: {REGROUPED}"),
            "{sql}"
        );
    }
}

#[test]
fn a_comma_before_inner_left_and_cross_joins_is_written_cross_join() {
    for sql in [
        "select 1 from a, b join c on b.k = c.k",
        "select 1 from a, b inner join c on b.k = c.k",
        "select 1 from a, b left join c on b.k = c.k",
        "select 1 from a, b left outer join c on b.k = c.k",
        "select 1 from a, b cross join c",
        "select 1 from a, b",
        "select 1 from a, (b right join c on b.k = c.k)",
        "select 1 from a right join z on a.k = z.k, b",
    ] {
        let found = find(CommaJoin, sql);
        assert_eq!(found.len(), 1, "{sql}");
        assert_eq!(found[0].what, COMMA_JOIN_TEXT, "{sql}");
        assert_eq!(
            fixed(sql, &found[0], 0),
            sql.replacen(", ", " cross join ", 1),
            "{sql}"
        );
    }
}

const COMMA_JOIN_TEXT: &str = "tables separated by a comma are a cross join: write `cross join`, or join them with `on`";

/// `from a, b right join c` on the vault, the structure rules off, `comma-join` decided.
const RIGHT_AFTER_THE_COMMA: &str = "select o.order_id, c.name, o2.amount\nfrom {{ ref('stg_orders') }} as o, {{ ref('stg_customers') }} as c\nright join {{ ref('stg_orders') }} as o2\n    on c.customer_id = o2.customer_id\n";

#[test]
fn a_decided_comma_join_before_a_right_join_is_left_and_named() {
    use super::pipeline::{refactor, style_vault, with_model};
    use crate::style::pipeline::FileOutcome;
    let (vault, path) = with_model(&style_vault(), "grouped", RIGHT_AFTER_THE_COMMA);
    let refactoring = refactor(&vault, &path, &decided_settings(&[CommaJoin]));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.report
    );
    assert!(refactoring.changes.is_none());
    let left: Vec<(Option<StyleRule>, u64, &str)> = refactoring
        .left_places
        .iter()
        .map(|place| {
            (
                place
                    .rule
                    .as_ref()
                    .map(crate::StyleRuleRef::expect_built_in),
                place.line,
                place.reason.as_str(),
            )
        })
        .collect();
    assert_eq!(
        left,
        [(
            Some(CommaJoin),
            2,
            "a `right join` follows this comma: `cross join` would group the tables another way and return other rows"
        )]
    );
    assert_eq!(
        refactoring.decide_places,
        [],
        "left, and not also to decide"
    );
    assert!(
        refactoring.report.contains("Left as it was"),
        "{}",
        refactoring.report
    );
    // Not decided: the finding stays, without a fix.
    let undecided = refactor(&vault, &path, &decided_settings(&[]));
    let said: Vec<&str> = undecided
        .decide_places
        .iter()
        .map(|place| place.what.as_str())
        .collect();
    assert_eq!(
        said,
        [
            "a `right join` follows this comma: `cross join` would group the tables another way and return other rows"
        ]
    );
}

#[test]
fn a_decided_comma_join_still_writes_the_three_safe_kinds() {
    use super::pipeline::{apply, refactor, style_vault, with_model};
    for kind in ["inner join", "left join", "cross join"] {
        let on = if kind == "cross join" {
            ""
        } else {
            " on c.customer_id = o2.customer_id"
        };
        let model = format!(
            "select o.order_id, c.name, o2.amount\nfrom {{{{ ref('stg_orders') }}}} as o, {{{{ ref('stg_customers') }}}} as c\n{kind} {{{{ ref('stg_orders') }}}} as o2{on}\n"
        );
        let (vault, path) = with_model(&style_vault(), "grouped_safely", &model);
        let refactoring = refactor(&vault, &path, &decided_settings(&[CommaJoin]));
        assert_eq!(refactoring.left_places, [], "{kind}");
        assert_eq!(
            apply(&vault, &path, &refactoring),
            model.replacen("as o, ", "as o cross join ", 1),
            "{kind}: {}",
            refactoring.report
        );
    }
}

#[test]
fn the_report_of_a_decided_comma_join_says_the_rows_stay() {
    use super::pipeline::{refactor, style_vault};
    let vault = style_vault();
    let refactoring = refactor(
        &vault,
        "models/marts/order_checks.sql",
        &decided_settings(&[CommaJoin]),
    );
    assert!(
        refactoring.report.contains(
            "the same rows: no right, full or natural join, and no `using`, follows the comma"
        ),
        "{}",
        refactoring.report
    );
    assert!(
        !refactoring.report.contains("binds as tightly"),
        "{}",
        refactoring.report
    );
}

const NULL_COMPARISONS: &str = "select o.order_id\nfrom {{ ref('stg_orders') }} as o\nwhere o.status = null\n    or o.amount != NULL\n";

#[test]
fn is_null_operator_is_a_finding_until_the_project_decides_and_then_a_proven_step() {
    use super::pipeline::{apply, refactor, style_vault, with_model};
    use crate::style::pipeline::FileOutcome;
    let (vault, path) =
        with_model(&style_vault(), "null_comparisons", NULL_COMPARISONS);
    let found = refactor(&vault, &path, &decided_settings(&[]));
    assert_eq!(found.outcome, FileOutcome::NothingToDo, "{}", found.report);
    let places: Vec<(StyleRule, u64)> = found
        .decide_places
        .iter()
        .map(|place| (place.rule.expect_built_in(), place.line))
        .collect();
    assert_eq!(places, [(IsNullOperator, 3), (IsNullOperator, 4)]);

    let made = refactor(&vault, &path, &decided_settings(&[IsNullOperator]));
    assert_eq!(made.outcome, FileOutcome::Changes, "{}", made.report);
    assert_eq!(
        apply(&vault, &path, &made),
        "select o.order_id\nfrom {{ ref('stg_orders') }} as o\nwhere o.status is null\n    or o.amount is not null\n"
    );
    assert_eq!(made.decide_places, []);
}

#[test]
fn a_decided_union_distinct_writes_the_configured_preference_and_does_nothing_without_one()
 {
    use super::pipeline::{apply, refactor, style_vault, with_model, with_options};
    use crate::UnionPreference;
    let model = "select o.order_id\nfrom {{ ref('stg_orders') }} as o\nunion\nselect c.customer_id\nfrom {{ ref('stg_customers') }} as c\n";
    let (vault, path) = with_model(&style_vault(), "unions", model);
    let none = refactor(&vault, &path, &decided_settings(&[UnionDistinct]));
    assert_eq!(none.changes, None, "{}", none.report);
    assert_eq!(none.decide_places.len(), 1);
    for (preference, written) in [
        (UnionPreference::All, "union all"),
        (UnionPreference::Distinct, "union distinct"),
    ] {
        let rules = with_options(decided_settings(&[UnionDistinct]), |settings| {
            settings.union_distinct = Some(preference);
        });
        let made = refactor(&vault, &path, &rules);
        assert_eq!(
            apply(&vault, &path, &made),
            model.replace("union", written),
            "{}",
            made.report
        );
        assert_eq!(made.decide_places, []);
    }
}
