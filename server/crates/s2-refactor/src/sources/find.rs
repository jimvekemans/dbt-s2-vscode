//! Finding the tables a project reads that no YAML declares, and the sources files
//! that could declare them.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use s2_catalog::{Column, RelationKey, SchemaLookup};
use s2_draft::{CallArgument, TagKind, scan_jinja};
use s2_project::{NodeKind, ProjectNode};
use s2_sql::TextSpan;

use super::words::{MissingKind, MissingSource, ReadPlace, SourceFile};
use crate::World;
use crate::hand_reads::{gather_hand_reads, is_same_relation};
use crate::view::{find_package, has_template};
use crate::yaml::{YamlText, is_yaml_file};

/// The tables the project reads that no YAML declares: calls of `source()` first, then
/// the names written by hand, each group by source and table.
pub fn find_missing_sources(world: &World) -> Vec<MissingSource> {
    let declared = gather_declared_sources(world);
    let mut found = gather_missing_calls(world, &declared);
    found.extend(gather_missing_hand_written(world, &declared));
    found
}

/// Every YAML file in a folder of models that has a `sources:` list.
pub fn find_source_files(world: &World) -> Vec<SourceFile> {
    let mut files: Vec<SourceFile> = Vec::new();
    for declared in gather_declared_sources(world) {
        match files.iter_mut().find(|known| known.file == declared.file) {
            Some(known) => known.sources.push(declared.name),
            None => files.push(SourceFile {
                file: declared.file,
                sources: vec![declared.name],
            }),
        }
    }
    files
}

/// Where a sources file is made when the project has none to add to.
pub fn find_new_sources_file(world: &World) -> PathBuf {
    let folder = world.files.model_folders().into_iter().next();
    folder
        .unwrap_or_else(|| PathBuf::from("models"))
        .join("sources.yml")
}

/// A source a YAML file of the project declares.
struct DeclaredSource {
    file: PathBuf,
    name: String,
    database: Option<String>,
}

pub(super) fn is_in_models(world: &World, file: &Path) -> bool {
    let plain = file
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    plain
        && world
            .files
            .model_folders()
            .iter()
            .any(|folder| file.starts_with(folder))
}

fn gather_declared_sources(world: &World) -> Vec<DeclaredSource> {
    let mut found = Vec::new();
    for file in world.files.list_files() {
        if !is_yaml_file(&file) || !is_in_models(world, &file) {
            continue;
        }
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        let yaml = YamlText::new(&text);
        for name in yaml.find_item_names("sources") {
            let database = yaml
                .find_entry("sources", &name)
                .and_then(|entry| read_database(&yaml, &entry));
            found.push(DeclaredSource {
                file: file.clone(),
                name,
                database,
            });
        }
    }
    found
}

/// The `database:` of an entry, else its `schema:`: SingleStore has no schema level.
pub(super) fn read_database(yaml: &YamlText, entry: &Range<usize>) -> Option<String> {
    yaml.find_key_text(entry, "database")
        .or_else(|| yaml.find_key_text(entry, "schema"))
}

/// The source and the table of a source node, from its id.
fn find_names_of_source(node: &ProjectNode) -> Option<(String, String)> {
    let parts: Vec<&str> = node.id.0.splitn(4, '.').collect();
    let [_, _, source, table] = parts.as_slice() else {
        return None;
    };
    Some((source.to_string(), table.to_string()))
}

/// The tables the project's nodes declare as sources, with the file that declares each.
pub(super) fn gather_declared_tables(
    world: &World,
) -> BTreeMap<(String, String), Option<PathBuf>> {
    world
        .project
        .snapshot
        .nodes
        .values()
        .filter(|node| node.kind == NodeKind::Source)
        .filter_map(|node| Some((find_names_of_source(node)?, node.file_path.clone())))
        .collect()
}

fn gather_missing_calls(
    world: &World,
    declared: &[DeclaredSource],
) -> Vec<MissingSource> {
    gather_calls(world)
        .into_iter()
        .map(|((source, table), read_by)| {
            let home = declared.iter().find(|known| known.name == source);
            let database = home.and_then(|known| known.database.as_deref());
            MissingSource {
                kind: MissingKind::UndeclaredCall,
                known_columns: count_warehouse_columns(world, database, &table),
                suggested_file: suggest_file(declared, &source, None),
                database: None,
                source,
                table,
                read_by,
            }
        })
        .collect()
}

/// Every `source('a', 'b')` with two quoted arguments that no node declares, by source
/// and table: lexical on purpose, a model with an undeclared source does not render.
fn gather_calls(world: &World) -> BTreeMap<(String, String), Vec<ReadPlace>> {
    let declared = gather_declared_tables(world);
    let mut calls: BTreeMap<(String, String), Vec<ReadPlace>> = BTreeMap::new();
    for file in world.files.list_files() {
        if file.extension().is_none_or(|extension| extension != "sql") {
            continue;
        }
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        for (source, table, span) in find_source_calls(&text) {
            let key = (source, table);
            if !declared.contains_key(&key) {
                let place = ReadPlace {
                    file: file.clone(),
                    span,
                };
                calls.entry(key).or_default().push(place);
            }
        }
    }
    calls
}

/// The source, the table and the place of each call of `source()` with two quoted names.
fn find_source_calls(text: &str) -> Vec<(String, String, TextSpan)> {
    scan_jinja(text)
        .tags
        .into_iter()
        .filter(|tag| tag.kind != TagKind::Comment)
        .flat_map(|tag| tag.calls)
        .filter(|call| call.name == "source")
        .filter_map(|call| match call.arguments.as_slice() {
            [
                CallArgument::Text { value: source, .. },
                CallArgument::Text { value: table, .. },
            ] => Some((source.clone(), table.clone(), call.call)),
            _ => None,
        })
        .collect()
}

fn gather_missing_hand_written(
    world: &World,
    declared: &[DeclaredSource],
) -> Vec<MissingSource> {
    let mut found: Vec<MissingSource> = gather_hand_written(world)
        .into_values()
        .map(|(relation, read_by)| {
            describe_hand_written(world, declared, relation, read_by)
        })
        .collect();
    found.sort_by(|left, right| {
        (&left.source, &left.table).cmp(&(&right.source, &right.table))
    });
    found
}

fn describe_hand_written(
    world: &World,
    declared: &[DeclaredSource],
    relation: RelationKey,
    read_by: Vec<ReadPlace>,
) -> MissingSource {
    let source = suggest_source_name(declared, &relation.database);
    MissingSource {
        kind: MissingKind::HandWrittenTable,
        known_columns: count_warehouse_columns(
            world,
            Some(&relation.database),
            &relation.table,
        ),
        suggested_file: suggest_file(declared, &source, Some(&relation.database)),
        database: Some(relation.database),
        table: relation.table,
        source,
        read_by,
    }
}

/// The relations the models of the project name by hand and no node writes, by name
/// without regard to case, with every place that reads each.
fn gather_hand_written(
    world: &World,
) -> BTreeMap<(String, String), (RelationKey, Vec<ReadPlace>)> {
    let mut found: BTreeMap<(String, String), (RelationKey, Vec<ReadPlace>)> =
        BTreeMap::new();
    for (relation, place) in gather_hand_places(world) {
        let key = (
            relation.database.to_lowercase(),
            relation.table.to_lowercase(),
        );
        found
            .entry(key)
            .or_insert_with(|| (relation, Vec::new()))
            .1
            .push(place);
    }
    for (_, places) in found.values_mut() {
        places.sort_by(|left, right| {
            (&left.file, left.span.start).cmp(&(&right.file, right.span.start))
        });
    }
    found
}

/// Every place of the project's own models that names a relation no node writes.
fn gather_hand_places(world: &World) -> Vec<(RelationKey, ReadPlace)> {
    let mut places = Vec::new();
    for node in world
        .project
        .snapshot
        .enabled_nodes()
        .filter(|node| is_read_as_saved(world, node))
    {
        let Some(view) = world.find_view(&node.id) else {
            continue;
        };
        for read in gather_hand_reads(&view) {
            if !is_written_by_a_node(world, &read.relation) {
                let place = ReadPlace {
                    file: view.path.clone(),
                    span: read.span,
                };
                places.push((read.relation, place));
            }
        }
    }
    places
}

/// A model of the project whose lineage is of the text it has now: one that is open with
/// changes that are not saved has the lineage of its saved text, and its places are not
/// known (unless it is the model the request is about).
fn is_read_as_saved(world: &World, node: &ProjectNode) -> bool {
    let own = has_template(node) && find_package(world, node).is_none();
    let unsaved = world
        .unsaved
        .iter()
        .any(|file| Some(file) == node.file_path.as_ref());
    let open = world.open.is_some_and(|open| open.node.id == node.id);
    own && (open || !unsaved)
}

fn is_written_by_a_node(world: &World, relation: &RelationKey) -> bool {
    world
        .project
        .snapshot
        .enabled_nodes()
        .any(|node| is_same_relation(&node.relation, relation))
}

fn count_warehouse_columns(
    world: &World,
    database: Option<&str>,
    table: &str,
) -> usize {
    database.map_or(0, |database| {
        read_warehouse_columns(world, database, table).len()
    })
}

/// The columns the warehouse gave for the table, when dbt S2 has them.
pub(super) fn read_warehouse_columns(
    world: &World,
    database: &str,
    table: &str,
) -> Vec<Column> {
    let key = RelationKey::new(database, table);
    world
        .project
        .warehouse_schemas()
        .find_relation(&key)
        .map(|(_, schema)| schema.columns.clone())
        .unwrap_or_default()
}

/// The one source the project has in that database, else the database's name.
fn suggest_source_name(declared: &[DeclaredSource], database: &str) -> String {
    let names: BTreeSet<&str> = declared
        .iter()
        .filter(|known| is_database(known, database))
        .map(|known| known.name.as_str())
        .collect();
    match names.len() {
        1 => names.into_iter().next().unwrap_or(database).to_string(),
        _ => database.to_string(),
    }
}

fn is_database(known: &DeclaredSource, database: &str) -> bool {
    known
        .database
        .as_deref()
        .is_some_and(|found| found.eq_ignore_ascii_case(database))
}

/// The file that declares the source, else the one file with a source of that database.
fn suggest_file(
    declared: &[DeclaredSource],
    source: &str,
    database: Option<&str>,
) -> Option<PathBuf> {
    if let Some(known) = declared.iter().find(|known| known.name == source) {
        return Some(known.file.clone());
    }
    let database = database?;
    let files: BTreeSet<&PathBuf> = declared
        .iter()
        .filter(|known| is_database(known, database))
        .map(|known| &known.file)
        .collect();
    match files.len() {
        1 => files.into_iter().next().cloned(),
        _ => None,
    }
}
