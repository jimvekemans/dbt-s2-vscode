//! The texts of what is in force against `fixtures/edit/goldens/rules.md`, with the
//! places of shop.

use serde_json::{Map, Value as Json, json};

use super::rules_golden;
use crate::StyleRule;
use crate::project_rules::{
    PlaceKind, ProjectRule, RulesInForce, describe_rule_in_force,
    describe_rules_plainly, describe_show_rules, describe_what_changes_nothing,
    read_settings_json, read_settings_scope, write_project_file,
};
use crate::style::read_project_file;
use crate::tests::vault::fixtures;

fn object(value: Json) -> Map<String, Json> {
    match value {
        Json::Object(map) => map,
        _ => Map::new(),
    }
}

fn shop_file() -> RulesInForce {
    let text =
        std::fs::read_to_string(fixtures().join("edit/rules/shop_dbt_s2.yml")).unwrap();
    RulesInForce::built_in().then(&read_project_file(&text).rules)
}

fn shop_workspace() -> Map<String, Json> {
    read_settings_json(&fixtures().join("edit/rules/shop_workspace_settings.json"))
        .unwrap()
}

/// The places of shop as the editor reads them.
fn shop_in_the_editor() -> RulesInForce {
    let user_text =
        std::fs::read_to_string(fixtures().join("edit/rules/shop_user_settings.json"))
            .unwrap();
    let user = object(serde_json::from_str(&user_text).unwrap());
    let file_text =
        std::fs::read_to_string(fixtures().join("edit/rules/shop_dbt_s2.yml")).unwrap();
    RulesInForce::built_in()
        .then(&read_settings_scope(&user, PlaceKind::UserSettings))
        .then(&read_project_file(&file_text).rules)
        .then(&read_settings_scope(
            &shop_workspace(),
            PlaceKind::WorkspaceSettings,
        ))
}

#[test]
fn show_rules_of_the_places_of_shop_matches_its_golden() {
    let shown = describe_show_rules(&shop_in_the_editor(), "style_vault");
    assert_eq!(shown.trim_end(), rules_golden("show rules", 0));
}

#[test]
fn the_plain_columns_of_dbt_s2_rules_match_their_golden() {
    let in_force = shop_file().then(&read_settings_scope(
        &shop_workspace(),
        PlaceKind::WorkspaceSettings,
    ));
    let rules_from =
        ["built in", "dbt_s2.yml", ".vscode/settings.json"].map(String::from);
    let shown = describe_rules_plainly(&in_force, &rules_from);
    assert_eq!(shown.trim_end(), rules_golden("dbt-s2 rules", 0));
}

#[test]
fn explain_ends_with_the_state_and_the_place_that_named_it() {
    let in_force = shop_in_the_editor();
    let ending = |rule| describe_rule_in_force(&in_force, rule, "style_vault");
    assert_eq!(
        ending(ProjectRule::Check(s2_lint::Rule::SelectStar)),
        rules_golden("explain", 0)
    );
    assert_eq!(
        ending(ProjectRule::Style(StyleRule::AliasAs)),
        rules_golden("explain", 1)
    );
    assert_eq!(
        ending(ProjectRule::Style(StyleRule::NotEqual)),
        rules_golden("explain", 2)
    );
}

fn workspace_with_join_type_off() -> RulesInForce {
    let empty = Map::new();
    RulesInForce::built_in()
        .then(&read_settings_scope(&empty, PlaceKind::UserSettings))
        .then(&read_project_file("").rules)
        .then(&read_settings_scope(
            &object(json!({"dbtS2.rules": {"join-type": "off"}})),
            PlaceKind::WorkspaceSettings,
        ))
}

#[test]
fn the_file_create_writes_matches_its_golden() {
    let written = write_project_file(&workspace_with_join_type_off());
    assert_eq!(written.trim_end(), rules_golden("create", 0));
    assert!(written.lines().all(|line| line.chars().count() <= 100));
}

#[test]
fn the_file_create_writes_with_values_matches_its_golden() {
    let user = object(json!({
        "dbtS2.style.finalCte": "last",
        "dbtS2.style.removeCommentsStartingWith": ["Migrated from:", "it's old"]
    }));
    let shop = shop_file();
    let workspace = object(json!({"dbtS2.style.imports": {
        "style": "macro",
        "macro": "import_inputs",
        "call": shop.settings().imports.call,
        "entries": {
            "ref": shop.settings().imports.entries.reference,
            "source": shop.settings().imports.entries.source,
        }
    }}));
    let in_force = RulesInForce::built_in()
        .then(&read_settings_scope(&user, PlaceKind::UserSettings))
        .then(&read_project_file("").rules)
        .then(&read_settings_scope(
            &workspace,
            PlaceKind::WorkspaceSettings,
        ));
    let written = write_project_file(&in_force);
    let style = written.split("\nstyle:\n").nth(1).expect("a style part");
    assert_eq!(
        format!("style:\n{style}").trim_end(),
        rules_golden("create with values", 0)
    );
}

#[test]
fn the_file_create_writes_reads_back_without_a_problem_and_changes_nothing() {
    for before in [workspace_with_join_type_off(), shop_in_the_editor()] {
        let written = write_project_file(&before);
        let file = read_project_file(&written);
        assert_eq!(file.problems, [], "{written}");
        let after = RulesInForce::built_in().then(&file.rules);
        for rule in ProjectRule::all() {
            assert_eq!(after.state_of(rule), before.state_of(rule), "{}", rule.id());
        }
        assert_eq!(after.settings(), before.settings());
    }
}

/// The places in order: built in, the user's settings, the file, the workspace's settings.
fn places_of(user: Json, file: &str, workspace: Json) -> RulesInForce {
    RulesInForce::built_in()
        .then(&read_settings_scope(&object(user), PlaceKind::UserSettings))
        .then(&read_project_file(file).rules)
        .then(&read_settings_scope(
            &object(workspace),
            PlaceKind::WorkspaceSettings,
        ))
}

#[test]
fn a_setting_that_a_more_specific_place_overrules_is_said_once() {
    let file = "rules:\n  select-star: on\n";
    let before = places_of(json!({}), file, json!({}));
    let now = places_of(
        json!({"dbtS2.rules": {"select-star": "off"}}),
        file,
        json!({}),
    );
    assert_eq!(
        describe_what_changes_nothing(&before, &now, "style_vault"),
        [rules_golden("a setting that changes nothing", 0)]
    );
    assert_eq!(
        describe_what_changes_nothing(&now, &now, "style_vault"),
        Vec::<String>::new(),
        "said once: the same state, the same words, no sentence"
    );
}

#[test]
fn a_value_that_a_more_specific_place_overrules_is_said_in_the_same_words() {
    let workspace = json!({"dbtS2.style.finalCte": "last"});
    let before =
        places_of(json!({}), "style:\n  final_cte: first\n", workspace.clone());
    let now = places_of(json!({}), "style:\n  final_cte: second\n", workspace);
    assert_eq!(
        describe_what_changes_nothing(&before, &now, "style_vault"),
        [rules_golden("a setting that changes nothing", 1)]
    );
}

#[test]
fn what_changes_something_or_was_there_before_is_not_said() {
    let file = "rules:\n  join-type: off\n";
    // The place that wins is the one that changed: it changes what is in force.
    let before = places_of(json!({}), "", json!({}));
    let now = places_of(json!({}), file, json!({}));
    assert_eq!(
        describe_what_changes_nothing(&before, &now, "shop"),
        Vec::<String>::new()
    );
    // The overruled place was named before, in the same words: no news.
    let workspace = json!({"dbtS2.rules": {"join-type": "on"}});
    let user = json!({"dbtS2.rules": {"join-type": "off"}});
    let before = places_of(user.clone(), file, workspace.clone());
    let now = places_of(user, "rules:\n  join-type: off # again\n", workspace);
    assert_eq!(
        describe_what_changes_nothing(&before, &now, "shop"),
        Vec::<String>::new()
    );
    // A project named by a folder is one line of plain text inside a code span.
    let user = json!({"dbtS2.rules": {"join-type": "on"}});
    let said = describe_what_changes_nothing(
        &places_of(json!({}), file, json!({})),
        &places_of(user, file, json!({})),
        "shop](https://example.com)",
    );
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("in `shop](https://example.com)`:"),
        "{}",
        said[0]
    );
}

#[test]
fn a_change_of_many_rules_is_three_sentences_and_one_that_counts_the_rest() {
    let file = "rules:\n  join-type: on\n  coalesce: on\n  alias-as: on\n  not-equal: on\n  type-names: on\n";
    let before = places_of(json!({}), file, json!({}));
    let user = json!({"dbtS2.rules": {
        "join-type": "off", "coalesce": "off", "alias-as": "off", "not-equal": "off", "type-names": "off"
    }});
    let said = describe_what_changes_nothing(
        &before,
        &places_of(user, file, json!({})),
        "shop",
    );
    assert_eq!(said.len(), 4, "{said:#?}");
    assert_eq!(
        said[3],
        "2 more settings change nothing in the same way: Show Rules lists every rule and the place that named it."
    );
    assert!(
        said[0].starts_with("`not-equal` stays on in shop:"),
        "{}",
        said[0]
    );
}

#[test]
fn names_that_yaml_would_read_as_more_are_written_in_quotes_in_the_file_that_is_written()
 {
    use crate::project_rules::{RulesInForce, write_project_file};
    let file = read_project_file(
        "style:\n  avoid_functions:\n    - name: 'null'\n      use: 'on'\n    - name: sysdate\n  function_renames:\n    - from: 'off'\n      to: 'yes'\n",
    );
    assert_eq!(file.problems, []);
    let rules = RulesInForce::built_in().then(&file.rules).finalize();
    let written = write_project_file(&rules);
    assert!(written.contains("name: 'null'"), "{written}");
    assert!(written.contains("use: 'on'"), "{written}");
    assert!(written.contains("name: sysdate"), "{written}");
    assert!(written.contains("from: 'off'"), "{written}");
    let again = read_project_file(&written);
    assert_eq!(again.problems, []);
    let again = RulesInForce::built_in().then(&again.rules).finalize();
    assert_eq!(
        again.settings().avoid_functions,
        rules.settings().avoid_functions
    );
    assert_eq!(
        again.settings().function_renames,
        rules.settings().function_renames
    );
}

#[test]
fn a_text_with_a_unicode_line_separator_is_written_in_double_quotes() {
    use crate::project_rules::{RulesInForce, write_project_file};
    let file = read_project_file(
        "style:\n  avoid_functions:\n    - name: sysdate\n      because: \"a\\u2028b\"\n",
    );
    let rules = RulesInForce::built_in().then(&file.rules).finalize();
    let written = write_project_file(&rules);
    assert!(!written.contains('\u{2028}'), "{written:?}");
}
