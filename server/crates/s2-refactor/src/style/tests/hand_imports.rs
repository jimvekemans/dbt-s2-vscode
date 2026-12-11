//! `imports-first` in the macro style: an import CTE written by hand becomes an entry of
//! the project's call, and what keeps one where it is.

use std::cell::RefCell;
use std::path::Path;

use super::golden::fixture;
use super::imports::only;
use super::pipeline::{
    apply, macro_settings, materialize_vault, refactor, settings_of, style_vault,
};
use crate::StyleRule;
use crate::project_rules::RulesInForce;
use crate::style::pipeline::{
    FileOutcome, FileRefactoring, StyleOptions, refactor_file_tampered,
};
use crate::style::place::Place;
use crate::style::report::Connectivity;
use crate::tests::vault::Vault;
use s2_sql::TextSpan;

fn shape(name: &str, part: &str) -> String {
    fixture(&format!("edit/style/imports/{name}.{part}.sql"))
}

/// Refactor File with only `imports-first` on a model of `text`.
fn imports_of(
    vault: &Vault,
    name: &str,
    text: &str,
    settings: &RulesInForce,
) -> (String, FileRefactoring) {
    let path = format!("models/marts/{name}.sql");
    let vault = vault.with_files(&[(&path, text)]);
    let refactoring = refactor(&vault, &path, &only(StyleRule::ImportsFirst, settings));
    let written = match refactoring.changes {
        Some(_) => apply(&vault, &path, &refactoring),
        None => text.to_string(),
    };
    (written, refactoring)
}

/// The fixture `name`, refactored with only `imports-first` in the macro style, is its
/// hand-written after.
fn check_hand(name: &str) {
    let (after, refactoring) = imports_of(
        &style_vault(),
        name,
        &shape(name, "before"),
        &macro_settings(),
    );
    assert_eq!(
        after,
        shape(name, "after"),
        "{name}: {}",
        refactoring.report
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
fn an_import_cte_with_the_name_of_its_input_becomes_an_entry_of_the_call() {
    check_hand("hand_same_name");
}

#[test]
fn an_import_cte_with_another_name_becomes_an_entry_and_its_reads_keep_the_name_as_alias()
 {
    check_hand("hand_another_name");
}

#[test]
fn a_read_with_its_own_alias_keeps_that_alias() {
    check_hand("hand_own_alias");
}

#[test]
fn two_import_ctes_of_one_input_become_one_entry() {
    check_hand("hand_two_of_one_input");
}

#[test]
fn import_ctes_join_the_call_the_model_already_has() {
    check_hand("hand_with_a_call");
}

#[test]
fn a_model_of_only_import_ctes_and_a_select_still_reads_right() {
    check_hand("hand_only_imports");
}

#[test]
fn a_cte_that_filters_or_picks_columns_is_not_an_import() {
    check_hand("hand_not_imports");
}

#[test]
fn an_import_cte_with_a_comment_is_left_and_says_the_comment_would_be_lost() {
    let text = "with o as (\n    -- the orders of the shop\n    select * from {{ ref('stg_orders') }}\n)\n\nselect x.order_id from o as x\n";
    let (after, refactoring) =
        imports_of(&style_vault(), "commented", text, &macro_settings());
    assert_eq!(after, text);
    assert_eq!(
        left_lines(&refactoring),
        ["line 1    imports-first     the CTE `o` holds a comment, which would be lost if it became an entry of import_inputs: dbt S2 leaves it"]
            .map(String::from)
    );
}

#[test]
fn an_import_cte_with_a_select_option_is_left_and_says_the_call_cannot_write_it() {
    let text = "with stg_orders as (\n    select with (force_random_reshuffle = 1) * from {{ ref('stg_orders') }}\n)\n\nselect o.order_id from stg_orders as o\n";
    let (after, refactoring) =
        imports_of(&style_vault(), "optioned", text, &macro_settings());
    assert_eq!(after, text, "{}", refactoring.report);
    assert_eq!(
        left_lines(&refactoring),
        ["line 2    imports-first     the CTE `stg_orders` reads `ref('stg_orders')` with an option of its `select`, which a call of import_inputs cannot write: dbt S2 leaves it"]
            .map(String::from)
    );
}

#[test]
fn an_import_cte_whose_call_name_is_taken_is_left_and_named() {
    let text = "with o as (\n    select * from {{ ref('stg_orders') }}\n),\n\nstg_orders as (\n    select o.order_id from o where o.status = 'paid'\n)\n\nselect s.order_id from stg_orders as s\n";
    let (after, refactoring) =
        imports_of(&style_vault(), "taken", text, &macro_settings());
    assert_eq!(after, text);
    assert_eq!(
        left_lines(&refactoring),
        ["line 1    imports-first     the name `stg_orders` that import_inputs would give `ref('stg_orders')` is taken by another CTE or table of this model: dbt S2 leaves the CTE `o`"]
            .map(String::from)
    );
}

#[test]
fn in_cte_style_hand_written_import_ctes_stay() {
    let vault = style_vault();
    let text = shape("hand_another_name", "before");
    let (after, refactoring) =
        imports_of(&vault, "cte_style", &text, &settings_of(&vault));
    assert_eq!(after, text);
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingToDo,
        "{}",
        refactoring.report
    );
    assert_eq!(refactoring.report, "");
}

#[test]
fn the_converted_model_refactored_again_changes_nothing() {
    let vault = style_vault();
    for name in [
        "hand_same_name",
        "hand_another_name",
        "hand_own_alias",
        "hand_two_of_one_input",
        "hand_with_a_call",
        "hand_only_imports",
        "hand_not_imports",
        "hand_comment_between",
    ] {
        let path = format!("models/marts/{name}.sql");
        let first_vault = vault.with_files(&[(&path, &shape(name, "before"))]);
        let first = refactor(&first_vault, &path, &macro_settings());
        assert!(first.changes.is_some(), "{name}: {}", first.report);
        let written = apply(&first_vault, &path, &first);
        let again = vault.with_files(&[(&path, &written)]);
        let second = refactor(&again, &path, &macro_settings());
        assert_eq!(
            second.outcome,
            FileOutcome::NothingToDo,
            "{name}\n{written}\n{}",
            second.report
        );
    }
}

fn read_the_copy(rule: StyleRule, places: &mut [Place]) {
    if rule == StyleRule::ImportsFirst {
        for place in places.iter_mut() {
            for edit in &mut place.fixes[0].edits {
                edit.text = edit.text.replace(
                    "{\"input\": \"stg_orders\"}",
                    "{\"input\": \"stg_orders_copy\", \"alias\": \"stg_orders\"}",
                );
            }
        }
    }
}

#[test]
fn an_import_cte_whose_entry_would_read_another_relation_is_dropped_and_named() {
    let path = "models/marts/hand_another_name.sql";
    let vault = style_vault().with_files(&[
        (path, &shape("hand_another_name", "before")),
        (
            "models/staging/stg_orders_copy.sql",
            "select order_id, customer_id, status, amount, ordered_at\nfrom {{ source('shop', 'orders') }}\n",
        ),
    ]);
    let settings = only(StyleRule::ImportsFirst, &macro_settings());
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let refactoring = refactor_file_tampered(
        &vault.world(),
        Path::new(path),
        &options,
        read_the_copy,
    );
    assert_eq!(
        refactoring.outcome,
        FileOutcome::NothingProven,
        "{}",
        refactoring.report
    );
    assert!(
        refactoring.report.contains(
            "after the change the SQL is not the same query once the new CTEs are put back"
        ),
        "{}",
        refactoring.report
    );
}

// ---- what stands between the CTEs: comments are kept with the CTE they describe -----------

/// The line of the first line of `text` that starts with `start`.
fn line_of(text: &str, start: &str) -> usize {
    text.lines()
        .position(|line| line.starts_with(start))
        .map(|at| at + 1)
        .unwrap_or_else(|| panic!("no line starts with {start:?}:\n{text}"))
}

/// A comment of every kind a model can hold.
const COMMENTS: [&str; 4] = [
    "-- the customers we keep",
    "# the customers we keep",
    "/* the customers we keep */",
    "{# the customers we keep #}",
];

/// The import CTE `o` goes; `comment` stands above the CTE `kept` that stays.
fn comment_above_the_cte_that_stays(comment: &str) -> String {
    shape("hand_comment_between", "before").replace("-- the customers we keep", comment)
}

/// The CTE `kept` stays first; `comment` stands above the import CTE `o`.
fn comment_above_an_import(comment: &str) -> String {
    format!(
        r#"with kept as (
    select customer_id, name
    from {{{{ ref('stg_customers') }}}}
    where country_code = 'BE'
),

{comment}
o as (
    select * from {{{{ ref('stg_orders') }}}}
),

final as (
    select kept.customer_id, kept.name, count(*) as order_count
    from o
    inner join kept
        on kept.customer_id = o.customer_id
    group by kept.customer_id, kept.name
)

select * from final
"#
    )
}

/// The import CTE `o` stays, with its comment; the call has what `kept` reads.
fn after_a_comment_above_an_import(comment: &str) -> String {
    format!(
        r#"{{{{
    import_inputs(
        [
            {{"input": "stg_customers"}},
        ]
    )
}}}},

kept as (
    select customer_id, name
    from stg_customers
    where country_code = 'BE'
),

{comment}
o as (
    select * from {{{{ ref('stg_orders') }}}}
),

final as (
    select kept.customer_id, kept.name, count(*) as order_count
    from o
    inner join kept
        on kept.customer_id = o.customer_id
    group by kept.customer_id, kept.name
)

select * from final
"#
    )
}

#[test]
fn a_comment_above_the_cte_that_stays_is_kept_when_the_import_before_it_moves() {
    check_hand("hand_comment_between");
    let vault = style_vault();
    for comment in COMMENTS {
        let before = comment_above_the_cte_that_stays(comment);
        let (after, refactoring) =
            imports_of(&vault, "comment_kept", &before, &macro_settings());
        let expected = shape("hand_comment_between", "after")
            .replace("-- the customers we keep", comment);
        assert_eq!(after, expected, "{comment}: {}", refactoring.report);
        assert_eq!(left_lines(&refactoring), Vec::<String>::new(), "{comment}");
    }
}

#[test]
fn an_import_cte_with_a_comment_above_it_is_left_and_says_the_comment_would_be_lost() {
    let vault = style_vault();
    for comment in COMMENTS {
        let (after, refactoring) = imports_of(
            &vault,
            "comment_above",
            &comment_above_an_import(comment),
            &macro_settings(),
        );
        assert_eq!(
            after,
            after_a_comment_above_an_import(comment),
            "{comment}: {}",
            refactoring.report
        );
        let line = line_of(&after, "o as (");
        assert_eq!(
            left_lines(&refactoring),
            [format!(
                "line {line:<4} imports-first     a comment stands above the CTE `o`, which would be lost if it became an entry of import_inputs: dbt S2 leaves it"
            )],
            "{comment}"
        );
        let (again, second) =
            imports_of(&vault, "comment_above", &after, &macro_settings());
        assert_eq!(again, after, "{comment}");
        assert_eq!(second.outcome, FileOutcome::NothingToDo, "{comment}");
        assert_eq!(left_lines(&second), left_lines(&refactoring), "{comment}");
    }
}

#[test]
fn a_comment_between_two_import_ctes_leaves_the_second() {
    let vault = style_vault();
    for comment in COMMENTS {
        let before = format!(
            r#"with o as (
    select * from {{{{ ref('stg_orders') }}}}
),

{comment}
stg_customers as (
    select * from {{{{ ref('stg_customers') }}}}
),

final as (
    select stg_customers.customer_id, count(*) as order_count
    from o
    inner join stg_customers
        on stg_customers.customer_id = o.customer_id
    group by stg_customers.customer_id
)

select * from final
"#
        );
        let (after, refactoring) =
            imports_of(&vault, "comment_between", &before, &macro_settings());
        let expected = format!(
            r#"{{{{
    import_inputs(
        [
            {{"input": "stg_orders"}},
        ]
    )
}}}},

{comment}
stg_customers as (
    select * from {{{{ ref('stg_customers') }}}}
),

final as (
    select stg_customers.customer_id, count(*) as order_count
    from stg_orders as o
    inner join stg_customers
        on stg_customers.customer_id = o.customer_id
    group by stg_customers.customer_id
)

select * from final
"#
        );
        assert_eq!(after, expected, "{comment}: {}", refactoring.report);
        let line = line_of(&after, "stg_customers as (");
        assert_eq!(
            left_lines(&refactoring),
            [format!(
                "line {line:<4} imports-first     a comment stands above the CTE `stg_customers`, which would be lost if it became an entry of import_inputs: dbt S2 leaves it"
            )],
            "{comment}"
        );
    }
}

#[test]
fn a_jinja_tag_between_the_ctes_leaves_the_import() {
    let vault = style_vault();
    // After the import that would go, and before it.
    for before in [
        "with o as (\n    select * from {{ ref('stg_orders') }}\n),\n{% set cut = 10 %}\nkept as (\n    select customer_id from {{ ref('stg_customers') }}\n)\n\nselect kept.customer_id from kept inner join o on o.customer_id = kept.customer_id\n",
        "with kept as (\n    select customer_id from {{ ref('stg_customers') }}\n),\n{% set cut = 10 %}\no as (\n    select * from {{ ref('stg_orders') }}\n)\n\nselect kept.customer_id from kept inner join o on o.customer_id = kept.customer_id\n",
    ] {
        let (after, refactoring) =
            imports_of(&vault, "tag_between", before, &macro_settings());
        assert!(after.contains("{% set cut = 10 %}\n"), "{after}");
        assert!(
            after.contains("o as (\n    select * from {{ ref('stg_orders') }}"),
            "{after}"
        );
        let line = line_of(&after, "o as (");
        assert_eq!(
            left_lines(&refactoring),
            [format!(
                "line {line:<4} imports-first     Jinja writes between the CTEs: dbt S2 leaves the CTE `o`"
            )],
            "{before}"
        );
    }
}

/// The models of the hand-written imports: the fixtures and the ones of this file.
fn models_of_the_hand_imports() -> Vec<(String, String)> {
    let folder = crate::tests::vault::fixtures().join("edit/style/imports");
    let mut models: Vec<(String, String)> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter_map(|path| {
            let name = path
                .file_name()?
                .to_str()?
                .strip_suffix(".before.sql")?
                .to_string();
            name.starts_with("hand_")
                .then(|| (name, std::fs::read_to_string(&path).unwrap()))
        })
        .collect();
    for comment in COMMENTS {
        models.push((
            format!("comment above the CTE that stays ({comment})"),
            comment_above_the_cte_that_stays(comment),
        ));
        models.push((
            format!("comment above an import ({comment})"),
            comment_above_an_import(comment),
        ));
    }
    models.sort();
    models
}

/// `text` without the CTEs in it: `name as ( … )`, to the parenthesis that closes.
fn without_ctes(text: &str) -> String {
    let mut kept = String::new();
    let mut rest = text;
    'scan: while !rest.is_empty() {
        let name_length = rest
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(rest.len());
        if name_length > 0 {
            let after_name = rest[name_length..].trim_start();
            if let Some(open) = after_name
                .strip_prefix("as")
                .map(str::trim_start)
                .filter(|after| after.starts_with('('))
            {
                let mut depth = 0;
                for (offset, character) in open.char_indices() {
                    match character {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        rest = &open[offset + 1..];
                        continue 'scan;
                    }
                }
                return kept;
            }
        }
        let length = rest
            .chars()
            .next()
            .map_or(1, char::len_utf8)
            .max(name_length);
        kept.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    kept
}

thread_local! {
    static REMOVED: RefCell<Vec<TextSpan>> = const { RefCell::new(Vec::new()) };
}

/// Notes what each place of `imports-first` deletes, and changes nothing.
fn note_the_removals(rule: StyleRule, places: &mut [Place]) {
    if rule != StyleRule::ImportsFirst {
        return;
    }
    for edit in places
        .iter()
        .flat_map(|place| &place.fixes)
        .flat_map(|fix| &fix.edits)
        .filter(|edit| edit.text.is_empty() && !edit.span.is_empty())
    {
        REMOVED.with_borrow_mut(|removed| removed.push(edit.span));
    }
}

#[test]
fn a_removal_takes_only_white_space_the_cte_and_its_comma() {
    let vault = style_vault();
    let settings = only(StyleRule::ImportsFirst, &macro_settings());
    let options = StyleOptions {
        rules: &settings,
        connectivity: Connectivity::Offline,
        conversion_level: Some(s2_catalog::ConversionLevel::new(8, 0)),
    };
    let mut removals = 0;
    for (name, before) in models_of_the_hand_imports() {
        let path = "models/marts/removal.sql";
        let vault = vault.with_files(&[(path, &before)]);
        REMOVED.with_borrow_mut(Vec::clear);
        refactor_file_tampered(
            &vault.world(),
            Path::new(path),
            &options,
            note_the_removals,
        );
        for span in REMOVED.with_borrow(Clone::clone) {
            removals += 1;
            let taken = &before[span.start..span.end];
            let rest = without_ctes(taken);
            assert!(
                rest.chars()
                    .all(|character| character.is_whitespace() || character == ','),
                "{name}: a removal takes {taken:?}, which is {rest:?} without its CTEs"
            );
        }
    }
    assert!(removals >= 10, "{removals} removals were looked at");
}

/// An import CTE `o`, and a nested `with` that defines `o` again.
const NESTED_SAME_NAME: &str = r#"with o as (
    select * from {{ ref('stg_orders') }}
),

final as (
    select o.customer_id, count(*) as order_count
    from o
    where o.order_id in (
        with o as (
            select order_id from {{ ref('stg_orders') }} where status = 'open'
        )
        select order_id from o
    )
    group by o.customer_id
)

select * from final
"#;

#[test]
fn an_import_cte_whose_name_is_defined_again_inside_the_model_is_left_and_named() {
    let (after, refactoring) = imports_of(
        &style_vault(),
        "nested_same_name",
        NESTED_SAME_NAME,
        &macro_settings(),
    );
    // The inner `ref` still reads the call; the CTE `o` and the reads of it stay.
    let expected = r#"{{
    import_inputs(
        [
            {"input": "stg_orders"},
        ]
    )
}},

o as (
    select * from {{ ref('stg_orders') }}
),

final as (
    select o.customer_id, count(*) as order_count
    from o
    where o.order_id in (
        with o as (
            select order_id from stg_orders where status = 'open'
        )
        select order_id from o
    )
    group by o.customer_id
)

select * from final
"#;
    assert_eq!(after, expected, "{}", refactoring.report);
    let line = line_of(&after, "o as (");
    assert_eq!(
        left_lines(&refactoring),
        [format!(
            "line {line:<4} imports-first     the name `o` is defined a second time inside this model: dbt S2 leaves the CTE `o`"
        )]
    );
}

#[test]
fn the_report_of_a_second_run_names_the_same_places_left() {
    let vault = style_vault();
    let (after, first) = imports_of(
        &vault,
        "nested_same_name",
        NESTED_SAME_NAME,
        &macro_settings(),
    );
    let (again, second) =
        imports_of(&vault, "nested_same_name", &after, &macro_settings());
    assert_eq!(again, after);
    assert_eq!(
        second.outcome,
        FileOutcome::NothingToDo,
        "{}",
        second.report
    );
    assert_eq!(left_lines(&first).len(), 1, "{}", first.report);
    assert_eq!(left_lines(&second), left_lines(&first));
}

#[test]
fn an_import_cte_with_a_hash_comment_is_left_and_says_the_comment_would_be_lost() {
    let text = "with o as (\n    # the orders of the shop\n    select * from {{ ref('stg_orders') }}\n)\n\nselect x.order_id from o as x\n";
    let (after, refactoring) =
        imports_of(&style_vault(), "hash_commented", text, &macro_settings());
    assert_eq!(after, text, "{}", refactoring.report);
    assert_eq!(
        left_lines(&refactoring),
        ["line 1    imports-first     the CTE `o` holds a comment, which would be lost if it became an entry of import_inputs: dbt S2 leaves it"]
            .map(String::from)
    );
}

#[test]
fn an_import_cte_whose_call_trims_is_left_and_says_so() {
    let vault = style_vault();
    for call in ["{{- ref('stg_orders') }}", "{{ ref('stg_orders') -}}"] {
        let text = format!(
            "with o as (\n    select * from {call}\n)\n\nselect x.order_id from o as x\n"
        );
        let (after, refactoring) =
            imports_of(&vault, "trimmed", &text, &macro_settings());
        assert_eq!(after, text, "{call}: {}", refactoring.report);
        assert_eq!(
            left_lines(&refactoring),
            ["line 1    imports-first     the call of `ref` trims the text around it: dbt S2 leaves the CTE `o`"]
                .map(String::from),
            "{call}"
        );
    }
}

// ---- a macro that writes `with (materialize = off)` into its CTEs ---------------------------

const HAND_ORDERS_PLAIN: &str = "with o as (\n    select * from {{ ref('stg_orders') }}\n)\n\nselect o.order_id from o\n";
const HAND_ORDERS_OFF: &str = "with o as (\n    select with (materialize = off) * from {{ ref('stg_orders') }}\n)\n\nselect o.order_id from o\n";
const CALL_OF_ORDERS: &str = "{{\n    import_inputs(\n        [\n            {\"input\": \"stg_orders\"},\n        ]\n    )\n}}\n\nselect o.order_id from stg_orders as o\n";

#[test]
fn a_hand_written_import_with_materialize_off_becomes_an_entry() {
    for (name, text) in [("plain", HAND_ORDERS_PLAIN), ("off", HAND_ORDERS_OFF)] {
        let (after, refactoring) =
            imports_of(&materialize_vault(), name, text, &macro_settings());
        assert_eq!(after, CALL_OF_ORDERS, "{name}: {}", refactoring.report);
        assert_eq!(left_lines(&refactoring), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn a_hand_written_import_with_materialize_on_is_left_and_says_the_call_cannot_write_it()
{
    for option in [
        "materialize = on",
        "materialize = off, force_random_reshuffle = 1",
    ] {
        let text = HAND_ORDERS_OFF.replace("materialize = off", option);
        let (after, refactoring) =
            imports_of(&materialize_vault(), "optioned", &text, &macro_settings());
        assert_eq!(after, text, "{option}: {}", refactoring.report);
        assert_eq!(
            left_lines(&refactoring),
            ["line 2    imports-first     the CTE `o` reads `ref('stg_orders')` with an option of its `select`, which a call of import_inputs cannot write: dbt S2 leaves it"]
                .map(String::from),
            "{option}"
        );
    }
}

/// The macro of the team, with a filter after the relation of each CTE.
fn filtering_vault() -> Vault {
    let macro_text = fixture("edit/style/import_inputs_materialize_off.sql").replace(
        "            {%- endif %}\n    )",
        "            {%- endif %}\n        where is_deleted = 0\n    )",
    );
    style_vault().with_files(&[("macros/import_inputs.sql", &macro_text)])
}

#[test]
fn a_macro_whose_cte_filters_rows_is_not_proven_and_the_reason_says_what_it_writes() {
    let vault = filtering_vault();
    for (name, text, leaves) in [
        (
            "read",
            "select * from {{ ref('stg_orders') }}\n",
            "the read",
        ),
        ("hand", HAND_ORDERS_PLAIN, "the CTE `o`"),
    ] {
        let (after, refactoring) = imports_of(&vault, name, text, &macro_settings());
        assert_eq!(after, text, "{name}: {}", refactoring.report);
        assert_eq!(refactoring.outcome, FileOutcome::NothingProven, "{name}");
        let reasons: Vec<&str> = refactoring
            .left_places
            .iter()
            .map(|place| place.reason.as_str())
            .collect();
        assert_eq!(
            reasons,
            [format!(
                "the CTE that import_inputs writes for `ref('stg_orders')` is not `select * from` it, so reading through it is not proven the same: dbt S2 leaves {leaves}"
            )],
            "{name}"
        );
        assert_eq!(
            refactoring.left_places[0].class(),
            crate::style::report::LeftClass::ProofFailed
        );
    }
}

#[test]
fn the_converted_model_of_the_materialize_macro_refactored_again_changes_nothing() {
    for (name, text) in [("plain", HAND_ORDERS_PLAIN), ("off", HAND_ORDERS_OFF)] {
        let vault = materialize_vault();
        let (after, first) = imports_of(&vault, name, text, &macro_settings());
        assert_eq!(after, CALL_OF_ORDERS, "{name}: {}", first.report);
        let (again, second) = imports_of(&vault, name, &after, &macro_settings());
        assert_eq!(again, after, "{name}");
        assert_eq!(
            second.outcome,
            FileOutcome::NothingToDo,
            "{name}: {}",
            second.report
        );
    }
}
