//! What the offline types of a model's values decide: which `char(n)` casts
//! `cast-operator` writes, and which are for the author to decide.

use super::pipeline::{apply, refactor, settings_of, style_vault, with_model};
use crate::style::pipeline::FileOutcome;
use crate::tests::vault::Vault;
use crate::{StyleRule, StyleSettings};

/// The vault's settings with the structure rules off: a test of one rule reads its text.
pub(crate) fn one_rule_settings(vault: &Vault) -> StyleSettings {
    let mut settings = settings_of(vault);
    settings.off.extend([
        StyleRule::ImportsFirst,
        StyleRule::SubqueryToCte,
        StyleRule::FinalCte,
        StyleRule::QualifyColumns,
    ]);
    settings
}

#[test]
fn cast_operator_writes_a_char_cast_as_varchar_when_the_value_is_known_to_be_no_float_or_double()
 {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "casts",
        "select cast(o.status as char(10)) as s,\n       convert(o.order_id, char(20)) as i\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &one_rule_settings(&vault));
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
    let refactoring = refactor(&vault, &path, &one_rule_settings(&vault));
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
    let refactoring = refactor(&vault, &path, &one_rule_settings(&vault));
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

// ---- the type check on the warehouse ------------------------------------------------

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::Path;

use crate::style::pipeline::StyleOptions;
use crate::style::report::Connectivity;
use crate::{
    FileRefactoring, ResultColumn, ResultTypes, TypesNotChecked,
    refactor_file_on_warehouse,
};

/// Answers from the compiled SQL of the first render, and counts the questions.
struct FakeWarehouse {
    answer: fn(&str) -> Result<Vec<ResultColumn>, TypesNotChecked>,
    asked: Cell<usize>,
}

impl ResultTypes for FakeWarehouse {
    fn ask_result_types(
        &self,
        _model: &s2_project::NodeId,
        renders: &[s2_project::CompiledRender],
    ) -> Result<Vec<ResultColumn>, TypesNotChecked> {
        self.asked.set(self.asked.get() + 1);
        (self.answer)(&renders[0].sql)
    }
}

fn column(name: &str, type_name: &str) -> ResultColumn {
    ResultColumn {
        name: name.to_string(),
        type_name: type_name.to_string(),
    }
}

/// `if` with results whose types are not known offline, and a `<>`.
const WAITS_FOR_THE_CHECK: &str = "select if(o.amount > 0, coalesce(o.status, o.order_id), 'n') as s,\n       o.status <> 'x' as t\nfrom {{ ref('stg_orders') }} as o\n";

fn refactor_live(
    sql: &str,
    warehouse: &FakeWarehouse,
    connectivity: Connectivity,
) -> (String, FileRefactoring) {
    let (vault, path) = with_model(&style_vault(), "checked", sql);
    let settings = one_rule_settings(&vault);
    let switched_off = BTreeSet::new();
    let options = StyleOptions {
        settings: &settings,
        switched_off: &switched_off,
        connectivity,
    };
    let refactoring = refactor_file_on_warehouse(
        &vault.world(),
        Path::new(&path),
        &options,
        warehouse,
    );
    let text = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => vault.text(&path).to_string(),
    };
    (text, refactoring)
}

#[test]
fn live_the_engine_is_asked_before_and_after_and_the_report_says_every_type_stayed() {
    let warehouse = FakeWarehouse {
        answer: |_| Ok(vec![column("s", "longtext"), column("t", "bigint")]),
        asked: Cell::new(0),
    };
    let (text, refactoring) =
        refactor_live(WAITS_FOR_THE_CHECK, &warehouse, Connectivity::Live);
    assert!(text.starts_with("select case when o.amount > 0"), "{text}");
    assert!(
        refactoring
            .report
            .contains("\n  SingleStore gives every column the same type as before."),
        "{}",
        refactoring.report
    );
    assert_eq!(warehouse.asked.get(), 2);
}

#[test]
fn live_a_step_that_gives_a_column_another_type_is_dropped_naming_the_column_and_both_types()
 {
    let warehouse = FakeWarehouse {
        answer: |sql| {
            let s = match sql.contains("case when") {
                true => "varchar(20)",
                false => "longtext",
            };
            Ok(vec![column("s", s), column("t", "bigint")])
        },
        asked: Cell::new(0),
    };
    let (text, refactoring) =
        refactor_live(WAITS_FOR_THE_CHECK, &warehouse, Connectivity::Live);
    assert!(text.starts_with("select if("), "{text}");
    assert!(text.contains("o.status != 'x'"), "{text}");
    let left: Vec<(Option<StyleRule>, &str)> = refactoring
        .left_places
        .iter()
        .map(|place| (place.rule, place.reason.as_str()))
        .collect();
    assert_eq!(
        left,
        [(
            Some(StyleRule::CaseOverIf),
            "this place was not changed: SingleStore gives the column `s` the type \
             `varchar(20)` where it gave `longtext`"
        )]
    );
    assert!(
        refactoring
            .report
            .contains("\n  SingleStore gives every column the same type as before."),
        "{}",
        refactoring.report
    );
}

#[test]
fn live_a_check_that_cannot_run_does_not_block_the_refactor_and_leaves_what_waited_for_it()
 {
    let warehouse = FakeWarehouse {
        answer: |_| {
            Err(TypesNotChecked(
                "an input is not built on this target".into(),
            ))
        },
        asked: Cell::new(0),
    };
    let (text, refactoring) =
        refactor_live(WAITS_FOR_THE_CHECK, &warehouse, Connectivity::Live);
    assert!(text.starts_with("select if("), "{text}");
    assert!(text.contains("o.status != 'x'"), "{text}");
    let left: Vec<&str> = refactoring
        .left_places
        .iter()
        .map(|place| place.reason.as_str())
        .collect();
    assert_eq!(
        left,
        [
            "this place was not changed: its result types could not be checked: an input \
          is not built on this target"
        ]
    );
    assert!(
        refactoring.report.contains(
            "\n  Types were not checked: an input is not built on this target.\n"
        ),
        "{}",
        refactoring.report
    );
    assert_eq!(
        warehouse.asked.get(),
        1,
        "a check that failed is not asked again"
    );
}

#[test]
fn offline_the_engine_is_never_asked() {
    let warehouse = FakeWarehouse {
        answer: |_| panic!("asked while offline"),
        asked: Cell::new(0),
    };
    let (text, refactoring) =
        refactor_live(WAITS_FOR_THE_CHECK, &warehouse, Connectivity::Offline);
    assert!(text.contains("o.status != 'x'"), "{text}");
    assert_eq!(warehouse.asked.get(), 0);
    assert!(
        refactoring
            .report
            .contains("Types were not checked: dbt S2 is offline."),
        "{}",
        refactoring.report
    );
}

// ---- a type that Jinja writes ----------------------------------------------------------

/// What Jinja writes can come from the environment: no text of the style may show it.
#[test]
fn a_cast_whose_type_jinja_writes_is_left_and_no_text_shows_what_jinja_wrote() {
    let model = "select cast(o.status as varchar({{ width() }})) as c,\n       cast(o.ordered_at as {{ day() }}) as d\nfrom {{ ref('stg_orders') }} as o\n";
    let vault = style_vault().with_files(&[
        (
            "macros/width.sql",
            "{% macro width() %}51080{% endmacro %}\n",
        ),
        ("macros/day.sql", "{% macro day() %}date{% endmacro %}\n"),
        ("models/marts/typed.sql", model),
    ]);
    let refactoring =
        refactor(&vault, "models/marts/typed.sql", &one_rule_settings(&vault));
    assert!(refactoring.changes.is_none(), "{}", refactoring.report);
    let said: Vec<&str> = refactoring
        .left_places
        .iter()
        .map(|place| place.reason.as_str())
        .chain(
            refactoring
                .decide_places
                .iter()
                .map(|place| place.what.as_str()),
        )
        .chain([refactoring.report.as_str(), refactoring.message.as_str()])
        .collect();
    for text in &said {
        assert!(!text.contains("51080"), "{text}");
    }
    let left: Vec<(Option<StyleRule>, &str)> = refactoring
        .left_places
        .iter()
        .map(|place| (place.rule, place.reason.as_str()))
        .collect();
    let reason = "Jinja writes the type of this cast, and can write another";
    assert_eq!(
        left,
        [
            (Some(StyleRule::CastOperator), reason),
            (Some(StyleRule::CastOperator), reason)
        ]
    );
    assert_eq!(refactoring.decide_places, []);
}

// ---- the tree proof of the steps that rewrite an expression -----------------------------

use crate::style::house::{Likeness, compare_in_house_form};
use crate::style::place::Place;
use s2_sql::TextSpan;

/// Each rule's two spellings, as its rewrite writes them.
const BOTH_SPELLINGS: [(StyleRule, &str, &str); 7] = [
    (
        StyleRule::CaseOverIf,
        "select if(a > 1, b, c) from t",
        "select case when a > 1 then b else c end from t",
    ),
    (
        StyleRule::CaseOverDecode,
        "select decode(a, 'x', 1, 'y', -2, 0), decode(b, 1, 'one') from t",
        "select case a when 'x' then 1 when 'y' then -2 else 0 end, case b when 1 then 'one' end from t",
    ),
    (
        StyleRule::LengthBytes,
        "select length(a) from t",
        "select char_length(a) from t",
    ),
    (
        StyleRule::PipesConcat,
        "select a || 'x' || b from t",
        "select concat(a, 'x', b) from t",
    ),
    (
        StyleRule::CastFunction,
        "select cast(a as decimal(10, 2)), convert(b, signed), cast((c) as char(5)) from t",
        "select a :> decimal(10, 2), b :> bigint, c :> varchar(5) from t",
    ),
    (
        StyleRule::CommaJoin,
        "select 1 from a, b inner join c on b.x = c.x",
        "select 1 from a cross join b inner join c on b.x = c.x",
    ),
    (
        StyleRule::JoinUsing,
        "select 1 from a as l inner join b as r using (x, y)",
        "select 1 from a as l inner join b as r on l.x = r.x and l.y = r.y",
    ),
];

#[test]
fn the_house_form_of_each_rewritten_expression_writes_both_spellings_one_way() {
    for (rule, before, after) in BOTH_SPELLINGS {
        assert_eq!(
            compare_in_house_form(rule, before, after),
            Likeness::Same,
            "{}: {before} | {after}",
            rule.id()
        );
    }
}

/// What a wrong rewrite could write in place of each rule's other spelling.
const OTHER_THINGS: [(StyleRule, &str, &str); 9] = [
    (
        StyleRule::CaseOverIf,
        "select if(a > 1, b, c) from t",
        "select case when a > 1 then c else b end from t",
    ),
    (
        StyleRule::CaseOverDecode,
        "select decode(a, 'x', 1, 'y', 2, 0) from t",
        "select case a when 'x' then 1 else 0 end from t",
    ),
    (
        StyleRule::CaseOverDecode,
        "select decode(a, null, 1, 0) from t",
        "select case a when null then 1 else 0 end from t",
    ),
    (
        StyleRule::LengthBytes,
        "select length(a) from t",
        "select char_length(b) from t",
    ),
    (
        StyleRule::PipesConcat,
        "select a || b from t",
        "select concat(b, a) from t",
    ),
    (
        StyleRule::CastFunction,
        "select cast(a as decimal(10, 2)) from t",
        "select a :> decimal(10, 3) from t",
    ),
    (
        StyleRule::CastFunction,
        "select cast(a as char) from t",
        "select a :> varchar(255) from t",
    ),
    (
        StyleRule::CommaJoin,
        "select 1 from a, b where a.x = b.x",
        "select 1 from a cross join b where a.x = b.y",
    ),
    (
        StyleRule::JoinUsing,
        "select 1 from a as l inner join b as r using (x)",
        "select 1 from a as l inner join b as r on l.x >= r.x",
    ),
];

#[test]
fn the_house_form_of_a_rewritten_expression_keeps_apart_what_the_rewrite_changed() {
    for (rule, before, after) in OTHER_THINGS {
        assert_eq!(
            compare_in_house_form(rule, before, after),
            Likeness::Differs,
            "{}: {before} | {after}",
            rule.id()
        );
    }
}

/// The edits of each place of `rule`, changed by `change`.
fn tamper_with(
    rule: StyleRule,
    places: &mut [Place],
    wanted: StyleRule,
    change: fn(&mut Vec<crate::style::candidates::Rewrite>),
) {
    if rule == wanted {
        for place in places {
            change(&mut place.fixes[0].edits);
        }
    }
}

/// `if(c, 'loyal', 'new')` written `case when c then 'new' else 'loyal' end`.
fn swap_the_results(rule: StyleRule, places: &mut [Place]) {
    tamper_with(rule, places, StyleRule::CaseOverIf, |edits| {
        let end = edits[3].span.end;
        edits[1].span = TextSpan::new(edits[1].span.start, end);
        edits[1].text = " then 'new' else 'loyal' end".to_string();
        edits.truncate(2);
    });
}

/// `decode(x, 'new', 1, 'paid', 2, 0)` written without its second pair.
fn drop_a_pair(rule: StyleRule, places: &mut [Place]) {
    tamper_with(rule, places, StyleRule::CaseOverDecode, |edits| {
        let end = edits[5].span.end;
        edits[3].span = TextSpan::new(edits[3].span.start, end);
        edits[3].text = " else ".to_string();
        edits.drain(4..6);
    });
}

/// `using (customer_id)` written `on r.customer_id >= d.customer_id`.
fn change_the_condition(rule: StyleRule, places: &mut [Place]) {
    tamper_with(rule, places, StyleRule::JoinUsing, |edits| {
        edits[0].text = edits[0].text.replace(" = ", " >= ");
    });
}

/// Refactor File on the model with `tamper` changing what the rules found.
fn refactor_tampered(
    vault: &Vault,
    path: &str,
    settings: &StyleSettings,
    tamper: crate::style::pipeline::Tamper,
) -> (String, FileRefactoring) {
    let switched_off = BTreeSet::new();
    let options = StyleOptions {
        settings,
        switched_off: &switched_off,
        connectivity: Connectivity::Offline,
    };
    let refactoring = crate::style::pipeline::refactor_file_tampered(
        &vault.world(),
        Path::new(path),
        &options,
        tamper,
    );
    let text = match refactoring.changes {
        Some(_) => apply(vault, path, &refactoring),
        None => vault.text(path).to_string(),
    };
    (text, refactoring)
}

const NOT_THE_SAME_TREE: &str = "this place was not changed: after the change the SQL did not parse to the same tree";

fn reasons_of(refactoring: &FileRefactoring) -> Vec<(Option<StyleRule>, &str)> {
    refactoring
        .left_places
        .iter()
        .map(|place| (place.rule, place.reason.as_str()))
        .collect()
}

#[test]
fn a_rewrite_that_swaps_the_results_is_dropped_and_named() {
    let model = "select if(o.amount > 10, 'loyal', 'new') as segment\nfrom {{ ref('stg_orders') }} as o\n";
    let (vault, path) = with_model(&style_vault(), "swapped", model);
    let (text, refactoring) =
        refactor_tampered(&vault, &path, &one_rule_settings(&vault), swap_the_results);
    assert_eq!(text, model, "{}", refactoring.report);
    assert_eq!(
        reasons_of(&refactoring),
        [(Some(StyleRule::CaseOverIf), NOT_THE_SAME_TREE)]
    );
}

#[test]
fn a_rewrite_that_drops_a_decode_pair_is_dropped_and_named() {
    let model = "select decode(o.status, 'new', 1, 'paid', 2, 0) as s\nfrom {{ ref('stg_orders') }} as o\n";
    let (vault, path) = with_model(&style_vault(), "lost_pair", model);
    let (text, refactoring) =
        refactor_tampered(&vault, &path, &one_rule_settings(&vault), drop_a_pair);
    assert_eq!(text, model, "{}", refactoring.report);
    assert_eq!(
        reasons_of(&refactoring),
        [(Some(StyleRule::CaseOverDecode), NOT_THE_SAME_TREE)]
    );
}

#[test]
fn a_rewrite_that_changes_a_join_condition_is_dropped_and_named() {
    let vault = style_vault();
    let path = "models/marts/order_checks.sql";
    let mut settings = one_rule_settings(&vault);
    settings.decided = [StyleRule::JoinUsing].into();
    let made = refactor(&vault, path, &settings);
    assert!(
        apply(&vault, path, &made).contains("on r.customer_id = d.customer_id"),
        "untampered, the decided fix is made: {}",
        made.report
    );
    let (text, refactoring) =
        refactor_tampered(&vault, path, &settings, change_the_condition);
    assert!(text.contains("using (customer_id)"), "{text}");
    let join_using: Vec<(Option<StyleRule>, &str)> = reasons_of(&refactoring)
        .into_iter()
        .filter(|(rule, _)| *rule == Some(StyleRule::JoinUsing))
        .collect();
    assert_eq!(
        join_using,
        [(Some(StyleRule::JoinUsing), NOT_THE_SAME_TREE)]
    );
}

// ---- nothing changed, but places left or to decide --------------------------------------

#[test]
fn nothing_changed_says_how_many_places_were_left_and_are_to_decide_in_the_golden_words()
 {
    use super::golden::golden;
    use crate::style::messages::nothing_changed_message;
    let section = "nothing changed, left or to decide";
    assert_eq!(
        nothing_changed_message("customer_orders.sql", 3, 2),
        golden(section, 0)
    );
    assert_eq!(
        nothing_changed_message("customer_orders.sql", 1, 1),
        golden(section, 1)
    );
    assert_eq!(
        nothing_changed_message("customer_orders.sql", 0, 2),
        golden(section, 2)
    );
}

#[test]
fn a_model_with_nothing_to_change_but_places_left_or_to_decide_says_so_and_has_a_report()
 {
    let (vault, path) = with_model(
        &style_vault(),
        "nothing_made",
        "select {{ upper_status('o.status') }} as shout,\n       length(o.status) as l\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &one_rule_settings(&vault));
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    assert_eq!(
        refactoring.message,
        "Nothing was changed in nothing_made.sql: 1 place is left as it was, 1 is for you to decide."
    );
    assert!(
        refactoring.report.contains("Left as it was (1)"),
        "{}",
        refactoring.report
    );
    assert!(
        refactoring
            .report
            .contains("For you to decide (1, also in Problems)"),
        "{}",
        refactoring.report
    );
}
