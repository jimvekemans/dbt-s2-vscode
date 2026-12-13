//! Columns in YAML: the ones a model returns and its entry does not list, and the
//! entry of a model that has none.

use std::path::{Path, PathBuf};

use s2_graph::NodeLineage;
use s2_project::{Contract, NodeId, ProjectNode};
use s2_sql::{SqlText, TextSpan};

use crate::World;
use crate::changes::{ChangeSet, Edit, NewFile, Proof};
use crate::names::same_column;
use crate::refusal::Refusal;
use crate::star::nothing;
use crate::yaml::YamlText;

/// What a new entry says about a column.
pub(crate) struct ColumnStyle {
    pub description: bool,
    pub data_type: bool,
}

/// A column as a new entry writes it.
pub(crate) struct ColumnToWrite<'a> {
    pub name: &'a str,
    pub data_type: Option<&'a str>,
}

impl<'a> ColumnToWrite<'a> {
    fn of_node(column: &'a s2_graph::NodeColumn) -> ColumnToWrite<'a> {
        ColumnToWrite {
            name: &column.name,
            data_type: column.data_type.as_deref(),
        }
    }
}

/// The columns of the model that its YAML entry does not list, or the whole entry.
pub fn plan_yaml_columns(world: &World, model: &NodeId) -> Result<ChangeSet, Refusal> {
    let node = world
        .project
        .snapshot
        .nodes
        .get(model)
        .ok_or(Refusal::NoName)?;
    let lineage = world
        .project
        .lineage
        .find_node(model)
        .ok_or(Refusal::NoName)?;
    if lineage.columns.is_empty() {
        return Err(nothing(&format!(
            "{} returns no column that is known.",
            node.name
        )));
    }
    match find_entry_file(world, node) {
        Some((path, text)) => add_columns(node, lineage, &path, &text),
        None => describe_model(world, node, lineage),
    }
}

/// The name of the model whose entry in the `models:` list of a properties file holds
/// `offset`.
pub fn find_model_entry_at(text: &str, offset: usize) -> Option<String> {
    let yaml = YamlText::new(text);
    let line = yaml.find_line_of(offset)?;
    let (section, name, _) = yaml.find_entry_at(line)?;
    (section == "models").then_some(name)
}

/// The file whose `models:` or `snapshots:` has an entry named like the model.
fn find_entry_file(world: &World, node: &ProjectNode) -> Option<(PathBuf, String)> {
    let mut candidates: Vec<PathBuf> = node.yaml_path.iter().cloned().collect();
    candidates.extend(world.files.list_files());
    for path in candidates {
        if !crate::yaml::is_yaml_file(&path) {
            continue;
        }
        let Some(text) = world.files.read_file(&path) else {
            continue;
        };
        let yaml = YamlText::new(&text);
        let found = ["models", "snapshots"]
            .iter()
            .any(|section| yaml.find_entry(section, &node.name).is_some());
        if found {
            return Some((path, text));
        }
    }
    None
}

fn add_columns(
    node: &ProjectNode,
    lineage: &NodeLineage,
    path: &Path,
    text: &str,
) -> Result<ChangeSet, Refusal> {
    let yaml = YamlText::new(text);
    let entry = ["models", "snapshots"]
        .iter()
        .find_map(|section| yaml.find_entry(section, &node.name))
        .ok_or(Refusal::NoName)?;
    let listed = yaml.find_columns(entry.clone());
    let missing: Vec<ColumnToWrite> = lineage
        .columns
        .iter()
        .filter(|column| {
            !listed
                .iter()
                .any(|known| same_column(&known.name, &column.name))
        })
        .map(ColumnToWrite::of_node)
        .collect();
    if missing.is_empty() {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        return Err(nothing(&format!(
            "{name} lists every column of {}.",
            node.name
        )));
    }
    let style = ColumnStyle {
        description: node
            .declared_columns
            .iter()
            .any(|column| !column.description.is_empty()),
        data_type: node
            .declared_columns
            .iter()
            .any(|column| column.data_type.is_some()),
    };
    let sql = SqlText::new(text);
    let mut replaced = TextSpan::new(0, 0);
    let (offset, mut written) = match listed.last() {
        Some(last) => {
            let indent = yaml_indent_of(&yaml, last.lines.start);
            let end = last.lines.end;
            let at = match end < yaml.line_count() {
                true => yaml.line_start(end),
                false => text.len(),
            };
            (at, column_lines(&missing, &style, indent, false))
        }
        None => {
            let key_indent = yaml.find_key_indent(&entry);
            let line_end = |line: usize| match line < yaml.line_count() {
                true => yaml.line_start(line),
                false => text.len(),
            };
            let (from, at) = match yaml.find_key_value(entry.clone(), "columns") {
                None => (line_end(entry.end), line_end(entry.end)),
                Some((line, "" | "[]" | "~" | "null")) => {
                    (yaml.line_start(line), line_end(line + 1))
                }
                Some(_) => {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default();
                    return Err(nothing(&format!(
                        "{name} lists the columns of {} in brackets: add them there by \
                         hand.",
                        node.name
                    )));
                }
            };
            let mut lines = format!("{}columns:\n", " ".repeat(key_indent));
            lines.push_str(&column_lines(&missing, &style, key_indent + 2, false));
            if from < at && at == text.len() && !text.ends_with('\n') {
                lines.pop();
            }
            replaced = TextSpan::new(from, at);
            (at, lines)
        }
    };
    if replaced.is_empty()
        && offset == text.len()
        && !text.is_empty()
        && !text.ends_with('\n')
    {
        written.insert(0, '\n');
    }
    let span = match replaced.is_empty() {
        true => TextSpan::new(offset, offset),
        false => replaced,
    };
    let count = missing.len();
    let noun = if count == 1 { "column" } else { "columns" };
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut changes = ChangeSet::new(
        format!("Add {count} {noun} to {file_name}"),
        Proof::NothingRead,
    );
    changes.edits.push(Edit::replace(
        path.to_path_buf(),
        &sql,
        span,
        &written,
        None,
    ));
    Ok(changes)
}

/// Words that a YAML reader takes for another kind of value.
const NOT_STRINGS: [&str; 10] = [
    "null", "true", "false", "yes", "no", "on", "off", "y", "n", "nan",
];

/// A value as a YAML scalar that reads back as the same string: bare when it can be,
/// else in double quotes.
pub(crate) fn write_scalar(value: &str) -> String {
    let starts_like_a_word = value
        .chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_');
    let breaks_a_line =
        |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}');
    let is_bare = starts_like_a_word
        && !value.contains(breaks_a_line)
        && !value.contains(": ")
        && !value.contains(" #")
        && !value.ends_with([':', ' '])
        && !NOT_STRINGS
            .iter()
            .any(|word| word.eq_ignore_ascii_case(value));
    if is_bare {
        return value.to_string();
    }
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for c in value.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            c if breaks_a_line(c) => quoted.push_str(&format!("\\u{:04x}", c as u32)),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The indent of the `- name:` line.
fn yaml_indent_of(yaml: &YamlText, line: usize) -> usize {
    let text = yaml.line_text(line);
    text.len() - text.trim_start().len()
}

/// `- name:` lines of columns written at `indent`.
pub(crate) fn column_lines(
    columns: &[ColumnToWrite],
    style: &ColumnStyle,
    indent: usize,
    every_type: bool,
) -> String {
    let mut lines = String::new();
    for column in columns {
        lines.push_str(&format!(
            "{}- name: {}\n",
            " ".repeat(indent),
            write_scalar(column.name)
        ));
        let inner = " ".repeat(indent + 2);
        if style.description {
            lines.push_str(&format!("{inner}description: \"\"\n"));
        }
        let typed = (style.data_type || every_type)
            .then_some(column.data_type)
            .flatten();
        if let Some(data_type) = typed {
            lines.push_str(&format!("{inner}data_type: {}\n", write_scalar(data_type)));
        }
    }
    lines
}

/// A model without an entry: its own file, or the one `models:` list of its folder.
fn describe_model(
    world: &World,
    node: &ProjectNode,
    lineage: &NodeLineage,
) -> Result<ChangeSet, Refusal> {
    let folder = node
        .file_path
        .as_ref()
        .and_then(|file| file.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let siblings = find_lists_in(world, &folder);
    let every_type = node.config.contract == Contract::Enforced;
    let style = ColumnStyle {
        description: true,
        data_type: false,
    };
    let columns: Vec<ColumnToWrite> =
        lineage.columns.iter().map(ColumnToWrite::of_node).collect();
    match siblings.as_slice() {
        [(path, text)] => {
            let yaml = YamlText::new(text);
            let indent = yaml.find_item_indent("models").unwrap_or(2);
            let end = yaml.find_section_end("models").unwrap_or(0);
            let at = match end < yaml.line_count() {
                true => yaml.line_start(end),
                false => text.len(),
            };
            let mut written = write_entry(node, &columns, &style, indent, every_type);
            if at == text.len() && !text.is_empty() && !text.ends_with('\n') {
                written.insert(0, '\n');
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut changes = ChangeSet::new(
                format!("Describe {} in {name}", node.name),
                Proof::NothingRead,
            );
            changes.edits.push(Edit::replace(
                path.clone(),
                &SqlText::new(text),
                TextSpan::new(at, at),
                &written,
                None,
            ));
            Ok(changes)
        }
        _ => {
            let path = folder.join(format!("{}.yml", node.name));
            let body = write_entry(node, &columns, &style, 2, every_type);
            let text = format!("version: 2\n\nmodels:\n{body}");
            let mut changes = ChangeSet::new(
                format!("Describe {} in {}.yml", node.name, node.name),
                Proof::NothingRead,
            );
            changes.new_files.push(NewFile { path, text });
            Ok(changes)
        }
    }
}

/// The YAML files of the folder that have a `models:` list.
fn find_lists_in(world: &World, folder: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for path in world.files.list_files() {
        let direct = path.parent() == Some(folder);
        if !direct || !crate::yaml::is_yaml_file(&path) {
            continue;
        }
        let Some(text) = world.files.read_file(&path) else {
            continue;
        };
        if YamlText::new(&text).has_section("models") {
            found.push((path, text));
        }
    }
    found
}

fn write_entry(
    node: &ProjectNode,
    columns: &[ColumnToWrite],
    style: &ColumnStyle,
    indent: usize,
    every_type: bool,
) -> String {
    let pad = " ".repeat(indent);
    let inner = " ".repeat(indent + 2);
    let mut text = format!(
        "{pad}- name: {}\n{inner}description: \"\"\n{inner}columns:\n",
        write_scalar(&node.name)
    );
    text.push_str(&column_lines(columns, style, indent + 4, every_type));
    text
}
