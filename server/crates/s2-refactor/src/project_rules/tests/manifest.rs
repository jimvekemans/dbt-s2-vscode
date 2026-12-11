//! The extension's `package.json` and the server's rules say the same.

use std::path::PathBuf;

use serde_json::Value as Json;

use crate::project_rules::{ProjectRule, rule_setting_names};
use crate::tests::vault::fixtures;

fn extension() -> PathBuf {
    fixtures().join("../../extension")
}

fn manifest() -> Json {
    let text = std::fs::read_to_string(extension().join("package.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn every_rule_is_a_property_of_the_rules_setting() {
    let manifest = manifest();
    let settings = &manifest["contributes"]["configuration"]["properties"];
    // The order of the keys is the extension's test: serde_json sorts them.
    let mut listed: Vec<&str> = settings["dbtS2.rules"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let ids = ProjectRule::ids();
    let mut expected: Vec<&str> = ids.iter().map(String::as_str).collect();
    listed.sort_unstable();
    expected.sort_unstable();
    assert_eq!(listed, expected);
    for rule in ProjectRule::all() {
        let property = &settings["dbtS2.rules"]["properties"][rule.id()];
        assert_eq!(
            property["markdownDescription"],
            rule.summary(),
            "{}",
            rule.id()
        );
        let states = match rule.has_a_fix_to_decide() {
            true => serde_json::json!(["on", "off", "fix"]),
            false => serde_json::json!(["on", "off"]),
        };
        assert_eq!(property["enum"], states, "the states of {}", rule.id());
    }
    let mut deprecated: Vec<&str> =
        settings["dbtS2.lint.disabledRules"]["items"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| rule.as_str().unwrap())
            .collect();
    deprecated.sort_unstable();
    let mut all = ids.iter().map(String::as_str).collect::<Vec<_>>();
    all.sort_unstable();
    assert_eq!(deprecated, all, "the deprecated list names the same rules");
}

#[test]
fn the_six_settings_of_the_server_are_the_settings_the_extension_sends() {
    let manifest = manifest();
    let properties = manifest["contributes"]["configuration"]["properties"]
        .as_object()
        .unwrap();
    let text = std::fs::read_to_string(extension().join("src/rulesText.ts")).unwrap();
    let list = text
        .split("export const RULE_SETTINGS = [")
        .nth(1)
        .and_then(|rest| rest.split("] as const").next())
        .expect("rulesText.ts lists RULE_SETTINGS");
    let sent: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
    let known: Vec<&str> = rule_setting_names().collect();
    assert_eq!(sent, known);
    for name in known {
        assert!(
            properties.contains_key(name),
            "{name} is a setting of the extension"
        );
    }
}
