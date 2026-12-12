//! *Refactor File* on the models of `style_vault`: what it writes, what it leaves,
//! and that each step is proven.

use std::path::{Path, PathBuf};

use super::golden::{fixture, golden};
use crate::project_rules::{
    PlaceKind, PlaceRules, ProjectRule, RuleState, RulesInForce,
};
use crate::style::pipeline::{
    FileOutcome, FileRefactoring, StyleOptions, refactor_file,
};
use crate::style::report::Connectivity;
use crate::tests::vault::{Vault, read_fixture_files};
use crate::{RenderModel, StyleRule, StyleSettings, apply_edits, read_project_file};

/// The vault's files, without the model whose Jinja the test renderer does not know
/// (`target.name`: the session tests render it with the engine), and with one that
/// has a block it knows.
pub(crate) fn style_vault() -> Vault {
    let mut files = read_fixture_files("style_vault");
    files.remove(Path::new("models/marts/order_blocks.sql"));
    files.insert(
        PathBuf::from("models/marts/order_updates.sql"),
        "select o.order_id, nvl(o.amount, 0) as amount\nfrom {{ ref('stg_orders') }} as o\n{% if is_incremental() %}\nwhere o.status <> 'x'\n{% endif %}\n".to_string(),
    );
    files.insert(
        PathBuf::from("models/marts/marts.yml"),
        "version: 2\n\nmodels:\n  - name: order_updates\n    config:\n      materialized: incremental\n".to_string(),
    );
    Vault::from_files(files)
}

/// The rules in force by the vault's project file.
pub(crate) fn settings_of(vault: &Vault) -> RulesInForce {
    rules_of_file(vault.text("dbt_s2.yml"))
}

pub(crate) fn rules_of_file(text: &str) -> RulesInForce {
    RulesInForce::built_in().then(&read_project_file(text).rules)
}

/// The rules with these states, named by the most specific place.
pub(crate) fn with_states(
    rules: RulesInForce,
    states: impl IntoIterator<Item = (StyleRule, RuleState)>,
) -> RulesInForce {
    let place = states.into_iter().fold(
        PlaceRules::of(PlaceKind::CommandLine),
        |place, (rule, state)| place.name(ProjectRule::Style(rule), state),
    );
    rules.then(&place)
}

/// The rules with the values `change` makes, named by the most specific place.
pub(crate) fn with_values(
    rules: RulesInForce,
    change: impl FnOnce(&mut StyleSettings),
) -> RulesInForce {
    let mut values = rules.settings().clone();
    change(&mut values);
    rules.then(&PlaceRules::of(PlaceKind::CommandLine).name_values(values))
}

/// The rules with the options `change` sets, which the project file does not read yet.
pub(crate) fn with_options(
    rules: RulesInForce,
    change: impl FnOnce(&mut StyleSettings),
) -> RulesInForce {
    let mut values = rules.settings().clone();
    change(&mut values);
    rules.with_settings(values)
}

pub(crate) fn refactor(
    vault: &Vault,
    path: &str,
    settings: &RulesInForce,
) -> FileRefactoring {
    let options = StyleOptions {
        rules: settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    refactor_file(&vault.world(), Path::new(path), &options)
}

/// The file with the edits of the refactoring made.
pub(crate) fn apply(
    vault: &Vault,
    path: &str,
    refactoring: &FileRefactoring,
) -> String {
    let changes = refactoring.changes.as_ref().expect("a change");
    apply_edits(vault.text(path), &changes.edits)
}

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

#[test]
fn refactoring_the_golden_model_writes_the_golden_text() {
    let vault = style_vault();
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &settings_of(&vault));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, CUSTOMER_ORDERS, &refactoring),
        fixture("edit/style/customer_orders.after.sql")
    );
    assert_eq!(refactoring.report, golden("report", 0));
    assert_eq!(refactoring.message, golden("messages", 0));
}

const ORDER_CHECKS: &str = "models/marts/order_checks.sql";
const ORDER_UPDATES: &str = "models/marts/order_updates.sql";

/// The vault with one more model.
pub(crate) fn with_model(vault: &Vault, name: &str, sql: &str) -> (Vault, String) {
    let path = format!("models/marts/{name}.sql");
    (vault.with_files(&[(&path, sql)]), path)
}

#[test]
fn the_message_after_the_change_is_the_golden_message() {
    let vault = style_vault();
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &settings_of(&vault));
    assert_eq!(refactoring.message, golden("messages", 0));
    assert_eq!(
        (refactoring.places, refactoring.rules, refactoring.to_decide),
        (18, 10, 1)
    );
    let changes = refactoring.changes.expect("changes");
    assert_eq!(
        changes.title,
        "Refactor File to the house style: 18 changes by 10 rules"
    );
}

#[test]
fn a_model_with_things_to_decide_reports_the_change_and_what_is_left_to_the_author() {
    let vault = style_vault();
    let refactoring = refactor(&vault, ORDER_CHECKS, &settings_of(&vault));
    assert_eq!(refactoring.outcome, FileOutcome::Changes);
    assert_eq!(refactoring.report, golden("report", 1));
    assert_eq!(
        refactoring.message,
        "Refactored order_checks.sql: 6 changes by 3 rules. It returns the same 5 columns from the same inputs. 6 things are left for you to decide (Problems)."
    );
    let after = apply(&vault, ORDER_CHECKS, &refactoring);
    assert!(after.contains("coalesce(o.amount, 0) as amount"), "{after}");
    assert!(
        after.contains("length(o.status)"),
        "a rule to decide changes nothing: {after}"
    );
    assert!(
        after.contains("from stg_orders as o, stg_customers as c"),
        "{after}"
    );
}

#[test]
fn a_model_that_already_follows_the_style_says_so() {
    let vault = style_vault();
    let (vault, path) =
        with_model(&vault, "followed", &fixture("edit/style/followed.sql"));
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    assert_eq!(
        refactoring.message,
        golden("messages", 2).replace("customer_orders", "followed")
    );
    assert!(refactoring.changes.is_none());
    assert_eq!(refactoring.report, "");
}

#[test]
fn a_file_that_is_no_model_is_refused() {
    let vault = style_vault();
    for path in [
        "macros/upper_status.sql",
        "models/sources.yml",
        "models/marts/nothing.sql",
    ] {
        let refactoring = refactor(&vault, path, &settings_of(&vault));
        assert_eq!(refactoring.outcome, FileOutcome::NotAModel, "{path}");
        assert_eq!(refactoring.message, golden("messages", 5));
    }
}

#[test]
fn a_model_that_does_not_read_a_column_it_names_does_not_compile() {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "broken",
        "select nvl(o.nothing_like_it, 0) x from {{ ref('stg_orders') }} o\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(refactoring.outcome, FileOutcome::NotCompiling);
    assert_eq!(
        refactoring.message,
        "broken.sql does not compile: fix that first."
    );
}

#[test]
fn the_edit_is_the_difference_between_the_file_and_the_last_proven_text() {
    let vault = style_vault();
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &settings_of(&vault));
    let changes = refactoring.changes.expect("changes");
    let lines_changed: usize = changes.edits.len();
    // The lines the rules did not touch stay out of the edits: the `config` line, the
    // blank line after it and what moved without changing.
    assert!((2..=12).contains(&lines_changed), "{lines_changed} edits");
    assert!(
        changes
            .edits
            .iter()
            .all(|edit| !edit.old.contains("config("))
    );
}

#[test]
fn jinja_around_the_edit_is_untouched() {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "around",
        "{{ config(materialized='table') }}\nselect nvl(o.amount, 0) a, {# keep #} o.status <> 'x' b\nfrom {{ ref('stg_orders') }} o\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    let after = apply(&vault, &path, &refactoring);
    assert!(
        after.contains("{{ config(materialized='table') }}"),
        "{after}"
    );
    assert!(after.contains("{# keep #}"), "{after}");
    assert!(after.contains("from stg_orders as o"), "{after}");
}

#[test]
fn a_place_in_a_jinja_block_is_left() {
    let vault = style_vault();
    let refactoring = refactor(&vault, ORDER_UPDATES, &settings_of(&vault));
    let after = apply(&vault, ORDER_UPDATES, &refactoring);
    assert!(
        after.contains("where o.status <> 'x'"),
        "inside the block: {after}"
    );
    assert!(
        after.contains("coalesce(o.amount, 0)"),
        "outside the block: {after}"
    );
    let left: Vec<&str> = refactoring
        .report
        .lines()
        .skip_while(|line| !line.starts_with("Left as it was"))
        .collect();
    assert_eq!(left.len(), 2, "{}", refactoring.report);
    assert_eq!(
        left[1].trim(),
        "line 9    not-equal         `<>` is inside a Jinja block (`{% if … %}`), which can render another text"
    );
}

#[test]
fn a_place_in_a_macros_sql_is_left_with_the_reason() {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "macro_text",
        "select {{ upper_status('o.status') }} as shout, nvl(o.amount, 0) as amount\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    let after = apply(&vault, &path, &refactoring);
    assert!(after.contains("{{ upper_status('o.status') }}"), "{after}");
    let left: Vec<&str> = refactoring
        .report
        .lines()
        .skip_while(|line| !line.starts_with("Left as it was"))
        .collect();
    assert_eq!(
        left[1].trim(),
        "line 6    function-names    `ucase` is written by the macro call `{{ upper_status('o.status') }}`, not in this file"
    );
}

/// A rewrite of `nvl` that is not the same function.
fn rename_to_another_function(
    rule: StyleRule,
    places: &mut [crate::style::place::Place],
) {
    if rule == StyleRule::Coalesce {
        for place in places {
            place.fixes[0].edits[0].text = "greatest".to_string();
        }
    }
}

#[test]
fn a_rewrite_that_changes_the_tree_is_dropped_and_named() {
    let vault = style_vault();
    let world = vault.world();
    let settings = settings_of(&vault);
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let refactoring = crate::style::pipeline::refactor_file_tampered(
        &world,
        Path::new(CUSTOMER_ORDERS),
        &options,
        rename_to_another_function,
    );
    assert_eq!(refactoring.outcome, FileOutcome::Changes);
    let after = apply_edits(
        vault.text(CUSTOMER_ORDERS),
        &refactoring.changes.expect("changes").edits,
    );
    assert!(
        after.contains("nvl(o.order_count, 0)"),
        "the rewrite was not made: {after}"
    );
    let named = refactoring
        .report
        .lines()
        .find(|line| line.contains("coalesce"))
        .expect("a line that names the rule");
    assert_eq!(
        named.trim(),
        "line 20   coalesce          this place was not changed: after the change the SQL did not parse to the same tree"
    );
}

/// An `if` written as a `case` that reads another column.
fn read_another_column(rule: StyleRule, places: &mut [crate::style::place::Place]) {
    if rule == StyleRule::CaseOverIf {
        for place in places {
            place.fixes[0].edits[0].text = "case when c.customer_id > 10 ".to_string();
            place.fixes[0].edits[0].text.push_str("or ");
        }
    }
}

#[test]
fn a_change_that_alters_a_column_is_dropped_and_named() {
    let vault = style_vault();
    let world = vault.world();
    let settings = settings_of(&vault);
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let refactoring = crate::style::pipeline::refactor_file_tampered(
        &world,
        Path::new(CUSTOMER_ORDERS),
        &options,
        read_another_column,
    );
    let after = apply_edits(
        vault.text(CUSTOMER_ORDERS),
        &refactoring.changes.expect("changes").edits,
    );
    assert!(
        after.contains("if(o.order_count > 10, 'loyal', 'new')"),
        "{after}"
    );
    let named = refactoring
        .report
        .lines()
        .find(|line| line.contains("case-over-if"))
        .expect("named");
    // The tree proof comes before the column proof and sees the other column first.
    assert!(
        named.contains(
            "this place was not changed: after the change the SQL did not parse to the same tree"
        ),
        "{named}"
    );
}

#[test]
fn the_pipeline_goes_on_after_a_dropped_step() {
    let vault = style_vault();
    let world = vault.world();
    let settings = settings_of(&vault);
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let refactoring = crate::style::pipeline::refactor_file_tampered(
        &world,
        Path::new(CUSTOMER_ORDERS),
        &options,
        rename_to_another_function,
    );
    let after = apply_edits(
        vault.text(CUSTOMER_ORDERS),
        &refactoring.changes.expect("changes").edits,
    );
    // The rules before and after the dropped one were made on the text it left.
    assert!(
        after.contains(
            "case when o.order_count > 10 then 'loyal' else 'new' end as segment"
        ),
        "{after}"
    );
    assert!(
        after.contains("current_timestamp() as loaded_at"),
        "{after}"
    );
    assert!(after.contains("inner join"), "{after}");
    assert!(
        refactoring.report.contains("Changed (17 places, 9 rules)"),
        "{}",
        refactoring.report
    );
}

#[test]
fn a_rule_the_project_switches_off_is_not_applied() {
    let vault = style_vault();
    let settings = with_states(
        settings_of(&vault),
        [
            (StyleRule::Coalesce, RuleState::Off),
            (StyleRule::AliasAs, RuleState::Off),
        ],
    );
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &settings);
    let after = apply(&vault, CUSTOMER_ORDERS, &refactoring);
    assert!(
        after.contains("nvl(o.order_count, 0) order_count"),
        "{after}"
    );
    assert!(
        !refactoring.report.contains("alias-as"),
        "{}",
        refactoring.report
    );
    assert!(
        refactoring.report.contains("Changed (9 places, 8 rules)"),
        "{}",
        refactoring.report
    );
}

#[test]
fn a_rule_the_model_allows_is_not_applied() {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "allows",
        "select nvl(o.amount, 0) a, o.status <> 'x' b from {{ ref('stg_orders') }} as o\n",
    );
    let node_id = crate::tests::vault::model_id("allows");
    let mut allowed = vault;
    let node = allowed.project.snapshot.nodes.get_mut(&node_id).unwrap();
    node.config.allowed_rules = vec!["coalesce".to_string()];
    let refactoring = refactor(&allowed, &path, &settings_of(&allowed));
    let after = apply(&allowed, &path, &refactoring);
    assert!(after.contains("nvl(o.amount, 0) as a"), "{after}");
    assert!(after.contains("o.status != 'x'"), "{after}");
}

#[test]
fn a_rule_the_editor_switches_off_is_not_applied() {
    let vault = style_vault();
    let settings = settings_of(&vault);
    let settings = with_states(
        settings,
        [
            (StyleRule::JoinType, RuleState::Off),
            (StyleRule::NotEqual, RuleState::Off),
        ],
    );
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let refactoring =
        refactor_file(&vault.world(), Path::new(CUSTOMER_ORDERS), &options);
    let after = apply(&vault, CUSTOMER_ORDERS, &refactoring);
    assert!(
        after.contains("join o on") && !after.contains("inner join"),
        "{after}"
    );
    assert!(after.contains("<> 'cancelled'"), "{after}");
}

#[test]
fn comment_remove_removes_a_jinja_comment_on_a_line_of_its_own_and_only_one_that_starts_with_the_text()
 {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "commented",
        "{# Migrated from: old/commented.sql #}\n{# another comment #}\nselect 1 as one -- Migrated from: elsewhere\nfrom {{ ref('stg_orders') }} as o /* keep this */\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    let after = apply(&vault, &path, &refactoring);
    assert_eq!(
        after,
        "{# another comment #}\nwith stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nfinal as (\n    select 1 as one\n    from stg_orders as o /* keep this */\n)\n\nselect * from final\n"
    );
    assert!(
        refactoring.report.contains(
            "comment-remove     2   comments that the project asks to remove are gone"
        ),
        "{}",
        refactoring.report
    );
}

#[test]
fn comment_remove_leaves_everything_when_the_project_names_no_text() {
    let vault = style_vault();
    let settings = with_values(settings_of(&vault), |values| {
        values.remove_comments_starting_with.clear()
    });
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &settings);
    let after = apply(&vault, CUSTOMER_ORDERS, &refactoring);
    assert!(
        after.starts_with("{# Migrated from: legacy/customer_orders.sql #}\n"),
        "{after}"
    );
}

#[test]
fn refactoring_twice_changes_nothing_the_second_time() {
    for vault in [style_vault(), Vault::rename_vault()] {
        let settings = settings_of_or_default(&vault);
        let models: Vec<String> = vault
            .project
            .snapshot
            .enabled_nodes()
            .filter(|node| node.kind == s2_project::NodeKind::Model)
            .filter_map(|node| node.file_path.as_ref())
            .map(|path| path.display().to_string())
            .collect();
        assert!(models.len() >= 5);
        for path in models {
            let first = refactor(&vault, &path, &settings);
            let Some(_) = &first.changes else {
                continue;
            };
            let text = apply(&vault, &path, &first);
            let again = vault.with_files(&[(&path, &text)]);
            let second = refactor(&again, &path, &settings);
            assert_eq!(
                second.outcome,
                FileOutcome::NothingToDo,
                "{path}: {}",
                second.report
            );
            assert!(second.changes.is_none(), "{path}");
        }
    }
}

fn settings_of_or_default(vault: &Vault) -> RulesInForce {
    match vault.files.contains_key(Path::new("dbt_s2.yml")) {
        true => settings_of(vault),
        false => RulesInForce::built_in(),
    }
}

#[test]
fn a_view_of_the_state_reads_the_text_the_steps_left() {
    use crate::style::pipeline::{Run, open_model};
    let vault = style_vault();
    let world = vault.world();
    let settings = settings_of(&vault);
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let (view, renders) = open_model(&world, Path::new(CUSTOMER_ORDERS)).unwrap();
    let mut run = Run::start(&world, &view, &options, renders);
    let before = run.state.clone();
    run.apply_step(StyleRule::NotEqual);
    run.apply_step(StyleRule::AliasAs);
    let read = |run: &Run, state: &crate::style::pipeline::State| {
        run.with_view_of(state, |_, seen| {
            (
                seen.template.as_str().to_string(),
                seen.renders.len(),
                seen.lineage.variants.len(),
            )
        })
        .unwrap()
    };
    let (text, renders, variants) = read(&run, &run.state);
    assert!(
        text.contains("status != 'cancelled'") && text.contains("as customer_name"),
        "{text}"
    );
    assert_eq!((renders, variants), (1, 1));
    let (original, _, _) = read(&run, &before);
    assert!(original.contains("status <> 'cancelled'"));
}

pub(crate) fn macro_settings() -> RulesInForce {
    rules_of_file(&fixture("edit/style/dbt_s2_macro.yml"))
}

/// The vault of a project whose import macro writes `with (materialize = off)` into each
/// CTE.
pub(crate) fn materialize_vault() -> Vault {
    style_vault().with_files(&[(
        "macros/import_inputs.sql",
        &fixture("edit/style/import_inputs_materialize_off.sql"),
    )])
}

#[test]
fn refactoring_the_golden_model_in_the_macro_style_writes_the_macro_twin() {
    let vault = style_vault();
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &macro_settings());
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, CUSTOMER_ORDERS, &refactoring),
        fixture("edit/style/customer_orders.macro.after.sql")
    );
}

/// The texts of the fixture models of the style rules, and of the vault's own.
fn fixture_models(vault: &Vault) -> Vec<String> {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/edit/style");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder.join("imports"))
        .expect("the import fixtures")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    paths.sort();
    paths.extend(
        [
            "customer_orders.after.sql",
            "customer_orders.macro.after.sql",
            "followed.sql",
        ]
        .map(|name| folder.join(name)),
    );
    let mut texts: Vec<String> = paths
        .iter()
        .map(|path| std::fs::read_to_string(path).expect("a fixture"))
        .collect();
    texts.extend(
        [CUSTOMER_ORDERS, ORDER_CHECKS, ORDER_UPDATES]
            .map(|path| vault.text(path).to_string()),
    );
    texts
}

#[test]
fn refactor_file_never_panics_on_a_fixture_model_with_a_line_taken_out_or_cut_short() {
    let vault = style_vault();
    let mut variants: Vec<String> = Vec::new();
    for text in fixture_models(&vault) {
        let lines: Vec<&str> = text.lines().collect();
        for at in 0..lines.len() {
            let mut kept = lines.clone();
            kept.remove(at);
            variants.push(kept.join("\n"));
            variants.push(lines[..at].join("\n"));
        }
    }
    let model = crate::tests::vault::model_id("customer_orders");
    let renderable: Vec<&String> = variants
        .iter()
        .filter(|text| vault.renderer.render_model(&model, text).is_ok())
        .collect();
    assert!(
        renderable.len() > 500,
        "{} variants render",
        renderable.len()
    );
    for text in renderable {
        let changed = vault.with_files(&[(CUSTOMER_ORDERS, text)]);
        for settings in [settings_of(&vault), macro_settings()] {
            let refactoring = refactor(&changed, CUSTOMER_ORDERS, &settings);
            if refactoring.changes.is_some() {
                apply(&changed, CUSTOMER_ORDERS, &refactoring);
            }
        }
    }
}

#[test]
fn a_refactoring_says_how_many_places_each_rule_changed_in_the_order_the_rules_ran() {
    let vault = style_vault();
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &settings_of(&vault));
    let changed: Vec<(StyleRule, usize)> = refactoring
        .changed_by_rule
        .iter()
        .map(|rule| (rule.rule.expect_built_in(), rule.places))
        .collect();
    assert_eq!(
        changed,
        [
            (StyleRule::ImportsFirst, 2),
            (StyleRule::SubqueryToCte, 1),
            (StyleRule::FinalCte, 1),
            (StyleRule::CaseOverIf, 1),
            (StyleRule::NotEqual, 1),
            (StyleRule::AliasAs, 8),
            (StyleRule::JoinType, 1),
            (StyleRule::Coalesce, 1),
            (StyleRule::FunctionNames, 1),
            (StyleRule::CommentRemove, 1),
        ]
    );
    let followed = vault.with_files(&[(
        "models/marts/followed.sql",
        &fixture("edit/style/followed.sql"),
    )]);
    let nothing =
        refactor(&followed, "models/marts/followed.sql", &settings_of(&vault));
    assert!(nothing.changed_by_rule.is_empty(), "{}", nothing.report);
}

#[test]
fn a_refactoring_lists_what_it_left_with_the_kind_of_reason_and_what_is_to_decide() {
    use crate::style::report::LeftClass;
    let vault = style_vault();
    let settings = settings_of(&vault);
    let updates = refactor(&vault, ORDER_UPDATES, &settings);
    let left: Vec<(Option<StyleRule>, u64, LeftClass)> = updates
        .left_places
        .iter()
        .map(|place| {
            (
                place
                    .rule
                    .as_ref()
                    .map(crate::StyleRuleRef::expect_built_in),
                place.line,
                place.class(),
            )
        })
        .collect();
    assert_eq!(
        left,
        [(Some(StyleRule::NotEqual), 9, LeftClass::JinjaBlock)],
        "the line in the text after the refactor"
    );
    let (vault, path) = with_model(
        &vault,
        "macro_text",
        "select {{ upper_status('o.status') }} as shout\nfrom {{ ref('stg_orders') }} as o\n",
    );
    let by_macro = refactor(&vault, &path, &settings);
    assert_eq!(by_macro.left_places[0].class(), LeftClass::MacroCall);
    let checks = refactor(&vault, ORDER_CHECKS, &settings);
    let decide: Vec<(StyleRule, u64)> = checks
        .decide_places
        .iter()
        .map(|place| (place.rule.expect_built_in(), place.line))
        .collect();
    assert_eq!(
        decide,
        [
            (StyleRule::LengthBytes, 12),
            (StyleRule::PipesConcat, 13),
            (StyleRule::AvoidFunction, 15),
            (StyleRule::CommaJoin, 16),
            (StyleRule::UnionDistinct, 18),
            (StyleRule::JoinUsing, 26),
        ]
    );
}

#[test]
fn a_model_that_does_not_compile_says_why() {
    let vault = style_vault();
    let (vault, path) = with_model(
        &vault,
        "broken",
        "select nvl(o.nothing_like_it, 0) x from {{ ref('stg_orders') }} o\n",
    );
    let refactoring = refactor(&vault, &path, &settings_of(&vault));
    assert_eq!(refactoring.outcome, FileOutcome::NotCompiling);
    assert_eq!(
        refactoring.reason.as_deref(),
        Some("it reads a column that is not found, at line 1")
    );
}

#[test]
fn the_rules_table_is_the_table_of_the_golden_texts() {
    assert_eq!(StyleRule::describe_table(), golden("rules", 0));
}

/// The first of two `<>` written as `=`: another condition.
fn change_the_first_condition(
    rule: StyleRule,
    places: &mut [crate::style::place::Place],
) {
    if rule == StyleRule::NotEqual && places.len() > 1 {
        places[0].fixes[0].edits[0].text = "=".to_string();
    }
}

#[test]
fn a_place_that_fails_alone_is_named_when_the_others_of_its_rule_are_made() {
    let model = "select o.order_id\nfrom {{ ref('stg_orders') }} as o\nwhere o.status <> 'cancelled'\n  and o.order_id <> 3\n";
    let (vault, path) = with_model(&style_vault(), "two_conditions", model);
    let settings = super::types::one_rule_settings(&vault);
    let made = refactor(&vault, &path, &settings);
    assert_eq!(
        apply(&vault, &path, &made),
        model.replace("<>", "!="),
        "untampered, both are made: {}",
        made.report
    );
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let refactoring = crate::style::pipeline::refactor_file_tampered(
        &vault.world(),
        Path::new(&path),
        &options,
        change_the_first_condition,
    );
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select o.order_id\nfrom {{ ref('stg_orders') }} as o\nwhere o.status <> 'cancelled'\n  and o.order_id != 3\n",
        "{}",
        refactoring.report
    );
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
            Some(StyleRule::NotEqual),
            3,
            "this place was not changed: after the change the SQL did not parse to the same tree"
        )]
    );
    assert!(
        refactoring.report.contains("Left as it was (1)"),
        "{}",
        refactoring.report
    );
}

#[test]
fn one_place_that_fails_among_many_costs_a_few_proofs_and_not_one_for_each() {
    let conditions: String = (1..=32)
        .map(|number| format!("  and o.order_id <> {number}\n"))
        .collect();
    let model = format!(
        "select o.order_id\nfrom {{{{ ref('stg_orders') }}}} as o\nwhere o.status <> 'cancelled'\n{conditions}"
    );
    let (vault, path) = with_model(&style_vault(), "many_conditions", &model);
    let settings = super::types::one_rule_settings(&vault);
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    vault.renderer.renders.set(0);
    let refactoring = crate::style::pipeline::refactor_file_tampered(
        &vault.world(),
        Path::new(&path),
        &options,
        change_the_first_condition,
    );
    let after = apply(&vault, &path, &refactoring);
    assert_eq!(after.matches("!=").count(), 32, "{after}");
    assert!(after.contains("where o.status <> 'cancelled'"), "{after}");
    // 33 places: one proof for all, two for the halves, and about two more for each level
    // of the one place that is the bad one; not 33 more.
    let renders = vault.renderer.renders.get();
    assert!(renders < 24, "{renders} renders");
}

/// The rules on, every other style rule off.
pub(crate) fn only_these(vault: &Vault, rules: &[StyleRule]) -> RulesInForce {
    let states = StyleRule::ALL.into_iter().map(|rule| {
        let state = match rules.contains(&rule) {
            true => RuleState::On,
            false => RuleState::Off,
        };
        (rule, state)
    });
    with_states(settings_of(vault), states)
}

#[test]
fn the_expanded_wording_rules_make_proven_steps_and_leave_a_model_that_needs_no_second_run()
 {
    use crate::{CasePreference, StyleRule::*};
    let vault = style_vault();
    let rules = with_options(
        only_these(
            &vault,
            &[
                KeywordCase,
                RedundantElseNull,
                CountStar,
                OuterJoin,
                OrderDirection,
            ],
        ),
        |settings| settings.sql_case.keywords = CasePreference::Lower,
    );
    let before = "SELECT\n    o.order_id,\n    CASE WHEN o.status = 'x' THEN 1 ELSE NULL END AS flagged,\n    COUNT(1) OVER (PARTITION BY o.status) AS n\nFROM {{ ref('stg_orders') }} AS o\nLEFT OUTER JOIN {{ ref('stg_customers') }} AS c ON c.customer_id = o.customer_id\nORDER BY o.order_id ASC\n";
    let (vault, path) = with_model(&vault, "expanded_wording", before);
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
        "select\n    o.order_id,\n    case when o.status = 'x' then 1 end as flagged,\n    COUNT(*) over (partition by o.status) as n\nfrom {{ ref('stg_orders') }} as o\nleft join {{ ref('stg_customers') }} as c on c.customer_id = o.customer_id\norder by o.order_id\n"
    );
    let steps: Vec<StyleRule> = refactoring
        .changed_by_rule
        .iter()
        .map(|rule| rule.rule.expect_built_in())
        .collect();
    assert_eq!(
        steps,
        [
            OuterJoin,
            RedundantElseNull,
            OrderDirection,
            CountStar,
            KeywordCase
        ]
    );
    let vault = vault.with_files(&[(path.as_str(), after.as_str())]);
    let again = refactor(&vault, &path, &rules);
    assert_eq!(again.outcome, FileOutcome::NothingToDo, "{}", again.report);
}

#[test]
fn keyword_case_leaves_the_text_that_jinja_writes() {
    use crate::{CasePreference, StyleRule::KeywordCase};
    let vault = style_vault();
    let rules = with_options(only_these(&vault, &[KeywordCase]), |settings| {
        settings.sql_case.keywords = CasePreference::Lower;
    });
    let before = "SELECT o.order_id\nFROM {{ ref('stg_orders') }} AS o\n{% if is_incremental() %}\nWHERE o.status = 'WHERE'\n{% endif %}\n";
    let (vault, path) = with_model(&vault, "order_updates", before);
    let refactoring = refactor(&vault, &path, &rules);
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "select o.order_id\nfrom {{ ref('stg_orders') }} as o\n{% if is_incremental() %}\nWHERE o.status = 'WHERE'\n{% endif %}\n",
        "{}",
        refactoring.report
    );
}

/// The lines of the "Changed" section that name `rule`, as `rule  places  line`.
fn changed_line(report: &str, rule: &str) -> String {
    report
        .lines()
        .find(|line| line.trim_start().starts_with(rule))
        .unwrap_or_else(|| panic!("no line for {rule} in\n{report}"))
        .split_whitespace()
        .skip(2)
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn refactor_report_summaries_follow_the_option_in_force() {
    use crate::{
        CastPreference, NotEqualSpelling,
        StyleRule::{CastOperator, NotEqual},
    };
    let report_of = |model: &str, change: fn(&mut StyleSettings)| {
        let vault = style_vault();
        let (vault, path) = with_model(&vault, "options_in_force", model);
        let rules = with_options(only_these(&vault, &[NotEqual, CastOperator]), change);
        let refactoring = refactor(&vault, &path, &rules);
        assert_eq!(
            refactoring.outcome,
            FileOutcome::Changes,
            "{}",
            refactoring.report
        );
        refactoring.report
    };
    let from = "from {{ ref('stg_orders') }} as o";
    // The options as the rules table says them: `!=` written `<>`, the casts written as calls.
    let turned_round = report_of(
        &format!(
            "select o.order_id, o.ordered_at :> date as d\n{from}\nwhere o.status != 'x'\n"
        ),
        |settings| {
            settings.not_equal = NotEqualSpelling::AngleBrackets;
            settings.cast_style = CastPreference::Function;
        },
    );
    assert_eq!(changed_line(&turned_round, "not-equal"), "`!=` is now `<>`");
    assert_eq!(
        changed_line(&turned_round, "cast-operator"),
        "`x :> t` is now `cast(x as t)`"
    );
    // The defaults say it the other way.
    let by_default = report_of(
        &format!(
            "select o.order_id, cast(o.ordered_at as date) as d\n{from}\nwhere o.status <> 'x'\n"
        ),
        |_| {},
    );
    assert_eq!(changed_line(&by_default, "not-equal"), "`<>` is now `!=`");
    assert_eq!(
        changed_line(&by_default, "cast-operator"),
        "`cast(x as t)` is now `x :> t`"
    );
}
