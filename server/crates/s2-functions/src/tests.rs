use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::*;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// The fenced blocks of one section of `fixtures/edit/goldens/completions.md`.
fn golden_blocks(section: &str) -> Vec<String> {
    let text = std::fs::read_to_string(fixtures().join("edit/goldens/completions.md"))
        .expect("completions golden");
    let section = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section = section.split("\n## ").next().expect("section text");
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

fn function(name: &str) -> &'static Function {
    find_function(name).unwrap_or_else(|| panic!("{name} is not in the catalogue"))
}

#[test]
fn every_measured_function_is_found_in_any_letter_case() {
    let measured = read_measured_file();
    assert_eq!(measured.functions.len(), 379);
    for entry in &measured.functions {
        for spelling in [entry.name.to_uppercase(), entry.name.clone()] {
            let found = find_function(&spelling).map(|function| function.name.as_str());
            assert_eq!(found, Some(entry.name.as_str()), "{spelling}");
        }
    }
    let found = find_function("Date_Format").map(|function| function.name.as_str());
    assert_eq!(found, Some("date_format"));
    assert_eq!(find_function("no_such_function"), None);
    let names: Vec<&str> = list_functions().iter().map(|f| f.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
}

#[test]
fn the_kinds_follow_the_measurements() {
    assert_eq!(function("count").kind, FunctionKind::AggregateOrWindow);
    assert_eq!(
        function("approx_count_distinct").kind,
        FunctionKind::Aggregate
    );
    assert_eq!(function("row_number").kind, FunctionKind::Window);
    assert_eq!(function("date_format").kind, FunctionKind::Function);
    assert_eq!(function("cast").kind, FunctionKind::SpecialForm);
    assert_eq!(function("current_date").parentheses, Parentheses::Optional);
    assert_eq!(function("now").parentheses, Parentheses::Needed);
    assert_eq!(describe_kind(function("sum")), "aggregate function");
    assert_eq!(describe_kind(function("rank")), "window function");
    assert_eq!(describe_kind(function("lower")), "function");
}

#[test]
fn parameter_names_fit_the_measured_counts() {
    for function in list_functions() {
        if function.parameters.is_empty() {
            continue;
        }
        let counts = function.usual_counts();
        assert_ne!(
            function.kind,
            FunctionKind::SpecialForm,
            "{}",
            function.name
        );
        let least = counts.first().copied().unwrap_or(0);
        let most = counts.last().copied().unwrap_or(0);
        match counts.contains(&ANY_NUMBER) {
            true => assert!(
                function.parameters.len() >= least.max(1),
                "{} takes {counts:?}, named {:?}",
                function.name,
                function.parameters
            ),
            false => assert_eq!(
                function.parameters.len(),
                most,
                "{} takes {counts:?}, named {:?}",
                function.name,
                function.parameters
            ),
        }
    }
}

#[test]
fn words_only_name_measured_functions() {
    let measured: BTreeSet<String> = read_measured_file()
        .functions
        .into_iter()
        .map(|function| function.name)
        .collect();
    let mut seen = BTreeSet::new();
    for words in read_words_file() {
        assert!(
            measured.contains(&words.name),
            "{} is not measured",
            words.name
        );
        assert!(seen.insert(words.name.clone()), "{} twice", words.name);
    }
    assert!(seen.len() >= 100, "{} functions have words", seen.len());
    assert!(!seen.contains("nullif"), "nullif stays without words");
}

#[test]
fn no_sentence_is_longer_than_110_characters() {
    for words in read_words_file() {
        let Some(sentence) = words.sentence else {
            continue;
        };
        assert!(
            sentence.chars().count() <= 110,
            "{}: {sentence}",
            words.name
        );
        assert!(sentence.ends_with('.'), "{}: {sentence}", words.name);
        for forbidden in ["arity", "variadic", "scalar", "overload"] {
            assert!(!sentence.contains(forbidden), "{}: {sentence}", words.name);
        }
    }
}

#[test]
fn too_few_and_too_many_arguments_are_told_apart() {
    let date_format = function("date_format");
    assert_eq!(check_call(date_format, 1), CallCheck::TooFew { least: 2 });
    assert_eq!(check_call(date_format, 2), CallCheck::Fits);
    assert_eq!(check_call(date_format, 3), CallCheck::TooMany { most: 2 });
    assert_eq!(check_call(date_format, 41), CallCheck::TooMany { most: 2 });
    let coalesce = function("coalesce");
    assert_eq!(check_call(coalesce, 0), CallCheck::TooFew { least: 1 });
    assert_eq!(check_call(coalesce, 100), CallCheck::Fits);
    // Refused with NULL, accepted with a literal precision.
    assert_eq!(check_call(function("now"), 1), CallCheck::Fits);
    assert_eq!(
        check_call(function("now"), 2),
        CallCheck::TooMany { most: 1 }
    );
    assert_eq!(
        check_call(function("lag"), 0),
        CallCheck::TooFew { least: 1 }
    );
    assert_eq!(
        check_call(function("lag"), 3),
        CallCheck::TooMany { most: 2 }
    );
}

#[test]
fn an_untried_count_is_never_called_wrong() {
    let untried: Vec<usize> = (0..=40)
        .filter(|count| !COUNTS_TRIED.contains(count))
        .collect();
    for function in list_functions() {
        for count in &untried {
            assert_eq!(
                check_call(function, *count),
                CallCheck::Fits,
                "{}",
                function.name
            );
        }
        if function.kind == FunctionKind::SpecialForm {
            for count in 0..50 {
                assert_eq!(check_call(function, count), CallCheck::Fits);
            }
        }
    }
    // Between accepted counts, nothing is called wrong.
    assert_eq!(check_call(function("concat_ws"), 7), CallCheck::Fits);
}

#[test]
fn signatures_read_as_the_goldens_show() {
    let blocks = golden_blocks("signature-function");
    assert_eq!(blocks.len(), 3);
    for block in &blocks {
        let mut lines = block.lines();
        let signature = lines.next().expect("a signature line");
        let name = signature.split('(').next().expect("a name");
        let function = function(name);
        assert_eq!(describe_signature(function), signature);
        assert_eq!(function.sentence.as_deref(), lines.next(), "{name}");
    }
    assert_eq!(
        describe_signature(function("row_number")),
        "row_number() over (…)"
    );
    assert_eq!(describe_signature(function("sum")), "sum(value)");
    assert_eq!(describe_signature(function("current_date")), "current_date");
    assert_eq!(describe_signature(function("now")), "now([precision])");
    assert_eq!(
        describe_signature(function("lag")),
        "lag(value[, offset]) over (…)"
    );
    assert_eq!(
        describe_signature(function("atan")),
        "atan(value 1[, value 2])"
    );
    assert_eq!(describe_signature(function("cast")), "cast");
    assert_eq!(
        describe_counts(function("nullif")),
        "Takes 2 arguments (measured on SingleStore 10.10)."
    );
}

#[test]
fn hover_sentences_read_as_the_goldens_show() {
    assert_eq!(
        function("sum").sentence.as_deref(),
        Some(
            "Adds up the values of each group. NULL when no value of the group is set."
        )
    );
    assert_eq!(
        function("row_number").sentence.as_deref(),
        Some("Numbers the rows of each partition 1, 2, 3 in the order given.")
    );
}

#[test]
fn snippets_put_the_cursor_inside_the_call() {
    let blocks = golden_blocks("select-item");
    let items: Vec<Vec<&str>> = blocks[0]
        .lines()
        .map(|line| line.split(" | ").collect())
        .filter(|parts: &Vec<&str>| parts.len() == 3 && parts[1].ends_with("function"))
        .collect();
    assert_eq!(items.len(), 5);
    for item in items {
        let function = function(item[0]);
        assert_eq!(describe_kind(function), item[1], "{}", item[0]);
        assert_eq!(prepare_snippet(function), item[2], "{}", item[0]);
    }
    assert_eq!(
        prepare_snippet(function("date_format")),
        "date_format($1, $2)"
    );
    assert_eq!(prepare_snippet(function("current_date")), "current_date");
    assert_eq!(prepare_snippet(function("now")), "now($1)");
    assert_eq!(prepare_snippet(function("pi")), "pi()");
    assert_eq!(prepare_snippet(function("lag")), "lag($1) over ($2)");
}

#[test]
fn a_reserved_word_is_refused_where_the_engine_refused_it() {
    let check = check_word;
    assert_eq!(check("add", WordUse::Column), ReservedWord::Reserved);
    assert_eq!(check("ADD", WordUse::TableAlias), ReservedWord::Reserved);
    assert_eq!(check("add", WordUse::Qualified), ReservedWord::Free);
    assert_eq!(
        check("current_date", WordUse::AliasAfterAs),
        ReservedWord::Reserved
    );
    assert_eq!(check("current_date", WordUse::Column), ReservedWord::Free);
    assert_eq!(check("over", WordUse::Qualified), ReservedWord::Reserved);
    assert_eq!(check("lateral", WordUse::BareAlias), ReservedWord::Reserved);
    assert_eq!(check("lateral", WordUse::AliasAfterAs), ReservedWord::Free);
    assert_eq!(check("amount", WordUse::Column), ReservedWord::Free);
    assert_eq!(check("abs", WordUse::Column), ReservedWord::Free);
}

#[test]
fn every_probe_is_planned_as_the_script_sends_it() {
    let probes = plan_probes("date_format");
    assert_eq!(probes.len(), 10 * 2 + 1 + 9 * 4);
    let statement = |form: ProbeForm| {
        probes
            .iter()
            .find(|probe| probe.form == form)
            .map(|probe| probe.statement.as_str())
    };
    assert_eq!(
        statement(ProbeForm::Plain(2)),
        Some("explain select (date_format(null, null)) is null")
    );
    assert_eq!(
        statement(ProbeForm::Over(0)),
        Some(
            "explain select (date_format() over (order by x)) is null \
             from (select 1 as x) t"
        )
    );
    assert_eq!(
        statement(ProbeForm::Bare),
        Some("explain select (date_format) is null")
    );
    let plan = ProbeForm::Plan {
        count: 3,
        filler: Filler::Text,
    };
    assert_eq!(
        statement(plan),
        Some(
            "explain select date_format(x, 'a', 'a') \
             from (select 1 as x union all select 2) t"
        )
    );
}

/// The script recorded a verdict per probe, not the engine's answer, and no plans: each
/// verdict becomes an answer that gives it, and the plan one line that groups when the
/// script saw it group.
fn read_recorded_outcomes(recorded: &serde_json::Value) -> Vec<ProbeOutcome> {
    let aggregate = recorded["aggregate"].as_bool().expect("aggregate");
    let verdicts = recorded["outcomes"].as_object().expect("outcomes");
    let mut outcomes: Vec<ProbeOutcome> = verdicts
        .iter()
        .map(|(key, verdict)| {
            let (form, count) = key.split_once('/').expect("form/count");
            let count: usize = count.parse().expect("a count");
            let form = match form {
                "plain" => ProbeForm::Plain(count),
                "over" => ProbeForm::Over(count),
                _ => ProbeForm::Bare,
            };
            ProbeOutcome {
                form,
                answer: answer_verdict(verdict.as_str().expect("a verdict")),
            }
        })
        .collect();
    let plan_line = match aggregate {
        true => "Aggregate local",
        false => "Project [...]",
    };
    for count in COUNTS_TRIED.into_iter().filter(|count| *count > 0) {
        for filler in Filler::ALL {
            outcomes.push(ProbeOutcome {
                form: ProbeForm::Plan { count, filler },
                answer: EngineAnswer::Accepted {
                    plan: vec![
                        "Gather partitions:all".to_string(),
                        plan_line.to_string(),
                    ],
                },
            });
        }
    }
    outcomes
}

fn answer_verdict(verdict: &str) -> EngineAnswer {
    let refuse = |code: u32, message: &str| EngineAnswer::Refused {
        code,
        message: message.to_string(),
    };
    match verdict {
        "ok" => EngineAnswer::Accepted { plan: Vec::new() },
        "syntax" => refuse(1064, "You have an error in your SQL syntax"),
        "undefined" => refuse(1128, "Function does not exist"),
        "arity" => refuse(1582, "Incorrect parameter count"),
        "not_allowed" => refuse(1716, "Operation not allowed"),
        other => {
            let code = other
                .strip_prefix("other:")
                .and_then(|code| code.parse().ok())
                .unwrap_or_else(|| panic!("verdict {other}"));
            refuse(code, "")
        }
    }
}

#[test]
fn probe_outcomes_become_the_measured_facts() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/probe-outcomes.json");
    let recorded: BTreeMap<String, serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(path).expect("fixture"))
            .expect("valid fixture");
    assert_eq!(recorded.len(), 5);
    let measured = read_measured_file();
    for (name, outcomes) in &recorded {
        let facts = read_probe_outcomes(name, &read_recorded_outcomes(outcomes));
        let expected = measured
            .functions
            .iter()
            .find(|function| function.name == name.to_lowercase())
            .expect("measured");
        assert_eq!(&facts, expected, "{name}");
    }
}

#[test]
fn a_missing_outcome_counts_as_refused() {
    let facts = read_probe_outcomes("abs", &[]);
    assert_eq!(facts.kind, MeasuredKind::Special);
    assert_eq!(facts.plain, Vec::<usize>::new());
}
