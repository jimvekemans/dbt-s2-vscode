//! The tree proof of the structure rules: once what a step introduced is undone, the
//! compiled SQL must be the query it was. Each test changes what a step writes, as a
//! wrong rule would, in a way that keeps the same columns from the same inputs.

use std::collections::BTreeSet;
use std::path::Path;

use super::imports::only;
use super::pipeline::{apply, settings_of, style_vault};
use crate::StyleRule;
use crate::style::candidates::Rewrite;
use crate::style::pipeline::{
    FileOutcome, FileRefactoring, StyleOptions, Tamper, refactor_file_tampered,
};
use crate::style::place::Place;
use crate::style::report::Connectivity;
use crate::tests::vault::Vault;

const NOT_THE_SAME_QUERY: &str =
    "after the change the SQL is not the same query once the new CTEs are put back";

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

/// Refactor File with only `rule`, its places changed by `tamper` first.
fn refactor_tampered(
    vault: &Vault,
    path: &str,
    rule: StyleRule,
    tamper: Tamper,
) -> FileRefactoring {
    let settings = only(rule, &settings_of(vault));
    let switched_off = BTreeSet::new();
    let options = StyleOptions {
        settings: &settings,
        switched_off: &switched_off,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    refactor_file_tampered(&vault.world(), Path::new(path), &options, tamper)
}

/// The step was dropped: nothing changed, and the report names the rule with the reason.
fn assert_dropped(refactoring: &FileRefactoring, rule: StyleRule, reason: &str) {
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingProven,
        "{}",
        refactoring.report
    );
    let named = refactoring
        .report
        .lines()
        .find(|line| line.contains(rule.id()))
        .unwrap_or_else(|| panic!("no line of {}: {}", rule.id(), refactoring.report));
    assert!(named.ends_with(reason), "{named}");
}

/// The texts a place writes into one span, as the chained rewrites carry them.
fn chained_texts(places: &mut [Place]) -> impl Iterator<Item = &mut String> {
    places
        .iter_mut()
        .flat_map(|place| place.fixes[0].edits.iter_mut())
        .filter(|edit| edit.chain.is_some())
        .map(|edit| &mut edit.text)
}

fn without_lines_holding(text: &str, words: &str) -> String {
    text.split_inclusive('\n')
        .filter(|line| !line.contains(words))
        .collect()
}

// ---- subquery-to-cte ------------------------------------------------------------------

/// Imports at the top already, so that moving the subquery leaves the order of the
/// relations the model reads as it is.
const WITH_A_SUBQUERY: &str = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_customers as (\n    select * from {{ ref('stg_customers') }}\n)\n\nselect c.customer_id, o.order_count\nfrom stg_customers as c\ninner join (\n    select customer_id, count(*) as order_count\n    from stg_orders\n    where status <> 'cancelled'\n    group by customer_id\n) as o on o.customer_id = c.customer_id\n";

const SUBQUERY_MODEL: &str = "models/marts/with_a_subquery.sql";

fn subquery_vault() -> Vault {
    style_vault().with_files(&[(SUBQUERY_MODEL, WITH_A_SUBQUERY)])
}

fn leave_as_found(_: StyleRule, _: &mut [Place]) {}

#[test]
fn the_model_of_the_subquery_tests_has_its_subquery_moved_when_nothing_is_changed() {
    let vault = subquery_vault();
    let refactoring = refactor_tampered(
        &vault,
        SUBQUERY_MODEL,
        StyleRule::SubqueryToCte,
        leave_as_found,
    );
    assert_eq!(
        refactoring.outcome,
        FileOutcome::Changes,
        "{}",
        refactoring.report
    );
}

fn lose_the_where(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::SubqueryToCte {
        for text in chained_texts(places) {
            *text = without_lines_holding(text, "where status");
        }
    }
}

#[test]
fn a_subquery_that_loses_its_where_on_the_way_is_dropped_and_named() {
    let vault = subquery_vault();
    let refactoring = refactor_tampered(
        &vault,
        SUBQUERY_MODEL,
        StyleRule::SubqueryToCte,
        lose_the_where,
    );
    assert_dropped(&refactoring, StyleRule::SubqueryToCte, NOT_THE_SAME_QUERY);
}

fn lose_the_group_by(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::SubqueryToCte {
        for text in chained_texts(places) {
            *text = without_lines_holding(text, "group by");
        }
    }
}

#[test]
fn a_subquery_that_loses_its_group_by_is_dropped_and_named() {
    let vault = subquery_vault();
    let refactoring = refactor_tampered(
        &vault,
        SUBQUERY_MODEL,
        StyleRule::SubqueryToCte,
        lose_the_group_by,
    );
    assert_dropped(&refactoring, StyleRule::SubqueryToCte, NOT_THE_SAME_QUERY);
}

fn filter_on_another_value(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::SubqueryToCte {
        for text in chained_texts(places) {
            *text = text.replace("'cancelled'", "'shipped'");
        }
    }
}

#[test]
fn a_subquery_whose_where_keeps_its_columns_but_not_its_rows_is_dropped_and_named() {
    let vault = subquery_vault();
    let refactoring = refactor_tampered(
        &vault,
        SUBQUERY_MODEL,
        StyleRule::SubqueryToCte,
        filter_on_another_value,
    );
    assert_dropped(&refactoring, StyleRule::SubqueryToCte, NOT_THE_SAME_QUERY);
}

// ---- final-cte ------------------------------------------------------------------------

const DISTINCT_AND_LIMIT: &str = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n)\n\nselect distinct o.customer_id\nfrom stg_orders as o\nlimit 10\n";

/// A rewrite that takes `words` out of the model, added to the first place's fix.
fn take_out(places: &mut [Place], model: &str, words: &str) {
    let start = model.find(words).expect("the words are in the model");
    let span = s2_sql::TextSpan::new(start, start + words.len());
    places[0].fixes[0].edits.push(Rewrite::delete(span));
}

fn lose_distinct(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::FinalCte {
        take_out(places, DISTINCT_AND_LIMIT, "distinct ");
    }
}

fn lose_limit(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::FinalCte {
        take_out(places, DISTINCT_AND_LIMIT, "limit 10");
    }
}

#[test]
fn a_final_cte_that_loses_distinct_or_limit_is_dropped_and_named() {
    let path = "models/marts/distinct_rows.sql";
    let vault = style_vault().with_files(&[(path, DISTINCT_AND_LIMIT)]);
    for tamper in [lose_distinct as Tamper, lose_limit] {
        let refactoring = refactor_tampered(&vault, path, StyleRule::FinalCte, tamper);
        assert_dropped(&refactoring, StyleRule::FinalCte, NOT_THE_SAME_QUERY);
    }
}

// ---- imports-first --------------------------------------------------------------------

const READS_ORDERS: &str =
    "select o.order_id, o.amount\nfrom {{ ref('stg_orders') }} as o\n";

fn read_the_copy(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::ImportsFirst {
        for text in chained_texts(places) {
            *text = text.replace("ref('stg_orders')", "ref('stg_orders_copy')");
        }
    }
}

#[test]
fn an_import_that_reads_another_relation_with_the_same_columns_is_dropped_and_named() {
    let path = "models/marts/reads_orders.sql";
    let vault = style_vault().with_files(&[
        (path, READS_ORDERS),
        (
            "models/staging/stg_orders_copy.sql",
            "select order_id, customer_id, status, amount, ordered_at\nfrom {{ source('shop', 'orders') }}\n",
        ),
    ]);
    let refactoring =
        refactor_tampered(&vault, path, StyleRule::ImportsFirst, read_the_copy);
    assert_dropped(&refactoring, StyleRule::ImportsFirst, NOT_THE_SAME_QUERY);
}

// ---- a join in a wrapped select -------------------------------------------------------

const JOINED: &str = "select o.order_id, c.name\nfrom {{ ref('stg_orders') }} as o\ninner join {{ ref('stg_customers') }} as c on c.customer_id = o.customer_id\n";

/// A rewrite of `old` into `new` in the model, added to the first place's fix.
fn rewrite(places: &mut [Place], model: &str, old: &str, new: &str) {
    let start = model.find(old).expect("the text is in the model");
    let span = s2_sql::TextSpan::new(start, start + old.len());
    places[0].fixes[0].edits.push(Rewrite::replace(span, new));
}

fn make_it_a_left_join(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::FinalCte {
        rewrite(places, JOINED, "inner join", "left join");
    }
}

fn widen_the_condition(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::FinalCte {
        rewrite(
            places,
            JOINED,
            "c.customer_id = o.customer_id",
            "c.customer_id >= o.customer_id",
        );
    }
}

#[test]
fn a_join_that_changes_its_kind_or_its_condition_is_dropped_and_named() {
    let path = "models/marts/joined.sql";
    let vault = style_vault().with_files(&[(path, JOINED)]);
    for tamper in [make_it_a_left_join as Tamper, widen_the_condition] {
        let refactoring = refactor_tampered(&vault, path, StyleRule::FinalCte, tamper);
        assert_dropped(&refactoring, StyleRule::FinalCte, NOT_THE_SAME_QUERY);
    }
}

// ---- qualify-columns ------------------------------------------------------------------

const UNQUALIFIED: &str = "with stg_orders as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_customers as (\n    select * from {{ ref('stg_customers') }}\n)\n\nselect o.order_id, c.customer_id, name\nfrom stg_orders as o\ninner join stg_customers as c on c.customer_id = o.customer_id\n";

fn qualify_with_the_other_input(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::QualifyColumns {
        for place in places.iter_mut() {
            for edit in &mut place.fixes[0].edits {
                edit.text = "o.".to_string();
            }
        }
    }
}

#[test]
fn a_qualifier_on_another_input_with_the_same_column_is_dropped_and_named() {
    let path = "models/marts/unqualified.sql";
    let vault = style_vault().with_files(&[(path, UNQUALIFIED)]);
    let refactoring = refactor_tampered(
        &vault,
        path,
        StyleRule::QualifyColumns,
        qualify_with_the_other_input,
    );
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingProven,
        "{}",
        refactoring.report
    );
    assert!(
        refactoring.report.contains("qualify-columns"),
        "{}",
        refactoring.report
    );
}

// ---- the other direction --------------------------------------------------------------

#[test]
fn every_step_of_the_golden_pair_holds_the_tree_proof() {
    let vault = style_vault();
    let refactoring =
        super::pipeline::refactor(&vault, CUSTOMER_ORDERS, &settings_of(&vault));
    assert!(
        !refactoring.report.contains("not the same query"),
        "{}",
        refactoring.report
    );
    assert_eq!(
        apply(&vault, CUSTOMER_ORDERS, &refactoring),
        super::golden::fixture("edit/style/customer_orders.after.sql")
    );
}

// ---- select heads where selects move ---------------------------------------------------

const DISTINCT_MODEL: &str = "models/marts/call_join_probe.sql";

fn distinct_vault() -> Vault {
    let before =
        super::golden::fixture("edit/style/subquery/distinct_in_a_join.before.sql");
    style_vault().with_files(&[(DISTINCT_MODEL, &before)])
}

fn lose_the_distinct(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::SubqueryToCte {
        for text in chained_texts(places) {
            *text = text.replace("select distinct", "select");
        }
    }
}

#[test]
fn a_moved_subquery_that_loses_its_distinct_is_dropped_and_named() {
    let vault = distinct_vault();
    let refactoring = refactor_tampered(
        &vault,
        DISTINCT_MODEL,
        StyleRule::SubqueryToCte,
        lose_the_distinct,
    );
    assert_dropped(&refactoring, StyleRule::SubqueryToCte, NOT_THE_SAME_QUERY);
}

#[test]
fn the_columns_proof_counts_the_heads_of_selects_and_names_them_in_words() {
    let vault = distinct_vault();
    let world = vault.world();
    let view = world
        .find_view_of_file(Path::new(DISTINCT_MODEL))
        .expect("the model");
    let text = vault.text(DISTINCT_MODEL);
    let start = text.find("select distinct").expect("the head") + "select".len();
    let mut changes =
        crate::changes::ChangeSet::new("t".into(), crate::changes::Proof::SameResult);
    changes.edits = vec![crate::changes::Edit::replace(
        std::path::PathBuf::from(DISTINCT_MODEL),
        &view.template,
        s2_sql::TextSpan::new(start, start + " distinct".len()),
        "",
        None,
    )];
    let verdict = crate::verify::verify_columns(&world, &changes);
    let found: Vec<String> = verdict
        .differences
        .iter()
        .map(|difference| format!("{:?}", difference.kind))
        .collect();
    assert!(
        found.iter().any(|kind| kind.contains(
            "the model had one `select distinct` and has no `select distinct`"
        )),
        "{found:?}"
    );
}

#[test]
fn the_columns_proof_names_the_relations_read_before_and_not_after() {
    let path = "models/marts/reads_orders.sql";
    let vault = style_vault().with_files(&[
        (path, READS_ORDERS),
        (
            "models/staging/stg_orders_copy.sql",
            "select order_id, customer_id, status, amount, ordered_at\nfrom {{ source('shop', 'orders') }}\n",
        ),
        (
            "macros/the_orders.sql",
            "{% macro the_orders() %}{{ ref('stg_orders_copy') }}{% endmacro %}\n",
        ),
    ]);
    let world = vault.world();
    let view = world.find_view_of_file(Path::new(path)).expect("the model");
    let start = READS_ORDERS
        .find("{{ ref('stg_orders') }}")
        .expect("the ref");
    let mut changes =
        crate::changes::ChangeSet::new("t".into(), crate::changes::Proof::SameResult);
    changes.edits = vec![crate::changes::Edit::replace(
        std::path::PathBuf::from(path),
        &view.template,
        s2_sql::TextSpan::new(start, start + "{{ ref('stg_orders') }}".len()),
        "{{ the_orders() }}",
        None,
    )];
    let verdict = crate::verify::verify_columns(&world, &changes);
    let found: Vec<String> = verdict
        .differences
        .iter()
        .map(|difference| format!("{:?}", difference.kind))
        .collect();
    assert!(
        found.iter().any(|kind| kind.contains(
            "it read `analytics.stg_orders` and no longer does, and reads `analytics.stg_orders_copy`, which it did not"
        )),
        "{found:?}"
    );
}
