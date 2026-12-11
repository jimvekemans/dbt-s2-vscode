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
