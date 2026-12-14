//! Columns in YAML: the ones a model returns and its entry does not list, and the
//! entry of a model that has none.

use std::ops::Range;
use std::path::{Path, PathBuf};

use s2_graph::NodeLineage;
use s2_project::{Contract, NodeId, NodeKind, ProjectNode};

use crate::World;
use crate::changes::{ChangeSet, NewFile, Proof};
use crate::names::same_column;
use crate::refusal::Refusal;
use crate::splice::{self, FileLines, Splice};
use crate::star::nothing;
use crate::yaml::{ColumnEntry, YamlText, write_description_key};

/// What a new entry says about a column.
pub(crate) struct ColumnStyle {
    pub description: bool,
    pub data_type: bool,
}

/// A column as a new entry writes it.
pub(crate) struct ColumnToWrite<'a> {
    pub name: &'a str,
    pub data_type: Option<&'a str>,
    /// What a person typed; a column without one gets an empty description when the
    /// entry's columns say theirs.
    pub description: Option<&'a str>,
}

impl<'a> ColumnToWrite<'a> {
    pub(crate) fn of_node(column: &'a s2_graph::NodeColumn) -> ColumnToWrite<'a> {
        ColumnToWrite {
            name: &column.name,
            data_type: column.data_type.as_deref(),
            description: None,
        }
    }
}

/// What a new entry starts with.
pub(crate) struct NewEntry<'a> {
    pub description: &'a str,
    pub columns: Vec<ColumnToWrite<'a>>,
}

/// The list a new entry would go in is written in brackets.
pub(crate) struct ListInBrackets {
    pub file: PathBuf,
    pub section: &'static str,
}

/// The `models:` or `snapshots:` list that holds the entry of a node.
pub(crate) fn section_of(node: &ProjectNode) -> &'static str {
    match node.kind {
        NodeKind::Snapshot => "snapshots",
        _ => "models",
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

/// The name of the model or snapshot whose entry in the `models:` or `snapshots:` list of
/// a properties file holds `offset`.
pub fn find_model_entry_at(text: &str, offset: usize) -> Option<String> {
    let yaml = YamlText::new(text);
    let line = yaml.find_line_of(offset)?;
    let (section, name, _) = yaml.find_entry_at(line)?;
    matches!(section.as_str(), "models" | "snapshots").then_some(name)
}

/// The lines of the entry named like the node, in the list of its kind or the other.
pub(crate) fn find_entry_in(
    yaml: &YamlText,
    node: &ProjectNode,
) -> Option<Range<usize>> {
    ["models", "snapshots"]
        .iter()
        .find_map(|section| yaml.find_entry(section, &node.name))
}

/// The file whose `models:` or `snapshots:` has an entry named like the model.
pub(crate) fn find_entry_file(
    world: &World,
    node: &ProjectNode,
) -> Option<(PathBuf, String)> {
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
    let entry = find_entry_in(&yaml, node).ok_or(Refusal::NoName)?;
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
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    if missing.is_empty() {
        return Err(nothing(&format!(
            "{file_name} lists every column of {}.",
            node.name
        )));
    }
    let style = find_entry_style(node);
    let lines = FileLines::new(&yaml, text);
    let place = ColumnsPlace {
        file: &lines,
        entry: &entry,
        listed: &listed,
        style: &style,
    };
    let placed = place_columns(&place, &missing).map_err(|_| {
        nothing(&format!(
            "{file_name} lists the columns of {} in brackets: add them there by hand.",
            node.name
        ))
    })?;
    let count = missing.len();
    let noun = if count == 1 { "column" } else { "columns" };
    let mut changes = ChangeSet::new(
        format!("Add {count} {noun} to {file_name}"),
        Proof::NothingRead,
    );
    changes.edits = splice::prepare_edits(path, text, vec![placed]);
    Ok(changes)
}

/// What the columns an entry has already say: written as new columns are.
pub(crate) fn find_entry_style(node: &ProjectNode) -> ColumnStyle {
    ColumnStyle {
        description: node
            .declared_columns
            .iter()
            .any(|column| !column.description.is_empty()),
        data_type: node
            .declared_columns
            .iter()
            .any(|column| column.data_type.is_some()),
    }
}

/// A `columns:` key is written as a list in brackets, which has no lines to add to.
pub(crate) struct ColumnsInBrackets;

/// Where an entry stands in its file, and what its columns are written like.
pub(crate) struct ColumnsPlace<'a> {
    pub file: &'a FileLines<'a>,
    pub entry: &'a Range<usize>,
    /// The columns the entry lists.
    pub listed: &'a [ColumnEntry],
    pub style: &'a ColumnStyle,
}

/// The lines that add `missing` to an entry: after the last column it lists, in the place
/// of an empty `columns:`, or as a `columns:` key at the end of the entry.
pub(crate) fn place_columns(
    place: &ColumnsPlace,
    missing: &[ColumnToWrite],
) -> Result<Splice, ColumnsInBrackets> {
    match place.listed.last() {
        Some(last) => Ok(place_after_column(place, last, missing)),
        None => place_with_columns_key(place, missing),
    }
}

fn place_after_column(
    place: &ColumnsPlace,
    last: &ColumnEntry,
    missing: &[ColumnToWrite],
) -> Splice {
    let indent = yaml_indent_of(place.file.yaml, last.lines.start);
    let inserted = place.file.insert_before(last.lines.end, String::new());
    Splice {
        text: column_lines(missing, place.style, indent, false),
        ..inserted
    }
}

/// The entry lists no column: its empty `columns:` key is made the key with them, or the
/// key goes at the end of the entry.
fn place_with_columns_key(
    place: &ColumnsPlace,
    missing: &[ColumnToWrite],
) -> Result<Splice, ColumnsInBrackets> {
    let (yaml, text) = (place.file.yaml, place.file.text);
    let key_indent = yaml.find_key_indent(place.entry);
    let mut lines = format!("{}columns:\n", " ".repeat(key_indent));
    lines.push_str(&column_lines(missing, place.style, key_indent + 2, false));
    let key = yaml.find_key_value(place.entry.clone(), "columns");
    let span = match key {
        None => {
            place
                .file
                .insert_before(place.entry.end, String::new())
                .span
        }
        Some((line, "" | "[]" | "~" | "null")) => {
            place.file.replace(line, String::new()).span
        }
        Some(_) => return Err(ColumnsInBrackets),
    };
    // A last line without a line end is replaced whole: its replacement has none either.
    if !span.is_empty() && span.end == text.len() && !text.ends_with('\n') {
        lines.pop();
    }
    Ok(Splice { span, text: lines })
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
        match column.description.filter(|text| !text.is_empty()) {
            Some(text) => lines.push_str(&write_description_key(indent + 2, text)),
            None if style.description => {
                lines.push_str(&format!("{inner}description: \"\"\n"))
            }
            None => {}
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
    let entry = NewEntry {
        description: "",
        columns: lineage.columns.iter().map(ColumnToWrite::of_node).collect(),
    };
    plan_new_entry(world, node, &entry).map_err(|brackets| {
        let name = brackets
            .file
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        nothing(&format!(
            "{name} lists its {} in brackets: add the entry there by hand.",
            brackets.section
        ))
    })
}

/// The entry of a model that has none: appended to the one list of its folder, or the
/// first entry of a file named like the model.
pub(crate) fn plan_new_entry(
    world: &World,
    node: &ProjectNode,
    entry: &NewEntry,
) -> Result<ChangeSet, ListInBrackets> {
    let lists = find_lists_in(world, &find_folder_of(node), section_of(node));
    match lists.as_slice() {
        [(path, text)] => plan_entry_in_list(node, entry, path, text),
        _ => Ok(plan_entry_in_new_file(node, entry)),
    }
}

fn plan_entry_in_list(
    node: &ProjectNode,
    entry: &NewEntry,
    path: &Path,
    text: &str,
) -> Result<ChangeSet, ListInBrackets> {
    let section = section_of(node);
    let yaml = YamlText::new(text);
    let indent = yaml.find_item_indent(section).unwrap_or(2);
    let body = write_entry(node, entry, indent);
    let placed = place_entry(&FileLines::new(&yaml, text), path, section, body)?;
    let mut changes =
        ChangeSet::new(find_new_entry_title(node, path), Proof::NothingRead);
    changes.edits = splice::prepare_edits(path, text, vec![placed]);
    Ok(changes)
}

fn plan_entry_in_new_file(node: &ProjectNode, entry: &NewEntry) -> ChangeSet {
    let path = find_new_entry_file(node);
    let body = write_entry(node, entry, 2);
    let text = format!("version: 2\n\n{}:\n{body}", section_of(node));
    let mut changes =
        ChangeSet::new(find_new_entry_title(node, &path), Proof::NothingRead);
    changes.new_files.push(NewFile { path, text });
    changes
}

/// `Describe orders in orders.yml`.
fn find_new_entry_title(node: &ProjectNode, path: &Path) -> String {
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    format!("Describe {} in {file}", node.name)
}

/// The folder of the model's file, where its entry is looked for and written.
pub(crate) fn find_folder_of(node: &ProjectNode) -> PathBuf {
    node.file_path
        .as_ref()
        .and_then(|file| file.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// The file a model's entry goes into when its folder has not one list to hold it.
pub(crate) fn find_new_entry_file(node: &ProjectNode) -> PathBuf {
    find_folder_of(node).join(format!("{}.yml", node.name))
}

/// Where the entry goes in the list: after the last entry, or in the place of an empty
/// list.
fn place_entry(
    file: &FileLines,
    path: &Path,
    section: &'static str,
    body: String,
) -> Result<Splice, ListInBrackets> {
    let (header, value) = file.yaml.find_section_value(section).unwrap_or((0, ""));
    match value {
        "" => {
            let end = file.yaml.find_section_end(section).unwrap_or(0);
            Ok(file.insert_before(end, body))
        }
        "[]" | "~" | "null" => Ok(file.replace(header, format!("{section}:\n{body}"))),
        _ => Err(ListInBrackets {
            file: path.to_path_buf(),
            section,
        }),
    }
}

/// The YAML files of the folder that have the list.
pub(crate) fn find_lists_in(
    world: &World,
    folder: &Path,
    section: &str,
) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for path in world.files.list_files() {
        let direct = path.parent() == Some(folder);
        if !direct || !crate::yaml::is_yaml_file(&path) {
            continue;
        }
        let Some(text) = world.files.read_file(&path) else {
            continue;
        };
        if YamlText::new(&text).has_section(section) {
            found.push((path, text));
        }
    }
    found
}

/// The entry of a node as a list item at `indent`: its description, and its columns when it
/// has any. A contract writes every column's type, and every description key is there to
/// be filled in.
fn write_entry(node: &ProjectNode, entry: &NewEntry, indent: usize) -> String {
    let style = ColumnStyle {
        description: true,
        data_type: false,
    };
    let every_type = node.config.contract == Contract::Enforced;
    let pad = " ".repeat(indent);
    let mut text = format!("{pad}- name: {}\n", write_scalar(&node.name));
    text.push_str(&write_description_key(indent + 2, entry.description));
    if !entry.columns.is_empty() {
        text.push_str(&format!("{}columns:\n", " ".repeat(indent + 2)));
        text.push_str(&column_lines(
            &entry.columns,
            &style,
            indent + 4,
            every_type,
        ));
    }
    text
}
