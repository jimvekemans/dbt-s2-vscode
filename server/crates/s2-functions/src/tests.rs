use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    assert_eq!(function("row_number").kind, FunctionKind::Window);
    assert_eq!(function("date_format").kind, FunctionKind::Function);
    assert_eq!(function("cast").kind, FunctionKind::SpecialForm);
    assert_eq!(function("grouping").kind, FunctionKind::Function);
    for refused_over_a_window in [
        "group_concat",
        "json_agg",
        "approx_count_distinct",
        "approx_count_distinct_accumulate",
        "approx_count_distinct_combine",
        "approx_count_distinct_estimate",
    ] {
        let function = function(refused_over_a_window);
        assert_eq!(
            function.kind,
            FunctionKind::Aggregate,
            "{refused_over_a_window}"
        );
        assert_eq!(prepare_window_snippet(function), None);
    }
    assert_eq!(function("current_date").parentheses, Parentheses::Optional);
    assert_eq!(function("now").parentheses, Parentheses::Needed);
    assert_eq!(describe_kind(function("sum")), "aggregate function");
    assert_eq!(describe_kind(function("rank")), "window function");
    assert_eq!(describe_kind(function("lower")), "function");
}

#[test]
fn first_and_last_are_aggregates() {
    for name in ["first", "last"] {
        assert_eq!(function(name).kind, FunctionKind::AggregateOrWindow);
        assert_eq!(describe_kind(function(name)), "aggregate function");
    }
    let aggregates = list_functions()
        .iter()
        .filter(|function| describe_kind(function) == "aggregate function")
        .count();
    assert_eq!(aggregates, 30);
}

#[test]
fn percentile_cont_and_disc_are_aggregates_written_within_group() {
    for name in ["percentile_cont", "percentile_disc"] {
        let function = function(name);
        assert_eq!(function.kind, FunctionKind::AggregateOrWindow, "{name}");
        assert_eq!(describe_kind(function), "aggregate function");
        assert_eq!(prepare_window_snippet(function), None);
    }
    let extract = function("extract");
    assert!(
        list_offered_functions()
            .iter()
            .any(|offered| offered == extract)
    );
}

#[test]
fn a_function_the_engine_refuses_is_found_but_never_offered() {
    let cume_dist = function("cume_dist");
    assert_eq!(cume_dist.availability, Availability::NotSupported);
    assert_eq!(
        describe_refusal(cume_dist).as_deref(),
        Some("SingleStore does not support the window function `cume_dist`.")
    );
    let offered: BTreeSet<&str> = list_offered_functions()
        .iter()
        .map(|function| function.name.as_str())
        .collect();
    for name in ["cume_dist", "collect", "scalar", "to_query"] {
        assert!(!offered.contains(name), "{name} is offered");
    }
    assert!(offered.contains("sum") && offered.contains("cast"));
    assert!(
        list_offered_functions()
            .iter()
            .all(|function| function.availability == Availability::Anywhere)
    );
    assert_eq!(describe_refusal(function("sum")), None);
}

#[test]
fn a_procedure_only_function_says_so() {
    for name in ["collect", "scalar", "to_query"] {
        assert_eq!(function(name).availability, Availability::ProceduresOnly);
    }
    assert_eq!(
        describe_refusal(function("collect")).as_deref(),
        Some("`collect` only works inside a stored procedure on SingleStore.")
    );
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
        let names = function.parameters.len();
        let fits = match counts.contains(&ANY_NUMBER) {
            true => names >= least.max(1),
            false => (least..=most).contains(&names),
        };
        assert!(
            fits,
            "{} takes {counts:?}, named {:?}",
            function.name, function.parameters
        );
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
        if words.written.is_some() {
            assert!(words.parameters.is_empty(), "{}", words.name);
        }
    }
    assert!(!seen.contains("nullif"), "nullif stays without words");
}

#[test]
fn every_sentence_i_was_given_is_in_words() {
    let given = [
        "regexp_replace",
        "regexp_substr",
        "regexp_instr",
        "approx_percentile",
        "first",
        "last",
        "trunc",
        "to_number",
        "months_between",
        "week",
        "convert_tz",
        "time_bucket",
        "to_days",
        "from_days",
        "timestamp",
        "adddate",
        "subdate",
        "json_set_string",
        "json_set_double",
        "json_set_json",
        "json_get_type",
        "json_splice_string",
        "json_array_contains_json",
        "json_array_contains_double",
        "conv",
        "bin",
        "elt",
        "field",
        "char",
        "log",
        "decode",
        "timestampdiff",
        "timestampadd",
        "date_add",
        "date_sub",
        "extract",
        "cast",
        "convert",
        "position",
        "percentile_cont",
        "percentile_disc",
    ];
    for name in given {
        assert!(function(name).sentence.is_some(), "{name} has no sentence");
    }
    let corrected = [
        (
            "median",
            "The median of each group, NULLs left out; with two middle values, their average.",
        ),
        (
            "greatest",
            "The largest of the values. NULL when any of them is NULL.",
        ),
        (
            "replace",
            "The text with every occurrence of the search text replaced; \
             upper and lower case must match.",
        ),
    ];
    for (name, sentence) in corrected {
        assert_eq!(function(name).sentence.as_deref(), Some(sentence));
    }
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
    assert_eq!(check_call(date_format, 7), CallCheck::TooMany { most: 2 });
    assert_eq!(check_call(date_format, 41), CallCheck::TooMany { most: 2 });
    let coalesce = function("coalesce");
    assert_eq!(check_call(coalesce, 0), CallCheck::TooFew { least: 1 });
    assert_eq!(check_call(coalesce, 100), CallCheck::Fits);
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
fn a_count_is_called_wrong_only_when_every_kind_was_refused() {
    // Refused at an argument, not for the number: `now(1, 2)` may not be called wrong.
    assert_eq!(check_call(function("now"), 2), CallCheck::Fits);
    assert_eq!(check_call(function("vector_sort"), 3), CallCheck::Fits);
    let object = function("json_build_object");
    assert_eq!(check_call(object, 3), CallCheck::NotThisCount);
    assert_eq!(check_call(object, 4), CallCheck::Fits);
    assert_eq!(check_call(object, 7), CallCheck::Fits);
    assert_eq!(
        describe_counts(object),
        "Takes an even number of arguments (measured on SingleStore 10.10)."
    );
    assert_eq!(
        check_call(function("decode"), 2),
        CallCheck::TooFew { least: 3 }
    );
    for function in list_functions() {
        for count in COUNTS_TRIED {
            if check_call(function, count) != CallCheck::Fits {
                assert!(
                    function.refused_counts.contains(&count),
                    "{} {count}",
                    function.name
                );
            }
        }
        if function.kind == FunctionKind::SpecialForm {
            for count in 0..50 {
                assert_eq!(check_call(function, count), CallCheck::Fits);
            }
        }
    }
    // Between accepted counts, an untried count fits.
    assert_eq!(check_call(function("concat_ws"), 7), CallCheck::Fits);
}

#[test]
fn now_takes_a_precision() {
    for name in [
        "now",
        "curtime",
        "current_time",
        "current_timestamp",
        "localtime",
        "localtimestamp",
        "utc_time",
        "utc_timestamp",
    ] {
        let function = function(name);
        assert_eq!(function.counts, vec![0, 1], "{name}");
        assert_eq!(check_call(function, 1), CallCheck::Fits, "{name}");
    }
    assert_eq!(describe_signature(function("now")), "now([precision])");
    assert_eq!(
        describe_signature(function("current_timestamp")),
        "current_timestamp([precision])"
    );
    assert_eq!(prepare_snippet(function("now")), "now($1)");
}

#[test]
fn median_over_a_window_takes_no_order_by() {
    let median = function("median");
    assert_eq!(median.kind, FunctionKind::AggregateOrWindow);
    assert_eq!(median.window_order, WindowOrder::Refused);
    assert_eq!(prepare_snippet(median), "median($1)");
    assert_eq!(
        prepare_window_snippet(median).as_deref(),
        Some("median($1) over (partition by $2)")
    );
    assert_eq!(
        prepare_window_snippet(function("sum")).as_deref(),
        Some("sum($1) over ($2)")
    );
    assert_eq!(function("sum").window_order, WindowOrder::Allowed);
}

#[test]
fn a_special_form_shows_how_it_is_written() {
    let cases = [
        (
            "timestampdiff",
            "timestampdiff(unit, start, end)",
            "timestampdiff($1, $2, $3)",
        ),
        (
            "date_add",
            "date_add(date, interval amount unit)",
            "date_add($1, interval $2 $3)",
        ),
        ("extract", "extract(unit from value)", "extract($1 from $2)"),
        ("cast", "cast(value as type)", "cast($1 as $2)"),
        (
            "percentile_cont",
            "percentile_cont(fraction) within group (order by value)",
            "percentile_cont($1) within group (order by $2)",
        ),
    ];
    for (name, signature, snippet) in cases {
        assert_eq!(describe_signature(function(name)), signature);
        assert_eq!(prepare_snippet(function(name)), snippet);
    }
    assert_eq!(describe_signature(function("between")), "between");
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
    assert_eq!(
        describe_signature(function("lag")),
        "lag(value[, offset]) over (…)"
    );
    assert_eq!(
        describe_signature(function("atan")),
        "atan(value 1[, value 2])"
    );
    assert_eq!(
        describe_signature(function("regexp_substr")),
        "regexp_substr(text, pattern[, …])"
    );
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
    assert_eq!(prepare_snippet(function("pi")), "pi()");
    assert_eq!(prepare_snippet(function("lag")), "lag($1) over ($2)");
}

#[test]
fn a_function_links_only_to_a_page_the_docs_list() {
    let rows: BTreeSet<(String, String)> = include_str!("../data/docs-links.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(label, url)| (label.to_string(), url.to_string()))
        .collect();
    assert_eq!(rows.len(), 278);
    for function in list_functions() {
        for link in &function.docs {
            let row = (link.label.clone(), link.url.clone());
            assert!(rows.contains(&row), "{}: {link:?}", function.name);
        }
    }
    let sum = &function("sum").docs;
    assert_eq!(sum.len(), 1);
    assert_eq!(sum[0].label, "SUM");
    assert!(function("dot_product_f32").docs.is_empty());
    assert!(function("json_extract").docs.is_empty());
    let like = find_docs_link("LIKE, NOT LIKE").expect("an operator page");
    assert!(like.url.starts_with("https://docs.singlestore.com/"));
    assert_eq!(find_docs_link("NO SUCH PAGE"), None);
}

#[test]
fn a_family_page_covers_its_functions() {
    let labels = |name: &str| -> Vec<String> {
        function(name)
            .docs
            .iter()
            .map(|link| link.label.clone())
            .collect()
    };
    for name in [
        "json_extract_string",
        "json_extract_double",
        "json_extract_bigint",
        "json_extract_json",
    ] {
        assert_eq!(labels(name), vec!["JSON_EXTRACT_<type>"], "{name}");
    }
    assert_eq!(labels("json_set_double"), vec!["JSON_SET_<type>"]);
    assert_eq!(labels("ifnull"), vec!["NVL and IFNULL"]);
    assert_eq!(labels("nvl"), vec!["NVL and IFNULL"]);
    assert_eq!(labels("curdate"), vec!["CURRENT_DATE And CURDATE"]);
    assert_eq!(labels("convert"), vec!["CAST or CONVERT"]);
    assert_eq!(labels("uuid"), vec!["SYS_GUID and UUID"]);
    assert_eq!(labels("atan"), vec!["ATAN", "ATAN2, ATAN"]);
    assert_eq!(labels("trunc"), vec!["TRUNC (date)", "TRUNC (numeric)"]);
    assert_eq!(
        labels("median"),
        vec!["MEDIAN", "PERCENTILE_CONT and MEDIAN"]
    );
    assert_eq!(labels("regexp_match"), vec!["REGEXP_MATCH()"]);
    assert_eq!(
        labels("json_exclude_mask"),
        vec!["JSON_INCLUDE/EXCLUDE_MASK"]
    );
    assert_eq!(labels("bson_normalize_asc"), vec!["BSON_NORMALIZE_*"]);
}

#[test]
fn another_spelling_links_only_where_the_page_names_it() {
    let labels = |name: &str| -> Vec<String> {
        function(name)
            .docs
            .iter()
            .map(|link| link.label.clone())
            .collect()
    };
    assert_eq!(labels("lower"), vec!["LCASE"]);
    assert_eq!(labels("ceiling"), vec!["CEIL"]);
    assert_eq!(labels("weekofyear"), vec!["WEEK"]);
    assert_eq!(labels("adddate"), vec!["DATE_ADD"]);
    assert_eq!(labels("ifnull"), vec!["NVL and IFNULL"]);
    assert_eq!(labels("stddev"), vec!["STDDEV"]);
    // The pages of DAY and LOCATE do not name them.
    assert!(labels("dayofmonth").is_empty());
    assert!(labels("position").is_empty());
    let aliases = include_str!("../data/docs-aliases.tsv");
    for line in aliases.lines().filter(|line| !line.starts_with('#')) {
        let (name, url) = line.split_once('\t').expect("name<TAB>url");
        let docs = &function(name).docs;
        assert!(docs.iter().any(|link| link.url == url), "{name}");
    }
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
}

#[test]
fn every_probe_is_planned_as_the_script_sends_it() {
    let probes = plan_probes("date_format");
    assert_eq!(probes.len(), 3 * (1 + 9 * 4) + 1 + 9 * 5);
    let statement = |form: ProbeForm| {
        probes
            .iter()
            .find(|probe| probe.form == form)
            .map(|probe| probe.statement.as_str())
    };
    let call = |place, count, filler| ProbeForm::Call {
        place,
        count,
        filler,
    };
    assert_eq!(
        statement(call(Place::Plain, 2, Filler::Six)),
        Some("explain select (date_format(6, 6)) is null")
    );
    assert_eq!(
        statement(call(Place::OverPartitioned, 1, Filler::Text)),
        Some(
            "explain select (date_format('a') over (partition by x)) is null \
             from (select 1 as x) t"
        )
    );
    assert_eq!(statement(call(Place::Plain, 0, Filler::One)), None);
    assert_eq!(
        statement(ProbeForm::Bare),
        Some("explain select (date_format) is null")
    );
    let plan = ProbeForm::Plan {
        count: 2,
        filler: Filler::Time,
    };
    assert!(
        statement(plan)
            .expect("planned")
            .starts_with("explain select date_format(x, ts) from (select 1 as x, ")
    );
}

/// An answer the engine would give that reads as `verdict`; `message` for `unsupported`.
fn answer_verdict(
    verdict: Verdict,
    statement: &str,
    call: &str,
    filler_index: usize,
    message: Option<&str>,
) -> EngineAnswer {
    let refuse = |code: u32, message: &str| EngineAnswer::Refused {
        code,
        message: message.to_string(),
    };
    let start = statement.find(call).expect("the call is in the statement");
    let near = |at: usize| {
        format!(
            "You have an error in your SQL syntax; check the manual that corresponds to \
             your MySQL server version for the right syntax to use near '{}' at line 1",
            &statement[at..]
        )
    };
    match verdict {
        Verdict::Ok => EngineAnswer::Accepted { plan: Vec::new() },
        Verdict::Count => refuse(1582, "Incorrect parameter count in the call"),
        Verdict::Kind => refuse(1064, &near(start + call.find('(').expect("(") + 1)),
        Verdict::Form => refuse(1064, &near(start + call.len())),
        Verdict::Syntax => refuse(1064, &near(start)),
        Verdict::Undefined => refuse(1128, "Function does not exist"),
        Verdict::Unsupported => refuse(1706, message.expect("a message")),
        Verdict::Unclear if filler_index == 0 => {
            refuse(1582, "Incorrect parameter count")
        }
        Verdict::Unclear => refuse(1064, &near(start + call.len())),
    }
}

/// Answers that give the recorded facts. The engine's messages of `not_supported` go to
/// the first unsupported count of their place, or else to one kind of argument of its
/// first accepted count.
fn answer_like(measured: &MeasuredFunction) -> Vec<ProbeOutcome> {
    let mut messages: BTreeMap<(&str, usize, usize), String> = BTreeMap::new();
    for refusal in &measured.not_supported {
        let (key, message) = refusal.split_once(": ").expect("place: message");
        let place = Place::ALL
            .into_iter()
            .find(|place| place.key() == key)
            .expect("a place");
        let verdicts = measured.verdicts(place);
        let unsupported = verdicts.iter().find(|(_, v)| **v == Verdict::Unsupported);
        let accepted = verdicts
            .iter()
            .find(|(count, v)| **count > 0 && **v == Verdict::Ok);
        let (count, fillers) = match (unsupported, accepted) {
            (Some((count, _)), _) => (*count, 0..Filler::for_count(*count).len()),
            (None, Some((count, _))) => (*count, 1..2),
            _ => panic!("no place for {refusal}"),
        };
        for filler in fillers {
            messages.insert((key, count, filler), message.to_string());
        }
    }
    let mut outcomes = Vec::new();
    for place in Place::ALL {
        for (count, verdict) in measured.verdicts(place) {
            for (index, filler) in Filler::for_count(*count).iter().enumerate() {
                let form = ProbeForm::Call {
                    place,
                    count: *count,
                    filler: *filler,
                };
                let statement = write_probe(&measured.name, form).statement;
                let call_start = statement.find(&measured.name).expect("name");
                let call_end = match place {
                    Place::Plain => statement.len() - ") is null".len(),
                    _ => statement.find(" over (").expect("over"),
                };
                let call = &statement[call_start..call_end];
                let message = messages.get(&(place.key(), *count, index));
                let verdict = match message {
                    Some(_) => Verdict::Unsupported,
                    None => *verdict,
                };
                let answer = answer_verdict(
                    verdict,
                    &statement,
                    call,
                    index,
                    message.map(String::as_str),
                );
                outcomes.push(ProbeOutcome { form, answer });
            }
        }
    }
    let bare = match measured.bare {
        BareVerdict::Ok => EngineAnswer::Accepted { plan: Vec::new() },
        BareVerdict::Refused => EngineAnswer::Refused {
            code: 1054,
            message: "Unknown column".to_string(),
        },
    };
    outcomes.push(ProbeOutcome {
        form: ProbeForm::Bare,
        answer: bare,
    });
    // The script did not record its plans: one line that groups when it saw grouping.
    let plan_line = match measured.aggregate {
        true => "Aggregate local",
        false => "Project [...]",
    };
    for count in COUNTS_TRIED.into_iter().filter(|count| *count > 0) {
        for filler in Filler::PLANS {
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

#[test]
fn probe_outcomes_become_the_measured_facts() {
    let measured = read_measured_file();
    for name in ["now", "median", "cume_dist", "lag", "json_build_object"] {
        let expected = measured
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("measured");
        let facts = read_probe_outcomes(name, &answer_like(expected));
        assert_eq!(&facts, expected, "{name}");
    }
}

#[test]
fn a_missing_outcome_is_unclear() {
    let facts = read_probe_outcomes("abs", &[]);
    assert!(
        facts
            .plain
            .values()
            .all(|verdict| *verdict == Verdict::Unclear)
    );
    assert_eq!(facts.bare, BareVerdict::Refused);
    assert!(!facts.aggregate);
}

const LIVE_COMMAND: &str = "server/scripts/fixture-warehouse.sh run --as ro -- cargo test -p s2-functions every_function_was_measured_on_the_engine -- --ignored";
const NAMES_PER_BATCH: usize = 25;
const CLIENTS: usize = 3;
const NAMES_LISTED: usize = 40;
/// Precedes every statement, so that the client's output can be told apart per statement.
const PROBE_MARK: &str = "@@probe ";
/// The client's own failures to reach or keep the server; the engine's refusals have
/// other codes.
const CLIENT_ERRORS: [u32; 4] = [2002, 2003, 2006, 2013];

/// What `fixture-warehouse.sh run` sets. The container's own client connects to its own
/// server, so the host and port are not used.
struct LiveEnvironment {
    container: String,
    user: String,
    password: String,
    database: String,
}

fn read_live_environment(
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<LiveEnvironment, String> {
    let get = |name: &str| {
        lookup(name).ok_or_else(|| format!("{name} is not set: run {LIVE_COMMAND}"))
    };
    if get("DBT_S2_LIVE_TESTS")? != "1" {
        return Err(format!("DBT_S2_LIVE_TESTS is not 1: run {LIVE_COMMAND}"));
    }
    Ok(LiveEnvironment {
        container: lookup("SINGLESTORE_CONTAINER").unwrap_or("singlestore".to_string()),
        user: get("SINGLESTORE_USER")?,
        password: get("SINGLESTORE_PASS")?,
        database: get("SINGLESTORE_DB")?,
    })
}

/// One answer per statement of a script that put a mark line before each statement line:
/// results follow their mark on stdout, refusals are named on stderr by the script's line.
fn read_client_output(
    stdout: &str,
    stderr: &str,
    count: usize,
) -> Result<Vec<EngineAnswer>, String> {
    let mut plans: Vec<Option<Vec<String>>> = vec![None; count];
    let mut current = None;
    for line in stdout.lines() {
        if let Some(index) = line.strip_prefix(PROBE_MARK) {
            let index: usize = index.parse().map_err(|_| format!("mark {line:?}"))?;
            let plan = plans
                .get_mut(index)
                .ok_or(format!("mark {index} of {count} statements"))?;
            *plan = Some(Vec::new());
            current = Some(index);
        } else if let Some(plan) = current.and_then(|index| plans[index].as_mut()) {
            plan.push(line.to_string());
        }
    }
    let mut refusals: BTreeMap<usize, (u32, String)> = BTreeMap::new();
    for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
        let parsed = line
            .strip_prefix("ERROR ")
            .and_then(|rest| rest.split_once(' '))
            .and_then(|(code, rest)| Some((code.parse::<u32>().ok()?, rest)))
            .and_then(|(code, rest)| Some((code, rest.split_once(") at line ")?.1)))
            .and_then(|(code, rest)| {
                let (at, message) = rest.split_once(": ")?;
                Some((code, at.parse::<usize>().ok()?, message))
            });
        let Some((code, at, message)) = parsed else {
            return Err(format!("the client said: {line}"));
        };
        if CLIENT_ERRORS.contains(&code) {
            return Err(format!("the client failed at line {at}: {code} {message}"));
        }
        let statement = at
            .checked_sub(2)
            .filter(|at| at % 2 == 0 && at / 2 < count)
            .map(|at| at / 2)
            .ok_or_else(|| format!("an error at line {at}: {code} {message}"))?;
        refusals.insert(statement, (code, message.to_string()));
    }
    plans
        .into_iter()
        .enumerate()
        .map(|(index, plan)| match (plan, refusals.remove(&index)) {
            (None, _) => Err(format!("statement {index} was never reached")),
            (Some(_), Some((code, message))) => {
                Ok(EngineAnswer::Refused { code, message })
            }
            (Some(plan), None) if plan.is_empty() => Err(format!(
                "statement {index} has neither a plan nor a refusal"
            )),
            (Some(plan), None) => Ok(EngineAnswer::Accepted { plan }),
        })
        .collect()
}

/// Sends constant selects through the container's client, which goes on after a refusal.
fn send_statements(
    environment: &LiveEnvironment,
    statements: &[&str],
) -> Vec<EngineAnswer> {
    let mut script = String::new();
    for (index, statement) in statements.iter().enumerate() {
        assert!(
            statement.starts_with("select ")
                || statement.starts_with("explain select "),
            "{statement}"
        );
        assert!(!statement.contains(['\n', ';']), "{statement}");
        script.push_str(&format!("select '{PROBE_MARK}{index}';\n{statement};\n"));
    }
    let mut client = Command::new("docker")
        .args([
            "exec",
            "-i",
            "-e",
            "MYSQL_PWD",
            &environment.container,
            "singlestore",
        ])
        .arg(format!("-u{}", environment.user))
        .args(["--force", "-N", "-B", &environment.database])
        .env("MYSQL_PWD", &environment.password)
        .env_remove("SINGLESTORE_PASS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("docker starts");
    let mut stdin = client.stdin.take().expect("stdin is piped");
    let output = std::thread::scope(|scope| {
        scope.spawn(move || stdin.write_all(script.as_bytes()));
        client.wait_with_output().expect("the client ends")
    });
    let stderr: String = String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| !line.contains("getopt") && !line.contains("Using a password"))
        .map(|line| format!("{line}\n"))
        .collect();
    let stdout = String::from_utf8_lossy(&output.stdout);
    read_client_output(&stdout, &stderr, statements.len())
        .unwrap_or_else(|reason| panic!("{reason} (client {})", output.status))
}

fn read_engine_version(environment: &LiveEnvironment) -> String {
    match send_statements(environment, &["select @@memsql_version"]).as_slice() {
        [EngineAnswer::Accepted { plan }] => plan.join(" "),
        answers => format!("{answers:?}"),
    }
}

fn measure_batch(
    environment: &LiveEnvironment,
    names: &[&str],
) -> Vec<MeasuredFunction> {
    let planned: Vec<(&str, Vec<Probe>)> = names
        .iter()
        .map(|name| (*name, plan_probes(name)))
        .collect();
    let statements: Vec<&str> = planned
        .iter()
        .flat_map(|(_, probes)| probes.iter().map(|probe| probe.statement.as_str()))
        .collect();
    let mut answers = send_statements(environment, &statements).into_iter();
    planned
        .iter()
        .map(|(name, probes)| {
            let outcomes: Vec<ProbeOutcome> = probes
                .iter()
                .zip(answers.by_ref())
                .map(|(probe, answer)| ProbeOutcome {
                    form: probe.form,
                    answer,
                })
                .collect();
            read_probe_outcomes(name, &outcomes)
        })
        .collect()
}

/// What the engine says now about each name, in the order given.
fn measure_functions(
    environment: &LiveEnvironment,
    names: &[&str],
) -> Vec<MeasuredFunction> {
    std::thread::scope(|scope| {
        let workers: Vec<_> = names
            .chunks(names.len().div_ceil(CLIENTS).max(1))
            .map(|share| {
                scope.spawn(|| {
                    share
                        .chunks(NAMES_PER_BATCH)
                        .flat_map(|batch| measure_batch(environment, batch))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    })
}

fn describe_verdicts(
    place: &str,
    recorded: &BTreeMap<usize, Verdict>,
    now: &BTreeMap<usize, Verdict>,
) -> Vec<String> {
    let counts: BTreeSet<usize> = recorded.keys().chain(now.keys()).copied().collect();
    let name = |verdict: Option<&Verdict>| {
        verdict.map_or("none".to_string(), |verdict| {
            format!("{verdict:?}").to_lowercase()
        })
    };
    counts
        .into_iter()
        .filter(|count| recorded.get(count) != now.get(count))
        .map(|count| {
            format!(
                "{place} {count}: recorded {}, now {}",
                name(recorded.get(&count)),
                name(now.get(&count))
            )
        })
        .collect()
}

fn describe_differences(
    recorded: &MeasuredFunction,
    now: &MeasuredFunction,
) -> Vec<String> {
    let mut differences = Vec::new();
    for place in Place::ALL {
        differences.extend(describe_verdicts(
            place.key(),
            recorded.verdicts(place),
            now.verdicts(place),
        ));
    }
    if recorded.bare != now.bare {
        differences.push(format!(
            "bare: recorded {:?}, now {:?}",
            recorded.bare, now.bare
        ));
    }
    if recorded.aggregate != now.aggregate {
        differences.push(format!(
            "aggregate: recorded {}, now {}",
            recorded.aggregate, now.aggregate
        ));
    }
    if recorded.not_supported != now.not_supported {
        differences.push(format!(
            "not_supported: recorded {:?}, now {:?}",
            recorded.not_supported, now.not_supported
        ));
    }
    differences
}

/// The names whose facts differ, at most `NAMES_LISTED` of them; `None` when none does.
fn write_differences_message(
    recorded: &[MeasuredFunction],
    now: &[MeasuredFunction],
) -> Option<String> {
    let differing: Vec<String> = recorded
        .iter()
        .zip(now)
        .filter_map(|(recorded, now)| {
            let differences = describe_differences(recorded, now);
            (!differences.is_empty())
                .then(|| format!("{}: {}", recorded.name, differences.join("; ")))
        })
        .collect();
    if differing.is_empty() {
        return None;
    }
    let mut message = format!(
        "{} of {} functions differ from the recorded facts:",
        differing.len(),
        recorded.len()
    );
    for line in differing.iter().take(NAMES_LISTED) {
        message.push_str(&format!("\n  {line}"));
    }
    if differing.len() > NAMES_LISTED {
        message.push_str(&format!("\n  and {} more", differing.len() - NAMES_LISTED));
    }
    Some(message)
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run --as ro -- cargo test -p s2-functions every_function_was_measured_on_the_engine -- --ignored"]
fn every_function_was_measured_on_the_engine() {
    let environment = read_live_environment(|name| std::env::var(name).ok())
        .unwrap_or_else(|reason| panic!("{reason}"));
    let recorded = read_measured_file();
    let names: Vec<&str> = recorded
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect();
    let now = measure_functions(&environment, &names);
    if let Some(message) = write_differences_message(&recorded.functions, &now) {
        let version = read_engine_version(&environment);
        panic!(
            "engine now {version}, recorded on {}\n{message}",
            recorded.engine
        );
    }
}

#[test]
fn client_output_is_read_as_one_answer_per_statement() {
    let stdout =
        "@@probe 0\nProject [ABS(1) IS NULL]\nTableScan t\n@@probe 1\n@@probe 2\n";
    let stderr = "\
ERROR 1064 (42000) at line 4: You have an error in your SQL syntax; near ') over (x)' at line 1
ERROR 2748 (HY000) at line 6: Incorrect parameters in the BSON_BUILD_OBJECT call.
";
    let refuse = |code: u32, message: &str| EngineAnswer::Refused {
        code,
        message: message.to_string(),
    };
    assert_eq!(
        read_client_output(stdout, stderr, 3),
        Ok(vec![
            EngineAnswer::Accepted {
                plan: vec![
                    "Project [ABS(1) IS NULL]".to_string(),
                    "TableScan t".to_string()
                ]
            },
            refuse(
                1064,
                "You have an error in your SQL syntax; near ') over (x)' at line 1"
            ),
            refuse(2748, "Incorrect parameters in the BSON_BUILD_OBJECT call."),
        ])
    );
}

#[test]
fn a_client_that_failed_gives_no_answers() {
    let one_plan = "@@probe 0\nProject []\n";
    let cases = [
        (
            one_plan,
            "ERROR 2013 (HY000) at line 2: Lost connection\n",
            1,
            "2013",
        ),
        (
            one_plan,
            "ERROR 1045 (28000): Access denied for user\n",
            1,
            "the client said",
        ),
        (one_plan, "", 2, "statement 1 was never reached"),
        ("@@probe 0\n", "", 1, "neither a plan nor a refusal"),
        (
            one_plan,
            "ERROR 1064 (42000) at line 1: a mark\n",
            1,
            "an error at line 1",
        ),
        (
            one_plan,
            "ERROR 1064 (42000) at line 4: no statement\n",
            1,
            "an error at line 4",
        ),
    ];
    for (stdout, stderr, count, reason) in cases {
        let error = read_client_output(stdout, stderr, count).expect_err(reason);
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn a_missing_live_environment_names_the_command() {
    let lookup_except = |skipped: &'static str, live_tests: &'static str| {
        move |name: &str| match name {
            _ if name == skipped => None,
            "DBT_S2_LIVE_TESTS" => Some(live_tests.to_string()),
            _ => Some("x".to_string()),
        }
    };
    assert!(read_live_environment(lookup_except("", "1")).is_ok());
    let names = [
        "DBT_S2_LIVE_TESTS",
        "SINGLESTORE_USER",
        "SINGLESTORE_PASS",
        "SINGLESTORE_DB",
    ];
    for missing in names {
        let error = read_live_environment(lookup_except(missing, "1")).err();
        let error = error.expect("refused");
        assert!(
            error.contains(missing) && error.contains(LIVE_COMMAND),
            "{error}"
        );
    }
    let error = read_live_environment(lookup_except("", "0")).err();
    assert!(error.expect("refused").contains(LIVE_COMMAND));
}

#[test]
fn differing_facts_are_named_with_both_answers_and_at_most_forty_names() {
    let recorded = read_measured_file().functions;
    assert_eq!(write_differences_message(&recorded, &recorded), None);
    let mut now = recorded.clone();
    now[0].plain.insert(1, Verdict::Count);
    now[0].aggregate = !now[0].aggregate;
    assert_eq!(
        write_differences_message(&recorded, &now).as_deref(),
        Some(
            "1 of 379 functions differ from the recorded facts:\n  abs: plain 1: \
             recorded ok, now count; aggregate: recorded false, now true"
        )
    );
    for function in &mut now[..50] {
        function.bare = BareVerdict::Ok;
    }
    let message = write_differences_message(&recorded, &now).expect("differ");
    assert_eq!(message.lines().count(), 1 + NAMES_LISTED + 1);
    assert!(message.starts_with("50 of 379"), "{message}");
    assert!(message.ends_with("and 10 more"), "{message}");
}

#[test]
fn how_many_arguments_a_function_takes_is_a_phrase() {
    let how_many = |name: &str| describe_how_many(function(name));
    assert_eq!(how_many("sum"), "1 argument");
    assert_eq!(how_many("nullif"), "2 arguments");
    assert_eq!(how_many("substring"), "2 or 3 arguments");
    assert_eq!(how_many("row_number"), "no arguments");
    assert_eq!(
        describe_counts(function("nullif")),
        format!("Takes 2 arguments (measured on {}).", measured_on())
    );
}
