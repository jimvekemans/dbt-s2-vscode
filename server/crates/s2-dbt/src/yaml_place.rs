//! The line of a test in a model's YAML file, read by indentation: a properties file
//! as dbt documents it, `- name:` entries with their keys below.

use std::ops::Range;

use crate::outcome::{Place, Point};

/// The test name's place in `yaml`, under the model and its column; else the
/// column's or the model's name; else line 1.
pub fn find_test_place(
    yaml: &str,
    model: &str,
    column: Option<&str>,
    test_names: &[String],
) -> Place {
    let lines: Vec<&str> = yaml.lines().collect();
    let Some(model_line) = find_entry(&lines, 0..lines.len(), model) else {
        return Place::at(0, 0);
    };
    let owner = match column {
        None => model_line,
        Some(column) => {
            let inside = block_of(&lines, model_line);
            match find_entry(&lines, inside, column) {
                Some(found) => found,
                None => return place_name(&lines, model_line),
            }
        }
    };
    find_test_item(&lines, owner, test_names)
        .unwrap_or_else(|| place_name(&lines, owner))
}

/// The unit test's own `- name:` entry in `yaml`; else line 1.
pub fn find_unit_test_place(yaml: &str, name: &str) -> Place {
    let lines: Vec<&str> = yaml.lines().collect();
    match find_entry(&lines, 0..lines.len(), name) {
        Some(entry) => place_name(&lines, entry),
        None => Place::at(0, 0),
    }
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn is_blank(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

fn unquote(text: &str) -> &str {
    text.trim()
        .trim_matches(|found| found == '"' || found == '\'')
}

/// The value of `- name: <value>` on the line, with its byte offset.
fn read_entry_name(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start().strip_prefix('-')?.trim_start();
    let after_key = rest.strip_prefix("name:")?;
    let value = after_key.split(" #").next().unwrap_or(after_key).trim();
    let offset = line.len() - after_key.len() + after_key.find(value)?;
    Some((offset, value))
}

fn find_entry(lines: &[&str], within: Range<usize>, name: &str) -> Option<usize> {
    within.into_iter().find(|&index| {
        read_entry_name(lines[index]).is_some_and(|(_, value)| unquote(value) == name)
    })
}

/// The lines below an entry that belong to it.
fn block_of(lines: &[&str], entry: usize) -> Range<usize> {
    let dash = indent_of(lines[entry]);
    let end = (entry + 1..lines.len())
        .find(|&index| !is_blank(lines[index]) && indent_of(lines[index]) <= dash)
        .unwrap_or(lines.len());
    entry + 1..end
}

/// Where the keys of the entry start: under `name`.
fn key_indent(line: &str) -> usize {
    let dash = indent_of(line);
    let after = &line[dash + 1..];
    dash + 1 + (after.len() - after.trim_start().len())
}

fn find_test_item(
    lines: &[&str],
    owner: usize,
    test_names: &[String],
) -> Option<Place> {
    let keys = key_indent(lines[owner]);
    let block = block_of(lines, owner);
    let tests_key = block.clone().find(|&index| {
        let line = lines[index];
        let trimmed = line.trim_start();
        indent_of(line) == keys
            && (trimmed.starts_with("data_tests:") || trimmed.starts_with("tests:"))
    })?;
    let flow = lines[tests_key];
    if let Some(bracket) = flow.find('[') {
        return find_word(flow, bracket, test_names)
            .map(|span| place_on(tests_key, flow, span));
    }
    (tests_key + 1..block.end)
        .take_while(|&index| {
            let line = lines[index];
            is_blank(line)
                || indent_of(line) > keys
                || (indent_of(line) == keys && line.trim_start().starts_with('-'))
        })
        .find_map(|index| {
            let line = lines[index];
            let rest = line.trim_start().strip_prefix('-')?;
            let start = line.len() - rest.trim_start().len();
            let name = rest
                .trim_start()
                .split(|found: char| found == ':' || found.is_whitespace())
                .next()?;
            let name = unquote(name);
            let offset = line[start..].find(name)? + start;
            test_names
                .iter()
                .any(|wanted| wanted == name)
                .then(|| place_on(index, line, offset..offset + name.len()))
        })
}

/// The first of `names` that stands as a word in `line` after `from`.
fn find_word(line: &str, from: usize, names: &[String]) -> Option<Range<usize>> {
    names.iter().find_map(|name| {
        let mut search = from;
        while let Some(found) = line[search..].find(name.as_str()) {
            let start = search + found;
            let end = start + name.len();
            let is_word = |found: Option<char>| {
                found.is_none_or(|found| !(found.is_alphanumeric() || found == '_'))
            };
            if is_word(line[..start].chars().next_back())
                && is_word(line[end..].chars().next())
            {
                return Some(start..end);
            }
            search = end;
        }
        None
    })
}

fn place_name(lines: &[&str], entry: usize) -> Place {
    let line = lines[entry];
    match read_entry_name(line) {
        Some((offset, value)) => place_on(entry, line, offset..offset + value.len()),
        None => Place::at(entry as u32, 0),
    }
}

fn place_on(index: usize, line: &str, span: Range<usize>) -> Place {
    let character = |offset: usize| line[..offset].encode_utf16().count() as u32;
    Place {
        start: Point {
            line: index as u32,
            character: character(span.start),
        },
        end: Point {
            line: index as u32,
            character: character(span.end),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = "\
version: 2
models:
  - name: orders
    data_tests:
      - dbt_utils.expression_is_true:
          arguments: {expression: 'a > 0'}
    columns:
      - name: id
        data_tests: [not_null, unique]
      - name: 'status'
        tests:
        - accepted_values:
            arguments: {values: [a]}
";

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn shown(place: Place) -> (u32, u32, u32) {
        (place.start.line, place.start.character, place.end.character)
    }

    #[test]
    fn tests_are_found_in_flow_lists_compact_lists_and_on_the_model() {
        let unique = find_test_place(YAML, "orders", Some("id"), &names(&["unique"]));
        assert_eq!(shown(unique), (8, 31, 37));
        let accepted = find_test_place(
            YAML,
            "orders",
            Some("status"),
            &names(&["accepted_values"]),
        );
        assert_eq!(shown(accepted), (11, 10, 25));
        let on_model = find_test_place(
            YAML,
            "orders",
            None,
            &names(&["expression_is_true", "dbt_utils.expression_is_true"]),
        );
        assert_eq!(shown(on_model), (4, 8, 36));
    }

    #[test]
    fn a_name_that_is_part_of_its_key_is_found_at_its_value() {
        let yaml = "models:\n  - name: a\n    columns:\n      - name: name\n";
        assert_eq!(shown(find_test_place(yaml, "a", None, &[])), (1, 10, 11));
        assert_eq!(
            shown(find_test_place(yaml, "a", Some("name"), &[])),
            (3, 14, 18)
        );
        let quoted = "models:\n  - name: 'n'\n";
        assert_eq!(shown(find_test_place(quoted, "n", None, &[])), (1, 10, 13));
    }

    #[test]
    fn a_test_not_written_falls_back_to_its_column_then_its_model() {
        let column =
            find_test_place(YAML, "orders", Some("id"), &names(&["relationships"]));
        assert_eq!(shown(column), (7, 14, 16));
        let model =
            find_test_place(YAML, "orders", Some("nothing"), &names(&["unique"]));
        assert_eq!(shown(model), (2, 10, 16));
        assert_eq!(shown(find_test_place(YAML, "other", None, &[])), (0, 0, 0));
    }
}
