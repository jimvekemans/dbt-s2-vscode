//! The text of a YAML value, read from how it is written, and written back as a value that
//! reads as the same text.

use crate::yaml::{ScalarStyle, YamlText};
use crate::yaml_columns::write_scalar;

/// The text the first line's key holds, as `YamlText` reads it.
fn read(yaml: &str) -> Option<String> {
    let text = YamlText::new(yaml);
    let value = text.find_value_span(0)?;
    text.read_value(&value)
}

/// What a YAML reader makes of the value of the key `k`.
fn oracle(yaml: &str) -> String {
    let document: dbt_yaml::Value =
        dbt_yaml::from_str(yaml).unwrap_or_else(|error| panic!("{error}:\n{yaml}"));
    match &document["k"] {
        dbt_yaml::Value::String(text, ..) => text.clone(),
        dbt_yaml::Value::Null(..) => String::new(),
        other => panic!("{other:?} in\n{yaml}"),
    }
}

#[test]
fn a_value_is_read_as_the_text_yaml_reads_from_it() {
    let table: &[(&str, &str)] = &[
        ("k: plain text\n", "plain text"),
        ("k:   spaced   \n", "spaced"),
        ("k: plain # a comment\n", "plain"),
        ("k: a#b\n", "a#b"),
        ("k: it's fine\n", "it's fine"),
        ("k: 'single'\n", "single"),
        ("k: 'it''s'\n", "it's"),
        ("k: '  kept  '\n", "  kept  "),
        ("k: \"double\"\n", "double"),
        ("k: \"a \\\"b\\\" \\\\ c\"\n", "a \"b\" \\ c"),
        ("k: \"tab\\there\\nnext\"\n", "tab\there\nnext"),
        ("k: \"\\x41\\u00e9\\U0001F600\"\n", "Aé😀"),
        (
            "k: \"\\/ \\0 \\a \\e \\_ \\N \\L \\P\"\n",
            "/ \0 \u{7} \u{1b} \u{a0} \u{85} \u{2028} \u{2029}",
        ),
        (
            "k: \"quoted # not a comment\" # a comment\n",
            "quoted # not a comment",
        ),
        ("k: ''\n", ""),
        ("k: \"\"\n", ""),
        ("k:\n", ""),
        ("k: ~\n", ""),
        ("k: null\n", ""),
        ("k: \"null\"\n", "null"),
        ("k:   # nothing yet\n", ""),
    ];
    for (yaml, expected) in table {
        assert_eq!(read(yaml).as_deref(), Some(*expected), "{yaml:?}");
        assert_eq!(oracle(yaml), *expected, "the oracle on {yaml:?}");
    }
}

#[test]
fn a_value_over_several_lines_is_folded_as_yaml_folds_it() {
    let table: &[(&str, &str)] = &[
        ("k: one\n  two\n  three\n", "one two three"),
        ("k: one\n\n  two\n", "one\ntwo"),
        ("k: one\n\n\n  two\n", "one\n\ntwo"),
        ("k: \"one\n  two\"\n", "one two"),
        ("k: \"one   \n    two\"\n", "one two"),
        ("k: \"one\n\n  two\"\n", "one\ntwo"),
        ("k: \"one\\\n   two\"\n", "onetwo"),
        ("k: \"one\\ \n   two\"\n", "one  two"),
        ("k: 'one\n  two'\n", "one two"),
        ("k: 'it''s\n  here'\n", "it's here"),
        ("k:\n  below\n", "below"),
        ("k:\n  \"below\"\n", "below"),
        ("k:\n  one\n  two\n", "one two"),
        ("k: one\n  two # note\n", "one two"),
    ];
    for (yaml, expected) in table {
        assert_eq!(read(yaml).as_deref(), Some(*expected), "{yaml:?}");
        assert_eq!(oracle(yaml), *expected, "the oracle on {yaml:?}");
    }
}

#[test]
fn a_block_scalar_is_read_with_its_chomping_and_its_folding() {
    let table: &[(&str, &str)] = &[
        ("k: |\n  one\n  two\n", "one\ntwo\n"),
        ("k: |-\n  one\n  two\n", "one\ntwo"),
        ("k: |+\n  one\n  two\n\n\nx: 1\n", "one\ntwo\n\n\n"),
        ("k: |\n  one\n\n  two\n", "one\n\ntwo\n"),
        (
            "k: |\n  one\n    indented\n  two\n",
            "one\n  indented\ntwo\n",
        ),
        ("k: |2-\n    shifted\n   x\n", "  shifted\n x"),
        ("k: >\n  one\n  two\n", "one two\n"),
        ("k: >-\n  one\n  two\n", "one two"),
        ("k: >-\n  one\n\n  two\n", "one\ntwo"),
        ("k: >\n  one\n    more\n  two\n", "one\n  more\ntwo\n"),
        ("k: |- # a comment\n  one\n  two\n", "one\ntwo"),
        (
            "k: |-\n  # not a comment\n  - x: y\n  *bold*\n",
            "# not a comment\n- x: y\n*bold*",
        ),
        ("k: |\n\n  after a blank line\n", "\nafter a blank line\n"),
        ("k: |\n", ""),
        ("k: |+\n\n\nnext: 1\n", "\n\n"),
    ];
    for (yaml, expected) in table {
        assert_eq!(read(yaml).as_deref(), Some(*expected), "{yaml:?}");
        assert_eq!(oracle(yaml), *expected, "the oracle on {yaml:?}");
    }
}

#[test]
fn a_value_that_is_no_text_is_not_read() {
    for yaml in [
        "k: [a, b]\n",
        "k: {a: b}\n",
        "k: *alias\n",
        "k: &anchor text\n",
        "k: !!str tagged\n",
        "k:\n  - a\n  - b\n",
        "k:\n  a: b\n",
        "k: \"never ends\n",
        "k: 'never ends\n",
        "k: \"ends\" and goes on\n",
    ] {
        assert_eq!(read(yaml), None, "{yaml:?}");
    }
}

#[test]
fn the_span_of_a_value_is_what_a_replacement_covers_and_a_comment_stays_outside_it() {
    let table: &[(&str, ScalarStyle, &str, Option<&str>)] = &[
        ("k: plain # c\n", ScalarStyle::Plain, "plain", Some("# c")),
        (
            "k: 'q' # c\n",
            ScalarStyle::SingleQuoted,
            "'q'",
            Some("# c"),
        ),
        ("k: \"q\"\n", ScalarStyle::DoubleQuoted, "\"q\"", None),
        (
            "k: one\n  two\nnext: x\n",
            ScalarStyle::Plain,
            "one\n  two",
            None,
        ),
        (
            "k: |-\n  one\n  two\n\nnext: x\n",
            ScalarStyle::Literal,
            "|-\n  one\n  two",
            None,
        ),
        (
            "k: >- # c\n  one\nnext: x\n",
            ScalarStyle::Folded,
            ">- # c\n  one",
            Some("# c"),
        ),
        ("k:\nnext: x\n", ScalarStyle::Empty, "", None),
        ("k: # c\nnext: x\n", ScalarStyle::Empty, "", Some("# c")),
        ("k:\n  below\nnext: x\n", ScalarStyle::Plain, "below", None),
    ];
    for (yaml, style, covered, comment) in table {
        let text = YamlText::new(yaml);
        let value = text
            .find_value_span(0)
            .unwrap_or_else(|| panic!("{yaml:?}"));
        assert_eq!(value.style, *style, "{yaml:?}");
        assert_eq!(text.slice(value.span), *covered, "{yaml:?}");
        assert_eq!(
            value.comment.map(|span| text.slice(span)),
            *comment,
            "{yaml:?}"
        );
    }
}

#[test]
fn a_value_below_its_key_starts_below() {
    let text = YamlText::new("k:\n  below\n");
    assert!(text.find_value_span(0).unwrap().starts_below);
    let text = YamlText::new("k: here\n");
    assert!(!text.find_value_span(0).unwrap().starts_below);
}

#[test]
fn a_line_of_a_block_that_reads_like_yaml_is_text_to_the_scan_of_anchors() {
    let yaml = "- name: a\n  description: |\n    *emphasis* first\n    &amp; second\n  tests:\n    - unique\n";
    let text = YamlText::new(yaml);
    assert!(!text.has_anchor_or_alias_in_structure(0..text.line_count()));
    let anchored = "- name: a\n  description: &d text\n";
    let text = YamlText::new(anchored);
    assert!(text.has_anchor_or_alias_in_structure(0..text.line_count()));
    let merged = "- name: a\n  <<: *base\n";
    let text = YamlText::new(merged);
    assert!(text.has_anchor_or_alias_in_structure(0..text.line_count()));
}

#[test]
fn a_description_is_written_as_a_value_that_reads_back_as_the_same_text() {
    let texts = [
        "plain",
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
        "\"quoted\"",
        "'single'",
        "it's",
        "back\\slash",
        "tab\there",
        "ends:",
        "x #y",
        "123",
        "1.5",
        "0x1f",
        "inf",
        "nan",
        "2024-01-01",
        "é ü ✓ 😀",
        "\u{2028}line separator",
        "\u{feff}mark",
        "*bold*",
        "&anchor",
        "!tag",
        "%percent",
        "@at",
        "`tick`",
        "? q",
        "[a, b]",
        "{a: b}",
        "",
    ];
    for text in texts {
        let yaml = format!("k: {}\n", write_scalar(text));
        assert_eq!(read(&yaml).as_deref(), Some(text), "{yaml:?}");
        assert_eq!(oracle(&yaml), text, "the oracle on {yaml:?}");
    }
}

/// Every `.yml` file under a folder, but not what a build leaves.
fn find_yaml_files(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir()
            && !["target", "dbt_packages", "node_modules"].contains(&name.as_str())
        {
            find_yaml_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "yml") {
            found.push(path);
        }
    }
}

/// The description at the lines, as `YamlText` reads it; `None` where the key is not.
fn read_description_of(
    yaml: &YamlText,
    lines: &std::ops::Range<usize>,
) -> Option<String> {
    let line = yaml.find_key_line(lines, "description")?;
    let value = yaml.find_value_span(line)?;
    yaml.read_value(&value)
}

/// What a YAML reader makes of a description or of a list of tests.
fn text_of(value: &dbt_yaml::Value) -> Option<String> {
    match value {
        dbt_yaml::Value::String(text, ..) => Some(text.clone()),
        dbt_yaml::Value::Null(..) => Some(String::new()),
        _ => None,
    }
}

fn test_names_of(value: &dbt_yaml::Value) -> Vec<String> {
    let items = value.as_sequence().cloned().unwrap_or_default();
    items
        .iter()
        .filter_map(|item| match item {
            dbt_yaml::Value::String(name, ..) => Some(name.clone()),
            dbt_yaml::Value::Mapping(map, ..) => map
                .iter()
                .next()
                .and_then(|(key, _)| key.as_str().map(str::to_string)),
            _ => None,
        })
        .collect()
}

#[test]
fn every_description_and_test_of_the_fixture_projects_is_read_as_a_yaml_reader_reads_it()
 {
    let mut files = Vec::new();
    find_yaml_files(&super::vault::fixtures(), &mut files);
    let mut checked = 0;
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        let Ok(document) = dbt_yaml::from_str::<dbt_yaml::Value>(&text) else {
            continue;
        };
        let yaml = YamlText::new(&text);
        for section in ["models", "snapshots"] {
            let entries = document[section].as_sequence().cloned().unwrap_or_default();
            for entry in &entries {
                let name = entry["name"].as_str().unwrap();
                let lines = yaml
                    .find_entry(section, name)
                    .unwrap_or_else(|| panic!("{name} in {}", file.display()));
                let described = text_of(&entry["description"]);
                assert_eq!(
                    read_description_of(&yaml, &lines).unwrap_or_default(),
                    described.unwrap_or_default(),
                    "{name} in {}",
                    file.display()
                );
                assert_eq!(
                    yaml.find_test_names(&lines),
                    [
                        test_names_of(&entry["tests"]),
                        test_names_of(&entry["data_tests"])
                    ]
                    .concat(),
                    "{name} in {}",
                    file.display()
                );
                checked += 1;
                let columns = yaml.find_columns(lines.clone());
                let oracle =
                    entry["columns"].as_sequence().cloned().unwrap_or_default();
                assert_eq!(columns.len(), oracle.len(), "{name} in {}", file.display());
                for (column, expected) in columns.iter().zip(&oracle) {
                    assert_eq!(
                        read_description_of(&yaml, &column.lines).unwrap_or_default(),
                        text_of(&expected["description"]).unwrap_or_default(),
                        "{name}.{} in {}",
                        column.name,
                        file.display()
                    );
                    assert_eq!(
                        yaml.find_test_names(&column.lines),
                        [
                            test_names_of(&expected["tests"]),
                            test_names_of(&expected["data_tests"])
                        ]
                        .concat(),
                        "{name}.{} in {}",
                        column.name,
                        file.display()
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 60, "{checked} entries and columns were read");
}
