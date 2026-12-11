//! What the offline types of a model's values decide: which `char(n)` casts
//! `cast-operator` writes, and which are for the author to decide.

use super::pipeline::{apply, refactor, settings_of, style_vault, with_model};
use crate::StyleRule;
use crate::style::pipeline::FileOutcome;

#[test]
fn cast_operator_writes_a_char_cast_as_varchar_when_the_value_is_known_to_be_no_float_or_double()
 {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "casts",
        "select cast(o.status as char(10)) as s,\n       convert(o.order_id, char(20)) as i\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select o.status :> varchar(10) as s,\n       o.order_id :> varchar(20) as i\nfrom {{ ref('stg_orders') }} as o\n",
        "{}",
        refactoring.report
    );
    let changed: Vec<(StyleRule, usize)> = refactoring
        .changed_by_rule
        .iter()
        .map(|rule| (rule.rule, rule.places))
        .collect();
    assert_eq!(changed, [(StyleRule::CastOperator, 2)]);
    assert_eq!(refactoring.left_places, []);
    assert_eq!(refactoring.decide_places, []);
}

#[test]
fn a_char_cast_of_a_double_or_of_a_value_whose_type_is_not_known_is_for_you_to_decide()
{
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "casts",
        "select cast(1e3 as char(10)) as d,\n       cast(coalesce(o.status, o.order_id) as char(10)) as u,\n       cast(o.amount as decimal(10, 2)) as a\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    let decide: Vec<(StyleRule, u64, &str)> = refactoring
        .decide_places
        .iter()
        .map(|place| (place.rule, place.line, place.what.as_str()))
        .collect();
    assert_eq!(
        decide,
        [
            (
                StyleRule::CastFunction,
                1,
                "`cast(… as char(10))` and `… :> varchar(10)` write a double as two different texts"
            ),
            (
                StyleRule::CastFunction,
                2,
                "`cast(… as char(10))` is `… :> varchar(10)` but for a float or a double, and the type of this value is not known offline"
            ),
            (
                StyleRule::CastFunction,
                3,
                "`cast(… as decimal(10, 2))` keeps the largest value that fits when a value is too large; `… :> decimal(10, 2)` is an error (SingleStore 2312)"
            ),
        ]
    );
    assert_eq!(
        refactoring.left_places,
        [],
        "no cast is left under cast-operator"
    );
}

#[test]
fn the_type_of_a_value_is_read_through_an_import_cte_and_its_star() {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "imported",
        "with orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nfinal as (\n    select cast(orders.status as char(5)) as s\n    from orders\n)\n\nselect * from final\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert!(
        apply(&vault, &path, &refactoring)
            .contains("select orders.status :> varchar(5) as s"),
        "{}",
        refactoring.report
    );
}

// ---- if and decode become case where the type of the result stays ------------------

/// The model with the one select `items`, from `stg_orders` as `o`, refactored offline.
fn refactor_items(items: &str) -> (String, crate::FileRefactoring) {
    let (vault, path) = with_model(
        &style_vault(),
        "cases",
        &format!("select {items}\nfrom {{{{ ref('stg_orders') }}}} as o\n"),
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    let text = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => vault.text(&path).to_string(),
    };
    (text, refactoring)
}

fn left_of(refactoring: &crate::FileRefactoring) -> Vec<(Option<StyleRule>, &str)> {
    refactoring
        .left_places
        .iter()
        .map(|place| (place.rule, place.reason.as_str()))
        .collect()
}

#[test]
fn case_over_if_is_made_offline_when_its_results_are_of_measured_types_that_keep_the_type()
 {
    let (text, refactoring) =
        refactor_items("if(o.status = 'x', o.status, 'none') as s");
    assert_eq!(
        text,
        "select case when o.status = 'x' then o.status else 'none' end as s\nfrom {{ ref('stg_orders') }} as o\n",
        "{}",
        refactoring.report
    );
}

#[test]
fn case_over_if_leaves_a_decimal_beside_an_integer_whose_precision_case_changes() {
    let (text, refactoring) =
        refactor_items("if(o.amount > 0, o.amount, o.order_id) as a");
    assert!(text.starts_with("select if("), "{text}");
    assert_eq!(
        left_of(&refactoring),
        [(
            Some(StyleRule::CaseOverIf),
            "for a decimal beside an integer `case` returns a decimal of another \
             precision than `if` does"
        )]
    );
}

#[test]
fn case_over_if_leaves_results_whose_types_are_not_known_offline_and_says_to_go_live() {
    let (text, refactoring) =
        refactor_items("if(o.amount > 0, coalesce(o.status, o.order_id), 'n') as a");
    assert!(text.starts_with("select if("), "{text}");
    assert_eq!(
        left_of(&refactoring),
        [(
            Some(StyleRule::CaseOverIf),
            "its result types are not known offline; go live and SingleStore checks it"
        )]
    );
}

#[test]
fn case_over_decode_writes_decode_with_literal_search_values_as_case() {
    let (text, refactoring) = refactor_items(
        "decode(o.status, 'new', 1, 'paid', 2, 0) as s,\n       decode(o.status, 'new', 'N') as n",
    );
    assert_eq!(
        text,
        "select case o.status when 'new' then 1 when 'paid' then 2 else 0 end as s,\n       case o.status when 'new' then 'N' end as n\nfrom {{ ref('stg_orders') }} as o\n",
        "{}",
        refactoring.report
    );
    assert!(
        refactoring
            .report
            .contains("case-over-decode    2   `decode()` is now `case`"),
        "{}",
        refactoring.report
    );
}

#[test]
fn case_over_decode_leaves_a_search_value_that_is_null_or_no_literal() {
    let (text, refactoring) = refactor_items(
        "decode(o.status, null, 'none', o.status) as s,\n       decode(o.order_id, o.customer_id, 1, 0) as c",
    );
    assert!(text.starts_with("select decode("), "{text}");
    let reason = "a search value is no literal other than NULL: `decode` matches NULL \
                  with NULL, `case` does not";
    assert_eq!(
        left_of(&refactoring),
        [
            (Some(StyleRule::CaseOverDecode), reason),
            (Some(StyleRule::CaseOverDecode), reason)
        ]
    );
}

#[test]
fn case_over_decode_leaves_results_whose_types_are_not_known_offline() {
    let (text, refactoring) = refactor_items(
        "decode(o.status, 'new', coalesce(o.status, o.order_id), 'n') as s",
    );
    assert!(text.starts_with("select decode("), "{text}");
    assert_eq!(
        left_of(&refactoring),
        [(
            Some(StyleRule::CaseOverDecode),
            "its result types are not known offline; go live and SingleStore checks it"
        )]
    );
}
