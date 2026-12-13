//! Descriptions: what a properties file says of them, and the edit that writes what a
//! person typed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::golden::{golden, golden_blocks};
use super::vault::{Screen, Vault, model_id};
use crate::{
    ChangeSet, ColumnText, DescribeRefusal, Descriptions, Edit, ModelDescriptions,
    ProjectFiles, Refusal, World, apply_edits, describe_refusal, plan_describe,
    plan_descriptions, read_descriptions,
};

const HUB: &str = "models/raw_vault/hub_customer.yml";
const BY_REF: &str = "select hub_customer_hkey as a, customer_bk as b, dv_load_ts as c from {{ ref('hub_customer') }}\n";

fn wanted(model: Option<&str>, columns: &[(&str, &str)]) -> Descriptions {
    Descriptions {
        model: model.map(str::to_string),
        columns: columns
            .iter()
            .map(|(name, description)| ColumnText {
                name: name.to_string(),
                description: description.to_string(),
            })
            .collect(),
    }
}

fn plan(
    vault: &Vault,
    model: &str,
    typed: &Descriptions,
) -> Result<ChangeSet, Refusal> {
    plan_describe(&vault.world(), &model_id(model), typed)
}

fn refusal_of(vault: &Vault, model: &str, typed: &Descriptions) -> String {
    match plan(vault, model, typed) {
        Ok(changes) => panic!("{model} was planned: {:?}", changes.edits),
        Err(refusal) => describe_refusal(&refusal),
    }
}

/// The text of `file` with the edits of the change applied.
fn after(vault: &Vault, changes: &ChangeSet, file: &str) -> String {
    let edits: Vec<Edit> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new(file))
        .cloned()
        .collect();
    apply_edits(vault.text(file), &edits)
}

/// The project's files, one of which reads as another text.
struct Edited<'v> {
    vault: &'v Vault,
    files: BTreeMap<PathBuf, String>,
}

impl ProjectFiles for Edited<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        match self.files.get(path) {
            Some(text) => Some(text.clone()),
            None => self.vault.read_file(path),
        }
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.vault.list_files()
    }
}

/// What the file says of the model once `file` has this text.
fn read_after(vault: &Vault, model: &str, file: &str, text: &str) -> ModelDescriptions {
    let edited = Edited {
        vault,
        files: BTreeMap::from([(PathBuf::from(file), text.to_string())]),
    };
    let world = World {
        files: &edited,
        ..vault.world()
    };
    read_descriptions(&world, &model_id(model)).unwrap()
}

fn read(vault: &Vault, model: &str) -> ModelDescriptions {
    read_descriptions(&vault.world(), &model_id(model)).unwrap()
}

/// What a YAML reader makes of the descriptions of one entry: the model's, then each
/// column's.
type ReadBack = (Option<String>, Vec<(String, Option<String>)>);

fn oracle_of(yaml: &str, model: &str) -> ReadBack {
    let document: dbt_yaml::Value = dbt_yaml::from_str(yaml)
        .unwrap_or_else(|error| panic!("{error}: not YAML:\n{yaml}"));
    let text = |value: &dbt_yaml::Value| match value {
        dbt_yaml::Value::String(text, ..) => Some(text.clone()),
        dbt_yaml::Value::Null(..) => None,
        other => panic!("a description that reads as {other:?} in\n{yaml}"),
    };
    let entry = document["models"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|entry| text(&entry["name"]).as_deref() == Some(model))
        .unwrap_or_else(|| panic!("no entry of {model} in\n{yaml}"));
    let columns = entry["columns"]
        .as_sequence()
        .map(|columns| {
            columns
                .iter()
                .map(|column| {
                    (text(&column["name"]).unwrap(), text(&column["description"]))
                })
                .collect()
        })
        .unwrap_or_default();
    (text(&entry["description"]), columns)
}

/// The document with every description of the model and its columns left out: what an edit
/// of descriptions must not change.
fn without_descriptions(yaml: &str) -> serde_json::Value {
    let document: dbt_yaml::Value = dbt_yaml::from_str(yaml).unwrap();
    let mut json = serde_json::to_value(&document).unwrap();
    for entry in json["models"].as_array_mut().unwrap() {
        entry.as_object_mut().unwrap().remove("description");
        for column in entry["columns"].as_array_mut().into_iter().flatten() {
            column.as_object_mut().unwrap().remove("description");
        }
    }
    json
}

// Reading

#[test]
fn the_entry_of_a_model_says_where_it_is_and_what_it_describes() {
    let vault = Vault::rename_vault();
    let found = read(&vault, "hub_customer");
    let entry = found.entry.as_ref().unwrap();
    assert_eq!(entry.file, Path::new(HUB));
    assert_eq!(
        &vault.text(HUB)[entry.name.start..entry.name.end],
        "hub_customer"
    );
    assert_eq!(found.writes_to, Path::new(HUB));
    assert!(!found.creates_file);
    assert_eq!(
        found.description.text,
        "One row per customer. hub_customer_hkey is the MD5 of customer_bk."
    );
    assert!(!found.description.read_only);
    assert_eq!(found.not_editable, None);
    let names: Vec<&str> = found
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["hub_customer_hkey", "customer_bk", "dv_load_ts"]);
    assert_eq!(
        found.columns[1].description.text,
        "The customer number of the source system."
    );
    assert_eq!(found.columns[0].tests, ["unique", "not_null"]);
    assert!(found.columns[1].tests.is_empty());
}

#[test]
fn a_model_without_an_entry_has_nothing_and_says_where_one_would_be_written() {
    let vault = Vault::rename_vault();
    let found = read(&vault, "customer_keys");
    assert_eq!(found.entry, None);
    assert_eq!(found.writes_to, Path::new("models/marts/customer_keys.yml"));
    assert!(found.creates_file);
    assert!(found.description.is_empty());
    assert!(found.columns.is_empty() && found.tests.is_empty());
    assert_eq!(found.not_editable, None);
    let one_list = vault.without_files(&["models/marts/marts.yml"]);
    let found = read(&one_list, "customer_keys");
    assert_eq!(
        found.writes_to,
        Path::new("models/marts/customers_current.yml")
    );
    assert!(!found.creates_file);
}

/// An entry of `described` with these lines in place of its descriptions.
fn entry_with(model_lines: &str, a_lines: &str) -> String {
    format!(
        "version: 2\n\nmodels:\n  - name: described\n{model_lines}    config:\n      materialized: view\n    columns:\n      - name: a\n{a_lines}        data_type: int\n      - name: b\n      - name: c\n"
    )
}

fn described(yaml: &str) -> Vault {
    Vault::rename_vault().with_files(&[
        ("models/marts/described.sql", BY_REF),
        ("models/marts/described.yml", yaml),
    ])
}

const DESCRIBED: &str = "models/marts/described.yml";

#[test]
fn every_way_of_writing_a_description_is_read_as_the_text_it_stands_for() {
    let table: &[(&str, &str)] = &[
        ("    description: plain text\n", "plain text"),
        ("    description: 'it''s quoted'\n", "it's quoted"),
        (
            "    description: \"tab\\there \\\"quoted\\\" \\\\ \\u00e9\\nnext\"\n",
            "tab\there \"quoted\" \\ é\nnext",
        ),
        ("    description: |\n      one\n      two\n", "one\ntwo\n"),
        (
            "    description: |-\n      one\n\n      two\n",
            "one\n\ntwo",
        ),
        ("    description: >\n      one\n      two\n", "one two\n"),
        ("    description: >-\n      one\n      two\n", "one two"),
        ("    description: one\n      two\n", "one two"),
        ("    description:\n      below\n", "below"),
        ("    description: ''\n", ""),
        ("    description:\n", ""),
        ("    meta:\n      description: not the entry's\n", ""),
    ];
    for (lines, expected) in table {
        let yaml = entry_with(lines, "        description: column\n");
        let vault = described(&yaml);
        let found = read(&vault, "described");
        assert_eq!(found.description.text, *expected, "{lines:?}");
        assert!(!found.description.read_only, "{lines:?}");
        let (model, _) = oracle_of(&yaml, "described");
        assert_eq!(
            model.unwrap_or_default(),
            *expected,
            "the oracle on {lines:?}"
        );
        assert_eq!(found.columns[0].description.text, "column", "{lines:?}");
    }
}

#[test]
fn a_column_without_a_description_key_has_an_empty_one_that_is_not_read_only() {
    let yaml = entry_with("", "");
    let found = read(&described(&yaml), "described");
    assert!(found.description.is_empty());
    assert_eq!(found.columns[0].description.text, "");
    assert!(found.columns[0].description.is_empty());
}

#[test]
fn a_description_with_jinja_is_read_only_and_shows_what_dbt_rendered() {
    let yaml = entry_with(
        "    description: \"{{ doc('whole') }}\"\n",
        "        description: '{{ doc(\"key\") }}'\n",
    );
    let mut vault = described(&yaml);
    let node = vault
        .project
        .snapshot
        .nodes
        .get_mut(&model_id("described"))
        .unwrap();
    node.declared_columns[0].description = "The key of the model.".to_string();
    let found = read(&vault, "described");
    // The snapshot keeps no description of a model: its own text is shown as written.
    assert_eq!(found.description.text, "{{ doc('whole') }}");
    assert!(found.description.read_only);
    assert_eq!(found.columns[0].description.text, "The key of the model.");
    assert!(found.columns[0].description.read_only);
    let block = entry_with("    description: |\n      {% docs x %}\n", "");
    let found = read(&described(&block), "described");
    assert!(found.description.read_only);
}

#[test]
fn a_description_that_is_no_text_is_read_only_as_written() {
    let yaml = entry_with("    description: [a, b]\n", "");
    let found = read(&described(&yaml), "described");
    assert!(found.description.read_only);
    assert_eq!(found.description.text, "[a, b]");
}

#[test]
fn tests_are_named_in_both_spellings_and_a_mapping_by_its_key() {
    let yaml = "version: 2\n\nmodels:\n  - name: described\n    tests:\n      - dbt_utils.unique_combination_of_columns:\n          combination_of_columns: [a, b]\n      - 'row_count'\n    data_tests: [custom_check, {accepted_values: {values: [x]}}]\n    columns:\n      - name: a\n        tests:\n          - unique\n          - relationships:\n              to: ref('hub_customer')\n              field: a\n          - not_null  # always\n      - name: b\n        data_tests:\n        - not_null\n        - accepted_values:\n            values: [1, 2]\n      - name: c\n";
    let found = read(&described(yaml), "described");
    assert_eq!(
        found.tests,
        [
            "dbt_utils.unique_combination_of_columns",
            "row_count",
            "custom_check",
            "accepted_values"
        ]
    );
    assert_eq!(
        found.columns[0].tests,
        ["unique", "relationships", "not_null"]
    );
    assert_eq!(found.columns[1].tests, ["not_null", "accepted_values"]);
    assert!(found.columns[2].tests.is_empty());
}

#[test]
fn what_a_block_scalar_holds_never_looks_like_the_structure_of_the_file() {
    let yaml = "version: 2\n\nmodels:\n  - name: described\n    description: |\n      *emphasis* first\n      - name: not_a_column\n      columns:\n      &amp; last\n    columns:\n      - name: a\n        description: |-\n          tests:\n          - not_a_test\n      - name: b\n      - name: c\n";
    let vault = described(yaml);
    let found = read(&vault, "described");
    assert_eq!(found.not_editable, None);
    let names: Vec<&str> = found
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["a", "b", "c"]);
    assert_eq!(found.columns[0].description.text, "tests:\n- not_a_test");
    assert!(found.columns[0].tests.is_empty());
}

#[test]
fn the_entry_is_found_by_the_text_on_screen_not_the_saved_file() {
    let vault = Vault::rename_vault();
    let on_screen = vault
        .text(HUB)
        .replace("One row per customer.", "On screen.");
    let found = read_after(&vault, "hub_customer", HUB, &on_screen);
    assert!(found.description.text.starts_with("On screen."));
}

#[test]
fn a_model_that_is_no_model_of_the_project_is_refused() {
    let vault = Vault::rename_vault();
    let source = crate::tests::vault::PROJECT.to_string();
    for node in [
        format!("source.{source}.raw.hub_customer"),
        format!("model.{source}.nowhere"),
    ] {
        let refusal =
            read_descriptions(&vault.world(), &s2_project::NodeId(node.clone()))
                .unwrap_err();
        assert_eq!(
            refusal,
            DescribeRefusal::NotAModel { node: node.clone() },
            "{node}"
        );
    }
}

// Writing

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

// Refusals

const BRACES: &str = "version: 2\n\nmodels:\n  - {name: braced, description: x, columns: [{name: hub_customer_hkey}]}\n";
const BRACKETS: &str = "version: 2\n\nmodels:\n  - name: bracketed\n    columns: [{name: hub_customer_hkey}, {name: customer_bk}]\n";
const ANCHORS: &str = "version: 2\n\nx-base: &base\n  description: shared\n\nmodels:\n  - name: anchored\n    <<: *base\n    columns:\n      - name: hub_customer_hkey\n";
const KEYS: &str =
    "select hub_customer_hkey, customer_bk from {{ ref('hub_customer') }}\n";

fn with_model(name: &str, yaml: &str) -> Vault {
    let sql = format!("models/marts/{name}.sql");
    let file = format!("models/marts/{}", yaml_file_of(name));
    Vault::rename_vault().with_files(&[(sql.as_str(), KEYS), (file.as_str(), yaml)])
}

fn yaml_file_of(name: &str) -> &'static str {
    match name {
        "braced" => "braces.yml",
        "bracketed" => "brackets.yml",
        "anchored" => "anchors.yml",
        "listed" => "lists.yml",
        other => panic!("no file for {other}"),
    }
}

fn refused_line(index: usize) -> String {
    golden("describe", 4)
        .lines()
        .nth(index)
        .unwrap()
        .to_string()
}

#[test]
fn an_entry_in_braces_is_refused_and_reads_as_not_editable() {
    let vault = with_model("braced", BRACES);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(refusal_of(&vault, "braced", &typed), refused_line(0));
    let found = read(&vault, "braced");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(0))
    );
    assert!(found.entry.is_some());
}

#[test]
fn columns_in_brackets_or_braces_are_refused() {
    let vault = with_model("bracketed", BRACKETS);
    let typed = wanted(None, &[("customer_bk", "New.")]);
    assert_eq!(refusal_of(&vault, "bracketed", &typed), refused_line(1));
    let found = read(&vault, "bracketed");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(1))
    );
    let one_in_braces = "version: 2\n\nmodels:\n  - name: bracketed\n    columns:\n      - name: hub_customer_hkey\n      - {name: customer_bk}\n";
    let vault = with_model("bracketed", one_in_braces);
    assert_eq!(refusal_of(&vault, "bracketed", &typed), refused_line(1));
}

#[test]
fn an_anchor_or_an_alias_in_the_entry_is_refused() {
    let vault = with_model("anchored", ANCHORS);
    let typed = wanted(None, &[("hub_customer_hkey", "New.")]);
    assert_eq!(refusal_of(&vault, "anchored", &typed), refused_line(2));
    // An anchor outside the entry is no reason to refuse.
    let outside = ANCHORS.replace("    <<: *base\n", "");
    let vault = with_model("anchored", &outside);
    assert!(plan(&vault, "anchored", &typed).is_ok());
}

/// The files of a vault, one of which is a link to a file outside the project.
struct Linking<'v> {
    vault: &'v Vault,
    link: &'static str,
}

impl ProjectFiles for Linking<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        self.vault.read_file(path)
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.vault.list_files()
    }

    fn links_outside(&self, path: &Path) -> bool {
        path == Path::new(self.link)
    }
}

#[test]
fn a_file_that_is_a_link_out_of_the_project_is_refused() {
    let vault = with_model("listed", "version: 2\n\nmodels:\n  - name: listed\n");
    let files = Linking {
        vault: &vault,
        link: "models/marts/lists.yml",
    };
    let world = World {
        files: &files,
        ..vault.world()
    };
    let linked = refused_line(3).replace("linked.yml", "lists.yml");
    let typed = wanted(Some("New."), &[]);
    let refusal = plan_describe(&world, &model_id("listed"), &typed).unwrap_err();
    assert_eq!(describe_refusal(&refusal), linked);
    let found = read_descriptions(&world, &model_id("listed")).unwrap();
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(linked)
    );
    // The folder of a file to create is a link as well.
    let folder = Linking {
        vault: &vault,
        link: "models/marts",
    };
    let world = World {
        files: &folder,
        ..vault.world()
    };
    let refusal =
        plan_describe(&world, &model_id("customer_keys"), &typed).unwrap_err();
    assert_eq!(
        describe_refusal(&refusal),
        refused_line(3).replace("linked.yml", "customer_keys.yml")
    );
}

#[test]
fn a_list_of_models_in_brackets_cannot_take_a_new_entry() {
    let vault = Vault::rename_vault()
        .without_files(&[
            "models/marts/marts.yml",
            "models/marts/customers_current.yml",
        ])
        .with_files(&[
            ("models/marts/listed.sql", KEYS),
            (
                "models/marts/lists.yml",
                "version: 2\n\nmodels: [{name: other}]\n",
            ),
        ]);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(refusal_of(&vault, "listed", &typed), refused_line(4));
    let found = read(&vault, "listed");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(4))
    );
}

#[test]
fn a_file_named_like_the_model_that_is_in_the_way_is_refused() {
    let vault = Vault::rename_vault()
        .with_files(&[("models/marts/customer_keys.yml", "version: 2\n")]);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(refusal_of(&vault, "customer_keys", &typed), refused_line(5));
    let found = read(&vault, "customer_keys");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(5))
    );
    assert!(!found.creates_file);
}

#[test]
fn a_column_that_is_neither_returned_nor_listed_is_refused_and_one_that_is_either_is_not()
 {
    let vault = Vault::rename_vault();
    let typed = wanted(None, &[("nobody", "New.")]);
    assert_eq!(
        refusal_of(&vault, "customer_orders", &typed),
        refused_line(6)
    );
    // Even with nothing to write for it.
    let empty = wanted(None, &[("nobody", "")]);
    assert_eq!(
        refusal_of(&vault, "customer_orders", &empty),
        refused_line(6)
    );
    // Returned, not listed: written. Listed, not returned: also written.
    let listed_only = "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: gone\n";
    let vault = described(listed_only);
    let typed = wanted(None, &[("gone", "Still listed."), ("a", "Returned.")]);
    assert!(plan(&vault, "described", &typed).is_ok());
}

#[test]
fn a_column_named_twice_is_refused() {
    let vault = Vault::rename_vault();
    for second in ["hub_customer_hkey", "HUB_CUSTOMER_HKEY"] {
        let typed = wanted(None, &[("hub_customer_hkey", "One."), (second, "Two.")]);
        assert_eq!(
            refusal_of(&vault, "hub_customer", &typed),
            refused_line(7),
            "{second}"
        );
    }
}

#[test]
fn a_description_written_with_jinja_cannot_be_changed_but_can_be_left_as_it_is() {
    let yaml = entry_with(
        "    description: \"{{ doc('whole') }}\"\n",
        "        description: \"{{ doc('key') }}\"\n",
    );
    let mut vault = described(&yaml);
    let node = vault
        .project
        .snapshot
        .nodes
        .get_mut(&model_id("described"))
        .unwrap();
    node.declared_columns[0].description = "The key.".to_string();
    let in_the_file = |line: String| line.replace(HUB, DESCRIBED);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(
        refusal_of(&vault, "described", &typed),
        in_the_file(refused_line(8).replace("of hub_customer is", "of described is"))
    );
    let typed = wanted(None, &[("a", "New.")]);
    assert_eq!(
        refusal_of(&vault, "described", &typed),
        in_the_file(refused_line(9).replace("of customer_bk is", "of a is"))
    );
    // What is shown is what is sent back unchanged: no edit, no refusal.
    let same = wanted(Some("{{ doc('whole') }}"), &[("a", "The key.")]);
    let changes = plan(&vault, "described", &same).unwrap();
    assert!(changes.edits.is_empty());
}

#[test]
fn a_description_over_eight_kilobytes_or_with_a_control_character_is_refused() {
    let vault = Vault::rename_vault();
    let fits = "é".repeat(4096);
    assert_eq!(fits.len(), 8192);
    assert!(
        plan(
            &vault,
            "hub_customer",
            &wanted(None, &[("customer_bk", &fits)])
        )
        .is_ok()
    );
    let over = format!("{fits}x");
    assert_eq!(
        refusal_of(
            &vault,
            "hub_customer",
            &wanted(None, &[("customer_bk", &over)])
        ),
        refused_line(10)
    );
    for text in ["a\u{0}b", "a\rb", "a\u{7f}b", "a\u{1b}[0m", "a\u{85}b"] {
        assert_eq!(
            refusal_of(
                &vault,
                "hub_customer",
                &wanted(None, &[("customer_bk", text)])
            ),
            refused_line(11),
            "{text:?}"
        );
    }
    let model_too = refusal_of(&vault, "hub_customer", &wanted(Some(&over), &[]));
    assert_eq!(
        model_too,
        refused_line(10).replace("customer_bk", "hub_customer")
    );
    assert!(
        plan(
            &vault,
            "hub_customer",
            &wanted(Some("tab\tand\nline feed"), &[])
        )
        .is_ok()
    );
}

#[test]
fn more_than_two_thousand_columns_are_refused() {
    let vault = Vault::rename_vault();
    let names: Vec<String> = (0..2001).map(|index| format!("c{index}")).collect();
    let columns: Vec<(&str, &str)> =
        names.iter().map(|name| (name.as_str(), "x")).collect();
    assert_eq!(
        refusal_of(&vault, "hub_customer", &wanted(None, &columns)),
        refused_line(12)
    );
    // Two thousand are not too many: they are only columns that nobody returns.
    let said = refusal_of(&vault, "hub_customer", &wanted(None, &columns[..2000]));
    assert!(said.ends_with("does not list it."), "{said}");
}

#[test]
fn a_column_name_that_is_not_one_plain_line_is_refused() {
    let vault = Vault::rename_vault();
    for name in ["a\nb", "", " a", "a ", "a\u{7}"] {
        let said = refusal_of(&vault, "hub_customer", &wanted(None, &[(name, "x")]));
        assert_eq!(
            said,
            format!("The column name {name:?} is not one plain line of text."),
            "{name:?}"
        );
    }
    assert_eq!(
        refusal_of(&vault, "hub_customer", &wanted(None, &[("a\nb", "x")])),
        refused_line(13)
    );
}

#[test]
fn a_node_that_is_no_model_of_the_project_is_refused_when_planning() {
    let vault = Vault::rename_vault();
    let typed = wanted(Some("x"), &[]);
    let source = format!("source.{}.raw.hub_customer", super::vault::PROJECT);
    let nowhere = format!("model.{}.nowhere", super::vault::PROJECT);
    for node in [source, nowhere.clone()] {
        let refusal =
            plan_describe(&vault.world(), &s2_project::NodeId(node.clone()), &typed)
                .unwrap_err();
        assert!(describe_refusal(&refusal).starts_with(&node), "{node}");
    }
    let refusal = plan_describe(&vault.world(), &s2_project::NodeId(nowhere), &typed)
        .unwrap_err();
    assert_eq!(describe_refusal(&refusal), refused_line(14));
}

#[test]
fn the_sentences_of_the_refusals_are_the_golden_ones() {
    assert_eq!(golden_blocks("describe").len(), 5);
    assert_eq!(golden("describe", 4).lines().count(), 15);
}

#[test]
fn splices_that_share_text_are_found_out() {
    use crate::splice::{Splice, has_overlap};
    use s2_sql::TextSpan;
    let at = |from: usize, to: usize| Splice {
        span: TextSpan::new(from, to),
        text: String::new(),
    };
    assert!(!has_overlap(&[at(0, 3), at(3, 5), at(5, 5), at(5, 9)]));
    assert!(has_overlap(&[at(0, 4), at(3, 5)]));
    assert!(has_overlap(&[at(2, 8), at(4, 4)]));
}

#[test]
fn an_entry_dbt_reads_and_these_lines_do_not_show_is_never_written_a_second_time() {
    // `name:` is not the first key: dbt reads the entry, the line reader does not find it.
    let yaml = "version: 2\n\nmodels:\n  - description: written before the name\n    name: described\n    columns:\n      - name: a\n";
    let mut vault = described(yaml);
    let node = vault.project.snapshot.nodes.get_mut(&model_id("described"));
    node.expect("the vault has the model").yaml_path = Some(PathBuf::from(DESCRIBED));
    let unplaced = DescribeRefusal::CannotPlace {
        file: PathBuf::from(DESCRIBED),
    };
    let found = read(&vault, "described");
    assert_eq!(found.entry, None);
    assert_eq!(found.writes_to, Path::new(DESCRIBED));
    assert!(!found.creates_file);
    assert_eq!(found.not_editable, Some(unplaced.clone()));
    let typed = wanted(Some("typed in the tab"), &[("a", "the first")]);
    assert_eq!(
        refusal_of(&vault, "described", &typed),
        unplaced.to_string()
    );
}
