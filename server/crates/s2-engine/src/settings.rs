//! The settings of a node that something reading the environment set: the snapshot keeps
//! none of their values, so no card, diagnostic or plan made from it can show one.
//!
//! A value is kept when nothing that produced the node's settings read the environment: the
//! record of the node's render holds no read, and no text of its properties file or of
//! `dbt_project.yml` for that key reads it; or when it equals a literal written for that
//! key in the repository, which tells nothing the repository does not, or is the default.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use dbt_yaml::Value;
use s2_draft::scan_jinja;
use s2_project::{NodeConfig, NodeId, NodeKind, ProjectNode, ProjectSnapshot};

use crate::environment::{
    NamedValues, gather_shown_names, read_environment_variables, reads_environment,
};
use crate::packages::find_install_path;
use crate::reads::{ReachingMacros, reaches_environment};
use crate::snapshot::{
    Yaml, find_template_path, find_yaml_entry, find_yaml_parent, parse_yaml, read_yaml,
};

/// A text that set a key: as written, and what it gives when it is a literal.
struct Origin {
    written: String,
    literal: Option<String>,
    /// The scalars of a literal written as a list or a map.
    literal_items: Option<Vec<String>>,
}

impl Origin {
    /// Whether the origin is a literal that gives the value: as a whole, or as every text
    /// of it.
    fn gives(&self, value: &str, texts: &[String]) -> bool {
        self.literal.as_deref() == Some(value)
            || self
                .literal_items
                .as_ref()
                .is_some_and(|items| texts.iter().all(|text| items.contains(text)))
    }
}

/// Drops the values of the settings that read the environment from `snapshot`.
pub(crate) fn drop_environment_settings(
    snapshot: &mut ProjectSnapshot,
    project_dir: &Path,
    reaching_macros: &ReachingMacros,
    target: &BTreeSet<String>,
    given: Option<&BTreeSet<String>>,
) {
    let install_path = find_install_path(project_dir);
    let variables = read_environment_variables(project_dir, &install_path);
    let mut documents: HashMap<PathBuf, Yaml> = HashMap::new();
    let mut projects: HashMap<String, Option<Value>> = HashMap::new();
    for node in snapshot.nodes.values() {
        if let Some(yaml) = &node.yaml_path {
            documents
                .entry(yaml.clone())
                .or_insert_with(|| read_yaml(&project_dir.join(yaml), &variables));
        }
        let package = node.id.0.split('.').nth(1).unwrap_or_default();
        let own_project = package == snapshot.project_name;
        projects.entry(package.to_string()).or_insert_with(|| {
            let path = match own_project {
                true => project_dir.join("dbt_project.yml"),
                false => install_path.join(package).join("dbt_project.yml"),
            };
            let text = std::fs::read_to_string(path).ok()?;
            parse_yaml(&text)
        });
    }
    let root_project = projects
        .get(&snapshot.project_name)
        .and_then(Option::as_ref);
    let named =
        NamedValues::gather(project_dir, &gather_shown_names(snapshot, target), given);
    let defaults = NodeConfig::default().settings();
    let mut dropped: Vec<(NodeId, &str, Option<String>)> = Vec::new();
    for node in snapshot.nodes.values() {
        let settings = node.config.settings();
        if settings.iter().all(|setting| setting.texts.is_empty()) {
            continue;
        }
        let template = match node.kind {
            NodeKind::Model | NodeKind::Snapshot => {
                find_template_path(snapshot, node, project_dir, &install_path)
                    .and_then(|path| std::fs::read_to_string(path).ok())
            }
            _ => None,
        };
        let yaml = node.yaml_path.as_ref().and_then(|yaml| documents.get(yaml));
        let document = yaml.and_then(|yaml| yaml.document.as_ref());
        let own_project = projects
            .get(node.id.0.split('.').nth(1).unwrap_or_default())
            .and_then(Option::as_ref);
        let project_files: Vec<&Value> =
            [root_project, own_project].into_iter().flatten().collect();
        // Settings are also set while dbt parses, which the record of the render does not
        // see: a tag of the template that can reach the environment counts, wherever in
        // the template it is. So does a properties file that cannot be parsed and reads it.
        let template_reads = template.as_deref().is_some_and(|text| {
            reaches_environment(
                text,
                &variables,
                reaching_macros,
                node.id.0.split('.').nth(1).unwrap_or_default(),
            )
        });
        let unparsed_reads = yaml.is_some_and(|yaml| yaml.reads);
        let render_reads = unparsed_reads
            || matches!(node.kind, NodeKind::Model | NodeKind::Snapshot)
                && (template_reads
                    || node.renders.is_empty()
                    || node.renders.iter().any(|render| {
                        render
                            .source_map
                            .as_ref()
                            .is_none_or(|source_map| source_map.reads_environment())
                    }));
        for setting in settings {
            if setting.texts.is_empty() {
                continue;
            }
            let value = setting.texts.join(", ");
            let origins = find_origins(
                node,
                template.as_deref(),
                &project_files,
                document,
                setting.config_key,
            );
            let key_reads = origins
                .iter()
                .any(|origin| reads_environment(&origin.written, &variables));
            let is_literal = origins
                .iter()
                .any(|origin| origin.gives(&value, &setting.texts));
            // A default tells the reader the variable's value when the variable sets it.
            let is_default = defaults
                .iter()
                .find(|default| default.key == setting.key)
                .is_some_and(|default| default.texts == setting.texts)
                && !key_reads
                && !unparsed_reads;
            if is_literal || is_default {
                continue;
            }
            // The record and the text say it read the environment; if they say nothing, a
            // text that holds the value of a variable the project names read it too.
            let holds_value = || {
                [value.as_str()]
                    .into_iter()
                    .chain(setting.texts.iter().map(String::as_str))
                    .any(|text| named.held_by(text))
            };
            if !(render_reads || key_reads || holds_value()) {
                continue;
            }
            let mut written: Vec<&str> = Vec::new();
            for origin in &origins {
                if !written.contains(&origin.written.as_str()) {
                    written.push(&origin.written);
                }
            }
            let written = (!written.is_empty()).then(|| written.join(", "));
            dropped.push((node.id.clone(), setting.key, written));
        }
    }
    for (id, key, written) in dropped {
        if let Some(node) = snapshot.nodes.get_mut(&id) {
            node.config.drop_setting(key, written);
        }
    }
}

/// Every text that sets `key` of the node: a `config()` call of its template, its entry
/// in a properties file, and `dbt_project.yml` along its path.
fn find_origins(
    node: &ProjectNode,
    template: Option<&str>,
    project_files: &[&Value],
    document: Option<&Value>,
    key: &str,
) -> Vec<Origin> {
    let mut origins = Vec::new();
    if let Some(template) = template {
        for tag in scan_jinja(template).tags {
            for call in tag.calls.iter().filter(|call| call.name == "config") {
                let text = &template[call.call.start..call.call.end];
                if let Some(value) = find_keyword_argument(text, key) {
                    origins.push(Origin {
                        written: value.to_string(),
                        literal: read_literal(value),
                        literal_items: read_literal_items(value),
                    });
                }
            }
        }
    }
    let mut values: Vec<&Value> = Vec::new();
    if let Some(entry) = document.and_then(|document| find_yaml_entry(document, node)) {
        values.extend(entry.get("config").and_then(|config| config.get(key)));
        values.extend(entry.get(key));
    }
    if node.kind == NodeKind::Source
        && let Some(source) =
            document.and_then(|document| find_yaml_parent(document, node))
    {
        values.extend(source.get("config").and_then(|config| config.get(key)));
    }
    let path = find_path(node);
    for project in project_files {
        if let Some(section) = project.get(section_of(node)) {
            collect_project_settings(section, &path, key, &mut values);
        }
    }
    for value in values {
        let written = write_yaml_value(value);
        let is_jinja = written.contains("{{") || written.contains("{%");
        let mut items = Vec::new();
        collect_yaml_scalars(value, &mut items);
        origins.push(Origin {
            literal: (!is_jinja).then(|| written.clone()),
            literal_items: (!is_jinja).then_some(items),
            written,
        });
    }
    origins
}

/// The section of `dbt_project.yml` that configures the kind of node.
fn section_of(node: &ProjectNode) -> &'static str {
    match node.kind {
        NodeKind::Model => "models",
        NodeKind::Seed => "seeds",
        NodeKind::Snapshot => "snapshots",
        NodeKind::Source => "sources",
    }
}

/// The package, the folders and the name that `dbt_project.yml` keys a node by.
fn find_path(node: &ProjectNode) -> Vec<String> {
    let mut path: Vec<String> = Vec::new();
    path.extend(node.id.0.split('.').nth(1).map(str::to_string));
    match node.kind {
        NodeKind::Source => {
            path.extend(node.id.0.split('.').nth(2).map(str::to_string))
        }
        _ => {
            let folders = node
                .file_path
                .as_deref()
                .and_then(Path::parent)
                .into_iter()
                .flat_map(Path::components);
            path.extend(
                folders
                    .skip(1)
                    .map(|folder| folder.as_os_str().to_string_lossy().to_string()),
            );
        }
    }
    path.push(node.name.clone());
    path
}

fn collect_project_settings<'v>(
    level: &'v Value,
    path: &[String],
    key: &str,
    values: &mut Vec<&'v Value>,
) {
    let Some(entries) = level.as_mapping() else {
        return;
    };
    for (name, value) in entries {
        let Some(name) = name.as_str() else {
            continue;
        };
        if name.trim_start_matches('+') == key {
            values.push(value);
        }
        if let (true, Some((first, rest))) =
            (value.as_mapping().is_some(), path.split_first())
            && name == first
        {
            collect_project_settings(value, rest, key, values);
        }
    }
}

/// A YAML value as it is written: a list as its items, a map as its values, joined.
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
        Value::Mapping(entries, _) => entries
            .values()
            .map(write_yaml_value)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// Every scalar of a YAML value, as a card would word it.
fn collect_yaml_scalars(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Sequence(items, _) => items
            .iter()
            .for_each(|item| collect_yaml_scalars(item, found)),
        Value::Mapping(entries, _) => entries
            .values()
            .for_each(|entry| collect_yaml_scalars(entry, found)),
        _ => found.push(write_yaml_value(value)),
    }
}

/// Splits at the commas outside brackets and quotes.
fn split_arguments(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (at, character) in text.char_indices() {
        match (quote, character) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                pieces.push(&text[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    pieces.push(&text[start..]);
    pieces
}

/// The text of `key=…` in `config(…)`, up to the comma that ends it.
fn find_keyword_argument<'t>(call: &'t str, key: &str) -> Option<&'t str> {
    let open = call.find('(')?;
    let inside = call[open + 1..].trim_end().strip_suffix(')')?;
    split_arguments(inside).into_iter().find_map(|piece| {
        let (name, value) = piece.split_once('=')?;
        (name.trim() == key).then(|| value.trim())
    })
}

/// What a literal argument of a call gives, as a card words it: a quoted string, a number,
/// a truth value, or a list of those.
fn read_literal(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(items) = text
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
    {
        let items: Option<Vec<String>> = split_arguments(items)
            .into_iter()
            .filter(|item| !item.trim().is_empty())
            .map(read_scalar)
            .collect();
        return items.map(|items| items.join(", "));
    }
    read_scalar(text)
}

/// The scalars of a literal argument written as a list or a map of scalars, nested as
/// deep as it goes; `None` when anything in it is not a literal.
fn read_literal_items(text: &str) -> Option<Vec<String>> {
    let mut items = Vec::new();
    let mut rest = text.trim();
    while let Some(next) = rest.chars().next() {
        match next {
            '[' | ']' | '{' | '}' | ',' | ':' => rest = rest[1..].trim_start(),
            '\'' | '"' => {
                let end = rest[1..].find(next)? + 1;
                items.push(read_scalar(&rest[..=end])?);
                rest = rest[end + 1..].trim_start();
            }
            _ => {
                let end = rest
                    .find(|c: char| {
                        matches!(c, '[' | ']' | '{' | '}' | ',' | ':')
                            || c.is_whitespace()
                    })
                    .unwrap_or(rest.len());
                items.push(read_scalar(&rest[..end])?);
                rest = rest[end..].trim_start();
            }
        }
    }
    Some(items)
}

fn read_scalar(text: &str) -> Option<String> {
    let text = text.trim();
    for quote in ['\'', '"'] {
        if let Some(inner) = text
            .strip_prefix(quote)
            .and_then(|text| text.strip_suffix(quote))
        {
            let plain = !inner.contains([quote, '\\', '{']);
            return plain.then(|| inner.to_string());
        }
    }
    match text {
        "True" | "true" => Some("true".to_string()),
        "False" | "false" => Some("false".to_string()),
        _ => text.parse::<f64>().is_ok().then(|| text.to_string()),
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
        assert_eq!(find_keyword_argument(call, "sort_key"), None);
    }

    #[test]
    fn a_literal_argument_gives_what_a_card_would_say() {
        assert_eq!(read_literal("['a', \"b\"]").as_deref(), Some("a, b"));
        assert_eq!(read_literal("'table'").as_deref(), Some("table"));
        assert_eq!(read_literal("4").as_deref(), Some("4"));
        assert_eq!(read_literal("True").as_deref(), Some("true"));
        assert_eq!(read_literal("[env_var('A')]"), None);
        assert_eq!(read_literal("[t]"), None);
        assert_eq!(read_literal("'{{ x }}'"), None);
    }
}
