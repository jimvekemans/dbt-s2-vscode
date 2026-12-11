//! The texts of what is in force against `fixtures/edit/goldens/rules.md`, with the
//! places of shop.

use serde_json::{Map, Value as Json, json};

use super::rules_golden;
use crate::StyleRule;
use crate::project_rules::{
    PlaceKind, ProjectRule, RulesInForce, describe_rule_in_force,
    describe_rules_plainly, describe_show_rules, read_settings_json,
    read_settings_scope, write_project_file,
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
