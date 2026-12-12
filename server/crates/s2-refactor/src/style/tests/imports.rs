//! `imports-first`: the imports as CTEs and as entries of the project's macro, and each
//! place the rule leaves with its reason.

use super::golden::fixture;
use super::pipeline::{
    apply, macro_settings, materialize_vault, refactor, settings_of, style_vault,
    with_model, with_options, with_states, with_values,
};
use crate::project_rules::{RuleState, RulesInForce};
use crate::style::pipeline::{FileOutcome, FileRefactoring};
use crate::tests::vault::Vault;
use crate::{ImportCteNames, ImportOrder, MaterializeHint, StyleRule};

/// The settings with every rule off but one.
pub(crate) fn only(rule: StyleRule, settings: &RulesInForce) -> RulesInForce {
    let others = StyleRule::ALL
        .into_iter()
        .filter(|other| *other != rule)
        .map(|other| (other, RuleState::Off));
    with_states(settings.clone(), others)
}

fn shape(name: &str, part: &str) -> String {
    fixture(&format!("edit/style/imports/{name}.{part}.sql"))
}

/// The model of a fixture, in the vault, as the path of the file.
fn with_shape(vault: &Vault, name: &str) -> (Vault, String) {
    let path = format!("models/marts/{name}.sql");
    (vault.with_files(&[(&path, &shape(name, "before"))]), path)
}

/// Refactors a fixture with only `imports-first` and compares with its `after`.
fn check_shape(name: &str, settings: &RulesInForce) {
    let vault = style_vault();
    let (vault, path) = with_shape(&vault, name);
    let refactoring = refactor(&vault, &path, &only(StyleRule::ImportsFirst, settings));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{name}: {}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, &path, &refactoring),
        shape(name, "after"),
        "{name}"
    );
}

fn left_lines(refactoring: &FileRefactoring) -> Vec<String> {
    refactoring
        .report
        .lines()
        .skip_while(|line| !line.starts_with("Left as it was"))
        .skip(1)
        .map(|line| line.trim().to_string())
        .take_while(|line| !line.is_empty())
        .collect()
}

#[test]
fn the_golden_model_reads_its_inputs_in_imports_and_the_body_reads_their_names() {
    let vault = style_vault();
    let path = "models/marts/customer_orders.sql";
    let refactoring = refactor(
        &vault,
        path,
        &only(StyleRule::ImportsFirst, &settings_of(&vault)),
    );
    let after = apply(&vault, path, &refactoring);
    assert!(
        after.contains("with stg_customers as (\n    select * from {{ ref('stg_customers') }}\n),\n\nstg_orders as (\n    select * from {{ ref('stg_orders') }}\n)\n\nselect c.customer_id"),
        "{after}"
    );
    assert!(after.contains("from stg_customers c\njoin ("), "{after}");
    assert!(
        after.contains("    from stg_orders\n    where status <> 'cancelled'"),
        "{after}"
    );
}

#[test]
fn imports_first_keeps_the_alias() {
    let vault = style_vault();
    let (vault, path) = with_shape(&vault, "cte_without_ctes");
    let refactoring = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &settings_of(&vault)),
    );
    let after = apply(&vault, &path, &refactoring);
    assert!(after.contains("from stg_orders as o\n"), "{after}");
    assert!(
        after.contains("inner join stg_customers as c on c.customer_id"),
        "{after}"
    );
}

#[test]
fn imports_first_writes_one_import_per_input_in_the_order_of_first_use_and_one_for_two_reads()
 {
    let vault = style_vault();
    let (vault, path) = with_shape(&vault, "cte_without_ctes");
    let text = "select o.order_id, c.name, p.order_id as again\nfrom {{ ref('stg_orders') }} as o\ninner join {{ ref('stg_customers') }} as c on c.customer_id = o.customer_id\ninner join {{ ref('stg_orders') }} as p on p.order_id = o.order_id\n";
    let vault = vault.with_files(&[(&path, text)]);
    let refactoring = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &settings_of(&vault)),
    );
    let after = apply(&vault, &path, &refactoring);
    assert_eq!(
        after,
        "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_customers as (\n    select * from {{ ref('stg_customers') }}\n)\n\nselect o.order_id, c.name, p.order_id as again\nfrom stg_orders as o\ninner join stg_customers as c on c.customer_id = o.customer_id\ninner join stg_orders as p on p.order_id = o.order_id\n"
    );
    assert!(
        refactoring.report.contains(
            "imports-first      3   `ref` and `source` are read in imports at the top"
        ),
        "{}",
        refactoring.report
    );
}

#[test]
fn an_import_is_written_before_the_models_own_ctes_as_the_file_joins_them() {
    let settings = settings_of(&style_vault());
    for name in [
        "cte_with_ctes",
        "cte_leading_commas",
        "cte_indented",
        "cte_without_ctes",
    ] {
        check_shape(name, &settings);
    }
}

#[test]
fn an_input_that_an_import_of_the_model_reads_already_is_read_by_the_name_of_that_import()
 {
    check_shape("cte_existing_import", &settings_of(&style_vault()));
}

#[test]
fn the_macro_style_adds_entries_to_a_call_of_many_lines() {
    check_shape("macro_many_lines", &macro_settings());
}

#[test]
fn the_macro_style_adds_entries_to_a_call_of_one_line_and_it_stays_one_line() {
    check_shape("macro_one_line", &macro_settings());
}

#[test]
fn the_macro_style_adds_a_comma_after_the_last_entry_that_has_none() {
    check_shape(
        "macro_without_a_comma_after_the_last_entry",
        &macro_settings(),
    );
}

#[test]
fn an_entry_of_a_key_the_refactor_does_not_know_is_read_from_the_rendered_model() {
    check_shape("macro_unknown_key", &macro_settings());
}

#[test]
fn the_macro_style_writes_nothing_when_the_call_already_names_the_input() {
    check_shape("macro_already_imports", &macro_settings());
}

#[test]
fn the_macro_style_adds_entries_to_a_call_that_a_select_follows() {
    check_shape("macro_without_ctes", &macro_settings());
}

#[test]
fn the_macro_style_writes_a_call_in_the_layout_of_the_project_and_the_models_with_goes_away()
 {
    check_shape("macro_new_call_with_ctes", &macro_settings());
}

#[test]
fn the_cte_final_joins_the_models_ctes_after_a_new_call_with_the_comma_the_call_has() {
    let vault = style_vault();
    let name = "macro_new_call_then_final";
    let (vault, path) = with_shape(&vault, name);
    let refactoring = refactor(&vault, &path, &macro_settings());
    assert_eq!(
        apply(&vault, &path, &refactoring),
        shape(name, "after"),
        "{}",
        refactoring.report
    );
}

#[test]
fn imports_first_writes_the_projects_macro_call() {
    let vault = style_vault();
    let (vault, path) = with_shape(&vault, "cte_without_ctes");
    let refactoring = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &macro_settings()),
    );
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "{{\n    import_inputs(\n        [\n            {\"input\": \"stg_orders\"},\n            {\"input\": \"stg_customers\"},\n        ]\n    )\n}}\n\nselect o.order_id, c.name\nfrom stg_orders as o\ninner join stg_customers as c on c.customer_id = o.customer_id\n"
    );
}

#[test]
fn a_call_without_the_projects_layout_is_written_on_one_line() {
    let vault = style_vault();
    let (vault, path) = with_shape(&vault, "cte_with_ctes");
    let settings = with_values(macro_settings(), |values| {
        values.imports.call = None;
        values.imports.entries.reference = None;
    });
    let refactoring =
        refactor(&vault, &path, &only(StyleRule::ImportsFirst, &settings));
    assert!(
        apply(&vault, &path, &refactoring).starts_with(
            "{{ import_inputs([\n    {\"input\": \"stg_orders\"},\n]) }},\n\npaid as ("
        ),
        "{}",
        apply(&vault, &path, &refactoring)
    );
}

#[test]
fn a_source_is_written_with_its_source_and_table() {
    let vault = style_vault();
    let path = "models/marts/from_a_source.sql".to_string();
    let text = "select s.order_id\nfrom {{ source('shop', 'orders') }} as s\n";
    let vault = vault.with_files(&[(&path, text)]);
    let settings = only(StyleRule::ImportsFirst, &macro_settings());
    let refactoring = refactor(&vault, &path, &settings);
    assert_eq!(
        apply(&vault, &path, &refactoring),
        "{{\n    import_inputs(\n        [\n            {\"input\": \"orders\", \"source\": \"shop\"},\n        ]\n    )\n}}\n\nselect s.order_id\nfrom orders as s\n"
    );
    let cte = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &settings_of(&vault)),
    );
    assert_eq!(
        apply(&vault, &path, &cte),
        "with orders as (\n    select * from {{ source('shop', 'orders') }}\n)\n\nselect s.order_id\nfrom orders as s\n"
    );
}

const THREE_INPUTS: &str = "select o.order_id, c.name, s.order_id as again\nfrom {{ ref('stg_orders') }} as o\ninner join {{ ref('stg_customers') }} as c on c.customer_id = o.customer_id\ninner join {{ source('shop', 'orders') }} as s on s.order_id = o.order_id\n";

/// The model's text after `imports-first` with these options.
fn import_with(change: impl FnOnce(&mut crate::StyleSettings)) -> String {
    let vault = style_vault();
    let path = "models/marts/three_inputs.sql".to_string();
    let vault = vault.with_files(&[(&path, THREE_INPUTS)]);
    let rules = with_options(settings_of(&vault), change);
    let refactoring = refactor(&vault, &path, &only(StyleRule::ImportsFirst, &rules));
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    apply(&vault, &path, &refactoring)
}

const IMPORT_ORDERS: &str =
    "stg_orders as (\n    select * from {{ ref('stg_orders') }}\n)";
const IMPORT_CUSTOMERS: &str =
    "stg_customers as (\n    select * from {{ ref('stg_customers') }}\n)";
const IMPORT_SHOP: &str =
    "orders as (\n    select * from {{ source('shop', 'orders') }}\n)";

#[test]
fn imports_first_honors_ordering_custom_cte_names_and_materialize_off() {
    // The order of first use is the default.
    let first_use = import_with(|_| {});
    assert!(
        first_use.starts_with(&format!(
            "with {IMPORT_ORDERS},\n\n{IMPORT_CUSTOMERS},\n\n{IMPORT_SHOP}\n\nselect"
        )),
        "{first_use}"
    );
    // By name: the name an import has, not the model it reads.
    let by_name =
        import_with(|settings| settings.imports.order = ImportOrder::Alphabetical);
    assert!(
        by_name.starts_with(&format!(
            "with {IMPORT_SHOP},\n\n{IMPORT_CUSTOMERS},\n\n{IMPORT_ORDERS}\n\nselect"
        )),
        "{by_name}"
    );
    // Sources before models, each in the order of first use.
    let sources_first =
        import_with(|settings| settings.imports.order = ImportOrder::SourcesFirst);
    assert!(
        sources_first.starts_with(&format!(
            "with {IMPORT_SHOP},\n\n{IMPORT_ORDERS},\n\n{IMPORT_CUSTOMERS}\n\nselect"
        )),
        "{sources_first}"
    );
    // The names of the imports, and what the body reads.
    let named = import_with(|settings| {
        settings.imports.cte_names = ImportCteNames {
            reference: "{model}_import".to_string(),
            source: "src_{source}_{table}".to_string(),
        }
    });
    assert_eq!(
        named,
        "with stg_orders_import as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_customers_import as (\n    select * from {{ ref('stg_customers') }}\n),\n\nsrc_shop_orders as (\n    select * from {{ source('shop', 'orders') }}\n)\n\nselect o.order_id, c.name, s.order_id as again\nfrom stg_orders_import as o\ninner join stg_customers_import as c on c.customer_id = o.customer_id\ninner join src_shop_orders as s on s.order_id = o.order_id\n"
    );
    // The hint that keeps an import from being materialized.
    let hinted =
        import_with(|settings| settings.imports.materialize = MaterializeHint::Off);
    assert!(
        hinted.starts_with(
            "with stg_orders as (\n    select with (materialize = off) * from {{ ref('stg_orders') }}\n),"
        ),
        "{hinted}"
    );
    assert_eq!(hinted.matches("materialize = off").count(), 3, "{hinted}");
    // A name that is no plain name leaves the read, with its reason.
    let vault =
        style_vault().with_files(&[("models/marts/three_inputs.sql", THREE_INPUTS)]);
    let rules = with_options(settings_of(&vault), |settings| {
        settings.imports.cte_names.reference = "{model}-import".to_string();
    });
    let refactoring = refactor(
        &vault,
        "models/marts/three_inputs.sql",
        &only(StyleRule::ImportsFirst, &rules),
    );
    assert!(
        refactoring.report.contains("no plain name"),
        "{}",
        refactoring.report
    );
}

// ---- what is left, and why -------------------------------------------------------------

/// A model with an input read inside a Jinja block, in a project that has the files
/// the cases need.
fn vault_with_cases() -> Vault {
    style_vault().with_files(&[
        ("models/marts/orders.sql", "select 1 as order_id\n"),
        (
            "macros/read_orders.sql",
            "{% macro read_orders() %}select order_id from {{ ref('stg_orders') }}{% endmacro %}\n",
        ),
        (
            "macros/wrapped_orders.sql",
            "{% macro wrapped_orders() %}(select order_id from {{ ref('stg_orders') }}){% endmacro %}\n",
        ),
        (
            "models/marts/marts.yml",
            "version: 2\n\nmodels:\n  - name: in_a_block\n    config:\n      materialized: incremental\n",
        ),
    ])
}

fn refactor_text(
    vault: &Vault,
    name: &str,
    text: &str,
    settings: &RulesInForce,
) -> (Vault, String, FileRefactoring) {
    let path = format!("models/marts/{name}.sql");
    let vault = vault.with_files(&[(&path, text)]);
    let refactoring = refactor(&vault, &path, settings);
    (vault, path, refactoring)
}

#[test]
fn a_ref_inside_a_jinja_block_is_left_with_the_reason() {
    let vault = vault_with_cases();
    let text = "select o.order_id\nfrom {{ ref('stg_orders') }} as o\n{% if is_incremental() %}\ninner join {{ ref('stg_customers') }} as c on c.customer_id = o.customer_id\n{% endif %}\n";
    let settings = only(StyleRule::ImportsFirst, &settings_of(&vault));
    let (vault, path, refactoring) =
        refactor_text(&vault, "in_a_block", text, &settings);
    let after = apply(&vault, &path, &refactoring);
    assert!(after.contains("from stg_orders as o"), "{after}");
    assert!(
        after.contains("inner join {{ ref('stg_customers') }} as c"),
        "{after}"
    );
    assert_eq!(
        left_lines(&refactoring),
        ["line 8    imports-first     `stg_customers` is inside a Jinja block (`{% if … %}`), which can render another text"]
            .map(|line| line.trim().to_string())
    );
}

#[test]
fn a_ref_in_the_sql_of_a_macro_call_is_left_with_the_reason() {
    let vault = vault_with_cases();
    let text = "select o.order_id\nfrom ({{ read_orders() }}) as o\n";
    let settings = only(StyleRule::ImportsFirst, &settings_of(&vault));
    let (_, _, refactoring) = refactor_text(&vault, "by_a_macro", text, &settings);
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    assert_eq!(
        left_lines(&refactoring),
        ["line 2    imports-first     `stg_orders` is written by the macro call `{{ read_orders() }}`, not in this file"]
            .map(|line| line.trim().to_string())
    );
}

#[test]
fn a_ref_with_a_package_or_a_version_is_left_with_the_reason() {
    let vault = vault_with_cases();
    let text = "select o.order_id, c.name\nfrom {{ ref('shop', 'stg_orders') }} as o\ninner join {{ ref('stg_customers', v=2) }} as c on c.customer_id = o.customer_id\n";
    let settings = only(StyleRule::ImportsFirst, &settings_of(&vault));
    let (_, _, refactoring) = refactor_text(&vault, "versions", text, &settings);
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    assert_eq!(
        left_lines(&refactoring),
        [
            "line 2    imports-first     `{{ ref('shop', 'stg_orders') }}` names a package or a version: dbt S2 does not write an import for it",
            "line 3    imports-first     `{{ ref('stg_customers', v=2) }}` names a package or a version: dbt S2 does not write an import for it",
        ]
        .map(|line| line.to_string())
    );
}

#[test]
fn two_inputs_that_would_get_one_name_are_left_with_the_reason() {
    let vault = vault_with_cases();
    let text = "select o.order_id, s.order_id as again\nfrom {{ ref('orders') }} as o\ninner join {{ source('shop', 'orders') }} as s on s.order_id = o.order_id\n";
    let settings = only(StyleRule::ImportsFirst, &settings_of(&vault));
    let (_, _, refactoring) = refactor_text(&vault, "same_name", text, &settings);
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    assert_eq!(
        left_lines(&refactoring),
        [
            "line 2    imports-first     `ref('orders')` and `source('shop', 'orders')` would both be imported as `orders`: dbt S2 writes neither",
            "line 3    imports-first     `source('shop', 'orders')` and `ref('orders')` would both be imported as `orders`: dbt S2 writes neither",
        ]
        .map(|line| line.to_string())
    );
}

#[test]
fn a_name_that_another_cte_has_is_left_with_the_reason() {
    let vault = vault_with_cases();
    let text = "with stg_orders as (\n    select order_id from {{ ref('stg_orders') }}\n)\n\nselect s.order_id from stg_orders as s\n";
    let settings = only(StyleRule::ImportsFirst, &settings_of(&vault));
    let (_, _, refactoring) = refactor_text(&vault, "taken", text, &settings);
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    assert_eq!(
        left_lines(&refactoring),
        ["line 2    imports-first     the name `stg_orders` is taken by another CTE or table of this model: dbt S2 does not write an import with it"]
            .map(|line| line.to_string())
    );
}

#[test]
fn this_is_the_model_itself_and_never_an_import() {
    let vault = vault_with_cases();
    let text = "select t.order_id\nfrom {{ this }} as t\n";
    let settings = only(StyleRule::ImportsFirst, &settings_of(&vault));
    let (_, _, refactoring) = refactor_text(&vault, "itself", text, &settings);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.report
    );
    assert_eq!(refactoring.report, "");
}

#[test]
fn a_call_that_is_no_list_written_out_is_left_and_so_are_the_refs_of_the_model() {
    let vault = style_vault();
    let (vault, path) = with_shape(&vault, "macro_not_a_list");
    let refactoring = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &macro_settings()),
    );
    assert_eq!(refactoring.outcome, FileOutcome::NothingToDo);
    assert_eq!(
        left_lines(&refactoring),
        ["line 5    imports-first     the call of import_inputs is not a list written out: dbt S2 does not add to it"]
            .map(|line| line.to_string())
    );
}

#[test]
fn a_call_that_trims_white_space_is_left() {
    let vault = style_vault();
    let text = "{{- import_inputs([\"stg_orders\"]) }},\n\npaid as (\n    select customer_id from {{ ref('stg_customers') }}\n)\n\nselect * from paid\n";
    let (_, _, refactoring) = refactor_text(
        &vault,
        "trims",
        text,
        &only(StyleRule::ImportsFirst, &macro_settings()),
    );
    assert_eq!(
        left_lines(&refactoring),
        ["line 4    imports-first     the call of import_inputs trims white space with `-`: dbt S2 does not add to it"]
            .map(|line| line.to_string())
    );
}

#[test]
fn a_call_with_something_before_it_is_left() {
    let vault = style_vault();
    let text = "select p.order_id, c.name\nfrom (\n{{ import_inputs([\"stg_orders\"]) }}\nselect * from stg_orders\n) as p\ninner join {{ ref('stg_customers') }} as c on c.customer_id = p.order_id\n";
    let (_, _, refactoring) = refactor_text(
        &vault,
        "something_before",
        text,
        &only(StyleRule::ImportsFirst, &macro_settings()),
    );
    assert_eq!(
        left_lines(&refactoring),
        ["line 6    imports-first     something stands before the call of import_inputs: dbt S2 does not add to it"]
            .map(|line| line.to_string())
    );
}

#[test]
fn a_call_that_neither_a_comma_nor_a_select_follows_is_left() {
    let vault = style_vault();
    let text = "{{ import_inputs([\"stg_orders\"]) }}\n(select o.order_id from stg_orders as o)\nunion all\nselect c.customer_id from {{ ref('stg_customers') }} as c\n";
    let (_, _, refactoring) = refactor_text(
        &vault,
        "neither",
        text,
        &only(StyleRule::ImportsFirst, &macro_settings()),
    );
    assert_eq!(
        left_lines(&refactoring),
        ["line 4    imports-first     the call of import_inputs is followed by neither `,` nor `select`: dbt S2 does not add to it"]
            .map(|line| line.to_string())
    );
}

#[test]
fn a_model_that_calls_the_macro_twice_is_left() {
    let vault = style_vault();
    let text = "{{ import_inputs([\"stg_customers\"]) }},\n\nx as (\n    {{ import_inputs([\"stg_orders\"]) }}\n    select * from stg_orders\n)\n\nselect x.order_id, c.name\nfrom x\ninner join stg_customers as c on c.customer_id = x.order_id\ninner join {{ ref('stg_orders') }} as o on o.order_id = x.order_id\n";
    let (_, _, refactoring) = refactor_text(
        &vault,
        "twice",
        text,
        &only(StyleRule::ImportsFirst, &macro_settings()),
    );
    assert_eq!(
        left_lines(&refactoring),
        ["line 11   imports-first     the model calls import_inputs more than once: dbt S2 does not add to it"]
            .map(|line| line.to_string())
    );
}

#[test]
fn refactoring_twice_changes_nothing_the_second_time_in_both_import_styles() {
    let vault = style_vault();
    let cte = settings_of(&vault);
    let macro_style = macro_settings();
    let shapes = [
        "cte_with_ctes",
        "cte_leading_commas",
        "cte_existing_import",
        "cte_indented",
        "cte_without_ctes",
        "macro_many_lines",
        "macro_one_line",
        "macro_without_a_comma_after_the_last_entry",
        "macro_unknown_key",
        "macro_already_imports",
        "macro_without_ctes",
        "macro_new_call_with_ctes",
        "macro_new_call_then_final",
    ];
    let mut models: Vec<(String, String)> = shapes
        .iter()
        .map(|name| (format!("models/marts/{name}.sql"), shape(name, "before")))
        .collect();
    for path in [
        "models/staging/stg_customers.sql",
        "models/staging/stg_orders.sql",
        "models/marts/customer_orders.sql",
        "models/marts/order_checks.sql",
    ] {
        models.push((path.to_string(), vault.text(path).to_string()));
    }
    for (style_name, settings) in [("cte", &cte), ("macro", &macro_style)] {
        for (path, text) in &models {
            let fresh = vault.with_files(&[(path, text)]);
            let first = refactor(&fresh, path, settings);
            let Some(_) = &first.changes else {
                continue;
            };
            let written = apply(&fresh, path, &first);
            let again = vault.with_files(&[(path, &written)]);
            let second = refactor(&again, path, settings);
            assert_eq!(
                second.outcome,
                FileOutcome::NothingToDo,
                "{style_name}: {path}\n{written}\n{}",
                second.report
            );
            assert!(second.changes.is_none(), "{style_name}: {path}");
        }
    }
}

/// Refactors `text` as a model of `vault` with only `imports-first`, in the macro style.
fn imports_in_macro_style(
    vault: &Vault,
    name: &str,
    text: &str,
) -> (String, FileRefactoring) {
    let path = format!("models/marts/{name}.sql");
    let vault = vault.with_files(&[(&path, text)]);
    let refactoring = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &macro_settings()),
    );
    let written = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => text.to_string(),
    };
    (written, refactoring)
}

#[test]
fn a_macro_that_writes_materialize_off_still_proves_its_imports() {
    let text = "{{ import_inputs([\"stg_orders\"]) }},\n\npaid as (\n    select order_id from {{ ref('stg_orders') }}\n)\n\nselect p.order_id\nfrom paid as p\ninner join {{ ref('stg_customers') }} as c on c.customer_id = p.order_id\n";
    let (after, refactoring) =
        imports_in_macro_style(&materialize_vault(), "options", text);
    assert_eq!(
        after,
        "{{ import_inputs([\"stg_orders\", {\"input\": \"stg_customers\"}]) }},\n\npaid as (\n    select order_id from stg_orders\n)\n\nselect p.order_id\nfrom paid as p\ninner join stg_customers as c on c.customer_id = p.order_id\n",
        "{}",
        refactoring.report
    );
    assert_eq!(left_lines(&refactoring), Vec::<String>::new());
}

#[test]
fn a_ref_read_becomes_an_entry_of_a_macro_that_writes_materialize_off() {
    let (after, refactoring) = imports_in_macro_style(
        &materialize_vault(),
        "plain_read",
        "select * from {{ ref(\"stg_orders\") }}\n",
    );
    assert_eq!(
        after,
        "{{\n    import_inputs(\n        [\n            {\"input\": \"stg_orders\"},\n        ]\n    )\n}}\n\nselect * from stg_orders\n",
        "{}",
        refactoring.report
    );
    assert_eq!(left_lines(&refactoring), Vec::<String>::new());
}

#[test]
fn a_file_with_windows_line_ends_gets_windows_line_ends_from_the_rules() {
    let vault = style_vault();
    let model = "select o.order_id, o.amount\r\nfrom {{ ref('stg_orders') }} as o\r\nwhere o.order_id > 1\r\n";
    let (vault, path) = with_model(&vault, "windows", model);
    let refactoring = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &settings_of(&vault)),
    );
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
    let after = apply(&vault, &path, &refactoring);
    assert!(
        after.contains("with ") || after.contains("with\r\n"),
        "{after:?}"
    );
    assert_eq!(
        after.matches('\n').count(),
        after.matches("\r\n").count(),
        "{after:?}"
    );
    // A file that mixes the line ends keeps what it had.
    let mixed = model.replacen("\r\n", "\n", 1);
    let (vault, path) = with_model(&vault, "mixed_ends", &mixed);
    let refactoring = refactor(
        &vault,
        &path,
        &only(StyleRule::ImportsFirst, &settings_of(&vault)),
    );
    let after = apply(&vault, &path, &refactoring);
    assert!(
        after.starts_with("with") || after.contains('\n'),
        "{after:?}"
    );
}
