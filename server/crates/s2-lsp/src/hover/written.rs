//! Texts of YAML and of `config()` that read the environment: a card shows the text as
//! written, never what the environment gave.

use dbt_yaml::Value;
use s2_draft::scan_jinja;
use s2_project::{NodeKind, ProjectNode};

use crate::analysis::Analysis;
use crate::hover::table::{find_node_entry, read_description, read_yaml_of};

/// What a table card says of a key whose text is not at hand.
pub(crate) const SET_FROM_THE_ENVIRONMENT: &str = "not shown, set from the environment";

/// How a setting that was written by something that reads the environment is shown.
pub(crate) enum EnvironmentSetting {
    /// The text that set it.
    Written(String),
    /// It was set by a call whose text does not name the key.
    Unknown,
}

/// A text from YAML as a card prints it: as written when it reads the environment,
/// otherwise as the engine rendered it.
pub(crate) fn show_yaml_text(
    analysis: &Analysis,
    written: Option<String>,
    rendered: String,
) -> String {
    match written {
        Some(written) if analysis.reads_environment(&written) => written,
        _ => rendered,
    }
}

/// The description of a column as its YAML file writes it.
pub(crate) fn find_written_column_description(
    analysis: &Analysis,
    found: &ProjectNode,
    column: &str,
) -> Option<String> {
    let document = read_yaml_of(analysis, found)?;
    let entry = find_node_entry(&document, found)?;
    let columns = entry.get("columns")?.as_sequence()?;
    let declared = columns.iter().find(|declared| {
        declared
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name.eq_ignore_ascii_case(column))
    })?;
    read_description(declared)
}

/// Where `key` of the model is set by a text that reads the environment: a `config()` call
/// of its template, `dbt_project.yml`, or its entry in a properties file.
pub(crate) fn find_environment_setting(
    analysis: &Analysis,
    found: &ProjectNode,
    key: &str,
) -> Option<EnvironmentSetting> {
    if found.kind != NodeKind::Model {
        return None;
    }
    let mut written = Vec::new();
    let mut unknown = false;
    if let Some(template) = found
        .file_path
        .as_deref()
        .and_then(|path| analysis.indexed_template(path))
    {
        for tag in scan_jinja(template).tags {
            for call in tag.calls.iter().filter(|call| call.name == "config") {
                let text = &template[call.call.start..call.call.end];
                match find_keyword_argument(text, key) {
                    Some(value) if analysis.reads_environment(value) => {
                        written.push(value.to_string())
                    }
                    Some(_) => {}
                    None => {
                        unknown |=
                            text.contains("**") && analysis.reads_environment(text)
                    }
                }
            }
        }
    }
    for value in find_project_settings(analysis, found, key)
        .into_iter()
        .chain(find_properties_settings(analysis, found, key))
    {
        let text = write_yaml_value(&value);
        if analysis.reads_environment(&text) {
            written.push(text);
        }
    }
    match (written.is_empty(), unknown) {
        (false, _) => Some(EnvironmentSetting::Written(written.join(", "))),
        (true, true) => Some(EnvironmentSetting::Unknown),
        (true, false) => None,
    }
}

/// The text of `key=…` in `config(…)`, up to the comma that ends it.
fn find_keyword_argument<'t>(call: &'t str, key: &str) -> Option<&'t str> {
    let open = call.find('(')?;
    let inside = call[open + 1..].trim_end().strip_suffix(')')?;
    let mut pieces = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (at, character) in inside.char_indices() {
        match (quote, character) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                pieces.push(&inside[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    pieces.push(&inside[start..]);
    pieces.into_iter().find_map(|piece| {
        let (name, value) = piece.split_once('=')?;
        (name.trim() == key).then(|| value.trim())
    })
}

/// The values `key` has in the `models:` of dbt_project.yml along the model's path.
fn find_project_settings(
    analysis: &Analysis,
    found: &ProjectNode,
    key: &str,
) -> Vec<Value> {
    let Some(package) = found.id.0.split('.').nth(1) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(analysis.root.join("dbt_project.yml"))
    else {
        return Vec::new();
    };
    let Ok(document) = dbt_yaml::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(models) = document.get("models") else {
        return Vec::new();
    };
    let mut path = vec![package.to_string()];
    if let Some(file) = found.file_path.as_deref() {
        let folders = file
            .parent()
            .into_iter()
            .flat_map(|folder| folder.components());
        path.extend(
            folders
                .skip(1)
                .map(|folder| folder.as_os_str().to_string_lossy().to_string()),
        );
    }
    path.push(found.name.clone());
    let mut values = Vec::new();
    collect_settings(models, &path, key, &mut values);
    values
}

fn collect_settings(
    level: &Value,
    path: &[String],
    key: &str,
    values: &mut Vec<Value>,
) {
    let Some(entries) = level.as_mapping() else {
        return;
    };
    for (name, value) in entries {
        let Some(name) = name.as_str() else {
            continue;
        };
        match (value.as_mapping().is_some(), path.split_first()) {
            (false, _) if name.trim_start_matches('+') == key => {
                values.push(value.clone())
            }
            (true, Some((first, rest))) if name == first => {
                collect_settings(value, rest, key, values)
            }
            _ => {}
        }
    }
}

/// The values `key` has in the model's entry of its properties file.
fn find_properties_settings(
    analysis: &Analysis,
    found: &ProjectNode,
    key: &str,
) -> Vec<Value> {
    let Some(document) = read_yaml_of(analysis, found) else {
        return Vec::new();
    };
    let Some(entry) = find_node_entry(&document, found) else {
        return Vec::new();
    };
    [
        entry.get("config").and_then(|config| config.get(key)),
        entry.get(key),
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect()
}

/// A YAML value as it is written: a list as its items, joined.
fn write_yaml_value(value: &Value) -> String {
    match value {
        Value::String(text, _) => text.clone(),
        Value::Number(number, _) => number.to_string(),
        Value::Bool(flag, _) => flag.to_string(),
        Value::Sequence(items, _) => items
            .iter()
            .map(write_yaml_value)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyword_argument_of_config_is_read_up_to_its_comma() {
        let call = "config(materialized='table', tags=[env_var('A', 'x, y'), 'b'], shard_key = ['k'] )";
        assert_eq!(
            find_keyword_argument(call, "tags"),
            Some("[env_var('A', 'x, y'), 'b']")
        );
        assert_eq!(find_keyword_argument(call, "shard_key"), Some("['k']"));
        assert_eq!(find_keyword_argument(call, "materialized"), Some("'table'"));
        assert_eq!(find_keyword_argument(call, "sort_key"), None);
    }
}
