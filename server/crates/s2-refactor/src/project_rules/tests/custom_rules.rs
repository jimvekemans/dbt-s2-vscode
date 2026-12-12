//! The rules a project defines: their states across places, the names that no rule has,
//! and what *Show Rules*, *Create dbt_s2.yml* and *Turn off* say of them.

use serde_json::json;

use super::house::{id, object, repository, style, write};
use crate::project_rules::{
    Place, PlaceKind, ProjectFileName, ProjectFileRead, ProjectRule, RuleState,
    RulesInForce, TurnOffRefusal, describe_custom_rule_in_force,
    describe_rules_plainly, describe_show_rules, plan_turn_off_custom,
    read_project_file_in, read_settings_scope, write_project_file,
};
use crate::style::{StyleSettings, read_project_file, read_project_file_named};
use crate::{StyleRule, UnionPreference};

const SHARED: &str = "\
style:
  function_renames:
    - from: substr
      to: substring
      arity: 3
  custom_rules:
    - id: prefer-safe-divide
      summary: use `safe_divide` instead of `nullif(..., 0)`
      match: \"$num / nullif($den, 0)\"
      replace: \"{{ safe_divide($num, $den) }}\"
      where:
        den: not_literal
";

const PROJECT_FILE: &str = "\
extends: [./shared.yml]
rules:
  prefer-safe-divide: off
style:
  custom_rules:
    - id: no-current-user
      match: \"current_user()\"
      because: models must not depend on the session user
";

#[test]
fn cross_layer_rules_override_toggles_custom_rule_defined_in_project_file_or_preset() {
    let (root, project) = repository("cross");
    write(&project, "shared.yml", SHARED);
    write(&project, "dbt_s2.yml", PROJECT_FILE);
    let read = read_project_file_in(&project);
    assert_eq!(read.file.problems, []);
    let base = RulesInForce::built_in().then(&read.file.rules);

    // Within the chain, the rules of the file and of what it extends are one list.
    let alone = base.clone().finalize();
    assert_eq!(alone.problems(), []);
    let ids: Vec<String> = alone
        .custom_rules()
        .iter()
        .map(|rule| rule.id().to_string())
        .collect();
    assert_eq!(
        ids,
        [
            "function-rename-substr-to-substring-3",
            "prefer-safe-divide",
            "no-current-user"
        ]
    );
    assert_eq!(
        alone.style_ref_state(&id("prefer-safe-divide").into()),
        RuleState::Off
    );

    // The workspace's settings switch a rule on by its id, without defining it again.
    let workspace = read_settings_scope(
        &object(json!({"dbtS2.rules": {
            "prefer-safe-divide": "fix",
            "function-rename-substr-to-substring-3": "off"
        }})),
        PlaceKind::WorkspaceSettings,
    );
    let layered = base.clone().then(&workspace).finalize();
    assert_eq!(layered.problems(), []);
    let state = layered.custom_state(&id("prefer-safe-divide"));
    assert_eq!(*state.value(), RuleState::Fix);
    assert_eq!(state.place(), Place::WorkspaceSettings);
    assert_eq!(
        state
            .overruled()
            .iter()
            .map(|said| said.value)
            .collect::<Vec<_>>(),
        [RuleState::Off],
        "the project file said off"
    );
    assert_eq!(
        layered.style_ref_state(&id("function-rename-substr-to-substring-3").into()),
        RuleState::Off
    );
    assert_eq!(
        layered.style_ref_state(&id("no-current-user").into()),
        RuleState::On
    );

    // A rule that only finds has no fix to make.
    let wants_a_fix = read_settings_scope(
        &object(json!({"dbtS2.rules": {"no-current-user": "fix"}})),
        PlaceKind::WorkspaceSettings,
    );
    let refused = base.clone().then(&wants_a_fix).finalize();
    assert_eq!(refused.problems().len(), 1, "{:?}", refused.problems());
    assert!(refused.problems()[0].message.contains("no `replace`"));

    // A list of rules in a more specific place replaces the list as a whole; the
    // toggle of a rule that is no longer there is a problem on the place that said it.
    let folder = read_settings_scope(
        &object(
            json!({"dbtS2.style.customRules": [{"id": "only-this", "match": "foo()"}]}),
        ),
        PlaceKind::FolderSettings,
    );
    let replaced = base.then(&workspace).then(&folder).finalize();
    let ids: Vec<String> = replaced
        .custom_rules()
        .iter()
        .map(|rule| rule.id().to_string())
        .collect();
    assert_eq!(ids, ["function-rename-substr-to-substring-3", "only-this"]);
    let problems: Vec<String> = replaced
        .problems()
        .iter()
        .map(|problem| problem.describe())
        .collect();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0]
            .starts_with("dbt_s2.yml, line 3: no rule is named `prefer-safe-divide`"),
        "the line of the project file that names it: {problems:?}"
    );
    assert!(
        problems[1].starts_with(
            "The workspace's settings: no rule is named `prefer-safe-divide`"
        ),
        "{problems:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn unknown_rule_id_not_matching_builtin_or_custom_reports_nearest_name() {
    let text = "\
style:
  custom_rules:
    - id: prefer-safe-divide
      match: \"$a / nullif($b, 0)\"
      replace: \"safe_divide($a, $b)\"
rules:
  prefer-safe-divid: on
  not-equel: off
  Not Valid: on
  prefer-safe-divide: off
";
    let file = read_project_file(text);
    let described: Vec<String> = file
        .problems
        .iter()
        .map(|problem| {
            let line = text[..problem.span.start].matches('\n').count() + 1;
            format!("{line}: {}", problem.message)
        })
        .collect();
    assert_eq!(
        described,
        [
            "7: no rule is named `prefer-safe-divid`. Did you mean `prefer-safe-divide`?",
            "8: no rule is named `not-equel`. Did you mean `not-equal`?",
            "9: no rule is named `Not Valid`. The rules are listed by dbt S2: Show Rules.",
        ]
    );
    assert_eq!(
        file.rules.custom_states.len(),
        1,
        "the rule that is there is named"
    );

    // A scope of the settings cannot see what the other places define: the name is
    // looked for once they are all read, and the problem stands on the scope.
    let workspace = read_settings_scope(
        &object(
            json!({"dbtS2.rules": {"prefer-safe-divid": "on", "not-equel": "off"}}),
        ),
        PlaceKind::WorkspaceSettings,
    );
    assert_eq!(workspace.problems, []);
    let in_force = RulesInForce::built_in()
        .then(&file.rules)
        .then(&workspace)
        .finalize();
    let problems: Vec<String> = in_force
        .problems()
        .iter()
        .map(|problem| problem.describe())
        .filter(|problem| problem.starts_with("The workspace"))
        .collect();
    assert_eq!(
        problems,
        [
            "The workspace's settings: no rule is named `not-equel`. Did you mean `not-equal`?",
            "The workspace's settings: no rule is named `prefer-safe-divid`. Did you mean `prefer-safe-divide`?",
        ]
    );
}

#[test]
fn show_rules_and_create_project_file_include_presets_expanded_options_and_custom_rules()
 {
    let (root, project) = repository("texts");
    write(&project, "shared.yml", SHARED);
    write(
        &project,
        "dbt_s2.yml",
        &format!(
            "extends: [dbt-labs, ./shared.yml]\n{}",
            PROJECT_FILE.replace("extends: [./shared.yml]\n", "")
        )
        .replace(
            "style:\n  custom_rules:",
            "style:\n  not_equal: \"<>\"\n  alias_as:\n    columns: explicit\n    tables: implicit\n  custom_rules:",
        ),
    );
    let read = read_project_file_in(&project);
    assert_eq!(read.file.problems, []);
    let in_force = RulesInForce::built_in().then(&read.file.rules).finalize();
    assert_eq!(in_force.problems(), []);

    let shown = describe_show_rules(&in_force, "shop");
    assert!(shown.contains("## Style packs"), "{shown}");
    assert!(
        shown.contains("| dbt-labs | the style guide of dbt Labs | dbt_s2.yml |"),
        "{shown}"
    );
    assert!(
        shown.contains(
            "| singlestore | the House style as SingleStore reads best | not extended |"
        ),
        "{shown}"
    );
    assert!(
        shown.contains("| `./shared.yml` | a file of this project | dbt_s2.yml |"),
        "{shown}"
    );
    assert!(
        shown.contains("| not_equal | `<>` | dbt_s2.yml, line"),
        "{shown}"
    );
    assert!(
        shown.contains("| alias_as | columns explicit, tables implicit |"),
        "{shown}"
    );
    assert!(shown.contains("| sql_case | keywords lower, functions lower, types lower | the dbt-labs preset |"), "{shown}");
    assert!(shown.contains("## Rules the project defines"), "{shown}");
    assert!(
        shown.contains("| prefer-safe-divide | off | dbt_s2.yml, line 3 |"),
        "{shown}"
    );
    assert!(
        shown.contains("| no-current-user | on | defined by the project |"),
        "{shown}"
    );
    assert!(
        shown.contains("| function-rename-substr-to-substring-3 | on |"),
        "{shown}"
    );
    assert!(
        !shown.contains("| order_direction |"),
        "a value no place names has no row"
    );

    let plain = describe_rules_plainly(
        &in_force,
        &["built in".to_string(), "dbt_s2.yml".to_string()],
    );
    assert!(plain.contains("Style packs\n"), "{plain}");
    assert!(plain.contains("Rules the project defines\n"), "{plain}");
    assert!(plain.contains("no-current-user"), "{plain}");

    let explained =
        describe_custom_rule_in_force(&in_force, &id("prefer-safe-divide"), "shop");
    assert!(
        explained.contains("`prefer-safe-divide` is off: dbt_s2.yml, line 3, names it"),
        "{explained}"
    );

    // The file Create writes says all of it, and reads back to the same rules.
    let written = write_project_file(&in_force);
    assert!(written.contains("not_equal: '<>'"), "{written}");
    assert!(
        written.contains("\n    - id: prefer-safe-divide\n      summary:"),
        "{written}"
    );
    assert!(written.contains("  custom_rules:  "), "{written}");
    assert!(
        written.contains("      match: '$num / nullif($den, 0)'"),
        "{written}"
    );
    assert!(written.contains("        den: not_literal"), "{written}");
    assert!(written.contains("  function_renames:"), "{written}");
    assert!(
        written.contains("(was set in the dbt-labs preset)"),
        "{written}"
    );
    assert!(
        written.contains("extends: [dbt-labs]"),
        "the pointer to the presets"
    );
    let again = read_project_file_named(ProjectFileName::DbtS2Yml, &written);
    assert_eq!(again.problems, [], "{written}");
    let after = RulesInForce::built_in().then(&again.rules).finalize();
    assert_eq!(after.settings(), in_force.settings());
    for rule in ProjectRule::all() {
        assert_eq!(
            after.state_of(rule),
            in_force.state_of(rule),
            "{}",
            rule.id()
        );
    }
    assert_eq!(
        after.style_ref_state(&id("prefer-safe-divide").into()),
        RuleState::Off
    );
    let defaults = StyleSettings::default();
    assert_ne!(after.settings().not_equal, defaults.not_equal);
    let _ = std::fs::remove_dir_all(root);
}

fn read_of(text: &str) -> (ProjectFileRead, RulesInForce) {
    let file = read_project_file_named(ProjectFileName::DbtS2Yml, text);
    let rules = RulesInForce::built_in().then(&file.rules).finalize();
    let read = ProjectFileRead {
        name: Some(ProjectFileName::DbtS2Yml),
        text: text.to_string(),
        file,
        not_read: Vec::new(),
    };
    (read, rules)
}

fn turn_off_custom(text: &str, rule: &str) -> Result<String, TurnOffRefusal> {
    let (read, rules) = read_of(text);
    let planned = plan_turn_off_custom(&read, &rules, &id(rule))?;
    assert!(!planned.creates_the_file);
    let span = planned.replaces;
    Ok(format!(
        "{}{}{}",
        &text[..span.start],
        planned.text,
        &text[span.end..]
    ))
}

#[test]
fn turn_off_writes_custom_rule_off_under_rules_in_project_file() {
    let rule = "no-current-user";
    let define = "style:\n  custom_rules:\n    - id: no-current-user\n      match: \"current_user()\"\n";

    // Without a file the edit is the file.
    let none = ProjectFileRead::default();
    let planned =
        plan_turn_off_custom(&none, &RulesInForce::built_in(), &id(rule)).unwrap();
    assert!(planned.creates_the_file);
    assert_eq!(
        planned.text,
        "# dbt S2: the checks and the house style of this project.\nrules:\n  no-current-user: off\n"
    );

    // A file with `rules:` gets one line, and every other line stays.
    let text = format!("rules:\n  join-type: on   # kept\n{define}");
    let edited = turn_off_custom(&text, rule).unwrap();
    assert_eq!(
        edited,
        format!("rules:\n  no-current-user: off\n  join-type: on   # kept\n{define}")
    );
    let (_, after) = read_of(&edited);
    assert_eq!(after.style_ref_state(&id(rule).into()), RuleState::Off);
    assert_eq!(after.problems(), []);

    // A file without `rules:` gets them at its end.
    let edited = turn_off_custom(define, rule).unwrap();
    assert_eq!(
        edited,
        format!("{define}\nrules:\n  no-current-user: off\n")
    );

    // A state that the file already names changes its word, and keeps its comment.
    let text = format!("rules:\n  no-current-user: on  # for now\n{define}");
    let edited = turn_off_custom(&text, rule).unwrap();
    assert_eq!(
        edited,
        format!("rules:\n  no-current-user: off  # for now\n{define}")
    );
    assert_eq!(
        read_of(&edited).1.style_ref_state(&id(rule).into()),
        RuleState::Off
    );

    // A `rules:` that is not one line per rule is left alone, and says why.
    let text = format!("rules: {{join-type: on}}\n{define}");
    assert!(matches!(
        turn_off_custom(&text, rule),
        Err(TurnOffRefusal::RulesNotInBlockStyle { .. })
    ));
}

#[test]
fn a_rename_shorthand_is_listed_under_a_readable_id_and_turns_off_like_any_rule() {
    let text = "style:\n  function_renames:\n    - from: substr\n      to: substring\n  type_renames:\n    - from: int4\n      to: int\n";
    let (read, rules) = read_of(text);
    assert_eq!(rules.problems(), []);
    let ids: Vec<&str> = rules
        .custom_rules()
        .iter()
        .map(|rule| rule.id().as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "function-rename-substr-to-substring",
            "type-rename-int4-to-int",
            "type-rename-int4-to-int-operator"
        ]
    );
    // Both lists of rules name each of them, and what they do.
    let shown = describe_show_rules(&rules, "shop");
    let plain = describe_rules_plainly(&rules, &["built in".to_string()]);
    for wanted in ids {
        assert!(shown.contains(&format!("| {wanted} |")), "{shown}");
        assert!(plain.contains(wanted), "{plain}");
    }
    assert!(
        shown.contains("call 'substring' instead of 'substr'"),
        "{shown}"
    );
    // Turning one off is one line under `rules:`, which the reader takes.
    let id = id("function-rename-substr-to-substring");
    let planned = plan_turn_off_custom(&read, &rules, &id).unwrap();
    let span = planned.replaces;
    let edited = format!(
        "{}{}{}",
        &text[..span.start],
        planned.text,
        &text[span.end..]
    );
    assert!(
        edited.ends_with("\nrules:\n  function-rename-substr-to-substring: off\n"),
        "{edited}"
    );
    let (_, after) = read_of(&edited);
    assert_eq!(after.problems(), []);
    assert_eq!(after.style_ref_state(&id.into()), RuleState::Off);
}

#[test]
fn fix_is_taken_for_is_null_operator_and_for_union_distinct_once_a_union_is_chosen() {
    let text = "rules:\n  is-null-operator: fix\n  union-distinct: fix\n";
    let file = read_project_file(text);
    assert_eq!(file.problems, [], "a fix to decide is accepted on its line");
    let lone = RulesInForce::built_in().then(&file.rules).finalize();
    assert_eq!(lone.style_state(StyleRule::IsNullOperator), RuleState::Fix);
    let problems: Vec<String> = lone
        .problems()
        .iter()
        .map(|problem| problem.describe())
        .collect();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with(
            "dbt_s2.yml, line 3: `union-distinct: fix` needs `style.union_distinct`"
        ),
        "{problems:?}"
    );
    // The choice may be made by a more specific place than the one that says `fix`.
    let workspace = read_settings_scope(
        &object(json!({"dbtS2.style.unionDistinct": "all"})),
        PlaceKind::WorkspaceSettings,
    );
    let chosen = RulesInForce::built_in()
        .then(&file.rules)
        .then(&workspace)
        .finalize();
    assert_eq!(chosen.problems(), []);
    assert_eq!(chosen.settings().union_distinct, Some(UnionPreference::All));
}

#[test]
fn a_case_for_keywords_turns_keyword_case_on_unless_a_rule_says_otherwise() {
    let file = read_project_file("style:\n  sql_case:\n    keywords: upper\n");
    let on = RulesInForce::built_in().then(&file.rules).finalize();
    assert_eq!(on.style_state(StyleRule::KeywordCase), RuleState::On);
    assert_eq!(
        on.rule(style(StyleRule::KeywordCase)).place(),
        Place::ProjectFile {
            file: ProjectFileName::DbtS2Yml,
            line: 2
        }
    );
    let said = read_project_file(
        "rules:\n  keyword-case: off\nstyle:\n  sql_case:\n    keywords: upper\n",
    );
    let off = RulesInForce::built_in().then(&said.rules).finalize();
    assert_eq!(off.style_state(StyleRule::KeywordCase), RuleState::Off);
    let follow = read_project_file("style:\n  sql_case:\n    functions: lower\n");
    let unchanged = RulesInForce::built_in().then(&follow.rules).finalize();
    assert_eq!(
        unchanged.style_state(StyleRule::KeywordCase),
        RuleState::Off
    );
}

#[test]
fn a_project_that_defines_more_than_256_rules_keeps_the_first_256_and_says_so() {
    let (_root, project) = repository("too_many_rules");
    let mut text = String::from("style:\n  function_renames:\n");
    for number in 0..100 {
        text.push_str(&format!("    - from: old{number}\n      to: new{number}\n"));
    }
    text.push_str("  type_renames:\n");
    for number in 0..20 {
        text.push_str(&format!("    - from: t{number}\n      to: u{number}\n"));
    }
    text.push_str("  custom_rules:\n");
    for number in 0..150 {
        text.push_str(&format!(
            "    - id: rule-{number}\n      match: \"f{number}($x)\"\n      replace: \"g{number}($x)\"\n"
        ));
    }
    write(&project, "dbt_s2.yml", &text);
    let read = read_project_file_in(&project);
    assert_eq!(read.file.problems, []);
    let in_force = RulesInForce::built_in().then(&read.file.rules).finalize();
    // 100 renames of functions, 40 rules for the 20 of types, 150 rules: 290 in all.
    assert_eq!(in_force.custom_rules().len(), 256);
    let problems = in_force.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0]
            .message
            .contains("more than 256 rules (the shorthands"),
        "{problems:?}"
    );
    assert!(problems[0].message.contains("the last 34 are not read"));
    // The first ones stay: the rules the project wrote last are the ones left out.
    assert!(in_force.custom_rule(&id("rule-115")).is_some());
    assert!(in_force.custom_rule(&id("rule-116")).is_none());
}
