//! The edits that write what a person typed, and what stays as it was.

use super::*;

/// One way an entry writes a description, as lines: `{p}` is the indent of the key, `{q}`
/// the indent two columns in.
fn fill(form: &str, indent: usize) -> String {
    form.replace("{p}", &" ".repeat(indent))
        .replace("{q}", &" ".repeat(indent + 2))
}

const FORMS: &[(&str, &str)] = &[
    ("{p}description: old text\n", "plain"),
    ("{p}description: old text # why\n", "plain with a comment"),
    ("{p}description: 'old ''text'''\n", "single quotes"),
    (
        "{p}description: \"old \\\"text\\\"\" # why\n",
        "double quotes",
    ),
    (
        "{p}description: |\n{q}old text\n{q}two lines\n",
        "a literal block",
    ),
    (
        "{p}description: >- # why\n{q}old text\n{q}two lines\n",
        "a folded block",
    ),
    (
        "{p}description: old\n{q}text over lines\n",
        "a plain value over lines",
    ),
    (
        "{p}description:\n{q}old text below\n",
        "a value below its key",
    ),
    ("{p}description:\n", "an empty value"),
    (
        "{p}description: # none yet\n",
        "an empty value with a comment",
    ),
    ("", "no key"),
];

/// A text for each form, and the lines a form that reads back as it is writes.
#[test]
fn a_description_is_replaced_over_its_whole_value_in_every_form_it_was_written() {
    for (form, name) in FORMS {
        let yaml = entry_with(&fill(form, 4), &fill(form, 8));
        let vault = described(&yaml);
        let typed = wanted(Some("new text"), &[("a", "new text")]);
        let changes = plan(&vault, "described", &typed)
            .unwrap_or_else(|refusal| panic!("{name}: {}", describe_refusal(&refusal)));
        let text = after(&vault, &changes, DESCRIBED);
        let comment = match form.contains("# why") {
            true => " # why",
            false => "",
        };
        let none_yet = match form.contains("# none yet") {
            true => " # none yet",
            false => "",
        };
        let below = form.contains("old text below");
        let line = |pad: usize| match below {
            true => format!("{0}description:\n{0}  new text\n", " ".repeat(pad)),
            false => format!(
                "{}description: new text{comment}{none_yet}\n",
                " ".repeat(pad)
            ),
        };
        assert_eq!(text, entry_with(&line(4), &line(8)), "{name}");
        let (model, columns) = oracle_of(&text, "described");
        assert_eq!(model.as_deref(), Some("new text"), "{name}");
        assert_eq!(columns[0].1.as_deref(), Some("new text"), "{name}");
    }
}

#[test]
fn a_description_over_several_lines_is_a_block_at_the_indent_two_in_from_its_key() {
    let typed = wanted(Some("one\n\ntwo"), &[("a", "first\n  indented\nlast")]);
    for (form, name) in FORMS {
        let yaml = entry_with(&fill(form, 4), &fill(form, 8));
        let vault = described(&yaml);
        let changes = plan(&vault, "described", &typed).unwrap();
        let text = after(&vault, &changes, DESCRIBED);
        let header = |comment: &str| format!("|-{comment}");
        let comment = match (form.contains("# why"), form.contains("# none yet")) {
            (true, _) => " # why",
            (_, true) => " # none yet",
            _ => "",
        };
        let below = form.contains("old text below");
        let expected = match below {
            true => entry_with(
                "    description:\n      \"one\\n\\ntwo\"\n",
                "        description:\n          \"first\\n  indented\\nlast\"\n",
            ),
            false => entry_with(
                &format!(
                    "    description: {}\n      one\n\n      two\n",
                    header(comment)
                ),
                &format!(
                    "        description: {}\n          first\n            indented\n          last\n",
                    header(comment)
                ),
            ),
        };
        assert_eq!(text, expected, "{name}");
        let (model, columns) = oracle_of(&text, "described");
        assert_eq!(model.as_deref(), Some("one\n\ntwo"), "{name}");
        assert_eq!(
            columns[0].1.as_deref(),
            Some("first\n  indented\nlast"),
            "{name}"
        );
    }
}

#[test]
fn a_missing_key_is_added_after_the_name_line_at_the_indent_of_the_keys() {
    let yaml = entry_with("", "");
    let vault = described(&yaml);
    let typed = wanted(
        Some("The model."),
        &[("a", "Column a."), ("b", "Column b.")],
    );
    let changes = plan(&vault, "described", &typed).unwrap();
    assert_eq!(changes.title, "Describe described in described.yml");
    let text = after(&vault, &changes, DESCRIBED);
    assert_eq!(
        text,
        "version: 2\n\nmodels:\n  - name: described\n    description: The model.\n    config:\n      materialized: view\n    columns:\n      - name: a\n        description: Column a.\n        data_type: int\n      - name: b\n        description: Column b.\n      - name: c\n"
    );
    let multi = wanted(Some("one\ntwo"), &[]);
    let text = after(
        &vault,
        &plan(&vault, "described", &multi).unwrap(),
        DESCRIBED,
    );
    assert!(
        text.contains("  - name: described\n    description: |-\n      one\n      two\n    config:"),
        "{text}"
    );
}

#[test]
fn a_description_is_cleared_with_empty_quotes_and_never_added_as_empty() {
    let yaml = entry_with("    description: old\n", "        description: old\n");
    let vault = described(&yaml);
    let changes = plan(
        &vault,
        "described",
        &wanted(Some(""), &[("a", ""), ("b", "")]),
    )
    .unwrap();
    let text = after(&vault, &changes, DESCRIBED);
    assert_eq!(
        text,
        entry_with("    description: \"\"\n", "        description: \"\"\n")
    );
    // `b` has no key: nothing is written for it.
    assert_eq!(changes.edits.len(), 2);
    let none = entry_with("", "");
    let vault = described(&none);
    let changes = plan(&vault, "described", &wanted(Some(""), &[("a", "")])).unwrap();
    assert!(changes.edits.is_empty() && changes.new_files.is_empty());
}

/// Descriptions that YAML would read as something else, or that a line could not hold.
const AWKWARD: &[&str] = &[
    "plain text",
    "yes",
    "No",
    "null",
    "~",
    "true",
    "- x",
    "a: b",
    "# x",
    " leading",
    "trailing ",
    "  both  ",
    "\"quoted\"",
    "'single'",
    "it's \"both\"",
    "back\\slash",
    "tab\there",
    "ends with colon:",
    "x #y",
    "123",
    "1.5",
    "0x1f",
    "inf",
    "2024-01-01",
    "é ü ✓ 😀",
    "\u{2028}line separator",
    "*bold* first",
    "&anchor",
    "!tag",
    "%percent",
    "[a, b]",
    "{a: b}",
    "| pipe",
    "> fold",
    "line one\nline two",
    "line one\n\nline three",
    "a\n  indented\nb",
    "trailing line break\n",
    "\nleading line break",
    "two  \nspaces at the end",
    "- not\n- a list",
    "key: value\nother: value",
    "# not\n# a comment",
    "",
];

#[test]
fn what_was_typed_reads_back_exactly_and_no_other_line_of_the_file_moves() {
    for (form, name) in FORMS {
        let yaml = entry_with(&fill(form, 4), &fill(form, 8));
        let vault = described(&yaml);
        for text in AWKWARD {
            let typed = wanted(Some(text), &[("a", text)]);
            let changes = plan(&vault, "described", &typed).unwrap_or_else(|refusal| {
                panic!("{name}, {text:?}: {}", describe_refusal(&refusal))
            });
            let written = after(&vault, &changes, DESCRIBED);
            let found = read_after(&vault, "described", DESCRIBED, &written);
            assert_eq!(
                found.description.text, *text,
                "{name}, {text:?}:\n{written}"
            );
            assert_eq!(found.columns[0].description.text, *text, "{name}, {text:?}");
            assert!(!found.description.read_only, "{name}, {text:?}");
            let (model, columns) = oracle_of(&written, "described");
            assert_eq!(
                model.unwrap_or_default(),
                *text,
                "the oracle, {name}, {text:?}:\n{written}"
            );
            assert_eq!(
                columns[0].1.clone().unwrap_or_default(),
                *text,
                "{name}, {text:?}"
            );
            assert_eq!(
                without_descriptions(&written),
                without_descriptions(&yaml),
                "{name}, {text:?}"
            );
            assert_only_values_were_touched(
                &yaml,
                &changes.edits,
                &format!("{name}, {text:?}"),
            );
        }
    }
}

/// Texts made of what YAML cares about, from a fixed seed: the same every run.
fn odd_texts(count: usize) -> Vec<String> {
    const PARTS: &[&str] = &[
        " ", " ", "\n", "\n", "\t", ":", ": ", " #", "#", "-", "- ", "\"", "'", "\\",
        "&", "*", "!", "|", ">", "{", "}", "[", "]", ",", "%", "@", "`", "?", "~", ".",
        "a", "b", "word", "yes", "null", "1", "é", "\u{2028}", "\u{a0}", "{{", "---",
    ];
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    (0..count)
        .map(|_| {
            let length = (next() % 14) as usize;
            let text: String = (0..length)
                .map(|_| PARTS[(next() % PARTS.len() as u64) as usize])
                .collect();
            // A text with `{{` or `{%` is Jinja: dbt reads it as a call, and it is read only.
            let mut text = text;
            while text.contains("{{") || text.contains("{%") {
                text = text.replace("{{", "{ ").replace("{%", "{ ");
            }
            text
        })
        .collect()
}

#[test]
fn two_thousand_odd_texts_read_back_as_typed_through_every_reader() {
    let forms = [
        "",
        "{p}description: old\n",
        "{p}description: |\n{q}old\n{q}block\n",
        "{p}description: \"old\"\n",
    ];
    for form in forms {
        let yaml = entry_with(&fill(form, 4), &fill(form, 8));
        let vault = described(&yaml);
        for text in odd_texts(500) {
            let typed = wanted(Some(&text), &[("a", &text)]);
            let changes = plan(&vault, "described", &typed).unwrap();
            let written = after(&vault, &changes, DESCRIBED);
            let found = read_after(&vault, "described", DESCRIBED, &written);
            assert_eq!(
                found.description.text, text,
                "{form:?}, {text:?}:\n{written}"
            );
            assert_eq!(
                found.columns[0].description.text, text,
                "{form:?}, {text:?}"
            );
            let (model, columns) = oracle_of(&written, "described");
            assert_eq!(
                model.unwrap_or_default(),
                text,
                "oracle, {form:?}, {text:?}:\n{written}"
            );
            assert_eq!(
                columns[0].1.clone().unwrap_or_default(),
                text,
                "oracle, {form:?}, {text:?}"
            );
            assert_eq!(
                without_descriptions(&written),
                without_descriptions(&yaml),
                "{form:?}, {text:?}"
            );
            // Saving it again changes nothing.
            let again = Edited {
                vault: &vault,
                files: BTreeMap::from([(PathBuf::from(DESCRIBED), written.clone())]),
            };
            let world = World {
                files: &again,
                ..vault.world()
            };
            let planned =
                plan_describe(&world, &model_id("described"), &typed).unwrap();
            assert!(planned.edits.is_empty(), "{form:?}, {text:?}");
        }
    }
}

/// Each edit puts whole lines before a line, or stands right after a `description:` key.
fn assert_only_values_were_touched(before: &str, edits: &[Edit], what: &str) {
    for edit in edits {
        let line_start = before[..edit.span.start].rfind('\n').map_or(0, |at| at + 1);
        let on_the_line = &before[line_start..edit.span.start];
        match edit.span.is_empty() && on_the_line.is_empty() {
            true => assert!(
                edit.text.trim_start().starts_with("description:")
                    && edit.text.ends_with('\n'),
                "{what}: {:?}",
                edit.text
            ),
            false => {
                let previous = before[..line_start]
                    .trim_end()
                    .lines()
                    .last()
                    .unwrap_or_default();
                let key_before = match on_the_line.trim().is_empty() {
                    true => previous,
                    false => on_the_line,
                };
                assert!(
                    key_before.trim().ends_with("description:"),
                    "{what}: the edit starts after {key_before:?}"
                );
                let next = before[edit.span.end..].chars().next();
                assert!(
                    matches!(next, None | Some('\n' | ' ' | '\t')),
                    "{what}: the edit ends before {next:?}"
                );
            }
        }
    }
}

#[test]
fn a_column_the_entry_does_not_list_is_added_with_its_description() {
    // `b` and `c` are listed; add one the model returns and the entry lacks.
    let yaml = "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n        description: first\n";
    let vault = described(yaml);
    let typed = wanted(
        None,
        &[("c", "The third."), ("B", "The second."), ("a", "first")],
    );
    let changes =
        plan_descriptions(&vault.world(), &model_id("described"), &typed).unwrap();
    assert_eq!(changes.written, 2);
    let text = after(&vault, &changes.changes, DESCRIBED);
    assert_eq!(
        text,
        "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n        description: first\n      - name: b\n        description: The second.\n      - name: c\n        description: The third.\n"
    );
}

#[test]
fn a_column_is_added_where_the_entry_has_no_columns_key_or_an_empty_one() {
    for (yaml, expected) in [
        (
            "version: 2\n\nmodels:\n  - name: described\n    config:\n      materialized: view\n",
            "version: 2\n\nmodels:\n  - name: described\n    config:\n      materialized: view\n    columns:\n      - name: a\n        description: The key.\n",
        ),
        (
            "version: 2\n\nmodels:\n  - name: described\n    columns: []\n    config:\n      materialized: view\n",
            "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n        description: The key.\n    config:\n      materialized: view\n",
        ),
        (
            "version: 2\n\nmodels:\n  - name: described\n    columns:\n",
            "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n        description: The key.\n",
        ),
    ] {
        let vault = described(yaml);
        let changes =
            plan(&vault, "described", &wanted(None, &[("a", "The key.")])).unwrap();
        assert_eq!(after(&vault, &changes, DESCRIBED), expected, "{yaml}");
    }
}

#[test]
fn a_new_column_is_written_as_the_entry_writes_its_columns() {
    let yaml = "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n        description: one\n        data_type: int\n";
    let vault = described(yaml);
    let changes =
        plan(&vault, "described", &wanted(None, &[("b", "two\nlines")])).unwrap();
    let text = after(&vault, &changes, DESCRIBED);
    assert!(
        text.ends_with("      - name: b\n        description: |-\n          two\n          lines\n        data_type: varchar(40)\n"),
        "{text}"
    );
}

#[test]
fn a_model_without_an_entry_gets_the_entry_of_its_golden_with_what_was_typed() {
    let vault = Vault::rename_vault();
    let typed = wanted(
        Some("One row per customer."),
        &[("customer_bk", "The customer number.")],
    );
    let changes =
        plan_descriptions(&vault.world(), &model_id("customer_keys"), &typed).unwrap();
    assert_eq!(changes.written, 2);
    let changes = changes.changes;
    assert_eq!(changes.title, golden("describe", 0).lines().nth(1).unwrap());
    assert_eq!(changes.new_files.len(), 1);
    assert_eq!(
        changes.new_files[0].path,
        Path::new("models/marts/customer_keys.yml")
    );
    assert_eq!(changes.new_files[0].text.trim_end(), golden("describe", 3));
    assert!(changes.edits.is_empty());
}

#[test]
fn a_model_without_an_entry_gets_it_at_the_end_of_the_one_list_of_its_folder() {
    let vault = Vault::rename_vault().without_files(&["models/marts/marts.yml"]);
    let typed = wanted(
        None,
        &[("hub_customer_hkey", "The key.\nOne per customer.")],
    );
    let changes = plan(&vault, "customer_keys", &typed).unwrap();
    assert!(changes.new_files.is_empty());
    assert_eq!(changes.title, golden("describe", 0).lines().nth(2).unwrap());
    let file = "models/marts/customers_current.yml";
    let text = after(&vault, &changes, file);
    assert!(
        text.ends_with("  - name: customer_keys\n    description: \"\"\n    columns:\n      - name: hub_customer_hkey\n        description: |-\n          The key.\n          One per customer.\n      - name: customer_bk\n        description: \"\"\n"),
        "{text}"
    );
    let (_, columns) = oracle_of(&text, "customer_keys");
    assert_eq!(columns[0].1.as_deref(), Some("The key.\nOne per customer."));
    assert_eq!(columns[1].1.as_deref(), Some(""));
}

#[test]
fn a_model_without_an_entry_and_nothing_typed_gets_no_entry() {
    let vault = Vault::rename_vault();
    let changes = plan(
        &vault,
        "customer_keys",
        &wanted(Some(""), &[("customer_bk", "")]),
    )
    .unwrap();
    assert!(changes.edits.is_empty() && changes.new_files.is_empty());
    let changes = plan(&vault, "customer_keys", &Descriptions::default()).unwrap();
    assert!(changes.edits.is_empty() && changes.new_files.is_empty());
}

#[test]
fn a_list_of_models_written_as_an_empty_list_gets_the_entry_in_its_place() {
    let vault = Vault::rename_vault()
        .without_files(&[
            "models/marts/marts.yml",
            "models/marts/customers_current.yml",
        ])
        .with_files(&[("models/marts/list.yml", "version: 2\n\nmodels: []\n")]);
    let changes = plan(&vault, "customer_keys", &wanted(Some("Keys."), &[])).unwrap();
    let text = after(&vault, &changes, "models/marts/list.yml");
    assert!(
        text.starts_with(
            "version: 2\n\nmodels:\n  - name: customer_keys\n    description: Keys.\n"
        ),
        "{text}"
    );
    assert!(!text.contains("[]"), "{text}");
}

#[test]
fn several_changes_in_one_file_are_edits_that_do_not_overlap() {
    let yaml = entry_with("    description: old # note\n", "");
    let vault = described(&yaml);
    let typed = wanted(
        Some("one\ntwo"),
        &[
            ("c", "added last"),
            ("a", "added to a"),
            ("b", "added to b"),
        ],
    );
    let changes = plan(&vault, "described", &typed).unwrap();
    let mut spans: Vec<_> = changes
        .edits
        .iter()
        .map(|edit| (edit.span.start, edit.span.end))
        .collect();
    let before = spans.clone();
    spans.sort();
    assert_eq!(spans, before, "in the order of the file");
    assert!(
        spans.windows(2).all(|pair| pair[0].1 <= pair[1].0),
        "{spans:?}"
    );
    let text = after(&vault, &changes, DESCRIBED);
    let (model, columns) = oracle_of(&text, "described");
    assert_eq!(model.as_deref(), Some("one\ntwo"));
    let columns: Vec<_> = columns
        .into_iter()
        .map(|(name, text)| (name, text.unwrap()))
        .collect();
    assert_eq!(
        columns,
        [
            ("a".to_string(), "added to a".to_string()),
            ("b".to_string(), "added to b".to_string()),
            ("c".to_string(), "added last".to_string())
        ]
    );
}

#[test]
fn a_description_added_to_the_last_column_and_a_new_column_keep_their_order() {
    let yaml =
        "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n";
    let vault = described(yaml);
    let changes = plan(
        &vault,
        "described",
        &wanted(None, &[("a", "Own."), ("b", "Next.")]),
    )
    .unwrap();
    assert_eq!(
        after(&vault, &changes, DESCRIBED),
        "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n        description: Own.\n      - name: b\n        description: Next.\n"
    );
}

#[test]
fn a_file_with_windows_line_ends_keeps_them_in_what_is_written() {
    let yaml = entry_with("    description: old\n", "        description: old\n")
        .replace('\n', "\r\n");
    let vault = described(&yaml);
    let typed = wanted(
        Some("one\ntwo"),
        &[("a", "new"), ("b", "added\nlines"), ("c", "x")],
    );
    let changes = plan(&vault, "described", &typed).unwrap();
    let text = after(&vault, &changes, DESCRIBED);
    assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");
    assert!(
        text.contains("    description: |-\r\n      one\r\n      two\r\n    config:"),
        "{text:?}"
    );
    assert!(text.contains("        description: new\r\n"), "{text:?}");
    let found = read_after(&vault, "described", DESCRIBED, &text);
    assert_eq!(found.description.text, "one\ntwo");
    assert_eq!(found.columns[1].description.text, "added\nlines");
}

#[test]
fn a_file_with_a_byte_order_mark_keeps_it_and_the_text_around_what_is_written() {
    let yaml = format!("\u{feff}{}", entry_with("    description: old\n", ""));
    let vault = described(&yaml);
    let changes =
        plan(&vault, "described", &wanted(Some("new"), &[("a", "added")])).unwrap();
    let text = after(&vault, &changes, DESCRIBED);
    assert!(text.starts_with("\u{feff}version: 2\n"), "{text:?}");
    assert!(text.contains("    description: new\n"), "{text:?}");
    let models_first =
        "\u{feff}models:\n  - name: described\n    columns:\n      - name: a\n";
    let vault = described(models_first);
    let changes = plan(&vault, "described", &wanted(Some("Found."), &[])).unwrap();
    let text = after(&vault, &changes, DESCRIBED);
    assert_eq!(
        text,
        "\u{feff}models:\n  - name: described\n    description: Found.\n    columns:\n      - name: a\n"
    );
}

#[test]
fn a_file_with_no_line_end_at_its_end_gets_one_before_what_is_added() {
    let name_last = "version: 2\n\nmodels:\n  - name: described";
    let vault = described(name_last);
    let changes = plan(&vault, "described", &wanted(Some("Last line."), &[])).unwrap();
    assert_eq!(
        after(&vault, &changes, DESCRIBED),
        format!("{name_last}\n    description: Last line.\n")
    );
    let column_last =
        "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a";
    let vault = described(column_last);
    let typed = wanted(None, &[("a", "First."), ("b", "Second.")]);
    let changes = plan(&vault, "described", &typed).unwrap();
    assert_eq!(
        after(&vault, &changes, DESCRIBED),
        format!(
            "{column_last}\n        description: First.\n      - name: b\n        description: Second.\n"
        )
    );
}

#[test]
fn what_the_file_says_already_is_no_edit() {
    let vault = Vault::rename_vault();
    for model in ["hub_customer", "customers_current", "country_names"] {
        let found = read(&vault, model);
        let columns: Vec<(&str, &str)> = found
            .columns
            .iter()
            .map(|column| (column.name.as_str(), column.description.text.as_str()))
            .collect();
        let typed = wanted(Some(&found.description.text), &columns);
        let planned =
            plan_descriptions(&vault.world(), &model_id(model), &typed).unwrap();
        assert!(
            planned.changes.edits.is_empty() && planned.changes.new_files.is_empty(),
            "{model}"
        );
        assert_eq!(planned.written, 0, "{model}");
    }
    let yaml = entry_with(
        "    description: |\n      block\n",
        "        description: >-\n          folded\n          text\n",
    );
    let vault = described(&yaml);
    let found = read(&vault, "described");
    let typed = wanted(
        Some(&found.description.text),
        &[("a", &found.columns[0].description.text)],
    );
    assert!(plan(&vault, "described", &typed).unwrap().edits.is_empty());
}

#[test]
fn only_what_differs_is_written() {
    let vault = Vault::rename_vault();
    let typed = wanted(
        Some("One row per customer. hub_customer_hkey is the MD5 of customer_bk."),
        &[
            (
                "hub_customer_hkey",
                "The key every satellite and link of the customer carries.",
            ),
            ("customer_bk", "Changed."),
            ("dv_load_ts", "When the row was loaded."),
        ],
    );
    let planned =
        plan_descriptions(&vault.world(), &model_id("hub_customer"), &typed).unwrap();
    assert_eq!(planned.written, 1);
    assert_eq!(planned.changes.edits.len(), 1);
    assert_eq!(
        planned.changes.edits[0].old,
        "The customer number of the source system."
    );
    assert_eq!(
        planned.changes.title,
        golden("describe", 0).lines().next().unwrap()
    );
}

#[test]
fn the_golden_file_is_what_a_save_of_three_descriptions_leaves() {
    let vault = Vault::rename_vault();
    let typed = wanted(
        Some("One row per customer.\nhub_customer_hkey is the MD5 of customer_bk."),
        &[("customer_bk", "yes"), ("dv_load_ts", "")],
    );
    let planned =
        plan_descriptions(&vault.world(), &model_id("hub_customer"), &typed).unwrap();
    assert_eq!(planned.written, 3);
    assert_eq!(
        after(&vault, &planned.changes, HUB).trim_end(),
        golden("describe", 2)
    );
}

#[test]
fn a_description_a_person_typed_with_jinja_is_written_and_then_read_only() {
    let vault = Vault::rename_vault();
    let typed = wanted(None, &[("customer_bk", "{{ doc('customer_bk') }}")]);
    let changes = plan(&vault, "hub_customer", &typed).unwrap();
    let text = after(&vault, &changes, HUB);
    assert!(
        text.contains("description: \"{{ doc('customer_bk') }}\""),
        "{text}"
    );
    let found = read_after(&vault, "hub_customer", HUB, &text);
    assert!(found.columns[1].description.read_only);
}

#[test]
fn a_block_over_several_lines_is_replaced_whole_in_a_file_with_windows_line_ends() {
    let yaml = entry_with(
        "    description: |\n      one\n      two\n",
        "        description: >-\n          x\n          y\n",
    )
    .replace('\n', "\r\n");
    let vault = described(&yaml);
    let changes = plan(
        &vault,
        "described",
        &wanted(Some("new"), &[("a", "also new")]),
    )
    .unwrap();
    let text = after(&vault, &changes, DESCRIBED);
    assert_eq!(
        text,
        entry_with("    description: new\n", "        description: also new\n")
            .replace('\n', "\r\n")
    );
}

/// The vault's model `described`, as a snapshot.
fn as_snapshot(mut vault: Vault) -> Vault {
    let node = vault
        .project
        .snapshot
        .nodes
        .get_mut(&model_id("described"))
        .unwrap();
    node.kind = s2_project::NodeKind::Snapshot;
    vault
}

#[test]
fn a_snapshot_is_described_in_its_snapshots_list() {
    let yaml = "version: 2\n\nsnapshots:\n  - name: described\n    columns:\n      - name: a\n";
    let vault = as_snapshot(described(yaml));
    let typed = wanted(Some("A snapshot."), &[("a", "Its key."), ("b", "Added.")]);
    let changes = plan(&vault, "described", &typed).unwrap();
    assert_eq!(
        after(&vault, &changes, DESCRIBED),
        "version: 2\n\nsnapshots:\n  - name: described\n    description: A snapshot.\n    columns:\n      - name: a\n        description: Its key.\n      - name: b\n        description: Added.\n"
    );
    assert!(read(&vault, "described").entry.is_some());
}

#[test]
fn a_snapshot_without_an_entry_gets_one_under_snapshots() {
    let vault = as_snapshot(
        Vault::rename_vault().with_files(&[("models/marts/described.sql", BY_REF)]),
    );
    let found = read(&vault, "described");
    assert_eq!(found.entry, None);
    let changes = plan(&vault, "described", &wanted(Some("A snapshot."), &[])).unwrap();
    assert_eq!(changes.new_files.len(), 1);
    assert!(
        changes.new_files[0].text.starts_with("version: 2\n\nsnapshots:\n  - name: described\n    description: A snapshot.\n"),
        "{}",
        changes.new_files[0].text
    );
}

#[test]
fn the_entry_under_a_position_names_its_model_and_nothing_else_in_the_file() {
    let yaml = "version: 2\n\nmodels:\n  - name: described\n    description: here\n    columns:\n      - name: a\n  - name: nobody\n\nsources:\n  - name: described\n\nseeds:\n  - name: described\n";
    let vault = described(yaml);
    let world = vault.world();
    let at = |marker: &str, shift: usize| yaml.find(marker).unwrap() + shift;
    let file = Path::new(DESCRIBED);
    let found = |offset: usize| crate::find_entry_node_at(&world, file, yaml, offset);
    assert_eq!(found(at("here", 1)), Some(model_id("described")));
    assert_eq!(found(at("- name: a", 3)), Some(model_id("described")));
    assert_eq!(
        found(at("- name: described", 4)),
        Some(model_id("described"))
    );
    assert_eq!(found(at("nobody", 1)), None, "no model of that name");
    assert_eq!(found(at("sources:", 1)), None);
    assert_eq!(found(at("name: described\n\nseeds", 8)), None, "a source");
    assert_eq!(found(at("seeds:\n  - name: described", 20)), None, "a seed");
    assert_eq!(found(0), None);
    let snapshots = "snapshots:\n  - name: described\n";
    let vault = as_snapshot(described(yaml));
    assert_eq!(
        crate::find_entry_node_at(&vault.world(), file, snapshots, 14),
        Some(model_id("described"))
    );
}

#[test]
fn an_anchor_on_the_description_itself_is_refused() {
    let yaml = entry_with("    description: &shared Written once\n", "");
    let vault = described(&yaml);
    let typed = wanted(Some("New."), &[]);
    let said = refusal_of(&vault, "described", &typed);
    assert!(
        said.contains("uses a YAML anchor or alias in the entry of described"),
        "{said}"
    );
    let alias = entry_with("    description: *shared\n", "");
    let said = refusal_of(&described(&alias), "described", &typed);
    assert!(said.contains("anchor or alias"), "{said}");
}

#[test]
fn a_column_the_text_on_screen_returns_is_a_column_that_can_be_described() {
    let yaml =
        "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: a\n";
    let vault = described(yaml);
    let typed = wanted(None, &[("extra", "Typed in the SQL, not saved.")]);
    let saved_says = refusal_of(&vault, "described", &typed);
    assert!(
        saved_says.starts_with("extra is not a column of described"),
        "{saved_says}"
    );
    let on_screen = BY_REF.replace(" from ", ", dv_load_ts as extra from ");
    let screen = Screen::open(&vault, "models/marts/described.sql", &on_screen);
    let world = screen.world();
    let planned = plan_descriptions(&world, &model_id("described"), &typed).unwrap();
    assert_eq!(planned.written, 1);
    let edits: Vec<Edit> = planned.changes.edits.clone();
    let text = apply_edits(vault.text(DESCRIBED), &edits);
    assert!(
        text.ends_with(
            "      - name: extra\n        description: Typed in the SQL, not saved.\n"
        ),
        "{text}"
    );
}
