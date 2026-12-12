//! VS Code's settings as places: each scope, the deprecated list, the checks, and
//! `.vscode/settings.json` for the command line.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};

use crate::StyleRule;
use crate::project_rules::{
    Place, PlaceKind, ProjectRule, RuleState, RulesInForce, SettingsFileError,
    find_settings_json, read_settings_json, read_settings_scope,
};
use crate::style::read_project_file;
use crate::tests::vault::fixtures;

fn scope(value: Json) -> Map<String, Json> {
    match value {
        Json::Object(map) => map,
        _ => panic!("a scope is an object"),
    }
}

fn style(rule: StyleRule) -> ProjectRule {
    ProjectRule::Style(rule)
}

#[test]
fn each_scope_is_a_place_of_its_own() {
    let user = scope(json!({"dbtS2.rules": {"join-type": "off", "coalesce": "off"}}));
    let workspace = scope(json!({"dbtS2.rules": {"join-type": "on"}}));
    let folder = scope(json!({"dbtS2.rules": {"coalesce": "on"}}));
    let in_force = RulesInForce::built_in()
        .then(&read_settings_scope(&user, PlaceKind::UserSettings))
        .then(&read_project_file("").rules)
        .then(&read_settings_scope(
            &workspace,
            PlaceKind::WorkspaceSettings,
        ))
        .then(&read_settings_scope(&folder, PlaceKind::FolderSettings));
    let join_type = in_force.rule(style(StyleRule::JoinType));
    assert_eq!(
        (*join_type.value(), join_type.place()),
        (RuleState::On, Place::WorkspaceSettings)
    );
    assert_eq!(join_type.overruled()[0].place, Place::UserSettings);
    let coalesce = in_force.rule(style(StyleRule::Coalesce));
    assert_eq!(
        (*coalesce.value(), coalesce.place()),
        (RuleState::On, Place::FolderSettings)
    );
}

#[test]
fn disabled_rules_still_turn_rules_off_at_their_scope() {
    let user =
        scope(json!({"dbtS2.lint.disabledRules": ["chunk-join", "union-distinct"]}));
    let workspace = scope(json!({
        "dbtS2.lint.disabledRules": ["shard-key", "coalesce"],
        "dbtS2.rules": {"coalesce": "on"}
    }));
    let user_place = read_settings_scope(&user, PlaceKind::UserSettings);
    let workspace_place = read_settings_scope(&workspace, PlaceKind::WorkspaceSettings);
    let in_force = RulesInForce::built_in()
        .then(&user_place)
        .then(&workspace_place);
    let off = |rule: ProjectRule| in_force.state_of(rule) == RuleState::Off;
    assert!(off(ProjectRule::Check(s2_lint::Rule::ChunkJoin)));
    assert!(off(style(StyleRule::UnionDistinct)));
    assert!(off(ProjectRule::Check(s2_lint::Rule::ShardKey)));
    assert!(
        !off(style(StyleRule::Coalesce)),
        "dbtS2.rules of the same scope names it"
    );
    assert_eq!(
        in_force
            .rule(ProjectRule::Check(s2_lint::Rule::ShardKey))
            .place(),
        Place::WorkspaceSettings
    );
    assert_eq!(
        in_force.checks_off(),
        [s2_lint::Rule::ChunkJoin, s2_lint::Rule::ShardKey].into()
    );
    let unknown = scope(json!({"dbtS2.lint.disabledRules": ["no-such-rule"]}));
    // A name that is written like a rule of the project is looked for in every place:
    // the problem is found once all of them are read.
    let in_force = RulesInForce::built_in()
        .then(&read_settings_scope(&unknown, PlaceKind::UserSettings))
        .finalize();
    let problems: Vec<String> = in_force
        .problems()
        .iter()
        .map(|problem| problem.describe())
        .collect();
    assert_eq!(
        problems,
        [
            "Your user settings: no rule is named `no-such-rule`. The rules are listed by dbt S2: Show Rules."
        ]
    );
}

#[test]
fn a_value_from_the_settings_is_checked_like_the_same_value_from_the_file() {
    let file = read_project_file(
        "rules:\n  select-star: fix\n  alias-ass: off\nstyle:\n  final_cte: 5\n  imports:\n    style: view\n  avoid_functions:\n    - use: to_date\n",
    );
    let settings = scope(json!({
        "dbtS2.rules": {"select-star": "fix", "alias-ass": "off"},
        "dbtS2.style.finalCte": 5,
        "dbtS2.style.imports": {"style": "view"},
        "dbtS2.style.avoidFunctions": [{"use": "to_date"}]
    }));
    let place = read_settings_scope(&settings, PlaceKind::WorkspaceSettings);
    let from_file: Vec<String> = file
        .problems
        .iter()
        .map(|problem| problem.message.clone())
        .collect();
    assert_eq!(
        from_file,
        [
            "`select-star` has no fix to decide: write `on` or `off`.",
            "no rule is named `alias-ass`. Did you mean `alias-as`?",
            "`style.final_cte` must be a name of letters, digits and `_`; here it is a number.",
            "`style.imports.style` must be `cte` or `macro`; here it is `view`.",
            "An `avoid_functions` entry needs a `name`.",
        ]
    );
    let in_force = RulesInForce::built_in().then(&place).finalize();
    let mut from_settings: Vec<String> = in_force
        .problems()
        .iter()
        .map(|problem| problem.describe())
        .collect();
    from_settings.sort();
    let mut expected = vec![
        "The workspace's settings: `select-star` has no fix to decide: write `on` or `off`.",
        "The workspace's settings: no rule is named `alias-ass`. Did you mean `alias-as`?",
        "The workspace's settings: `dbtS2.style.finalCte` must be a name of letters, digits and `_`; here it is a number.",
        "The workspace's settings: `dbtS2.style.imports.style` must be `cte` or `macro`; here it is `view`.",
        "The workspace's settings: An entry of `dbtS2.style.avoidFunctions` needs a `name`.",
    ];
    expected.sort();
    assert_eq!(from_settings, expected);
    assert!(place.states.is_empty());
    assert!(place.final_cte.is_none());
    assert_eq!(
        place.imports.as_ref().map(|said| said.place),
        Some(Place::WorkspaceSettings),
        "what could be read of the imports is named, as in the file"
    );
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "s2-refactor-settings-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn settings_json_with_comments_and_trailing_commas_is_read() {
    let dir = scratch("comments");
    let file = dir.join("settings.json");
    let shop = fixtures().join("edit/rules/shop_workspace_settings.json");
    std::fs::copy(&shop, &file).unwrap();
    let read = read_settings_json(&file).expect("read");
    assert_eq!(
        read.get("dbtS2.rules"),
        Some(&json!({"alias-as": "off", "select-star": "fix"}))
    );
    write(
        &file,
        "{\n  \"dbtS2.style.finalCte\": \"a//b /* c */\", // the name\n}\n",
    );
    let read = read_settings_json(&file).expect("read");
    assert_eq!(
        read.get("dbtS2.style.finalCte"),
        Some(&json!("a//b /* c */"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_the_six_settings_are_taken_from_settings_json() {
    let dir = scratch("six");
    let file = dir.join("settings.json");
    std::fs::copy(
        fixtures().join("edit/rules/shop_workspace_settings.json"),
        &file,
    )
    .unwrap();
    let read = read_settings_json(&file).expect("read");
    let names: Vec<&str> = read.keys().map(String::as_str).collect();
    assert_eq!(names, ["dbtS2.rules"]);
    write(
        &file,
        r#"{
          "dbtS2.rules": {}, "dbtS2.style.finalCte": "f", "dbtS2.style.imports": {},
          "dbtS2.style.removeCommentsStartingWith": [], "dbtS2.style.avoidFunctions": [],
          "dbtS2.lint.disabledRules": [], "dbtS2.server.path": "/tmp/x",
          "dbtS2.profilesDir": "/elsewhere", "dbtS2.env": {"A": "b"}, "dbtS2.target": "prod"
        }"#,
    );
    let read = read_settings_json(&file).expect("read");
    let mut names: Vec<&str> = read.keys().map(String::as_str).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "dbtS2.lint.disabledRules",
            "dbtS2.rules",
            "dbtS2.style.avoidFunctions",
            "dbtS2.style.finalCte",
            "dbtS2.style.imports",
            "dbtS2.style.removeCommentsStartingWith",
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_json_is_found_in_the_project_or_above_it_up_to_the_repository() {
    let root = scratch("found");
    let repository = root.join("repository");
    let project = repository.join("projects/shop");
    std::fs::create_dir_all(repository.join(".git")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let canonical = |path: PathBuf| path.canonicalize().unwrap();
    assert_eq!(find_settings_json(&project), None);

    let above_the_repository = root.join(".vscode/settings.json");
    write(&above_the_repository, "{}");
    assert_eq!(
        find_settings_json(&project),
        None,
        "not above the repository"
    );

    let at_the_repository = repository.join(".vscode/settings.json");
    write(&at_the_repository, "{}");
    assert_eq!(
        find_settings_json(&project).map(canonical),
        Some(canonical(at_the_repository.clone()))
    );
    let between = repository.join("projects/.vscode/settings.json");
    write(&between, "{}");
    assert_eq!(
        find_settings_json(&project).map(canonical),
        Some(canonical(between))
    );
    let own = project.join(".vscode/settings.json");
    write(&own, "{}");
    assert_eq!(
        find_settings_json(&project).map(canonical),
        Some(canonical(own))
    );

    let loose = root.join("loose/shop");
    std::fs::create_dir_all(&loose).unwrap();
    assert_eq!(
        find_settings_json(&loose),
        None,
        "without a repository, only the project's own"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_settings_file_that_is_not_json_says_its_line() {
    let dir = scratch("broken");
    let file = dir.join("settings.json");
    write(
        &file,
        "{\n  // fine\n  \"dbtS2.rules\": {\n    \"join-type\" \"off\"\n  }\n}\n",
    );
    let Err(SettingsFileError::NotJson { line, reason, .. }) =
        read_settings_json(&file)
    else {
        panic!("not JSON");
    };
    assert_eq!(line, 4);
    assert_eq!(reason, "expected `:`");
    let missing = read_settings_json(&dir.join("none.json"));
    assert!(matches!(missing, Err(SettingsFileError::Unreadable { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_json_that_begins_with_a_byte_order_mark_is_read() {
    let dir = scratch("bom");
    let file = dir.join("settings.json");
    write(&file, "\u{feff}{\"dbtS2.style.finalCte\": \"last\"}\n");
    let read = read_settings_json(&file).expect("read");
    assert_eq!(read.get("dbtS2.style.finalCte"), Some(&json!("last")));
    let _ = std::fs::remove_dir_all(&dir);
}
