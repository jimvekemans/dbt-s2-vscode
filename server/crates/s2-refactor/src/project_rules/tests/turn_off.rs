//! *Turn off <rule> for this project* writes one line, or changes one word, and keeps
//! the rest of the file.

use crate::StyleRule;
use crate::project_rules::{
    ProjectFileName, ProjectFileRead, ProjectRule, RuleState, RulesInForce,
    TurnOffRefusal, plan_turn_off,
};
use crate::style::read_project_file_named;

fn join_type() -> ProjectRule {
    ProjectRule::Style(StyleRule::JoinType)
}

fn read(text: &str) -> (ProjectFileRead, RulesInForce) {
    let file = read_project_file_named(ProjectFileName::DbtS2Yml, text);
    let rules = RulesInForce::built_in().then(&file.rules);
    let read = ProjectFileRead {
        name: Some(ProjectFileName::DbtS2Yml),
        text: text.to_string(),
        file,
        not_read: Vec::new(),
    };
    (read, rules)
}

/// The file after the edit, and the edit.
fn turn_off(text: &str, rule: ProjectRule) -> Result<String, TurnOffRefusal> {
    let (read, rules) = read(text);
    let planned = plan_turn_off(&read, &rules, rule)?;
    assert!(!planned.creates_the_file);
    let span = planned.replaces;
    Ok(format!(
        "{}{}{}",
        &text[..span.start],
        planned.text,
        &text[span.end..]
    ))
}

/// What `text` makes of `rule`, when it is read again.
fn state_in(text: &str, rule: ProjectRule) -> RuleState {
    let file = read_project_file_named(ProjectFileName::DbtS2Yml, text);
    assert_eq!(file.problems, [], "{text}");
    RulesInForce::built_in().then(&file.rules).state_of(rule)
}

#[test]
fn without_a_file_the_edit_is_the_file() {
    let read = ProjectFileRead::default();
    let planned = plan_turn_off(&read, &RulesInForce::built_in(), join_type()).unwrap();
    assert!(planned.creates_the_file);
    assert_eq!(planned.file, ProjectFileName::DbtS2Yml);
    assert_eq!(
        planned.text,
        "# dbt S2: the checks and the house style of this project.\nrules:\n  join-type: off\n"
    );
    assert_eq!(state_in(&planned.text, join_type()), RuleState::Off);
}

#[test]
fn a_file_without_rules_gets_them_at_its_end_and_keeps_every_line() {
    let before = "style:\n  final_cte: last\n";
    let after = turn_off(before, join_type()).unwrap();
    assert_eq!(after, format!("{before}\nrules:\n  join-type: off\n"));
    assert_eq!(state_in(&after, join_type()), RuleState::Off);
    let no_final_break = turn_off("style:\n  final_cte: last", join_type()).unwrap();
    assert_eq!(
        no_final_break,
        "style:\n  final_cte: last\n\nrules:\n  join-type: off\n"
    );
    assert_eq!(
        turn_off("", join_type()).unwrap(),
        "rules:\n  join-type: off\n"
    );
}

#[test]
fn a_rule_under_rules_gets_one_line_in_the_indent_of_the_others() {
    let before = "# mine\nrules:   # the team's\n    coalesce: off\n    alias-as: on\nstyle:\n  final_cte: x\n";
    let after = turn_off(before, join_type()).unwrap();
    assert_eq!(
        after,
        "# mine\nrules:   # the team's\n    join-type: off\n    coalesce: off\n    alias-as: on\nstyle:\n  final_cte: x\n"
    );
    assert_eq!(state_in(&after, join_type()), RuleState::Off);
    assert_eq!(
        after.lines().count(),
        before.lines().count() + 1,
        "one line more, none changed"
    );
    // `rules:` last in a file that does not end in a line break.
    assert_eq!(
        turn_off("rules:", join_type()).unwrap(),
        "rules:\n  join-type: off\n"
    );
}

#[test]
fn a_rule_the_file_names_changes_its_word_and_keeps_its_comment() {
    let before = "rules:\n  join-type: on     # we like it\n  coalesce: off\n";
    let after = turn_off(before, join_type()).unwrap();
    assert_eq!(
        after,
        "rules:\n  join-type: off     # we like it\n  coalesce: off\n"
    );
    for (written, expected) in [
        ("rules:\n  join-type: true\n", "rules:\n  join-type: off\n"),
        (
            "rules:\n  Join-Type: \"on\"\n",
            "rules:\n  Join-Type: off\n",
        ),
        (
            "rules:\n  join-type:    on\n",
            "rules:\n  join-type:    off\n",
        ),
        ("rules:\n  join-type: off\n", "rules:\n  join-type: off\n"),
    ] {
        assert_eq!(
            turn_off(written, join_type()).unwrap(),
            expected,
            "{written}"
        );
    }
    let length_bytes = ProjectRule::Style(StyleRule::LengthBytes);
    assert_eq!(
        turn_off("rules:\n  length-bytes: fix\n", length_bytes).unwrap(),
        "rules:\n  length-bytes: off\n"
    );
}

#[test]
fn a_file_that_dbt_s2_cannot_edit_in_one_line_is_left_alone_and_says_why() {
    for before in [
        "rules: {coalesce: off}\n",
        "rules: []\n",
        "\"rules\":\n  coalesce: off\n",
    ] {
        let refused = turn_off(before, join_type()).unwrap_err();
        assert!(
            refused.to_string().contains("write `join-type: off` there"),
            "{before}: {refused}"
        );
    }
    let refused = turn_off("rules:\n  join-type: {x: 1}\n", join_type()).unwrap_err();
    assert!(
        refused.to_string().contains("change its state there"),
        "{refused}"
    );
}

fn coalesce() -> ProjectRule {
    ProjectRule::Style(StyleRule::Coalesce)
}

#[test]
fn a_style_key_that_is_named_like_a_rule_is_not_the_line_of_the_rule() {
    // `coalesce` is a rule and a value of `style:`: the value is not the state.
    let text = "style:\n  coalesce: ifnull\n";
    let edited = turn_off(text, coalesce()).unwrap();
    assert_eq!(
        edited,
        "style:\n  coalesce: ifnull\n\nrules:\n  coalesce: off\n"
    );
    assert_eq!(state_in(&edited, coalesce()), RuleState::Off);

    // With a `rules:` of its own, the line goes under it and the value stays.
    let text = "style:\n  coalesce: ifnull\nrules:\n  join-type: on\n";
    let edited = turn_off(text, coalesce()).unwrap();
    assert_eq!(
        edited,
        "style:\n  coalesce: ifnull\nrules:\n  coalesce: off\n  join-type: on\n"
    );
    assert_eq!(state_in(&edited, coalesce()), RuleState::Off);

    // A key of `rules:` that the reader could not read is still found under it, and a
    // `rules:` that ends before the key does not hold it.
    let text = "rules:\n  join-type: on\nstyle:\n  coalesce: ifnull\n";
    let edited = turn_off(text, coalesce()).unwrap();
    assert!(edited.contains("coalesce: ifnull"), "{edited}");
    assert!(edited.contains("  coalesce: off\n"), "{edited}");
}

#[test]
fn a_file_with_a_byte_order_mark_and_windows_line_ends_gets_its_line_in_its_own_way() {
    let text = "\u{feff}rules:\r\n  join-type: on\r\n";
    let edited = turn_off(text, coalesce()).unwrap();
    assert_eq!(
        edited, "\u{feff}rules:\r\n  coalesce: off\r\n  join-type: on\r\n",
        "one `rules:` only, and the file's own line ends"
    );
    assert_eq!(state_in(&edited, coalesce()), RuleState::Off);
    let text = "\u{feff}style:\r\n  final_cte: f\r\n";
    let edited = turn_off(text, coalesce()).unwrap();
    assert_eq!(
        edited,
        "\u{feff}style:\r\n  final_cte: f\r\n\r\nrules:\r\n  coalesce: off\r\n"
    );
}
