//! The rules a project defines itself, in *Refactor File*: how they are proven, what
//! they report, and when they are left.

use std::cell::Cell;
use std::path::Path;

use super::findings::findings_of;
use super::pipeline::{
    apply, only_these, refactor, style_vault, with_model, with_options,
};
use crate::project_rules::{PlaceKind, PlaceRules, RulesInForce};
use crate::style::pipeline::{FileOutcome, FileRefactoring, StyleOptions};
use crate::style::report::Connectivity;
use crate::tests::vault::{Vault, model_id};
use crate::{
    CaptureGuard, CustomRuleId, CustomRuleMode, CustomRuleSpec, FixOfferRequest,
    FunctionRename, PatternSource, ReplacementTemplate, ResultColumn, ResultTypes,
    RuleState, ShownAs, StyleRuleRef, TypeRename, TypesNotChecked, offer_style_fixes,
    refactor_file_on_warehouse,
};

fn spec(id: &str, matching: &str, replacing: Option<&str>) -> CustomRuleSpec {
    CustomRuleSpec {
        id: CustomRuleId::parse(id).expect("an id"),
        summary: format!("write it the project's way ({id})"),
        pattern: PatternSource::new(matching),
        replacement: replacing.map(ReplacementTemplate::new),
        because: Some("the project says so".to_string()),
        mode: CustomRuleMode::Fix,
        guards: Vec::new(),
    }
}

fn id(name: &str) -> CustomRuleId {
    CustomRuleId::parse(name).expect("an id")
}

/// Every built-in rule off, the project's own rules as given.
fn only_custom(vault: &Vault, rules: Vec<CustomRuleSpec>) -> RulesInForce {
    with_options(only_these(vault, &[]), |settings| {
        settings.custom_rules = rules
    })
}

fn left_of(refactoring: &FileRefactoring) -> Vec<(String, String)> {
    refactoring
        .left_places
        .iter()
        .map(|place| {
            let rule = place.rule.as_ref().map_or("(model)", StyleRuleRef::id);
            (rule.to_string(), place.reason.clone())
        })
        .collect()
}

const NULL_DEFAULT: &str =
    "select ifnull(o.amount, 0) as a, o.order_id\nfrom {{ ref('stg_orders') }} as o\n";

#[test]
fn function_renames_and_type_renames_shorthands_rewrite_and_prove_on_tree() {
    let vault = style_vault();
    let rules = with_options(only_these(&vault, &[]), |settings| {
        settings.function_renames = vec![FunctionRename {
            from: "substr".into(),
            to: "substring".into(),
            arity: Some(3),
            because: Some("standardize on ANSI `substring`".into()),
            mode: CustomRuleMode::Fix,
        }];
        settings.type_renames = vec![TypeRename {
            from: "decimal(10, 2)".into(),
            to: "decimal(12, 2)".into(),
        }];
    });
    let (vault, path) = with_model(
        &vault,
        "renames",
        "select SUBSTR(o.status, 1, 2) as s, substr(o.status, 1) as t,\n       o.amount :> decimal(10, 2) as a, cast(o.amount as DECIMAL(10,2)) as b\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select substring(o.status, 1, 2) as s, substr(o.status, 1) as t,\n       o.amount :> decimal(12, 2) as a, cast(o.amount as decimal(12, 2)) as b\nfrom {{ ref('stg_orders') }} as o\n"
    );
    let changed: Vec<(String, usize)> = refactoring
        .changed_by_rule
        .iter()
        .map(|step| (step.rule.id().to_string(), step.places))
        .collect();
    assert_eq!(
        changed,
        [
            ("function-rename-substr-to-substring-3".to_string(), 1),
            ("type-rename-decimal-10-2-to-decimal-12-2".to_string(), 1),
            (
                "type-rename-decimal-10-2-to-decimal-12-2-operator".to_string(),
                1
            ),
        ]
    );
    // The model needs no second run.
    let (again, _) = (
        vault.with_files(&[(&path, &apply(&vault, &path, &refactoring))]),
        (),
    );
    assert_eq!(
        refactor(&again, &path, &rules).outcome,
        FileOutcome::NothingToDo
    );
}

#[test]
fn function_rename_without_arity_matches_any_argument_count() {
    let vault = style_vault();
    let rename = |from: &str, to: &str| FunctionRename {
        from: from.into(),
        to: to.into(),
        arity: None,
        because: None,
        mode: CustomRuleMode::Fix,
    };
    let rules = with_options(only_these(&vault, &[]), |settings| {
        settings.function_renames = vec![
            rename("substr", "substring"),
            rename("ifnull", "coalesce"),
            rename("trim", "btrim"),
        ];
    });
    let (vault, path) = with_model(
        &vault,
        "renames_any_arity",
        "select substr(o.status, 1, 2) as s, SUBSTR(o.status, 3) as t, ifnull(o.amount, 0) as a,\n       trim(o.status) as u\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select substring(o.status, 1, 2) as s, substring(o.status, 3) as t, coalesce(o.amount, 0) as a,\n       btrim(o.status) as u\nfrom {{ ref('stg_orders') }} as o\n"
    );
}

#[test]
fn function_rename_of_syntax_with_words_of_its_own_is_refused_with_the_reason() {
    let rename = |from: &str, arity: Option<usize>| FunctionRename {
        from: from.into(),
        to: "other".into(),
        arity,
        because: None,
        mode: CustomRuleMode::Fix,
    };
    for name in ["cast", "extract", "convert", "overlay", "interval"] {
        for arity in [None, Some(2)] {
            let refused =
                crate::CompiledCustomRule::lower_function_rename(&rename(name, arity))
                    .expect_err(name);
            assert!(
                matches!(&refused, crate::PatternError::SyntaxOfItsOwn { name: found } if found == name),
                "{name}: {refused}"
            );
        }
    }
    for name in ["substr", "substring", "trim", "ceil", "floor", "nvl"] {
        assert!(
            crate::CompiledCustomRule::lower_function_rename(&rename(name, None))
                .is_ok(),
            "{name}"
        );
    }
}

#[test]
fn custom_sql_rule_auto_applies_in_refactor_file_and_reports_under_project_rules() {
    let vault = style_vault();
    let rules = only_custom(
        &vault,
        vec![spec(
            "null-default",
            "ifnull($a, $b)",
            Some("coalesce($a, $b)"),
        )],
    );
    let (vault, path) = with_model(&vault, "defaults", NULL_DEFAULT);
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select coalesce(o.amount, 0) as a, o.order_id\nfrom {{ ref('stg_orders') }} as o\n"
    );
    assert!(
        refactoring
            .report
            .contains("By project-defined rules (1 place, 1 rule)\n  null-default"),
        "{}",
        refactoring.report
    );
    assert!(
        refactoring
            .report
            .contains("`ifnull(o.amount, 0)` is now `coalesce(o.amount, 0)`"),
        "{}",
        refactoring.report
    );
    assert_eq!(refactoring.places, 1);
    assert_eq!(refactoring.rules, 1);
    assert_eq!(
        refactoring.changed_by_rule[0].rule,
        StyleRuleRef::Custom(id("null-default"))
    );
    // The text a project writes about its rule goes through the same sentence rules as
    // the rest: a backtick or a line break in it cannot break the report.
    let mut hostile = spec("null-default", "ifnull($a, $b)", Some("coalesce($a, $b)"));
    hostile.summary = "use `coalesce`\nthen **bold**".to_string();
    let rules = only_custom(&style_vault(), vec![hostile]);
    let refactoring = refactor(&vault, &path, &rules);
    assert!(refactoring.report.contains("`ifnull(o.amount, 0)` is now"));
    assert!(
        !refactoring.report.contains("then **bold**\n"),
        "{}",
        refactoring.report
    );
}

#[test]
fn custom_sql_rule_handles_nested_calls_across_multiple_rounds() {
    let vault = style_vault();
    let rules = only_custom(
        &vault,
        vec![spec(
            "null-default",
            "ifnull($a, $b)",
            Some("coalesce($a, $b)"),
        )],
    );
    let (vault, path) = with_model(
        &vault,
        "nested",
        "select ifnull(ifnull(o.amount, o.order_id), ifnull(0, 1)) as a\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select coalesce(coalesce(o.amount, o.order_id), coalesce(0, 1)) as a\nfrom {{ ref('stg_orders') }} as o\n"
    );
    assert_eq!(refactoring.places, 3);
}

#[test]
fn custom_sql_rule_stops_gracefully_on_mutual_cycle_between_two_rules() {
    let vault = style_vault();
    let rules = only_custom(
        &vault,
        vec![
            spec("to-coalesce", "ifnull($a, $b)", Some("coalesce($a, $b)")),
            spec("to-ifnull", "coalesce($a, $b)", Some("ifnull($a, $b)")),
        ],
    );
    let (vault, path) = with_model(&vault, "cycle", NULL_DEFAULT);
    let refactoring = refactor(&vault, &path, &rules);
    // The first rule is made; the second would bring the model back to the text it had.
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert!(
        apply(&vault, &path, &refactoring).starts_with("select coalesce(o.amount, 0)")
    );
    let left = left_of(&refactoring);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].0, "to-ifnull");
    assert!(left[0].1.contains("written before"), "{left:?}");
}

#[test]
fn custom_rule_that_writes_its_capture_many_times_stops_before_the_model_explodes() {
    let vault = style_vault();
    let many = vec!["$x"; 16].join(" + ");
    let rules = only_custom(
        &vault,
        vec![spec("blow-up", "dbl($x)", Some(&format!("dbl2({many})")))],
    );
    let nested = format!(
        "select {}o.amount{} as a\nfrom {{{{ ref('stg_orders') }}}} as o\n",
        "dbl(".repeat(8),
        ")".repeat(8)
    );
    let (vault, path) = with_model(&vault, "blowup", &nested);
    let refactoring = refactor(&vault, &path, &rules);
    // The proof would write a tree of 16 to the power of 8 nodes: it is refused before.
    let left = left_of(&refactoring);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].0, "blow-up");
    assert!(left[0].1.contains("so many times"), "{left:?}");
    assert!(refactoring.changes.is_none(), "{}", refactoring.report);
}

#[test]
fn a_model_that_holds_the_words_the_proof_writes_its_holes_with_cannot_make_it_loop() {
    // The proof writes a hole as `__s2ph_<n>`; a column of the model of that name used
    // to be read as a hole again and again, in a tree that grew without end.
    let vault = style_vault();
    let rules = only_custom(&vault, vec![spec("dbl-to-g", "dbl($x)", Some("g($x)"))]);
    let model = "select dbl(__s2ph_0 + 1) as a, dbl(__s2ph_1) as b\nfrom (select o.amount as __s2ph_0, o.amount as __s2ph_1 from {{ ref('stg_orders') }} as o) as h\n";
    let (vault, path) = with_model(&vault, "holes", model);
    let refactoring = refactor(&vault, &path, &rules);
    assert!(refactoring.changes.is_none(), "{}", refactoring.report);
    // The same model without those words is rewritten.
    let plain = model.replace("__s2ph_", "ph_");
    let (vault, path) = with_model(&vault, "holes_plain", &plain);
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select g(ph_0 + 1) as a, g(ph_1) as b\nfrom (select o.amount as ph_0, o.amount as ph_1 from {{ ref('stg_orders') }} as o) as h\n"
    );
}

#[test]
fn a_rename_that_cannot_be_made_says_why_in_its_own_words() {
    use crate::style::custom::CompiledCustomRule;
    let rename = |from: &str, to: &str, arity: Option<usize>| FunctionRename {
        from: from.into(),
        to: to.into(),
        arity,
        because: None,
        mode: CustomRuleMode::Fix,
    };
    let said = |rename: FunctionRename| {
        CompiledCustomRule::lower_function_rename(&rename)
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default()
    };
    assert!(
        said(rename("substr", "substring", Some(9))).contains("more than 8 arguments"),
        "{}",
        said(rename("substr", "substring", Some(9)))
    );
    let long = "a_very_long_name_of_a_function_it_is";
    assert!(
        said(rename(long, long, None)).contains("longer than an id may be"),
        "{}",
        said(rename(long, long, None))
    );
    assert!(said(rename("bad name", "x", None)).contains("cannot be a function"));
}

#[test]
fn custom_rule_that_would_make_the_model_much_longer_is_left_with_the_reason() {
    let vault = style_vault();
    let many = vec!["$x"; 16].join(", ");
    let rules = only_custom(
        &vault,
        vec![spec(
            "long-way",
            "dbl($x)",
            Some(&format!("concat({many})")),
        )],
    );
    let model = format!(
        "select dbl('{}') as a\nfrom {{{{ ref('stg_orders') }}}} as o\n",
        "x".repeat(2_500)
    );
    let (vault, path) = with_model(&vault, "longway", &model);
    let refactoring = refactor(&vault, &path, &rules);
    let left = left_of(&refactoring);
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(
        left[0].1.contains("more than four times as long"),
        "{left:?}"
    );
    assert!(refactoring.changes.is_none(), "{}", refactoring.report);
}

#[test]
fn custom_rule_in_decide_mode_emits_information_finding_and_quick_fix_without_auto_applying()
 {
    let vault = style_vault();
    let mut decide = spec("null-default", "ifnull($a, $b)", Some("coalesce($a, $b)"));
    decide.mode = CustomRuleMode::Decide;
    let only_finds = spec("no-order-id", "o.order_id", None);
    let rules = only_custom(&vault, vec![decide, only_finds]);
    let (vault, path) = with_model(&vault, "decides", NULL_DEFAULT);
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.report
    );
    assert!(refactoring.changes.is_none());
    assert_eq!(refactoring.to_decide, 2);
    assert!(
        refactoring.report.contains("For you to decide (2"),
        "{}",
        refactoring.report
    );
    let found = findings_of(&vault, &path, &rules);
    let shown: Vec<(&str, ShownAs, usize)> = found
        .findings
        .iter()
        .map(|finding| (finding.rule.id(), finding.shown_as, finding.fixes.len()))
        .collect();
    assert_eq!(
        shown,
        [
            ("null-default", ShownAs::Information, 1),
            ("no-order-id", ShownAs::Information, 0)
        ]
    );
    assert_eq!(found.changes, 0);
    // The quick fix is offered through the same path as any fix, and is proven.
    let options = StyleOptions {
        rules: &rules,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let world = vault.world();
    let offers = offer_style_fixes(&FixOfferRequest {
        world: &world,
        file: Path::new(&path),
        rule: StyleRuleRef::Custom(id("null-default")),
        offset: found.findings[0].span.start,
        options,
    });
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].title, "write it the project's way (null-default)");
    let fix = offers[0].plan.as_ref().expect("a proven fix");
    assert_eq!(
        crate::apply_edits(vault.text(&path), &fix.changes.edits),
        "select coalesce(o.amount, 0) as a, o.order_id\nfrom {{ ref('stg_orders') }} as o\n"
    );
    // A project that decides the rule makes the change in Refactor File.
    let decided = rules
        .clone()
        .then(
            &PlaceRules::of(PlaceKind::CommandLine)
                .name_custom(&id("null-default"), RuleState::Fix),
        )
        .finalize();
    let refactoring = refactor(&vault, &path, &decided);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
}

const SAFE_DIVIDE: &str =
    "{% macro safe_divide(a, b) %}{{ a }} / nullif({{ b }}, 0){% endmacro %}\n";

#[test]
fn custom_jinja_macro_rule_rerenders_and_proves_columns_and_lineage() {
    let vault = style_vault().with_files(&[("macros/safe_divide.sql", SAFE_DIVIDE)]);
    let mut divide = spec(
        "prefer-safe-divide",
        "$num / nullif($den, 0)",
        Some("{{ safe_divide('$num', '$den') }}"),
    );
    divide.guards = vec![("den".to_string(), CaptureGuard::NotLiteral)];
    let rules = only_custom(&vault, vec![divide]);
    let (vault, path) = with_model(
        &vault,
        "ratios",
        "select o.amount / nullif(o.order_id, 0) as ratio, o.amount / nullif(2, 0) as lit\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    let after = apply(&vault, &path, &refactoring);
    assert_eq!(
        after,
        "select {{ safe_divide('o.amount', 'o.order_id') }} as ratio, o.amount / nullif(2, 0) as lit\nfrom {{ ref('stg_orders') }} as o\n"
    );
    assert!(
        refactoring.report.contains("By project-defined rules"),
        "{}",
        refactoring.report
    );
    // What the macro writes is not offered again, and the model needs no second run.
    let again = vault.with_files(&[(&path, &after)]);
    let second = refactor(&again, &path, &rules);
    assert_eq!(
        second.outcome,
        FileOutcome::NothingToDo,
        "{}",
        second.report
    );
    assert!(second.left_places.is_empty(), "{:?}", second.left_places);
    // A macro that does not write what the pattern matched changes the columns: dropped.
    let wrong = vault.with_files(&[(
        "macros/safe_divide.sql",
        "{% macro safe_divide(a, b) %}{{ b }} / nullif({{ a }}, 0){% endmacro %}\n",
    )]);
    let refactoring = refactor(&wrong, &path, &rules);
    assert_eq!(refactoring.outcome, FileOutcome::NothingProven);
    assert!(refactoring.changes.is_none());
    let left = left_of(&refactoring);
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(
        left[0]
            .1
            .contains("the model would not return the same columns"),
        "{left:?}"
    );
}

#[test]
fn custom_rule_whose_rewrite_reads_another_column_is_dropped_by_the_column_proof() {
    let vault = style_vault();
    let rules = only_custom(
        &vault,
        vec![spec(
            "null-default",
            "ifnull($a, $b)",
            Some("$a + o.customer_id"),
        )],
    );
    let (vault, path) = with_model(&vault, "reads_more", NULL_DEFAULT);
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingProven,
        "{}",
        refactoring.report
    );
    assert!(refactoring.changes.is_none());
    assert!(
        left_of(&refactoring)[0]
            .1
            .contains("the model would not return the same columns"),
        "{:?}",
        left_of(&refactoring)
    );
}

/// Answers the types of the columns from the compiled SQL of the first render.
struct Warehouse {
    answer: fn(&str) -> Result<Vec<ResultColumn>, TypesNotChecked>,
    asked: Cell<usize>,
}

impl ResultTypes for Warehouse {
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

#[test]
fn custom_rule_is_dropped_when_live_warehouse_reports_changed_column_type() {
    let vault = style_vault();
    let rules = only_custom(
        &vault,
        vec![spec(
            "null-default",
            "ifnull($a, $b)",
            Some("coalesce($a, $b)"),
        )],
    );
    let (vault, path) = with_model(&vault, "typed", NULL_DEFAULT);
    let run = |answer: fn(&str) -> Result<Vec<ResultColumn>, TypesNotChecked>| {
        let warehouse = Warehouse {
            answer,
            asked: Cell::new(0),
        };
        let options = StyleOptions {
            rules: &rules,
            connectivity: Connectivity::Live,
            conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
        };
        let refactoring = refactor_file_on_warehouse(
            &vault.world(),
            Path::new(&path),
            &options,
            &warehouse,
        );
        (refactoring, warehouse.asked.get())
    };
    // The type stays: the rule is made, and the report says every type stayed.
    let (kept, asked) = run(|_| {
        Ok(vec![
            column("a", "decimal(10,2)"),
            column("order_id", "bigint"),
        ])
    });
    assert_eq!(kept.outcome, FileOutcome::Changes, "{}", kept.report);
    assert_eq!(asked, 2);
    assert!(
        kept.report
            .contains("SingleStore gives every column the same type as before.")
    );
    // The type of a column changes: the step is not made, and the report says which.
    let (dropped, _) = run(|sql| {
        let a = match sql.contains("coalesce(") {
            true => "bigint",
            false => "decimal(10,2)",
        };
        Ok(vec![column("a", a), column("order_id", "bigint")])
    });
    assert!(dropped.changes.is_none(), "{}", dropped.report);
    assert_eq!(
        left_of(&dropped),
        [(
            "null-default".to_string(),
            "this place was not changed: SingleStore gives the column `a` the type `bigint` where it gave `decimal(10,2)`"
                .to_string()
        )]
    );
}

#[test]
fn custom_rule_respects_model_meta_allow_and_per_rule_off_override() {
    let vault = style_vault();
    let rules = only_custom(
        &vault,
        vec![spec(
            "null-default",
            "ifnull($a, $b)",
            Some("coalesce($a, $b)"),
        )],
    );
    let (vault, path) = with_model(&vault, "allowed", NULL_DEFAULT);
    assert_eq!(
        refactor(&vault, &path, &rules).outcome,
        FileOutcome::Changes,
        "the rule is on by default"
    );
    // `meta: {dbt_s2: {allow: [null-default]}}` on the model.
    let (mut allowing, _) = with_model(&style_vault(), "allowed", NULL_DEFAULT);
    let node = allowing
        .project
        .snapshot
        .nodes
        .get_mut(&model_id("allowed"))
        .expect("the model");
    node.config.allowed_rules = vec!["Null-Default".to_string()];
    let refactoring = refactor(&allowing, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.report
    );
    assert!(findings_of(&allowing, &path, &rules).findings.is_empty());
    // `null-default: off` under `rules:`.
    let off = rules
        .clone()
        .then(
            &PlaceRules::of(PlaceKind::CommandLine)
                .name_custom(&id("null-default"), RuleState::Off),
        )
        .finalize();
    let refactoring = refactor(&vault, &path, &off);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.report
    );
    assert!(findings_of(&vault, &path, &off).findings.is_empty());
    // The rule the project settings name stays what they say.
    assert_eq!(
        off.style_ref_state(&StyleRuleRef::Custom(id("null-default"))),
        RuleState::Off
    );
}

#[test]
fn explain_text_of_a_custom_rule_is_built_from_the_words_of_the_project() {
    let mut rule = spec("null-default", "ifnull($a, $b)", Some("coalesce($a, $b)"));
    rule.summary = "use `coalesce`".to_string();
    rule.because = Some("one spelling\nis easier".to_string());
    rule.guards = vec![("b".to_string(), CaptureGuard::Literal)];
    let compiled = crate::CompiledCustomRule::compile(&rule).expect("compiles");
    let text = compiled.explain();
    assert!(
        text.starts_with("null-default (rule of this project)"),
        "{text}"
    );
    assert!(text.contains("use 'coalesce'"), "{text}");
    assert!(
        text.contains("It finds `ifnull($a, $b)`. It writes `coalesce($a, $b)`."),
        "{text}"
    );
    assert!(text.contains("Only where `$b` is a literal."), "{text}");
    assert!(text.contains("Why: one spelling is easier"), "{text}");
    assert!(
        text.contains("How it is proven: the compiled SQL before and after"),
        "{text}"
    );
    assert!(
        text.contains("`null-default: off` under `rules:`"),
        "{text}"
    );
    let finds_only = crate::CompiledCustomRule::compile(&spec(
        "no-current-user",
        "current_user()",
        None,
    ))
    .expect("compiles");
    assert!(
        finds_only.explain().contains("It only finds"),
        "{}",
        finds_only.explain()
    );
}

/// The column of the first backtick of each row of a section of the report, which is
/// where the sentence about the rule starts.
fn sentence_columns(report: &str, heading: &str) -> Vec<usize> {
    let section = report
        .split("\n\n")
        .find(|section| section.starts_with(heading))
        .unwrap_or_else(|| panic!("no section {heading:?} in\n{report}"));
    section
        .lines()
        .skip(1)
        .map(|line| {
            line.find('`')
                .unwrap_or_else(|| panic!("no sentence in {line:?}"))
        })
        .collect()
}

#[test]
fn report_columns_stay_aligned_when_a_rule_id_is_longer_than_the_column() {
    use crate::style::StyleRule::{NotEqual, RedundantElseNull};
    let vault = style_vault();
    let rules = with_options(
        only_these(&vault, &[NotEqual, RedundantElseNull]),
        |settings| {
            settings.function_renames = vec![FunctionRename {
                from: "substr".into(),
                to: "substring".into(),
                arity: Some(3),
                because: None,
                mode: CustomRuleMode::Fix,
            }];
            settings.custom_rules = vec![spec(
                "null-default",
                "ifnull($a, $b)",
                Some("coalesce($a, $b)"),
            )];
        },
    );
    let (vault, path) = with_model(
        &vault,
        "columns",
        "select substr(o.status, 1, 2) as s, ifnull(o.amount, 0) as a,\n       case when o.amount <> 1 then 1 else null end as c\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    for heading in ["Changed (", "By project-defined rules ("] {
        let columns = sentence_columns(&refactoring.report, heading);
        assert!(columns.len() >= 2, "{heading}: {}", refactoring.report);
        assert!(
            columns.windows(2).all(|pair| pair[0] == pair[1]),
            "{heading} rows start their sentences in columns {columns:?}:\n{}",
            refactoring.report
        );
    }
}
