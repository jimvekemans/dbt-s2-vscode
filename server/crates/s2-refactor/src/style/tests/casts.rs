//! The casts against `fixtures/style_vault`: which `cast(x as t)` become `x :> t` at which
//! conversion level and for which type of value, and what `cast-function` says of the rest.

use std::path::Path;

use s2_catalog::ConversionLevel;

use super::imports::only;
use super::pipeline::{
    apply, settings_of, style_vault, with_model, with_options, with_states,
};
use super::types::one_rule_settings;
use crate::CastPreference;
use crate::project_rules::{RuleState, RulesInForce};
use crate::style::pipeline::{
    FileOutcome, FileRefactoring, StyleOptions, refactor_file,
};
use crate::style::report::Connectivity;
use crate::tests::vault::Vault;
use crate::{FixOfferRequest, StyleRule, offer_style_fixes};

const fn level(major: u16, minor: u16) -> Option<ConversionLevel> {
    Some(ConversionLevel::new(major, minor))
}

/// Columns of the types the measurement of `cast-levels` named, to cast.
const KINDS: &str = "version: 2

sources:
  - name: kinds
    database: raw_kinds
    schema: raw_kinds
    tables:
      - name: values_of_every_type
        columns:
          - name: c
            data_type: char(32)
          - name: vc
            data_type: varchar(64)
          - name: t
            data_type: text
          - name: lt
            data_type: longtext
          - name: b
            data_type: binary(8)
          - name: vb
            data_type: varbinary(32)
          - name: bl
            data_type: blob
          - name: ti
            data_type: tinyint
          - name: si
            data_type: smallint
          - name: i
            data_type: int
          - name: bi
            data_type: bigint
          - name: bu
            data_type: bigint unsigned
          - name: whole
            data_type: decimal(14,0)
          - name: frac
            data_type: decimal(14,4)
          - name: fl
            data_type: float
          - name: db
            data_type: double
          - name: d
            data_type: date
          - name: dt
            data_type: datetime
          - name: ts
            data_type: timestamp(6)
          - name: tm
            data_type: time
          - name: y
            data_type: year
          - name: js
            data_type: json
          - name: flags
            data_type: bit(8)
          - name: spot
            data_type: geographypoint
";

fn kinds_vault() -> Vault {
    style_vault().with_files(&[("models/kinds.yml", KINDS)])
}

fn options_at<'a>(
    rules: &'a RulesInForce,
    level: Option<ConversionLevel>,
) -> StyleOptions<'a> {
    StyleOptions {
        rules,
        connectivity: Connectivity::Offline,
        conversion_level: level,
    }
}

fn refactor_at(
    vault: &Vault,
    path: &str,
    settings: &RulesInForce,
    level: Option<ConversionLevel>,
) -> FileRefactoring {
    let options = options_at(settings, level);
    refactor_file(&vault.world(), Path::new(path), &options)
}

/// The model refactored at `level` with the wording rules only: its text after, and the
/// refactoring.
fn write_at(model: &str, level: Option<ConversionLevel>) -> (String, FileRefactoring) {
    let (vault, path) = with_model(&kinds_vault(), "casts_at_a_level", model);
    let refactoring = refactor_at(&vault, &path, &one_rule_settings(&vault), level);
    let text = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => vault.text(&path).to_string(),
    };
    (text, refactoring)
}

fn decisions(refactoring: &FileRefactoring) -> Vec<(u64, String)> {
    refactoring
        .decide_places
        .iter()
        .map(|place| (place.line, place.what.clone()))
        .collect()
}

fn said(lines: &[(u64, &str)]) -> Vec<(u64, String)> {
    lines
        .iter()
        .map(|(line, text)| (*line, text.to_string()))
        .collect()
}

/// The titles of the fixes of `cast-function` offered at the first `marker` of the model.
fn offers_at(model: &str, marker: &str, level: Option<ConversionLevel>) -> Vec<String> {
    let (vault, path) = with_model(&kinds_vault(), "casts_at_a_level", model);
    let settings = one_rule_settings(&vault);
    let options = options_at(&settings, level);
    let offset = model.find(marker).expect("the marker is in the model");
    offer_style_fixes(&FixOfferRequest {
        world: &vault.world(),
        file: Path::new(&path),
        rule: StyleRule::CastFunction.into(),
        offset,
        options,
    })
    .into_iter()
    .map(|offer| offer.title)
    .collect()
}

fn from_orders(select: &str) -> String {
    format!("select {select}\nfrom {{{{ ref('stg_orders') }}}} as o\n")
}

fn from_kinds(select: &str) -> String {
    format!(
        "select {select}\nfrom {{{{ source('kinds', 'values_of_every_type') }}}} as k\n"
    )
}

#[test]
fn a_cast_to_a_date_is_the_operator_from_level_7_for_a_value_of_a_measured_type() {
    let model = from_orders(
        "cast(o.ordered_at as date) as d,\n       convert(o.order_id, datetime(6)) as i,\n       cast(o.status as datetime) as s",
    );
    for at in [level(7, 0), level(7, 5), level(8, 0), level(8, 1)] {
        let (text, refactoring) = write_at(&model, at);
        assert_eq!(
            text,
            from_orders(
                "o.ordered_at :> date as d,\n       o.order_id :> datetime(6) as i,\n       o.status :> datetime as s"
            ),
            "{at:?}: {}",
            refactoring.report
        );
        let changed: Vec<_> = refactoring
            .changed_by_rule
            .iter()
            .map(|rule| (rule.rule.expect_built_in(), rule.places))
            .collect();
        assert_eq!(changed, [(StyleRule::CastOperator, 3)], "{at:?}");
        assert_eq!(refactoring.decide_places, [], "{at:?}");
    }
    let measured = [
        "c", "vc", "t", "lt", "b", "vb", "bl", "ti", "si", "i", "bi", "bu", "whole",
        "d", "dt", "ts", "tm", "y", "js",
    ];
    let every_type = measured
        .map(|column| format!("cast(k.{column} as date) as {column}"))
        .join(",\n       ");
    let (text, refactoring) = write_at(&from_kinds(&every_type), level(8, 0));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(text.matches(":> date").count(), measured.len(), "{text}");
    assert_eq!(refactoring.decide_places, []);
}

#[test]
fn a_cast_to_a_time_is_the_operator_only_from_level_8() {
    let model = from_orders(
        "cast(o.status as time) as s,\n       convert(o.order_id, time(6)) as i",
    );
    for at in [level(8, 0), level(8, 1)] {
        let (text, refactoring) = write_at(&model, at);
        assert_eq!(
            text,
            from_orders("o.status :> time as s,\n       o.order_id :> time(6) as i"),
            "{at:?}"
        );
        assert_eq!(refactoring.decide_places, []);
    }
    for at in [level(7, 0), level(7, 5)] {
        let (text, refactoring) = write_at(&model, at);
        assert_eq!(text, model, "{at:?}");
        assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
        let shown = at.unwrap();
        assert_eq!(
            decisions(&refactoring),
            [
                (
                    1,
                    format!(
                        "at this warehouse's conversion level ({shown}) `cast(… as time)` is an error for a value that is no time, and `… :> time` gives `00:00:00`"
                    )
                ),
                (
                    2,
                    format!(
                        "at this warehouse's conversion level ({shown}) `cast(… as time(6))` is an error for a value that is no time, and `… :> time(6)` gives `00:00:00`"
                    )
                ),
            ],
            "{at:?}"
        );
        assert_eq!(
            offers_at(&model, "cast(o.status as time)", at),
            [
                "Write `:> time` (a value that is no time gives `00:00:00`, not an error)"
            ]
        );
    }
    let (_, refactoring) = write_at(&model, level(6, 5));
    assert_eq!(
        decisions(&refactoring)[0].1,
        "at this warehouse's conversion level (6.5) `cast(… as time)` gives NULL for a value that is no time, and `… :> time` gives `00:00:00`"
    );
}

#[test]
fn a_cast_to_a_date_at_level_6_5_is_a_finding_that_names_the_level_and_null_against_the_zero_date()
 {
    let model = from_orders(
        "cast(o.ordered_at as date) as d,\n       cast(o.ordered_at as datetime(6)) as s",
    );
    for at in [level(6, 0), level(6, 5)] {
        let (text, refactoring) = write_at(&model, at);
        assert_eq!(text, model);
        let shown = at.unwrap();
        assert_eq!(
            decisions(&refactoring),
            [
                (
                    1,
                    format!(
                        "at this warehouse's conversion level ({shown}) `cast(… as date)` gives NULL for a value that is no date, and `… :> date` gives the zero date"
                    )
                ),
                (
                    2,
                    format!(
                        "at this warehouse's conversion level ({shown}) `cast(… as datetime(6))` gives NULL for a value that is no date, and `… :> datetime(6)` gives the zero date"
                    )
                ),
            ]
        );
    }
    assert_eq!(
        offers_at(&model, "cast(o.ordered_at as date)", level(6, 5)),
        ["Write `:> date` (a value that is no date gives the zero date, not NULL)"]
    );
    assert_eq!(
        offers_at(&model, "cast(o.ordered_at as datetime(6))", level(6, 5)),
        [
            "Write `:> datetime(6)` (a value that is no date gives the zero date, not NULL)"
        ]
    );
}

#[test]
fn a_cast_to_a_date_with_no_level_known_is_a_finding_that_says_go_live_once_and_offers_no_fix()
 {
    let model = from_orders(
        "cast(o.ordered_at as date) as d,\n       cast(o.status as time) as t,\n       cast(o.status as char(10)) as c",
    );
    let (text, refactoring) = write_at(&model, None);
    assert_eq!(
        text,
        from_orders(
            "cast(o.ordered_at as date) as d,\n       cast(o.status as time) as t,\n       o.status :> varchar(10) as c"
        )
    );
    assert_eq!(
        decisions(&refactoring),
        said(&[
            (
                1,
                "whether `cast(… as date)` and `… :> date` are the same thing depends on how the warehouse converts a value that is no date, and dbt S2 has not read that from the warehouse yet: go live once"
            ),
            (
                2,
                "whether `cast(… as time)` and `… :> time` are the same thing depends on how the warehouse converts a value that is no time, and dbt S2 has not read that from the warehouse yet: go live once"
            ),
        ])
    );
    assert_eq!(
        offers_at(&model, "cast(o.ordered_at as date)", None),
        Vec::<String>::new()
    );
    let (vault, path) = with_model(&kinds_vault(), "casts_at_a_level", &model);
    let settings = with_states(
        one_rule_settings(&vault),
        [(StyleRule::CastFunction, RuleState::Fix)],
    );
    let refactoring = refactor_at(&vault, &path, &settings, None);
    let after = apply(&vault, &path, &refactoring);
    assert!(
        after.contains("cast(o.ordered_at as date)"),
        "a decision has no fix to make where the level is not known: {after}"
    );
}

#[test]
fn a_cast_of_a_decimal_with_a_scale_a_float_or_a_double_to_a_date_is_a_finding_that_says_rounded_against_cut_off()
 {
    let model = from_kinds(
        "cast(k.frac as date) as a,\n       cast(k.fl as datetime) as b,\n       cast(k.db as datetime(6)) as c,\n       convert(k.db, time) as d",
    );
    for at in [level(8, 0), level(8, 1)] {
        let (text, refactoring) = write_at(&model, at);
        assert_eq!(text, model, "{at:?}");
        assert_eq!(
            decisions(&refactoring),
            said(&[
                (
                    1,
                    "`cast(… as date)` rounds a number with a fraction before it reads it as a date; `… :> date` cuts the fraction off"
                ),
                (
                    2,
                    "`cast(… as datetime)` rounds a number with a fraction before it reads it as a date; `… :> datetime` cuts the fraction off"
                ),
                (
                    3,
                    "`cast(… as datetime(6))` rounds a number with a fraction before it reads it as a date; `… :> datetime(6)` cuts the fraction off"
                ),
                (
                    4,
                    "`cast(… as time)` rounds a number with a fraction before it reads it as a time; `… :> time` cuts the fraction off"
                ),
            ]),
            "{at:?}"
        );
    }
    assert_eq!(
        offers_at(&model, "cast(k.frac as date)", level(8, 0)),
        ["Write `:> date` (a number with a fraction is cut off, not rounded)"]
    );
    assert_eq!(
        offers_at(&model, "convert(k.db, time)", level(8, 0)),
        ["Write `:> time` (a number with a fraction is cut off, not rounded)"]
    );
}

#[test]
fn a_cast_of_a_decimal_without_a_scale_to_a_date_is_the_operator() {
    let model = from_kinds("cast(k.whole as date) as w");
    let (text, refactoring) = write_at(&model, level(8, 0));
    assert_eq!(text, from_kinds("k.whole :> date as w"));
    assert_eq!(refactoring.decide_places, []);
}

#[test]
fn a_cast_of_a_value_of_unknown_type_to_a_date_is_a_finding_with_the_fix_as_a_decision()
{
    let model = from_orders("cast(coalesce(o.status, o.order_id) as date) as d");
    let (text, refactoring) = write_at(&model, level(8, 0));
    assert_eq!(text, model);
    assert_eq!(
        decisions(&refactoring),
        said(&[(
            1,
            "`cast(… as date)` is `… :> date` but for a decimal with a fraction, a float, a double or a bit, and the type of this value is not known offline"
        )])
    );
    assert_eq!(
        offers_at(&model, "cast(coalesce", level(8, 0)),
        ["Write `:> date` (a number with a fraction is cut off, not rounded)"]
    );
    let (vault, path) = with_model(&kinds_vault(), "casts_at_a_level", &model);
    let settings = with_states(
        one_rule_settings(&vault),
        [(StyleRule::CastFunction, RuleState::Fix)],
    );
    let refactoring = refactor_at(&vault, &path, &settings, level(8, 0));
    assert_eq!(
        apply(&vault, &path, &refactoring),
        from_orders("coalesce(o.status, o.order_id) :> date as d")
    );
}

#[test]
fn a_cast_of_a_bit_to_a_time_is_a_finding_without_a_fix() {
    let model = from_kinds(
        "cast(k.flags as time) as t,\n       cast(k.flags as date) as d,\n       cast(k.spot as time) as p",
    );
    let (text, refactoring) = write_at(&model, level(8, 0));
    assert_eq!(text, model);
    assert_eq!(
        decisions(&refactoring),
        said(&[
            (
                1,
                "`cast(… as time)` and `… :> time` were not compared for a value of type bit"
            ),
            (
                2,
                "`cast(… as date)` and `… :> date` were not compared for a value of type bit"
            ),
            (
                3,
                "`cast(… as time)` and `… :> time` were not compared for a value of type geographypoint"
            ),
        ])
    );
    assert_eq!(
        offers_at(&model, "cast(k.flags as time)", level(8, 0)),
        Vec::<String>::new()
    );
}

#[test]
fn a_cast_to_char_n_does_not_ask_for_the_level() {
    let model = from_orders("cast(o.status as char(10)) as s");
    for at in [None, level(6, 5), level(7, 5), level(8, 0), level(8, 1)] {
        let (text, refactoring) = write_at(&model, at);
        assert_eq!(text, from_orders("o.status :> varchar(10) as s"), "{at:?}");
        assert_eq!(refactoring.decide_places, [], "{at:?}");
    }
}

#[test]
fn the_decimal_finding_says_the_operator_is_an_error_from_level_8_0_on() {
    let model = from_orders("cast(o.amount as decimal(10, 2)) as a");
    for at in [None, level(6, 5), level(7, 5), level(8, 0), level(8, 1)] {
        let (text, refactoring) = write_at(&model, at);
        assert_eq!(text, model);
        assert_eq!(
            decisions(&refactoring),
            said(&[(
                1,
                "`cast(… as decimal(10, 2))` keeps the largest value that fits when a value is too large; `… :> decimal(10, 2)` does the same below conversion level 8.0 and is an error (SingleStore 2312) from 8.0 on"
            )]),
            "{at:?}"
        );
        assert_eq!(
            offers_at(&model, "cast(o.amount", at),
            [
                "Write `:> decimal(10, 2)` (from conversion level 8.0 on, a value that is too large is an error)"
            ],
            "{at:?}"
        );
    }
}

#[test]
fn the_unsigned_finding_names_a_float_or_a_double_of_2_63_or_more() {
    let model = from_orders("cast(o.order_id as unsigned) as u");
    let (_, refactoring) = write_at(&model, level(8, 0));
    assert_eq!(
        decisions(&refactoring),
        said(&[(
            1,
            "`cast(… as unsigned)` wraps a negative number around to a huge one and cuts a float or a double of 2^63 or more off at 2^63 - 1; `… :> bigint unsigned` gives 0 for a negative number and keeps a float or a double of 2^63 or more"
        )])
    );
    assert_eq!(
        offers_at(&model, "cast(o.order_id", level(8, 0)),
        [
            "Write `:> bigint unsigned` (a negative number gives 0, and a float or a double of 2^63 or more is no longer cut off at 2^63 - 1)"
        ]
    );
    let (_, no_level) = write_at(&model, None);
    assert_eq!(decisions(&no_level), decisions(&refactoring));
}

#[test]
fn the_level_is_read_as_major_and_minor_and_anything_else_is_not_known() {
    for (text, major, minor) in [
        ("6.0", 6, 0),
        ("6.5", 6, 5),
        ("7.0", 7, 0),
        ("7.5", 7, 5),
        ("8.0", 8, 0),
        ("8.1", 8, 1),
        (" 8.0\n", 8, 0),
        ("10.25", 10, 25),
    ] {
        assert_eq!(
            ConversionLevel::read(text),
            Some(ConversionLevel::new(major, minor)),
            "{text:?}"
        );
    }
    for text in [
        "",
        " ",
        "8",
        "8.",
        ".5",
        "a.b",
        "8.x",
        "8.0.1",
        "-8.0",
        "+8.0",
        "8,0",
        "high",
        "99999999.0",
    ] {
        assert_eq!(ConversionLevel::read(text), None, "{text:?}");
    }
    assert!(ConversionLevel::new(6, 5) < ConversionLevel::new(7, 0));
    assert!(ConversionLevel::new(7, 5) < ConversionLevel::new(8, 0));
    assert!(ConversionLevel::new(8, 0) < ConversionLevel::new(8, 1));
    assert_eq!(ConversionLevel::new(8, 0).to_string(), "8.0");
}

#[test]
fn cast_operator_rewrites_cast_and_convert() {
    let model = from_orders(
        "cast(o.ordered_at as date) as a, convert(o.order_id, datetime(6)) as b, cast( o.status  as  time ) as c",
    );
    let (text, _) = write_at(&model, level(8, 0));
    assert_eq!(
        text,
        from_orders(
            "o.ordered_at :> date as a, o.order_id :> datetime(6) as b, o.status :> time as c"
        )
    );
}

#[test]
fn cast_of_an_expression_gets_parentheses() {
    let model = from_orders(
        "cast(o.order_id + o.customer_id as date) as a, cast(-1 as date) as b, cast((o.order_id) as date) as c, cast('2024-01-01' as date) as e, cast(case when o.order_id > 1 then 1 end as date) as f",
    );
    let (text, refactoring) = write_at(&model, level(8, 0));
    assert_eq!(
        text,
        from_orders(
            "(o.order_id + o.customer_id) :> date as a, (-1) :> date as b, (o.order_id) :> date as c, '2024-01-01' :> date as e, (case when o.order_id > 1 then 1 end) :> date as f"
        ),
        "{}",
        refactoring.report
    );
}

#[test]
fn cast_of_a_cast_is_written_with_parentheses_around_the_inner_one() {
    let model = from_orders("cast(cast(o.ordered_at as date) as datetime) as a");
    let (text, refactoring) = write_at(&model, level(8, 0));
    assert_eq!(
        text,
        from_orders("(o.ordered_at :> date) :> datetime as a"),
        "{}",
        refactoring.report
    );
}

#[test]
fn the_golden_model_leaves_the_cast_it_cannot_type() {
    let vault = style_vault();
    let refactoring = refactor_at(
        &vault,
        "models/marts/customer_orders.sql",
        &settings_of(&vault),
        level(8, 0),
    );
    assert_eq!(
        decisions(&refactoring),
        said(&[(
            21,
            "`cast(… as date)` is `… :> date` but for a decimal with a fraction, a float, a double or a bit, and the type of this value is not known offline"
        )])
    );
}

// ---- style.cast_style: function ----------------------------------------------------------

/// The model refactored at `level` with the cast rule alone, written as calls.
fn write_as_calls_at(
    model: &str,
    level: Option<ConversionLevel>,
) -> (String, FileRefactoring) {
    let (vault, path) = with_model(&kinds_vault(), "casts_as_calls", model);
    let rules = only(StyleRule::CastOperator, &settings_of(&vault));
    let rules = with_options(rules, |settings| {
        settings.cast_style = CastPreference::Function;
    });
    let refactoring = refactor_at(&vault, &path, &rules, level);
    let text = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => vault.text(&path).to_string(),
    };
    (text, refactoring)
}

#[test]
fn casts_that_stand_in_each_other_are_all_written_as_calls_and_each_is_counted_once() {
    let model = from_orders("(o.ordered_at :> date) :> date as d");
    let (text, refactoring) = write_as_calls_at(&model, level(8, 0));
    assert_eq!(
        text,
        from_orders("cast(cast(o.ordered_at as date) as date) as d"),
        "{}",
        refactoring.report
    );
    let changed: Vec<_> = refactoring
        .changed_by_rule
        .iter()
        .map(|rule| (rule.rule.expect_built_in(), rule.places))
        .collect();
    assert_eq!(
        changed,
        [(StyleRule::CastOperator, 2)],
        "{}",
        refactoring.report
    );
    // The model needs no second run.
    let (again, second) = write_as_calls_at(&text, level(8, 0));
    assert_eq!(again, text);
    assert!(second.changes.is_none(), "{}", second.report);
}

#[test]
fn cast_operator_in_function_mode_rewrites_safe_operator_casts_and_leaves_refused_types()
 {
    let model = from_orders(
        "o.ordered_at :> date as d,\n       o.status :> varchar(10) as s,\n       o.order_id :> datetime(6) as dt,\n       o.order_id :> bigint as i,\n       o.status :> decimal(10, 2) as m",
    );
    let (text, refactoring) = write_as_calls_at(&model, level(8, 0));
    assert_eq!(
        text,
        from_orders(
            "cast(o.ordered_at as date) as d,\n       cast(o.status as char(10)) as s,\n       cast(o.order_id as datetime(6)) as dt,\n       o.order_id :> bigint as i,\n       o.status :> decimal(10, 2) as m"
        ),
        "{}",
        refactoring.report
    );
    let changed: Vec<_> = refactoring
        .changed_by_rule
        .iter()
        .map(|rule| (rule.rule.expect_built_in(), rule.places))
        .collect();
    assert_eq!(changed, [(StyleRule::CastOperator, 3)]);
    // Below its conversion level the operator of a date is not the call's: left.
    let (text, _) = write_as_calls_at(&model, level(6, 5));
    assert!(text.contains("o.ordered_at :> date"), "{text}");
    // A value of a type that is not known offline: left, as `char(n)` is.
    let unknown = "select a :> varchar(10) as s, a :> date as d\nfrom {{ ref('stg_orders') }} as a\n";
    let (text, _) = write_as_calls_at(unknown, level(8, 0));
    assert_eq!(text, unknown);
    // Written the other way again: the operator of the same casts is the same tree.
    let (round, _) = write_at(
        &from_orders(
            "cast(o.ordered_at as date) as d,\n       cast(o.status as char(10)) as s,\n       cast(o.order_id as datetime(6)) as dt",
        ),
        level(8, 0),
    );
    assert_eq!(
        round,
        from_orders(
            "o.ordered_at :> date as d,\n       o.status :> varchar(10) as s,\n       o.order_id :> datetime(6) as dt"
        )
    );
}
