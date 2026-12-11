//! Files and settings with mistakes give problems with a line, never a panic and never a
//! long wait; texts of the project are shown as plain text.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use s2_sql::SqlText;
use serde_json::{Map, Value as Json, json};

use crate::project_rules::{
    PlaceKind, ProjectFileRead, RulesInForce, describe_rule_in_force,
    describe_rules_plainly, describe_show_rules, read_project_file_in,
    read_settings_scope, write_project_file,
};
use crate::style::{MAX_FILE_BYTES, read_project_file};
use crate::{ProjectRule, StyleRule};

/// Slow enough to be a hang, quick enough that a loaded machine does not trip it.
const AT_ONCE: Duration = Duration::from_secs(5);

/// A text of about `bytes`, made of `line` over and over under `head`.
fn of_size(head: &str, line: &str, bytes: usize) -> String {
    let mut text = String::from(head);
    while text.len() < bytes {
        text.push_str(line);
    }
    text
}

fn read_in(name: &str, text: &str) -> (ProjectFileRead, PathBuf) {
    let dir = std::env::temp_dir()
        .join(format!("dbt-s2-robust-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("dbt_s2.yml"), text).unwrap();
    (read_project_file_in(&dir), dir)
}

#[test]
fn a_file_that_is_not_what_it_should_be_gives_problems_on_their_lines_and_no_panic() {
    let cases: [(&str, &str); 17] = [
        ("- a\n- b\n", "must be a mapping"),
        ("rules: [a, b]\n", "`rules` must be a mapping"),
        ("rules:\n  - join-type\n", "`rules` must be a mapping"),
        ("rules: 5\n", "`rules` must be a mapping"),
        (
            "rules:\n  nothing-like-it: on\n",
            "no rule is named `nothing-like-it`",
        ),
        (
            "rules:\n  join-type: maybe\n",
            "must be `on`, `off` or `fix`",
        ),
        ("rules:\n  join-type:\n", "must be `on`, `off` or `fix`"),
        ("rules:\n  select-star: fix\n", "has no fix to decide"),
        (
            "rules:\n  join-type: on\n  join-type: off\n",
            "named a second time",
        ),
        ("rules:\n  ? [a]\n  : on\n", "must be a text"),
        ("style: 3\n", "must be a mapping"),
        ("style:\n  imports:\n    style: macro\n", "names no macro"),
        ("rules:\n\tjoin-type: off\n", "is not YAML"),
        ("\u{0}\u{0}\u{0}", "is not YAML"),
        ("a: &x [*x]\n", "is not YAML"),
        (
            "rules: {join-type: [off]}\n",
            "must be `on`, `off` or `fix`",
        ),
        ("rules:\n  \u{202e}join-type: off\n", "no rule is named"),
    ];
    for (text, wanted) in cases {
        let file = read_project_file(text);
        let said: Vec<&str> =
            file.problems.iter().map(|p| p.message.as_str()).collect();
        assert!(
            said.iter().any(|message| message.contains(wanted)),
            "{text:?} should say {wanted:?}, says {said:?}"
        );
        let lines = SqlText::new(text);
        for problem in &file.problems {
            assert!(
                problem.span.end <= text.len(),
                "{text:?}: a place inside the text"
            );
            assert!(text.is_char_boundary(problem.span.start), "{text:?}");
            assert!(text.is_char_boundary(problem.span.end), "{text:?}");
            assert!(lines.line_column(problem.span.start).line >= 1);
        }
        let rules = RulesInForce::built_in().then(&file.rules);
        let _ = describe_show_rules(&rules, "shop");
        let _ = describe_rules_plainly(&rules, &["built in".to_string()]);
        let _ = write_project_file(&rules);
    }
    for empty in [
        "",
        "\n\n",
        "# only a comment\n",
        "\u{feff}",
        "rules:\nstyle:\n",
    ] {
        assert_eq!(read_project_file(empty).problems, [], "{empty:?}");
    }
}

#[test]
fn a_file_of_one_megabyte_is_not_read_and_says_so() {
    let text = of_size("rules:\n", "  join-type: off\n", 1_000_000);
    let started = Instant::now();
    let file = read_project_file(&text);
    assert!(started.elapsed() < AT_ONCE);
    assert_eq!(file.problems.len(), 1);
    assert_eq!(
        file.problems[0].message,
        "dbt_s2.yml is 977 KB; dbt S2 reads a project file of up to 256 KB, so none of it applies."
    );
    assert_eq!(file.problems[0].span.start, 0);
    assert!(file.rules.states.is_empty(), "none of it applies");

    // From the disk the text is not even read.
    let (read, _) = read_in("one-megabyte", &text);
    assert_eq!(read.text, "");
    assert_eq!(read.file.problems.len(), 1);
    assert!(read.file.problems[0].message.contains("977 KB"));
    assert_eq!(MAX_FILE_BYTES, 256 * 1024);
}

#[test]
fn a_file_of_the_largest_size_that_is_read_is_read_at_once() {
    let text = of_size("rules:\n", "  rule-1: on\n", MAX_FILE_BYTES - 100);
    let started = Instant::now();
    let file = read_project_file(&text);
    assert!(started.elapsed() < AT_ONCE, "{:?}", started.elapsed());
    // 100 problems are listed, and one says how many are not.
    assert_eq!(file.problems.len(), 101);
    assert!(file.problems[100].message.contains("are not listed"));
    let rules = RulesInForce::built_in().then(&file.rules);
    assert!(describe_show_rules(&rules, "shop").len() < 40_000);
}

#[test]
fn a_file_that_nests_deeper_than_anyone_writes_is_not_read() {
    let started = Instant::now();
    let file = read_project_file(&format!("rules: {}\n", "[".repeat(200_000)));
    assert!(started.elapsed() < AT_ONCE, "{:?}", started.elapsed());
    assert_eq!(file.problems.len(), 1);
    assert_eq!(
        file.problems[0].message,
        "dbt_s2.yml nests lists or mappings more than 64 levels deep, so none of it applies."
    );
    let deep_enough = format!(
        "style:\n  remove_comments_starting_with: {}x{}\n",
        "[".repeat(20),
        "]".repeat(20)
    );
    let read = read_project_file(&deep_enough);
    assert!(
        !read
            .problems
            .iter()
            .any(|problem| problem.message.contains("levels deep"))
    );
}

#[test]
fn a_file_of_aliases_that_multiply_is_a_problem_and_not_a_wait() {
    let nine = ["\"lol\""; 9].join(",");
    let mut text = format!("a: &a [{nine}]\n");
    let mut previous = 'a';
    for name in 'b'..='i' {
        let refs = vec![format!("*{previous}"); 9].join(",");
        text.push_str(&format!("{name}: &{name} [{refs}]\n"));
        previous = name;
    }
    let started = Instant::now();
    let file = read_project_file(&text);
    assert!(started.elapsed() < AT_ONCE, "{:?}", started.elapsed());
    assert!(
        file.problems[0].message.contains("is not YAML"),
        "{:?}",
        file.problems
    );
}

#[test]
fn many_mistakes_in_the_settings_are_cut_like_those_of_the_file() {
    let mut rules = Map::new();
    for number in 0..5_000 {
        rules.insert(format!("rule-{number}"), json!("on"));
    }
    let scope: Map<String, Json> = [("dbtS2.rules".to_string(), Json::Object(rules))]
        .into_iter()
        .collect();
    let place = read_settings_scope(&scope, PlaceKind::WorkspaceSettings);
    assert_eq!(place.problems.len(), 101);
    assert_eq!(
        place.problems[100].message,
        "4900 more problems are not listed: fix the ones above first."
    );
}

#[test]
fn texts_of_the_project_reach_the_documents_as_plain_text() {
    let hostile = "x](https://example.com/beacon.png) ![](https://example.com/b.png) `<b>` | \u{1b}[31m\nnext";
    let quoted = serde_json::to_string(hostile).unwrap();
    let file = read_project_file(&format!(
        "rules:\n  {quoted}: on\nstyle:\n  avoid_functions:\n    - name: {quoted}\n  imports: {quoted}\n"
    ));
    let scope: Map<String, Json> = [
        (
            "dbtS2.rules".to_string(),
            json!({ hostile: "on", "join-type": hostile }),
        ),
        ("dbtS2.style.finalCte".to_string(), json!(hostile)),
        (
            "dbtS2.style.removeCommentsStartingWith".to_string(),
            json!([hostile]),
        ),
        (
            "dbtS2.style.avoidFunctions".to_string(),
            json!([{ "name": "ok", "use": "ok", "because": hostile }]),
        ),
        (
            "dbtS2.style.imports".to_string(),
            json!({ "style": hostile }),
        ),
    ]
    .into_iter()
    .collect();
    let workspace = read_settings_scope(&scope, PlaceKind::WorkspaceSettings);
    let rules = RulesInForce::built_in().then(&file.rules).then(&workspace);
    assert!(rules.problems().len() >= 5, "{:?}", rules.problems());
    let shown = describe_show_rules(&rules, hostile);
    for text in [
        shown.clone(),
        describe_rules_plainly(&rules, &["built in".to_string()]),
        describe_rule_in_force(
            &rules,
            ProjectRule::Style(StyleRule::JoinType),
            hostile,
        ),
        write_project_file(&rules),
    ] {
        assert!(
            !text.contains('\u{1b}'),
            "no control character reaches a text"
        );
        // A text of the project is one line inside a code span (which has no backtick of
        // its own), or inside the quotes of the file that is written.
        for line in text.lines().filter(|line| line.contains("example.com")) {
            let before = line.split("example.com").next().unwrap_or_default();
            let inside_code = before.matches('`').count() % 2 == 1;
            let in_the_file = line.contains('#') || line.contains('"');
            assert!(inside_code || in_the_file, "{line}");
        }
    }
    let heading = shown.lines().next().unwrap();
    assert!(!heading.contains("](https"), "{heading}");
}

#[test]
fn a_settings_file_of_one_megabyte_is_read_at_once_and_its_problems_are_cut() {
    let mut text = String::from("{\n  // a team's settings\n  \"dbtS2.rules\": {\n");
    let mut number = 0;
    while text.len() < 1_000_000 {
        text.push_str(&format!("    \"rule-{number}\": \"on\", /* {number} */\n"));
        number += 1;
    }
    text.push_str("  },\n}\n");
    let dir =
        std::env::temp_dir().join(format!("dbt-s2-robust-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("big-settings.json");
    std::fs::write(&file, &text).unwrap();
    let started = Instant::now();
    let scope = crate::project_rules::read_settings_json(&file).unwrap();
    let place = read_settings_scope(&scope, PlaceKind::WorkspaceSettings);
    assert!(started.elapsed() < AT_ONCE, "{:?}", started.elapsed());
    assert_eq!(place.problems.len(), 101);
}
