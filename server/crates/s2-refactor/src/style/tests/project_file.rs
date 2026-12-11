//! `dbt_s2.yml`: read, checked on its lines, applied.

use s2_sql::SqlText;

use super::golden::{fixture, golden};
use crate::{ImportStyle, ProjectFile, StyleRule, read_project_file};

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

#[test]
fn an_unknown_key_is_a_problem_on_its_line() {
    let text = "style:\n  off: []\n  finalcte: x\n";
    let file = read_project_file(text);
    assert_eq!(file.problems.len(), 1);
    let found = &file.problems[0];
    assert_eq!(&text[found.span.start..found.span.end], "finalcte");
    assert_eq!(
        found.message,
        "`finalcte` is not a key under `style`. The keys are: off, decided, final_cte, imports, \
         remove_comments_starting_with, avoid_functions. Did you mean `final_cte`?"
    );
}

#[test]
fn an_unknown_rule_names_the_nearest() {
    let text = "style:\n  off: [union-distint, nothing-like-it]\n";
    let file = read_project_file(text);
    let said: Vec<&str> = file.problems.iter().map(|p| p.message.as_str()).collect();
    assert_eq!(
        said,
        [
            "`union-distint` is not a style rule. Did you mean `union-distinct`?",
            "`nothing-like-it` is not a style rule. See \"dbt S2: Explain Lint Rule\" \
             for the names."
        ]
    );
}

#[test]
fn off_switches_a_rule_off() {
    let file = read_project_file("style:\n  off: [union-distinct, coalesce]\n");
    assert!(file.problems.is_empty());
    assert!(file.settings.off.contains(&StyleRule::UnionDistinct));
    assert!(file.settings.off.contains(&StyleRule::Coalesce));
    assert!(!file.settings.off.contains(&StyleRule::NotEqual));
}

#[test]
fn a_broken_file_still_applies_what_it_can() {
    let text = fixture("edit/style/dbt_s2_mistakes.yml");
    let file = read_project_file(&text);
    assert!(!file.problems.is_empty());
    // The valid parts of the same file: the two rules that exist, the entries that
    // are texts, the avoided function whose entry is right.
    assert!(file.settings.off.contains(&StyleRule::CommaJoin));
    assert_eq!(
        file.settings.final_cte, "final",
        "5 is no name: the default stays"
    );
    assert_eq!(file.settings.imports.style, ImportStyle::Cte);
    assert_eq!(file.settings.avoid_functions.len(), 1);
    assert_eq!(file.settings.avoid_functions[0].name, "str_to_date");
    assert_eq!(
        file.settings.avoid_functions[0].replacement.as_deref(),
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
    let file = read_project_file(&fixture("edit/style/dbt_s2_complete.yml"));
    assert!(file.problems.is_empty(), "{:?}", file.problems);
    let settings = file.settings;
    assert_eq!(
        settings.off.iter().collect::<Vec<_>>(),
        [&StyleRule::UnionDistinct]
    );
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
    let call = settings.imports.call.expect("a call");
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
fn an_empty_file_or_one_with_only_comments_has_no_settings_and_no_problem() {
    for text in ["", "# nothing yet\n", "style:\n"] {
        let file = read_project_file(text);
        assert!(file.problems.is_empty(), "{text:?}");
        assert_eq!(file.settings, crate::StyleSettings::default(), "{text:?}");
    }
}

#[test]
fn a_file_that_is_not_yaml_applies_nothing_and_says_where() {
    let text = "style:\n  off: [union-distinct\n  final_cte: x\n";
    let file = read_project_file(text);
    assert_eq!(file.settings, crate::StyleSettings::default());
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
    let text = "style:\n  off: [\"a `b`\\n[c](d)\"]\n";
    let file = read_project_file(text);
    assert_eq!(
        file.problems[0].message,
        "`a 'b' [c](d)` is not a style rule. See \"dbt S2: Explain Lint Rule\" for the names."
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
    assert_eq!(file.settings.imports.call, None);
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
        assert_eq!(file.settings.imports.call, None, "{call}");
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
fn decided_takes_the_rules_to_decide_that_have_one_fix() {
    let file = read_project_file(
        "style:\n  decided: [cast-function, length-bytes, pipes-concat, join-using, comma-join]\n",
    );
    assert_eq!(describe_problems("", &file), "");
    let decided: Vec<StyleRule> = file.settings.decided.iter().copied().collect();
    let mut expected = StyleRule::DECIDABLE.to_vec();
    expected.sort();
    assert_eq!(decided, expected);
}

#[test]
fn a_rule_that_cannot_be_decided_is_a_problem_on_its_line_that_says_why() {
    let text = "style:\n  decided:\n    - union-distinct\n    - avoid-function\n    - coalesce\n    - length-bites\n    - length-bytes\n";
    let file = read_project_file(text);
    let decidable = "The rules a project can decide are: cast-function, length-bytes, \
                     pipes-concat, join-using, comma-join.";
    assert_eq!(
        describe_problems(text, &file),
        [
            format!(
                "3:7-3:21  `union-distinct` cannot be decided: it has two fixes (`union all` \
                 keeps duplicate rows, `union distinct` removes them), and the choice is each \
                 place's. {decidable}"
            ),
            format!(
                "4:7-4:21  `avoid-function` cannot be decided: it has no fix: the function the \
                 project names in its place may take other arguments. {decidable}"
            ),
            format!(
                "5:7-5:15  `coalesce` cannot be decided: it is not a rule to decide: Refactor \
                 File makes it without being told. {decidable}"
            ),
            "6:7-6:19  `length-bites` is not a style rule. Did you mean `length-bytes`?"
                .to_string(),
        ]
        .join("\n")
    );
    let decided: Vec<StyleRule> = file.settings.decided.iter().copied().collect();
    assert_eq!(decided, [StyleRule::LengthBytes]);
}
