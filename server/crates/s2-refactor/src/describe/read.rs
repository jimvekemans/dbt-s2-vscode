//! What a model's properties file says of its descriptions, and why none can be saved.

use std::ops::Range;
use std::path::{Path, PathBuf};

use s2_project::{NodeId, ProjectNode};
use s2_sql::TextSpan;

use crate::World;
use crate::describe::{
    DescribeRefusal, DescriptionText, EntryInFile, EntryPlace, ListedColumn,
    ModelDescriptions, find_documentable, is_documentable,
};
use crate::names::same_column;
use crate::splice::FileLines;
use crate::yaml::{ValueSpan, YamlText};
use crate::yaml_columns::{
    find_entry_file, find_entry_in, find_folder_of, find_lists_in, find_model_entry_at,
    find_new_entry_file, section_of,
};

/// What the entry of the model says of its descriptions, as the text on screen has it,
/// and where one would be written when there is none.
pub fn read_descriptions(
    world: &World,
    model: &NodeId,
) -> Result<ModelDescriptions, DescribeRefusal> {
    let node = find_documentable(world, model)?;
    let found = find_entry_file(world, node).and_then(|(path, text)| {
        let yaml = YamlText::new(&text);
        let lines = find_entry_in(&yaml, node)?;
        let entry = EntryInFile {
            path: &path,
            file: FileLines::new(&yaml, &text),
            lines,
        };
        Some(read_entry(world, node, &entry))
    });
    Ok(found.unwrap_or_else(|| read_missing_entry(world, node)))
}

/// The model or snapshot whose entry in a properties file holds `offset`.
pub fn find_entry_node_at(
    world: &World,
    file: &Path,
    text: &str,
    offset: usize,
) -> Option<NodeId> {
    let name = find_model_entry_at(text, offset)?;
    let named: Vec<&ProjectNode> = world
        .project
        .snapshot
        .enabled_nodes()
        .filter(|node| node.name == name && is_documentable(world, node))
        .collect();
    // Two models of one name are in packages of their own; this file's is the one meant.
    let here = named
        .iter()
        .find(|node| node.yaml_path.as_deref() == Some(file));
    here.or(named.first()).map(|node| node.id.clone())
}

fn read_entry(
    world: &World,
    node: &ProjectNode,
    entry: &EntryInFile,
) -> ModelDescriptions {
    let yaml = entry.file.yaml;
    let at = yaml.line_start(entry.lines.start);
    let name = yaml
        .find_entry_name(&entry.lines)
        .map_or(TextSpan::new(at, at), |(_, span)| span);
    ModelDescriptions {
        entry: Some(EntryPlace {
            file: entry.path.to_path_buf(),
            name,
        }),
        writes_to: entry.path.to_path_buf(),
        creates_file: false,
        description: read_description_at(yaml, &entry.lines, None).0,
        tests: yaml.find_test_names(&entry.lines),
        columns: read_listed_columns(node, yaml, &entry.lines),
        not_editable: find_obstacle(world, node, entry),
    }
}

fn read_listed_columns(
    node: &ProjectNode,
    yaml: &YamlText,
    entry: &Range<usize>,
) -> Vec<ListedColumn> {
    yaml.find_columns(entry.clone())
        .into_iter()
        .map(|column| {
            let rendered = find_rendered_description(node, &column.name);
            ListedColumn {
                description: read_description_at(yaml, &column.lines, rendered).0,
                tests: yaml.find_test_names(&column.lines),
                name: column.name,
            }
        })
        .collect()
}

/// The description dbt has of a column, rendered: what `doc()` stands for.
pub(super) fn find_rendered_description<'n>(
    node: &'n ProjectNode,
    column: &str,
) -> Option<&'n str> {
    node.declared_columns
        .iter()
        .find(|declared| same_column(&declared.name, column))
        .map(|declared| declared.description.as_str())
}

/// Where the description of an entry or a column is written.
pub(super) struct DescriptionAt {
    /// `None` when the key is there and its value is no text.
    pub value: Option<ValueSpan>,
}

/// The description of the lines of an entry or a column, and where it is written when it
/// is. One written with Jinja, or in a form that is no text, is read only: Jinja shows
/// `rendered` when dbt S2 has it, else the text as written.
pub(super) fn read_description_at(
    yaml: &YamlText,
    lines: &Range<usize>,
    rendered: Option<&str>,
) -> (DescriptionText, Option<DescriptionAt>) {
    let Some(line) = yaml.find_key_line(lines, "description") else {
        return (DescriptionText::default(), None);
    };
    match yaml.find_value_span(line) {
        None => {
            let text = read_only(yaml.find_value_of(line));
            (text, Some(DescriptionAt { value: None }))
        }
        Some(value) => {
            let text = read_value_text(yaml, &value, rendered);
            (text, Some(DescriptionAt { value: Some(value) }))
        }
    }
}

fn read_value_text(
    yaml: &YamlText,
    value: &ValueSpan,
    rendered: Option<&str>,
) -> DescriptionText {
    let written = yaml.slice(value.span);
    let decoded = yaml.read_value(value);
    let jinja = written.contains("{{") || written.contains("{%");
    match (jinja, decoded) {
        (true, decoded) => read_only(
            rendered
                .map(str::to_string)
                .or(decoded)
                .unwrap_or_else(|| written.to_string()),
        ),
        (false, Some(text)) => DescriptionText {
            text,
            read_only: false,
        },
        (false, None) => read_only(written),
    }
}

fn read_only(text: impl Into<String>) -> DescriptionText {
    DescriptionText {
        text: text.into(),
        read_only: true,
    }
}

/// Why nothing can be saved in the file of the entry, when so.
pub(super) fn find_obstacle(
    world: &World,
    node: &ProjectNode,
    entry: &EntryInFile,
) -> Option<DescribeRefusal> {
    let yaml = entry.file.yaml;
    let file = entry.path.to_path_buf();
    let model = node.name.clone();
    if world.files.links_outside(entry.path) {
        return Some(DescribeRefusal::LinkedOutside { file });
    }
    if yaml.is_written_in_braces(&entry.lines) {
        return Some(DescribeRefusal::EntryInBraces { file, model });
    }
    if yaml.has_anchor_or_alias_in_structure(entry.lines.clone()) {
        return Some(DescribeRefusal::AnchorOrAlias { file, model });
    }
    is_written_in_flow_style(yaml, &entry.lines)
        .then_some(DescribeRefusal::ColumnsInBrackets { file, model })
}

/// The `columns:` of the entry is a list in brackets, or one of its columns is a mapping
/// in braces.
fn is_written_in_flow_style(yaml: &YamlText, entry: &Range<usize>) -> bool {
    let in_brackets = yaml
        .find_columns_key(entry)
        .is_some_and(|key| !is_empty_value(yaml.find_value_of(key)));
    in_brackets
        || yaml
            .find_columns(entry.clone())
            .iter()
            .any(|column| yaml.is_written_in_braces(&column.lines))
}

fn is_empty_value(value: &str) -> bool {
    matches!(value, "" | "[]" | "~" | "null")
}

/// Where the entry of a model that has none would be written, and what stands in the way.
pub(super) struct NewHome {
    pub path: PathBuf,
    pub creates_file: bool,
    pub obstacle: Option<DescribeRefusal>,
}

pub(super) fn find_new_home(world: &World, node: &ProjectNode) -> NewHome {
    if let Some(unseen) = find_unseen_entry(world, node) {
        return unseen;
    }
    let lists = find_lists_in(world, &find_folder_of(node), section_of(node));
    match lists.as_slice() {
        [list] => NewHome {
            path: list.0.clone(),
            creates_file: false,
            obstacle: find_obstacle_of_list(world, node, list),
        },
        _ => find_new_file_home(world, node),
    }
}

/// dbt read an entry of the model in a file where these lines show none (its `name:` is
/// not its first key, say): a second entry is never written beside it.
fn find_unseen_entry(world: &World, node: &ProjectNode) -> Option<NewHome> {
    let file = node.yaml_path.as_ref()?;
    world.files.has_file(file).then(|| NewHome {
        path: file.clone(),
        creates_file: false,
        obstacle: Some(DescribeRefusal::CannotPlace { file: file.clone() }),
    })
}

/// The list the entry goes into is a link out of the project, or a list in brackets,
/// which has no lines to add one to.
fn find_obstacle_of_list(
    world: &World,
    node: &ProjectNode,
    (path, text): &(PathBuf, String),
) -> Option<DescribeRefusal> {
    if world.files.links_outside(path) {
        return Some(DescribeRefusal::LinkedOutside { file: path.clone() });
    }
    let section = section_of(node);
    let (_, value) = YamlText::new(text).find_section_value(section)?;
    (!is_empty_value(value)).then(|| DescribeRefusal::ListInBrackets {
        file: path.clone(),
        section,
        model: node.name.clone(),
    })
}

fn find_new_file_home(world: &World, node: &ProjectNode) -> NewHome {
    let path = find_new_entry_file(node);
    let folder_links_out = path
        .parent()
        .is_some_and(|folder| world.files.links_outside(folder));
    let links_out = folder_links_out || world.files.links_outside(&path);
    let exists = world.files.has_file(&path);
    let obstacle = match (links_out, exists) {
        (true, _) => Some(DescribeRefusal::LinkedOutside { file: path.clone() }),
        (false, true) => Some(DescribeRefusal::FileInTheWay {
            file: path.clone(),
            model: node.name.clone(),
        }),
        (false, false) => None,
    };
    NewHome {
        creates_file: !exists,
        path,
        obstacle,
    }
}

fn read_missing_entry(world: &World, node: &ProjectNode) -> ModelDescriptions {
    let home = find_new_home(world, node);
    ModelDescriptions {
        entry: None,
        writes_to: home.path,
        creates_file: home.creates_file,
        description: DescriptionText::default(),
        tests: Vec::new(),
        columns: Vec::new(),
        not_editable: home.obstacle,
    }
}
