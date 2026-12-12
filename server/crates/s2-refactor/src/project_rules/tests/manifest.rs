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

fn schema() -> Json {
    let text = std::fs::read_to_string(extension().join("schemas/dbt_s2.schema.json"))
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn manifest_and_schema_stay_in_sync_with_all_rules_and_settings() {
    use crate::project_rules::ValueName;

    let manifest = manifest();
    let settings = &manifest["contributes"]["configuration"]["properties"];
    let schema = schema();

    // Every rule: the same ids and the same states in the settings and in the schema; a
    // rule that has a fix to decide lists `fix` in both.
    let schema_rules = &schema["properties"]["rules"]["properties"];
    let mut in_schema: Vec<&str> = schema_rules
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let ids = ProjectRule::ids();
    let mut expected: Vec<&str> = ids.iter().map(String::as_str).collect();
    in_schema.sort_unstable();
    expected.sort_unstable();
    assert_eq!(in_schema, expected, "the rules of the schema");
    for rule in ProjectRule::all() {
        let from_schema = schema_rules[rule.id()]["oneOf"][0]["enum"]
            .as_array()
            .unwrap();
        let has_fix = from_schema.iter().any(|state| state == "fix");
        assert_eq!(
            has_fix,
            rule.has_a_fix_to_decide(),
            "fix for {} in the schema",
            rule.id()
        );
        let from_settings = settings["dbtS2.rules"]["properties"][rule.id()]["enum"]
            .as_array()
            .unwrap();
        assert_eq!(
            from_settings.iter().any(|state| state == "fix"),
            has_fix,
            "{}",
            rule.id()
        );
    }

    // A rule that the project defines is named by a pattern, in both.
    for (name, rules) in [
        ("settings", &settings["dbtS2.rules"]),
        ("schema", &schema["properties"]["rules"]),
    ] {
        let patterns = rules["patternProperties"].as_object().unwrap();
        assert_eq!(patterns.len(), 1, "{name}");
        let pattern = patterns.keys().next().unwrap();
        assert_eq!(pattern, "^[a-z]([a-z0-9]|-[a-z0-9])*$", "{name}");
        assert_eq!(rules["additionalProperties"], false, "{name}");
    }

    // Every value: a setting `dbtS2.style.<camelCase>` and a key under `style:`, and
    // `extends` in both places.
    let schema_style = schema["properties"]["style"]["properties"]
        .as_object()
        .unwrap();
    let mut keys: Vec<&str> = schema_style.keys().map(String::as_str).collect();
    let mut expected: Vec<&str> = ValueName::STYLE_KEYS.to_vec();
    keys.sort_unstable();
    expected.sort_unstable();
    assert_eq!(keys, expected, "the keys under `style` in the schema");
    for name in ValueName::ALL {
        assert!(
            settings[name.setting()].is_object(),
            "{} is a setting",
            name.setting()
        );
        assert_eq!(
            settings[name.setting()]["scope"],
            "resource",
            "{}",
            name.setting()
        );
        assert!(
            settings[name.setting()].get("default").is_none(),
            "{} names nothing unless a person wrote it",
            name.setting()
        );
        if name != ValueName::Extends {
            assert!(
                schema_style.contains_key(name.id()),
                "{} is a key of `style`",
                name.id()
            );
        }
    }
    assert_eq!(schema["properties"]["extends"]["type"], "array");
    // Each setting is the camelCase of its key.
    for name in ValueName::ALL {
        let camel: String = name
            .id()
            .split('_')
            .enumerate()
            .map(|(at, word)| match at {
                0 => word.to_string(),
                _ => word[..1].to_uppercase() + &word[1..],
            })
            .collect();
        assert_eq!(name.setting(), format!("dbtS2.style.{camel}"));
    }
    // The values with words list the words the reader takes.
    let words = |value: &Json| -> Vec<String> {
        value["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|word| word.as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(words(&settings["dbtS2.style.notEqual"]), ["!=", "<>"]);
    assert_eq!(words(&schema_style["not_equal"]), ["!=", "<>"]);
    assert_eq!(
        words(&settings["dbtS2.style.coalesce"]),
        ["coalesce", "ifnull", "nvl"]
    );
    assert_eq!(
        words(&settings["dbtS2.style.imports"]["properties"]["order"]),
        ["first_use", "alphabetical", "sources_first"]
    );
    assert_eq!(
        schema_style["custom_rules"]["items"]["required"],
        serde_json::json!(["id", "match"])
    );
}
