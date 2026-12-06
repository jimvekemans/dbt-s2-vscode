//! The columns that YAML and `config()` list must be columns the model returns: each
//! column of an entry, each key setting, each column a test argument names, each
//! `field` of a `relationships` test pointing at the model. Compared with the project
//! before the edits, so a name that was wrong already is not blamed on the change.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use s2_catalog::SchemaLookup;
use s2_project::{NodeId, ProjectNode};
use s2_sql::{SqlText, TextSpan};

use crate::changes::apply_edits;
use crate::names::same_column;
use crate::verify::{Check, Difference, DifferenceKind, Standing, find_source_table};
use crate::view::has_template;
use crate::yaml::{YamlText, find_config_items};

/// A name a file lists as a column, in the text it is read from.
struct Listed {
    file: PathBuf,
    name: String,
    span: TextSpan,
}

pub(crate) fn check_listed_names(check: &Check) -> Vec<Difference> {
    let mut found = Vec::new();
    let nodes = gather_nodes(check);
    for id in &nodes {
        let Some(node) = check.world.project.snapshot.nodes.get(id) else {
            continue;
        };
        let (Some(before), Some(after)) = (
            find_columns_of(&check.world.project.catalog, node),
            find_columns_of(&check.schemas, node),
        ) else {
            continue;
        };
        let was = list_unknown(node, &|file| read_before(check, file), &before);
        let is = list_unknown(node, &|file| read_after(check, file), &after);
        found.extend(blame(check, node, &was, is));
    }
    found.extend(check_relationships(check, &nodes));
    found
}

/// The models and sources whose own YAML or `config()` is checked: those that are
/// touched, and those whose YAML file has edits.
fn gather_nodes(check: &Check) -> BTreeSet<NodeId> {
    let mut nodes: BTreeSet<NodeId> = BTreeSet::new();
    for node in crate::verify::gather_touched_models(check) {
        nodes.insert(node.id.clone());
    }
    for column in check.renames.keys() {
        nodes.insert(column.node.clone());
    }
    for node in check.world.project.snapshot.enabled_nodes() {
        let yaml_edited = node
            .yaml_path
            .as_ref()
            .is_some_and(|path| check.edits.contains_key(path));
        if yaml_edited {
            nodes.insert(node.id.clone());
        }
    }
    nodes
}

/// The columns of a node as the schemas have them; `None` when they are not all known.
fn find_columns_of(
    schemas: &dyn SchemaLookup,
    node: &ProjectNode,
) -> Option<Vec<String>> {
    let (_, schema) = schemas.find_relation(&node.relation)?;
    match schema.completeness {
        s2_catalog::Completeness::Open => None,
        s2_catalog::Completeness::Closed => Some(
            schema
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect(),
        ),
    }
}

fn read_before(check: &Check, file: &Path) -> Option<String> {
    check.world.files.read_file(file)
}

fn read_after(check: &Check, file: &Path) -> Option<String> {
    let text = check.world.files.read_file(file)?;
    match check.edits.get(file) {
        Some(edits) => Some(apply_edits(&text, edits)),
        None => Some(text),
    }
}

/// The names the node's YAML entry and `config()` list that are no column of it.
fn list_unknown(
    node: &ProjectNode,
    read: &dyn Fn(&Path) -> Option<String>,
    columns: &[String],
) -> Vec<Listed> {
    let mut listed = Vec::new();
    if let Some(path) = &node.yaml_path
        && let Some(text) = read(path)
    {
        let yaml = YamlText::new(&text);
        let entry = match has_template(node) {
            true => yaml
                .find_entry("models", &node.name)
                .or_else(|| yaml.find_entry("snapshots", &node.name)),
            false => find_source_table(&yaml, &node.id, &node.name),
        };
        if let Some(entry) = entry {
            for column in yaml.find_columns(entry.clone()) {
                listed.push(Listed {
                    file: path.clone(),
                    name: column.name,
                    span: column.name_span,
                });
            }
            for item in yaml.find_key_items(entry) {
                listed.push(Listed {
                    file: path.clone(),
                    name: item.name,
                    span: item.span,
                });
            }
        }
    }
    if let Some(path) = &node.file_path
        && has_template(node)
        && let Some(text) = read(path)
    {
        for item in find_config_items(&text) {
            listed.push(Listed {
                file: path.clone(),
                name: item.name,
                span: item.span,
            });
        }
    }
    listed.retain(|item| !columns.iter().any(|column| same_column(column, &item.name)));
    listed
}

/// The names that are no column now and were a column, or not listed, before.
fn blame(
    check: &Check,
    node: &ProjectNode,
    was: &[Listed],
    is: Vec<Listed>,
) -> Vec<Difference> {
    let mut known: Vec<&Listed> = was.iter().collect();
    let mut found = Vec::new();
    for item in is {
        let before = known.iter().position(|old| {
            old.file == item.file && same_column(&old.name, &item.name)
        });
        match before {
            Some(position) => {
                known.remove(position);
            }
            None => {
                found.push(difference(check, node, &item.file, item.span, &item.name))
            }
        }
    }
    found
}

/// Every `field` of a `relationships` test that points at a node whose columns are
/// known, in the files with the edits, and in the files that are edited.
fn check_relationships(check: &Check, nodes: &BTreeSet<NodeId>) -> Vec<Difference> {
    let world = &check.world;
    let mut found = Vec::new();
    for file in world.files.list_files() {
        if file.extension().is_none_or(|ext| ext != "yml") {
            continue;
        }
        let (Some(before), Some(after)) =
            (read_before(check, &file), read_after(check, &file))
        else {
            continue;
        };
        let edited = check.edits.contains_key(&file);
        let was = YamlText::new(&before).find_relationships();
        let sql = SqlText::new(&after);
        for test in YamlText::new(&after).find_relationships() {
            let Some(field) = &test.field else { continue };
            for node in world.project.snapshot.enabled_nodes() {
                if !crate::column::points_at(&test.to, node) {
                    continue;
                }
                if !edited && !nodes.contains(&node.id) {
                    continue;
                }
                let Some(columns) = find_columns_of(&check.schemas, node) else {
                    continue;
                };
                if columns
                    .iter()
                    .any(|column| same_column(column, &field.name))
                {
                    continue;
                }
                let known = find_columns_of(&world.project.catalog, node);
                let was_wrong = was.iter().any(|old| {
                    old.field
                        .as_ref()
                        .is_some_and(|old| same_column(&old.name, &field.name))
                        && known.as_ref().is_none_or(|known| {
                            !known.iter().any(|column| same_column(column, &field.name))
                        })
                });
                if !was_wrong {
                    found.push(difference_in(
                        node,
                        &file,
                        &sql,
                        field.span,
                        &field.name,
                    ));
                }
            }
        }
    }
    found
}

fn difference(
    check: &Check,
    node: &ProjectNode,
    file: &Path,
    span: TextSpan,
    name: &str,
) -> Difference {
    let text = read_after(check, file).unwrap_or_default();
    difference_in(node, file, &SqlText::new(&text), span, name)
}

fn difference_in(
    node: &ProjectNode,
    file: &Path,
    text: &SqlText,
    span: TextSpan,
    name: &str,
) -> Difference {
    Difference {
        model: node.id.clone(),
        file: file.to_path_buf(),
        variant: None,
        stands: Standing::AtPlace,
        at: text.line_column(span.start),
        span,
        kind: DifferenceKind::NotAColumn {
            name: name.to_string(),
        },
    }
}
