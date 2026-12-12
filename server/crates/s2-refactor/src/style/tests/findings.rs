//! The findings of an open model, the count the lens shows, and the fixes the light
//! bulb offers with their proofs.

use std::path::Path;

use s2_sql::SqlText;

use super::golden::golden;
use super::pipeline::{refactor, settings_of, style_vault, with_states};
use crate::style::pipeline::StyleOptions;
use crate::style::report::Connectivity;
use crate::tests::vault::Vault;
use crate::{
    FixPlanRequest, FixRefusal, FixScope, RuleKind, RuleState, RulesInForce,
    StyleFindings, StyleFindingsRequest, StyleRule, apply_edits, find_style_findings,
    plan_style_fix,
};

pub(crate) fn findings_of(
    vault: &Vault,
    path: &str,
    settings: &RulesInForce,
) -> StyleFindings {
    let options = StyleOptions {
        rules: settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let node = vault
        .project
        .snapshot
        .nodes
        .values()
        .find(|node| node.file_path.as_deref() == Some(Path::new(path)))
        .expect("a model");
    let lineage = vault.project.lineage.find_node(&node.id).expect("traced");
    let catalog = &vault.project.catalog;
    find_style_findings(&StyleFindingsRequest {
        node,
        lineage,
        catalog,
        project: &vault.project.lineage,
        template: vault.text(path),
        options,
    })
}

/// One finding as the golden writes it: place, kind, rule, message and the fix titles.
fn describe_findings(vault: &Vault, path: &str, found: &StyleFindings) -> String {
    let text = SqlText::new(vault.text(path));
    let file = Path::new(path).file_name().unwrap().to_string_lossy();
    let mut lines = Vec::new();
    for finding in &found.findings {
        let start = text.line_column(finding.span.start);
        let end = text.line_column(finding.span.end);
        let kind = match finding.rule.expect_built_in().kind() {
            RuleKind::Decide => "information",
            _ => "hint",
        };
        lines.push(format!(
            "{file} {}:{}-{}:{} {kind} {} {}",
            start.line,
            start.column,
            end.line,
            end.column,
            finding.rule.id(),
            finding.message
        ));
        for (index, title) in finding.fixes.iter().enumerate() {
            let shown = match finding.rule.expect_built_in().kind() {
                RuleKind::Decide => title.clone(),
                _ => format!("Fix: {title}"),
            };
            let note = match (&finding.fix_unavailable, index) {
                (Some(reason), _) => format!("  (greyed out: {reason})"),
                _ => String::new(),
            };
            lines.push(format!("  {shown}{note}"));
        }
        if finding.rule.expect_built_in().kind() != RuleKind::Decide {
            lines.push(format!("  Fix all {} in this file", finding.rule.id()));
        }
        lines.push(format!("  Explain {}", finding.rule.id()));
    }
    lines.join("\n")
}

#[test]
fn the_findings_of_a_model_with_things_to_decide_are_the_golden_findings() {
    let vault = style_vault();
    let found = findings_of(
        &vault,
        "models/marts/order_checks.sql",
        &settings_of(&vault),
    );
    assert_eq!(
        describe_findings(&vault, "models/marts/order_checks.sql", &found),
        golden("findings", 1)
    );
}

#[test]
fn the_lens_counts_the_places_refactor_file_would_change() {
    let vault = style_vault();
    let settings = settings_of(&vault);
    let found = findings_of(&vault, "models/marts/customer_orders.sql", &settings);
    assert_eq!(found.changes, 18);
    let refactoring = refactor(&vault, "models/marts/customer_orders.sql", &settings);
    assert_eq!(found.changes, refactoring.places);
    let vault = vault.with_files(&[(
        "models/marts/followed.sql",
        &super::golden::fixture("edit/style/followed.sql"),
    )]);
    let clean = findings_of(&vault, "models/marts/followed.sql", &settings);
    assert_eq!((clean.changes, clean.findings.len()), (0, 0));
}

#[test]
fn the_lens_counts_the_places_refactor_file_would_change_in_the_macro_style() {
    let vault = style_vault();
    let settings = super::pipeline::macro_settings();
    let path = "models/marts/customer_orders.sql";
    let found = findings_of(&vault, path, &settings);
    let refactoring = refactor(&vault, path, &settings);
    assert_eq!((found.changes, refactoring.places), (18, 18));
}

#[test]
fn a_model_that_follows_the_style_has_no_finding_in_either_import_style() {
    use super::golden::fixture;
    let cte = settings_of(&style_vault());
    let macro_style = super::pipeline::macro_settings();
    let followed = [
        ("edit/style/customer_orders.after.sql", &cte),
        ("edit/style/followed.sql", &cte),
        ("edit/style/customer_orders.macro.after.sql", &macro_style),
        (
            "edit/style/imports/macro_many_lines.after.sql",
            &macro_style,
        ),
        ("edit/style/imports/macro_one_line.after.sql", &macro_style),
        (
            "edit/style/imports/macro_unknown_key.after.sql",
            &macro_style,
        ),
        (
            "edit/style/imports/macro_already_imports.after.sql",
            &macro_style,
        ),
        (
            "edit/style/imports/macro_new_call_then_final.after.sql",
            &macro_style,
        ),
    ];
    for (fixture_path, settings) in followed {
        let path = "models/marts/followed.sql";
        let vault = style_vault().with_files(&[(path, &fixture(fixture_path))]);
        let found = findings_of(&vault, path, settings);
        // The golden pair keeps `cast(o.first_order_at as date)`: the type of that value
        // is not known offline, so the cast is for its author to decide.
        let to_decide = usize::from(fixture_path.contains("customer_orders."));
        assert_eq!(
            (found.changes, found.findings.len()),
            (0, to_decide),
            "{fixture_path}: {found:?}"
        );
        let refactoring = refactor(&vault, path, settings);
        assert!(refactoring.changes.is_none(), "{fixture_path}");
    }
}

#[test]
fn a_place_in_a_jinja_block_has_a_finding_whose_fix_is_greyed_out_with_the_reason() {
    let vault = style_vault();
    let found = findings_of(
        &vault,
        "models/marts/order_updates.sql",
        &settings_of(&vault),
    );
    let in_block = found
        .findings
        .iter()
        .find(|finding| finding.rule == StyleRule::NotEqual)
        .expect("a finding");
    assert_eq!(
        in_block.fix_unavailable.as_deref(),
        Some(
            "`<>` is inside a Jinja block (`{% if … %}`), which can render another text"
        )
    );
    assert_eq!(in_block.fixes, ["write `!=`"]);
    // The places outside the block are ones the lens counts (the `nvl`, the import and
    // the last select); the one inside is not.
    assert_eq!(found.changes, 3, "{found:?}");
}

#[test]
fn a_cast_with_no_alike_spelling_is_a_finding_to_decide_that_the_lens_does_not_count() {
    let vault = style_vault();
    let vault = vault.with_files(&[(
        "models/marts/casts.sql",
        "select cast(o.amount as char(10)) as a, cast(o.ordered_at as date) as b, cast(1e3 as char(10)) as c from {{ ref('stg_orders') }} as o\n",
    )]);
    let found = findings_of(&vault, "models/marts/casts.sql", &settings_of(&vault));
    let wording: Vec<&crate::StyleFinding> = found
        .findings
        .iter()
        .filter(|finding| finding.rule.expect_built_in().kind() == RuleKind::Wording)
        .collect();
    let rules: Vec<StyleRule> = wording
        .iter()
        .map(|finding| finding.rule.expect_built_in())
        .collect();
    assert_eq!(
        rules,
        [StyleRule::CastOperator, StyleRule::CastOperator],
        "{found:?}"
    );
    assert_eq!(wording[0].fixes, ["write `:> varchar(10)`"]);
    let decide: Vec<&crate::StyleFinding> = found
        .findings
        .iter()
        .filter(|finding| finding.rule.expect_built_in().kind() == RuleKind::Decide)
        .collect();
    assert_eq!(decide.len(), 1, "{found:?}");
    assert_eq!(decide[0].rule, StyleRule::CastFunction);
    assert_eq!(
        decide[0].message,
        "`cast(… as char(10))` and `… :> varchar(10)` write a double as two different texts"
    );
    // The two casts, the import and the last select.
    assert_eq!(found.changes, 4);
}

fn options_of(settings: &RulesInForce) -> StyleOptions<'_> {
    StyleOptions {
        rules: settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    }
}

#[test]
fn a_fix_changes_the_one_place_it_is_for_and_is_proven() {
    let vault = style_vault();
    let settings = settings_of(&vault);
    let path = "models/marts/customer_orders.sql";
    let text = vault.text(path);
    let at = text.find("nvl(").unwrap();
    let fix = plan_style_fix(&FixPlanRequest {
        world: &vault.world(),
        file: Path::new(path),
        rule: StyleRule::Coalesce.into(),
        scope: FixScope::At { offset: at, fix: 0 },
        options: options_of(&settings),
    })
    .expect("a fix");
    assert_eq!(fix.places, 1);
    assert_eq!(fix.changes.title, "write `coalesce`");
    let after = apply_edits(text, &fix.changes.edits);
    assert_eq!(after, text.replace("nvl(", "coalesce("));
}

#[test]
fn fix_all_changes_every_place_of_the_rule_and_nothing_else() {
    let vault = style_vault();
    let settings = settings_of(&vault);
    let path = "models/marts/customer_orders.sql";
    let fix = plan_style_fix(&FixPlanRequest {
        world: &vault.world(),
        file: Path::new(path),
        rule: StyleRule::AliasAs.into(),
        scope: FixScope::EveryPlace,
        options: options_of(&settings),
    })
    .expect("a fix");
    assert_eq!(fix.places, 9);
    assert_eq!(fix.changes.title, "Fix all alias-as in this file");
    let after = apply_edits(vault.text(path), &fix.changes.edits);
    assert!(after.contains("c.name as customer_name"), "{after}");
    assert!(
        after.contains("nvl(o.order_count, 0) as order_count"),
        "{after}"
    );
    assert!(after.contains("<> 'cancelled'"), "{after}");
}

#[test]
fn fix_all_of_a_rule_to_decide_that_the_project_did_not_decide_is_refused() {
    let vault = style_vault();
    let settings = settings_of(&vault);
    let path = "models/marts/order_checks.sql";
    let plan = |settings: &RulesInForce| {
        plan_style_fix(&FixPlanRequest {
            world: &vault.world(),
            file: Path::new(path),
            rule: StyleRule::LengthBytes.into(),
            scope: FixScope::EveryPlace,
            options: options_of(settings),
        })
    };
    // `length` to `char_length` changes what is counted: it is for each place to decide.
    assert!(
        matches!(plan(&settings), Err(FixRefusal::NotHere(_))),
        "{:?}",
        plan(&settings)
    );
    let decided = with_states(settings, [(StyleRule::LengthBytes, RuleState::Fix)]);
    assert_eq!(plan(&decided).expect("decided").places, 1);
}

#[test]
fn a_fix_for_a_place_in_a_block_is_refused_with_the_reason() {
    let vault = style_vault();
    let settings = settings_of(&vault);
    let path = "models/marts/order_updates.sql";
    let at = vault.text(path).find("<>").unwrap();
    let refusal = plan_style_fix(&FixPlanRequest {
        world: &vault.world(),
        file: Path::new(path),
        rule: StyleRule::NotEqual.into(),
        scope: FixScope::At { offset: at, fix: 0 },
        options: options_of(&settings),
    })
    .unwrap_err();
    assert_eq!(
        refusal,
        FixRefusal::NotHere("`<>` is inside a Jinja block (`{% if … %}`), which can render another text".to_string())
    );
    let nowhere = plan_style_fix(&FixPlanRequest {
        world: &vault.world(),
        file: Path::new(path),
        rule: StyleRule::NotEqual.into(),
        scope: FixScope::At { offset: 3, fix: 0 },
        options: options_of(&settings),
    });
    assert_eq!(nowhere.unwrap_err(), FixRefusal::NoFixHere);
}

#[test]
fn a_fix_of_a_rule_to_decide_is_one_edit_and_says_what_it_changes_in_its_title() {
    let vault = style_vault();
    let settings = settings_of(&vault);
    let path = "models/marts/order_checks.sql";
    let text = vault.text(path);
    for (rule, marker, fix, title, replaced) in [
        (
            StyleRule::LengthBytes,
            "length(",
            0,
            "Use char_length (counts characters)",
            ("length(o.status)", "char_length(o.status)"),
        ),
        (
            StyleRule::UnionDistinct,
            "union\n",
            1,
            "union distinct (says what it does)",
            ("union\n", "union distinct\n"),
        ),
        (
            StyleRule::UnionDistinct,
            "union\n",
            0,
            "union all (keeps duplicate rows)",
            ("union\n", "union all\n"),
        ),
        (
            StyleRule::CommaJoin,
            ", {{ ref('stg_customers') }}",
            0,
            "Write cross join",
            (
                ", {{ ref('stg_customers') }}",
                " cross join {{ ref('stg_customers') }}",
            ),
        ),
    ] {
        let at = text.find(marker).unwrap();
        let planned = plan_style_fix(&FixPlanRequest {
            world: &vault.world(),
            file: Path::new(path),
            rule: rule.into(),
            scope: FixScope::At { offset: at, fix },
            options: options_of(&settings),
        })
        .unwrap_or_else(|refusal| panic!("{}: {}", rule.id(), refusal.describe()));
        assert_eq!(planned.changes.title, title);
        assert_eq!(
            apply_edits(text, &planned.changes.edits),
            text.replace(replaced.0, replaced.1),
            "{}",
            rule.id()
        );
    }
}

#[test]
fn a_fix_that_would_change_what_the_model_returns_is_refused_with_what_differs() {
    let vault = style_vault();
    let vault = vault.with_files(&[(
        "models/marts/everything.sql",
        "select * from {{ ref('stg_orders') }} as o join {{ ref('stg_customers') }} as c using (customer_id)\n",
    )]);
    let settings = settings_of(&vault);
    let path = "models/marts/everything.sql";
    let at = vault.text(path).find("using").unwrap();
    let refusal = plan_style_fix(&FixPlanRequest {
        world: &vault.world(),
        file: Path::new(path),
        rule: StyleRule::JoinUsing.into(),
        scope: FixScope::At { offset: at, fix: 0 },
        options: options_of(&settings),
    })
    .unwrap_err();
    let FixRefusal::NotProven(reason) = refusal else {
        panic!("{refusal:?}");
    };
    assert!(
        reason.starts_with("the model would not return the same columns: "),
        "{reason}"
    );
}

#[test]
fn every_rule_has_an_explanation_that_says_what_why_and_how() {
    for rule in StyleRule::ALL {
        let text = crate::explain_style_rule(rule);
        let first = text.lines().next().unwrap();
        assert_eq!(first, format!("{} ({})", rule.id(), rule.kind().id()));
        for part in [
            "Why it matters: ",
            "What to do: ",
            "When it leaves a place: ",
            "To switch it off: ",
        ] {
            assert!(text.contains(part), "{}: {part}", rule.id());
        }
        assert!(text.contains(&format!("[{}]", rule.id())), "{}", rule.id());
    }
}

#[test]
fn a_decided_rules_finding_is_a_hint_that_the_lens_counts_and_one_without_a_fix_stays_information()
 {
    use crate::ShownAs;
    let vault = style_vault();
    let vault = vault.with_files(&[(
        "models/marts/lengths.sql",
        "select length(o.status) as l, cast(o.status as binary(5)) as b from {{ ref('stg_orders') }} as o\n",
    )]);
    let settings = super::types::one_rule_settings(&vault);
    let path = "models/marts/lengths.sql";
    let undecided = findings_of(&vault, path, &settings);
    let settings = with_states(
        settings,
        [
            (StyleRule::LengthBytes, RuleState::Fix),
            (StyleRule::CastFunction, RuleState::Fix),
        ],
    );
    let decided = findings_of(&vault, path, &settings);
    let shown = |found: &StyleFindings| -> Vec<(StyleRule, ShownAs)> {
        found
            .findings
            .iter()
            .map(|finding| (finding.rule.expect_built_in(), finding.shown_as))
            .collect()
    };
    assert_eq!(
        shown(&undecided),
        [
            (StyleRule::LengthBytes, ShownAs::Information),
            (StyleRule::CastFunction, ShownAs::Information)
        ]
    );
    assert_eq!(
        shown(&decided),
        [
            (StyleRule::LengthBytes, ShownAs::Hint),
            (StyleRule::CastFunction, ShownAs::Information)
        ]
    );
    assert_eq!((undecided.changes, decided.changes), (0, 1));
}
