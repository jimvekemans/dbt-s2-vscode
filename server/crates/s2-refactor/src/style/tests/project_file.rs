//! The project file: `rules:` and `style:` read, checked on their lines, applied.

use s2_sql::SqlText;

use super::golden::{fixture, golden};
use super::pipeline::rules_of_file;
use crate::project_rules::{
    Place, ProjectFileName, ProjectRule, RuleState, read_project_file_in,
};
use crate::{ImportStyle, ProjectFile, StyleRule, StyleSettings, read_project_file};

/// `line:column-line:column  message`, as the golden writes a problem.
fn describe_problems(text: &str, file: &ProjectFile) -> String {
    let lines = SqlText::new(text);
    file.problems
        .iter()
        .map(|problem| {
            let start = lines.line_column(problem.span.start);
            let end = lines.line_column(problem.span.end);
            format!(
                "{}:{}-{}:{}  {}",
                start.line, start.column, end.line, end.column, problem.message
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The values the file alone puts in force.
fn settings_of_text(text: &str) -> StyleSettings {
    rules_of_file(text).settings().clone()
}

fn line(line: u32) -> Place {
    Place::ProjectFile {
        file: ProjectFileName::DbtS2Yml,
        line,
    }
}

/// A block of `fixtures/edit/goldens/rules.md`.
pub(crate) fn rules_golden(section: &str, index: usize) -> String {
    let text = fixture("edit/goldens/rules.md");
    let section = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .nth(index)
        .unwrap_or_else(|| panic!("no block {index} in {section}"))
        .trim_end()
        .to_string()
}

#[test]
fn the_project_file_reads_on_off_true_false_and_fix() {
    let text = "rules:\n  join-type: off\n  alias-as: on\n  coalesce: false\n  not-equal: true\n  length-bytes: fix\n";
    let file = read_project_file(text);
    assert_eq!(file.problems, []);
    let said: Vec<(&str, RuleState, Place)> = file
        .rules
        .states
        .iter()
        .map(|(rule, said)| (rule.id(), said.value, said.place))
        .collect();
    let expected = [
        ("not-equal", RuleState::On, line(5)),
        ("alias-as", RuleState::On, line(3)),
        ("join-type", RuleState::Off, line(2)),
        ("coalesce", RuleState::Off, line(4)),
        ("length-bytes", RuleState::Fix, line(6)),
    ];
    assert_eq!(said.len(), expected.len());
    for named in expected {
        assert!(said.contains(&named), "{named:?} in {said:?}");
    }
}

#[test]
fn fix_is_refused_for_a_rule_without_one_fix_on_its_line() {
    let text = "rules:\n  select-star: fix\n  coalesce: fix\n  cast-function: fix\n";
    let file = read_project_file(text);
    assert_eq!(
        describe_problems(text, &file),
        "2:16-2:19  `select-star` has no fix to decide: write `on` or `off`.\n\
         3:13-3:16  `coalesce` has no fix to decide: write `on` or `off`."
    );
    let named: Vec<ProjectRule> = file.rules.states.keys().copied().collect();
    assert_eq!(named, [ProjectRule::Style(StyleRule::CastFunction)]);
}

#[test]
fn an_unknown_rule_is_a_problem_with_the_closest_name() {
    let text = "rules:\n  alias-ass: off\n  nothing-like-it: on\n  chunk-joins: off\n";
    let file = read_project_file(text);
    assert_eq!(
        describe_problems(text, &file),
        "2:3-2:12  no rule is named `alias-ass`. Did you mean `alias-as`?\n\
         3:3-3:18  no rule is named `nothing-like-it`. The rules are listed by dbt S2: Show Rules.\n\
         4:3-4:14  no rule is named `chunk-joins`. Did you mean `chunk-join`?"
    );
    assert!(file.rules.states.is_empty());
}

#[test]
fn off_and_decided_under_style_are_problems_that_say_the_new_form() {
    let text = "style:\n  off: [union-distinct, coalesce]\n  decided: [cast-function]\n  final_cte: last\n";
    let file = read_project_file(text);
    assert_eq!(
        describe_problems(text, &file),
        "2:3-2:6  `off` is written under `rules:`, one line per rule: `union-distinct: off`.\n\
         3:3-3:10  `decided` is written under `rules:`, one line per rule: `cast-function: fix`."
    );
    assert!(file.rules.states.is_empty(), "neither is read");
    let in_force = rules_of_file(text);
    assert_eq!(
        in_force.style_state(StyleRule::UnionDistinct),
        RuleState::On
    );
    assert_eq!(in_force.settings().final_cte, "last", "the rest applies");
}

#[test]
fn the_project_files_problems_match_the_golden() {
    let text = fixture("edit/rules/mistakes_dbt_s2.yml");
    let file = read_project_file(&text);
    assert_eq!(
        describe_problems(&text, &file),
        rules_golden("the project file's problems", 0)
    );
    let in_force = rules_of_file(&text);
    let join_type = in_force.rule(ProjectRule::Style(StyleRule::JoinType));
    assert_eq!(
        (*join_type.value(), join_type.place()),
        (RuleState::Off, line(2)),
        "the first of two is read"
    );
}

fn scratch_folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "s2-refactor-project-file-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_four_file_names_are_read_and_a_second_file_is_a_problem() {
    for name in ProjectFileName::ALL {
        let dir = scratch_folder(name.as_str());
        std::fs::write(dir.join(name.as_str()), "rules:\n  coalesce: off\n").unwrap();
        let read = read_project_file_in(&dir);
        assert_eq!(read.name, Some(name));
        let said = &read.file.rules.states[&ProjectRule::Style(StyleRule::Coalesce)];
        assert_eq!(said.place, Place::ProjectFile { file: name, line: 2 });
        assert!(read.not_read.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    let dir = scratch_folder("two");
    std::fs::write(dir.join("dbt-s2.yaml"), "rules:\n  coalesce: on\n").unwrap();
    std::fs::write(dir.join("dbt_s2.yml"), "rules:\n  coalesce: off\n").unwrap();
    let read = read_project_file_in(&dir);
    assert_eq!(read.name, Some(ProjectFileName::DbtS2Yml));
    let said = &read.file.rules.states[&ProjectRule::Style(StyleRule::Coalesce)];
    assert_eq!(said.value, RuleState::Off);
    assert_eq!(read.not_read.len(), 1);
    let other = &read.not_read[0];
    assert_eq!(other.name, ProjectFileName::DashedYaml);
    assert_eq!(other.problem.message, rules_golden("a second project file", 0));
    assert_eq!(
        (other.problem.span.start, other.problem.span.end),
        (0, "rules:".len()),
        "on its first line"
    );
    let described: Vec<String> = read
        .file
        .rules
        .problems
        .iter()
        .map(|problem| problem.describe())
        .collect();
    assert_eq!(
        described,
        ["dbt-s2.yaml, line 1: not read: dbt S2 reads `dbt_s2.yml` of this folder"]
    );
    let _ = std::fs::remove_dir_all(&dir);

    let empty = scratch_folder("none");
    let read = read_project_file_in(&empty);
    assert_eq!(read.name, None);
    assert!(!read.file.rules.names_anything());
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn an_unknown_key_is_a_problem_on_its_line() {
    let text = "style:\n  final_cte: x\n  finalcte: x\n";
    let file = read_project_file(text);
    assert_eq!(file.problems.len(), 1);
    let found = &file.problems[0];
    assert_eq!(&text[found.span.start..found.span.end], "finalcte");
    assert_eq!(
        found.message,
        "`finalcte` is not a key under `style`. The keys are: final_cte, imports, \
         remove_comments_starting_with, avoid_functions. Did you mean `final_cte`?"
    );
}

#[test]
fn a_broken_file_still_applies_what_it_can() {
    let text = fixture("edit/style/dbt_s2_mistakes.yml");
    let file = read_project_file(&text);
    assert!(!file.problems.is_empty());
    let in_force = rules_of_file(&text);
    // `style.off` is not read: it is a problem that says the new form.
    assert_eq!(in_force.style_state(StyleRule::CommaJoin), RuleState::On);
    let settings = in_force.settings();
    assert_eq!(settings.final_cte, "final", "5 is no name: the default stays");
    assert_eq!(settings.imports.style, ImportStyle::Cte);
    assert_eq!(settings.avoid_functions.len(), 1);
    assert_eq!(settings.avoid_functions[0].name, "str_to_date");
    assert_eq!(
        settings.avoid_functions[0].replacement.as_deref(),
        Some("to_date")
    );
}

#[test]
fn a_file_with_every_mistake_names_each_on_its_line() {
    let text = fixture("edit/style/dbt_s2_mistakes.yml");
    let file = read_project_file(&text);
    assert_eq!(describe_problems(&text, &file), golden("project file", 0));
}

#[test]
fn the_complete_file_reads_without_a_problem() {
    let text = fixture("edit/style/dbt_s2_complete.yml");
    let file = read_project_file(&text);
    assert!(file.problems.is_empty(), "{:?}", file.problems);
    let in_force = rules_of_file(&text);
    let union = in_force.rule(ProjectRule::Style(StyleRule::UnionDistinct));
    assert_eq!((*union.value(), union.place()), (RuleState::Off, line(3)));
    let settings = in_force.settings();
    assert_eq!(settings.final_cte, "final");
    assert_eq!(settings.imports.style, ImportStyle::Macro);
    assert_eq!(
        settings.imports.macro_name.as_deref(),
        Some("import_inputs")
    );
    assert_eq!(
        settings.imports.entries.reference.as_deref(),
        Some("{\"input\": \"{model}\"}")
    );
    assert_eq!(
        settings.imports.entries.source.as_deref(),
        Some("{\"input\": \"{table}\", \"source\": \"{source}\"}")
    );
    let call = settings.imports.call.clone().expect("a call");
    assert_eq!(
        call,
        "{{\n    import_inputs(\n        [\n            {entries}\n        ]\n    )\n}}\n"
    );
    assert_eq!(settings.remove_comments_starting_with, ["Migrated from:"]);
    let avoided = &settings.avoid_functions[0];
    assert_eq!(
        (
            avoided.name.as_str(),
            avoided.replacement.as_deref(),
            avoided.reason.as_deref()
        ),
        (
            "str_to_date",
            Some("to_date"),
            Some("its result is a binary type")
        )
    );
}

#[test]
fn an_empty_file_or_one_with_only_comments_names_nothing_and_has_no_problem() {
    for text in ["", "# nothing yet\n", "style:\n", "rules:\n"] {
        let file = read_project_file(text);
        assert!(file.problems.is_empty(), "{text:?}");
        assert!(!file.rules.names_anything(), "{text:?}");
        assert_eq!(settings_of_text(text), StyleSettings::default(), "{text:?}");
    }
}

#[test]
fn a_file_that_is_not_yaml_applies_nothing_and_says_where() {
    let text = "rules:\n  join-type: [off\n  coalesce: off\n";
    let file = read_project_file(text);
    assert!(!file.rules.names_anything());
    assert_eq!(file.problems.len(), 1);
    assert!(
        file.problems[0]
            .message
            .starts_with("dbt_s2.yml is not YAML that dbt S2 can read")
    );
}

#[test]
fn the_macro_style_needs_a_macro() {
    let text = "style:\n  imports:\n    style: macro\n";
    let file = read_project_file(text);
    assert_eq!(file.problems.len(), 1);
    assert_eq!(
        file.problems[0].message,
        "`style.imports.style` is `macro`, but `style.imports.macro` names no macro."
    );
}

#[test]
fn a_text_the_project_wrote_is_shown_as_one_plain_line() {
    let text = "rules:\n  \"a `b`\\n[c](d)\": off\n";
    let file = read_project_file(text);
    assert_eq!(
        file.problems[0].message,
        "no rule is named `a 'b' [c](d)`. The rules are listed by dbt S2: Show Rules."
    );
}

#[test]
fn a_call_that_does_not_name_the_macro_is_a_problem_on_its_line() {
    let text = "style:\n  imports:\n    style: macro\n    macro: import_inputs\n    call: |\n      {{ other([\n          {entries}\n      ]) }}\n";
    let file = read_project_file(text);
    assert_eq!(file.problems.len(), 1, "{:?}", file.problems);
    assert_eq!(
        file.problems[0].message,
        "`style.imports.call` must be one `{{ import_inputs([…]) }}` with its list written out, or the call it writes is not found again."
    );
    let line = &text[file.problems[0].span.start..file.problems[0].span.end];
    assert_eq!(line, "|");
    assert_eq!(settings_of_text(text).imports.call, None);
}

#[test]
fn a_call_that_would_not_be_found_again_is_a_problem_and_is_not_used() {
    for call in [
        "{{ import_inputs(inputs=[\n    {entries}\n]) }}",
        "{{- import_inputs([\n    {entries}\n]) -}}",
        "import_inputs([\n    {entries}\n])",
    ] {
        let indented: Vec<String> =
            call.lines().map(|line| format!("      {line}")).collect();
        let text = format!(
            "style:\n  imports:\n    style: macro\n    macro: import_inputs\n    call: |\n{}\n",
            indented.join("\n")
        );
        let file = read_project_file(&text);
        assert_eq!(file.problems.len(), 1, "{call}: {:?}", file.problems);
        assert!(
            file.problems[0]
                .message
                .contains("or the call it writes is not found again"),
            "{call}"
        );
        assert_eq!(settings_of_text(&text).imports.call, None, "{call}");
    }
}

#[test]
fn a_call_with_two_entries_lines_is_a_problem() {
    let text = "style:\n  imports:\n    call: |\n      x([\n      {entries}\n      {entries}\n      ])\n";
    let file = read_project_file(text);
    assert_eq!(file.problems.len(), 1, "{:?}", file.problems);
    assert_eq!(
        file.problems[0].message,
        "`style.imports.call` must have one line that is `{entries}`; here it has 2."
    );
}

#[test]
fn a_value_is_named_on_the_line_of_its_key() {
    let text = fixture("edit/rules/shop_dbt_s2.yml");
    let file = read_project_file(&text);
    let places = (
        file.rules.imports.as_ref().map(|said| said.place),
        file.rules
            .remove_comments_starting_with
            .as_ref()
            .map(|said| said.place),
        file.rules.avoid_functions.as_ref().map(|said| said.place),
        file.rules.final_cte.as_ref().map(|said| said.place),
    );
    assert_eq!(
        places,
        (Some(line(11)), Some(line(25)), Some(line(27)), None)
    );
}
