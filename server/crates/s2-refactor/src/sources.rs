//! Sources: the tables a project reads that no YAML declares, and the YAML that
//! declares them, by text splicing so that nothing else in a file moves.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use s2_catalog::{Column, RelationKey, SchemaLookup};
use s2_draft::{CallArgument, TagKind, scan_jinja};
use s2_project::{NodeKind, ProjectNode};
use s2_sql::{SqlText, TextSpan};

use crate::World;
use crate::changes::{ChangeSet, Edit, NewFile, Proof};
use crate::hand_reads::{gather_hand_reads, is_same_relation};
use crate::refusal::Refusal;
use crate::view::{find_package, has_template};
use crate::yaml::{ColumnEntry, YamlText, is_yaml_file};
use crate::yaml_columns::{ColumnStyle, ColumnToWrite, column_lines, write_scalar};

/// A place that reads a table: the call or the name, in the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPlace {
    pub file: PathBuf,
    pub span: TextSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingKind {
    /// A `source('a', 'b')` call that no YAML declares.
    UndeclaredCall,
    /// A `database.table` written by hand that no node of the project writes.
    HandWrittenTable,
}

/// A table the project reads and no sources file declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingSource {
    pub kind: MissingKind,
    /// As the call writes it; for a hand-written table the name dbt S2 suggests: the one
    /// source of that database, else the database's name.
    pub source: String,
    pub table: String,
    /// `None` for a call, which names no database.
    pub database: Option<String>,
    /// Every place that reads it, by file and place.
    pub read_by: Vec<ReadPlace>,
    /// Project-relative: the file that declares that source, else the one file with a
    /// source of that database.
    pub suggested_file: Option<PathBuf>,
    /// How many of its columns the warehouse gave.
    pub known_columns: usize,
}

/// A YAML file of the project, in a folder of models, with a `sources:` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub file: PathBuf,
    /// The names of the sources it declares, in its order.
    pub sources: Vec<String>,
}

/// A table to declare, and the file that declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceToAdd {
    pub source: String,
    pub table: String,
    /// Written as the source's `database` and `schema` when the source is new; `None`
    /// when it is not known.
    pub database: Option<String>,
    /// Project-relative: a YAML file in a folder of models, or one to create.
    pub file: PathBuf,
}

/// The name a source, a table or a database was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameOf {
    Source,
    Table,
    Database,
}

impl std::fmt::Display for NameOf {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            NameOf::Source => "source",
            NameOf::Table => "table",
            NameOf::Database => "database",
        })
    }
}

/// Why no source is declared.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourcesRefusal {
    #[error("{} lists its sources in brackets: add the table there by hand.", .file.display())]
    SourcesInBrackets { file: PathBuf },
    #[error(
        "{} writes the source {name} in brackets: add the table there by hand.",
        .file.display()
    )]
    SourceInBrackets { file: PathBuf, name: String },
    #[error(
        "{} lists the tables of {name} in brackets: add the table there by hand.",
        .file.display()
    )]
    TablesInBrackets { file: PathBuf, name: String },
    #[error(
        "{} uses a YAML anchor or alias in its sources: add the table there by hand.",
        .file.display()
    )]
    AnchorOrAlias { file: PathBuf },
    #[error("{} is not in a folder of models, where sources are declared.", .file.display())]
    OutsideModels { file: PathBuf },
    #[error("{} is not a YAML file: sources are declared in .yml or .yaml files.", .file.display())]
    NotYaml { file: PathBuf },
    #[error("{} cannot be read as text.", .file.display())]
    Unreadable { file: PathBuf },
    #[error(
        "{} is a link to a file outside the project, and dbt S2 does not write there.",
        .file.display()
    )]
    LinkedOutside { file: PathBuf },
    #[error("{source_name}.{table} is declared already in {}.", .file.display())]
    AlreadyDeclared {
        source_name: String,
        table: String,
        file: PathBuf,
    },
    #[error("The {what} name {name:?} is not one plain line of text.")]
    NotOnePlainLine { what: NameOf, name: String },
}

impl From<SourcesRefusal> for Refusal {
    fn from(refusal: SourcesRefusal) -> Refusal {
        Refusal::Sources(refusal)
    }
}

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

/// The edits of the sources files that declare the tables; nothing else of a file moves.
pub fn plan_add_sources(
    world: &World,
    items: &[SourceToAdd],
) -> Result<ChangeSet, Refusal> {
    let wanted = drop_repeats(items);
    refuse_odd_names(&wanted)?;
    let mut changes = ChangeSet::new(describe_title(&wanted), Proof::NothingRead);
    for (file, group) in group_by_file(&wanted) {
        refuse_misplaced_file(world, &file)?;
        let existing = read_existing_file(world, &file)?;
        refuse_declared(world, &file, existing.as_deref(), &group)?;
        match existing {
            Some(text) => changes
                .edits
                .extend(write_in_file(world, &file, &text, &group)?),
            None => changes.new_files.push(write_new_file(world, &file, &group)),
        }
    }
    Ok(changes)
}

/// A source a YAML file of the project declares.
struct DeclaredSource {
    file: PathBuf,
    name: String,
    database: Option<String>,
}

fn is_in_models(world: &World, file: &Path) -> bool {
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
fn read_database(yaml: &YamlText, entry: &Range<usize>) -> Option<String> {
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
fn gather_declared_tables(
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
fn read_warehouse_columns(world: &World, database: &str, table: &str) -> Vec<Column> {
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

/// The first of each source and table, in the order they came.
fn drop_repeats(items: &[SourceToAdd]) -> Vec<&SourceToAdd> {
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    items
        .iter()
        .filter(|item| seen.insert((item.source.as_str(), item.table.as_str())))
        .collect()
}

fn refuse_odd_names(items: &[&SourceToAdd]) -> Result<(), SourcesRefusal> {
    for item in items {
        let names = [
            (NameOf::Source, Some(&item.source)),
            (NameOf::Table, Some(&item.table)),
            (NameOf::Database, item.database.as_ref()),
        ];
        for (what, name) in names {
            let Some(name) = name else {
                continue;
            };
            if !is_one_plain_line(name) {
                return Err(SourcesRefusal::NotOnePlainLine {
                    what,
                    name: name.clone(),
                });
            }
        }
    }
    Ok(())
}

fn is_one_plain_line(name: &str) -> bool {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    !name.is_empty() && name == name.trim() && !name.contains(breaks)
}

fn describe_title(items: &[&SourceToAdd]) -> String {
    let files = group_by_file(items);
    match (items, files.as_slice()) {
        ([], _) => "Declare no table as a source".to_string(),
        ([only], _) => format!(
            "Declare {}.{} in {}",
            only.source,
            only.table,
            only.file.display()
        ),
        (_, [(file, _)]) => {
            format!("Declare {} tables in {}", items.len(), file.display())
        }
        _ => format!("Declare {} tables in {} files", items.len(), files.len()),
    }
}

/// The items of each file, files in the order they are first named.
fn group_by_file<'a>(
    items: &[&'a SourceToAdd],
) -> Vec<(PathBuf, Vec<&'a SourceToAdd>)> {
    let mut groups: Vec<(PathBuf, Vec<&SourceToAdd>)> = Vec::new();
    for item in items {
        match groups.iter_mut().find(|(file, _)| *file == item.file) {
            Some((_, group)) => group.push(item),
            None => groups.push((item.file.clone(), vec![item])),
        }
    }
    groups
}

fn refuse_misplaced_file(world: &World, file: &Path) -> Result<(), SourcesRefusal> {
    let file_is = |refusal: fn(PathBuf) -> SourcesRefusal| refusal(file.to_path_buf());
    if !is_in_models(world, file) {
        return Err(file_is(|file| SourcesRefusal::OutsideModels { file }));
    }
    if !is_yaml_file(file) {
        return Err(file_is(|file| SourcesRefusal::NotYaml { file }));
    }
    let folder_links_out = file
        .parent()
        .is_some_and(|folder| world.files.links_outside(folder));
    match world.files.links_outside(file) || folder_links_out {
        true => Err(file_is(|file| SourcesRefusal::LinkedOutside { file })),
        false => Ok(()),
    }
}

/// The text of the file, `None` for a file to create. Only a file the project lists is
/// read: the client names the path, and a pipe or a device is no file to read.
fn read_existing_file(
    world: &World,
    file: &Path,
) -> Result<Option<String>, SourcesRefusal> {
    let unreadable = || SourcesRefusal::Unreadable {
        file: file.to_path_buf(),
    };
    if world.files.list_files().iter().any(|listed| listed == file) {
        return world.files.read_file(file).map(Some).ok_or_else(unreadable);
    }
    match world.files.has_file(file) {
        true => Err(unreadable()),
        false => Ok(None),
    }
}

/// A table the project declares already, wherever it is declared, or the file has.
fn refuse_declared(
    world: &World,
    file: &Path,
    text: Option<&str>,
    items: &[&SourceToAdd],
) -> Result<(), SourcesRefusal> {
    let declared = gather_declared_tables(world);
    let yaml = text.map(YamlText::new);
    for item in items {
        let key = (item.source.clone(), item.table.clone());
        let here = yaml.as_ref().is_some_and(|yaml| {
            yaml.find_table_entry(&item.source, &item.table).is_some()
        });
        let found = match (declared.get(&key), here) {
            (Some(declaring), _) => declaring.clone().or(Some(file.to_path_buf())),
            (None, true) => Some(file.to_path_buf()),
            (None, false) => None,
        };
        if let Some(found) = found {
            return Err(SourcesRefusal::AlreadyDeclared {
                source_name: item.source.clone(),
                table: item.table.clone(),
                file: found,
            });
        }
    }
    Ok(())
}

/// The tables of one source that go into one file.
struct SourceGroup<'a> {
    name: &'a str,
    /// The first database the items name.
    database: Option<&'a str>,
    tables: Vec<&'a SourceToAdd>,
}

fn group_by_source<'a>(items: &[&'a SourceToAdd]) -> Vec<SourceGroup<'a>> {
    let mut groups: Vec<SourceGroup> = Vec::new();
    for item in items {
        let group = match groups.iter().position(|group| group.name == item.source) {
            Some(position) => &mut groups[position],
            None => {
                groups.push(SourceGroup {
                    name: &item.source,
                    database: None,
                    tables: Vec::new(),
                });
                groups.last_mut().expect("a group was just added")
            }
        };
        group.database = group.database.or(item.database.as_deref());
        group.tables.push(item);
    }
    groups
}

/// Which of the two keys that name a source's database an entry of the file writes.
#[derive(Debug, Clone, Copy)]
struct EntryKeys {
    database: bool,
    schema: bool,
}

/// How the file lays out what a new entry writes: the indent of its items and of the
/// tables and columns under them, the keys of an entry, and what a column says.
struct Layout {
    item_indent: usize,
    tables_offset: usize,
    columns_offset: usize,
    style: ColumnStyle,
    keys: EntryKeys,
}

impl Layout {
    /// What a new file, or a file with no source yet, is written as.
    fn new_file() -> Layout {
        Layout {
            item_indent: 2,
            tables_offset: 2,
            columns_offset: 2,
            style: ColumnStyle {
                description: false,
                data_type: true,
            },
            keys: EntryKeys {
                database: true,
                schema: true,
            },
        }
    }

    /// As the sources the file has write it; what it does not say stays as a new file's.
    fn read(yaml: &YamlText) -> Layout {
        let mut layout = Layout::new_file();
        layout.item_indent = yaml.find_first_item_indent().unwrap_or(2);
        let entries: Vec<Range<usize>> = yaml
            .find_item_names("sources")
            .iter()
            .filter_map(|name| yaml.find_entry("sources", name))
            .collect();
        layout.keys = read_entry_keys(yaml, &entries).unwrap_or(layout.keys);
        layout.tables_offset = find_tables_offset(yaml, &entries).unwrap_or(2);
        let tables = gather_table_entries(yaml, &entries);
        layout.columns_offset = find_columns_offset(yaml, &tables).unwrap_or(2);
        layout.style = read_column_style(yaml, &tables).unwrap_or(layout.style);
        layout
    }
}

/// The keys the entries write; `None` when none writes either, because then they lean
/// on defaults that a table of another database would not have.
fn read_entry_keys(yaml: &YamlText, entries: &[Range<usize>]) -> Option<EntryKeys> {
    let keys = EntryKeys {
        database: entries.iter().any(|entry| yaml.has_key(entry, "database")),
        schema: entries.iter().any(|entry| yaml.has_key(entry, "schema")),
    };
    (keys.database || keys.schema).then_some(keys)
}

fn find_indent_of(yaml: &YamlText, line: usize) -> usize {
    let text = yaml.line_text(line);
    text.len() - text.trim_start().len()
}

fn find_tables_offset(yaml: &YamlText, entries: &[Range<usize>]) -> Option<usize> {
    entries.iter().find_map(|entry| {
        let tables = yaml.find_tables_key(entry)?;
        let under = yaml.find_block_under(tables, entry.end);
        let first = yaml.find_block_indent(under)?;
        Some(first.saturating_sub(find_indent_of(yaml, tables)))
    })
}

/// The entry of each table of each source.
fn gather_table_entries(
    yaml: &YamlText,
    entries: &[Range<usize>],
) -> Vec<Range<usize>> {
    let mut tables = Vec::new();
    for entry in entries {
        let Some(key) = yaml.find_tables_key(entry) else {
            continue;
        };
        let under = yaml.find_block_under(key, entry.end);
        for name in yaml.find_item_names_in(under.clone()) {
            tables.extend(yaml.find_item_named(under.clone(), &name));
        }
    }
    tables
}

fn find_columns_offset(yaml: &YamlText, tables: &[Range<usize>]) -> Option<usize> {
    tables.iter().find_map(|table| {
        let key = yaml.find_columns_key(table)?;
        let first = yaml.find_columns(table.clone()).into_iter().next()?;
        Some(
            find_indent_of(yaml, first.lines.start)
                .saturating_sub(find_indent_of(yaml, key)),
        )
    })
}

/// What the columns of the tables say; `None` when the file lists no column.
fn read_column_style(yaml: &YamlText, tables: &[Range<usize>]) -> Option<ColumnStyle> {
    let columns: Vec<ColumnEntry> = tables
        .iter()
        .flat_map(|table| yaml.find_columns(table.clone()))
        .collect();
    if columns.is_empty() {
        return None;
    }
    let writes = |key: &str| {
        columns.iter().any(|column| {
            (column.lines.start + 1..column.lines.end)
                .any(|line| yaml.find_key_of_line(line) == Some(key))
        })
    };
    Some(ColumnStyle {
        description: writes("description"),
        data_type: writes("data_type"),
    })
}

/// Writes the lines of a source, its tables and their columns.
struct Writer<'w> {
    world: World<'w>,
    layout: Layout,
}

impl Writer<'_> {
    fn write_entries(&self, indent: usize, sources: &[SourceGroup]) -> String {
        let mut text = String::new();
        let inner = indent + 2;
        for source in sources {
            text.push_str(&format!(
                "{}- name: {}\n",
                pad(indent),
                write_scalar(source.name)
            ));
            if let Some(database) = source.database {
                let keys = self.layout.keys;
                for (written, key) in
                    [(keys.database, "database"), (keys.schema, "schema")]
                {
                    if written {
                        let line = format!(
                            "{}{key}: {}\n",
                            pad(inner),
                            write_scalar(database)
                        );
                        text.push_str(&line);
                    }
                }
            }
            text.push_str(&format!("{}tables:\n", pad(inner)));
            let tables = inner + self.layout.tables_offset;
            text.push_str(&self.write_tables(tables, &source.tables, source.database));
        }
        text
    }

    fn write_tables(
        &self,
        indent: usize,
        tables: &[&SourceToAdd],
        database: Option<&str>,
    ) -> String {
        let mut text = String::new();
        for table in tables {
            let database = table.database.as_deref().or(database);
            let columns = database.map_or_else(Vec::new, |database| {
                read_warehouse_columns(&self.world, database, &table.table)
            });
            text.push_str(&format!(
                "{}- name: {}\n",
                pad(indent),
                write_scalar(&table.table)
            ));
            if !columns.is_empty() {
                text.push_str(&self.write_columns(indent + 2, &columns));
            }
        }
        text
    }

    fn write_columns(&self, indent: usize, columns: &[Column]) -> String {
        let to_write: Vec<ColumnToWrite> = columns
            .iter()
            .map(|column| ColumnToWrite {
                name: &column.name,
                data_type: column.data_type.as_deref(),
            })
            .collect();
        let items = indent + self.layout.columns_offset;
        let lines = column_lines(&to_write, &self.layout.style, items, false);
        format!("{}columns:\n{lines}", pad(indent))
    }
}

fn pad(indent: usize) -> String {
    " ".repeat(indent)
}

/// A new file: `version: 2` and the sources, with both keys of a database.
fn write_new_file(world: &World, file: &Path, items: &[&SourceToAdd]) -> NewFile {
    let writer = Writer {
        world: *world,
        layout: Layout::new_file(),
    };
    let entries = writer.write_entries(2, &group_by_source(items));
    NewFile {
        path: file.to_path_buf(),
        text: format!("version: 2\n\nsources:\n{entries}"),
    }
}

/// New text for a span of a file: lines before a line, or a line made other lines.
struct Insertion {
    span: TextSpan,
    text: String,
}

/// The tables of one source that go into its entry, and where the entry's keys stand.
struct TablesToAdd<'g, 'a> {
    group: &'g SourceGroup<'a>,
    /// The source's, for the columns the warehouse gave.
    database: Option<String>,
    key_indent: usize,
}

/// A file as it is, and the places the plan writes in it.
struct FileContext<'a, 'w> {
    writer: Writer<'w>,
    file: &'a Path,
    text: &'a str,
    yaml: YamlText<'a>,
}

fn write_in_file(
    world: &World,
    file: &Path,
    text: &str,
    items: &[&SourceToAdd],
) -> Result<Vec<Edit>, SourcesRefusal> {
    let yaml = YamlText::new(text);
    refuse_anchors(&yaml, file)?;
    let context = FileContext {
        writer: Writer {
            world: *world,
            layout: Layout::read(&yaml),
        },
        file,
        text,
        yaml,
    };
    let mut insertions = Vec::new();
    let mut fresh = Vec::new();
    for source in group_by_source(items) {
        match context.yaml.find_entry("sources", source.name) {
            Some(entry) => insertions.push(context.add_to_entry(&entry, &source)?),
            None => fresh.push(source),
        }
    }
    if !fresh.is_empty() {
        insertions.push(context.add_entries(&fresh)?);
    }
    Ok(context.prepare_edits(insertions))
}

fn refuse_anchors(yaml: &YamlText, file: &Path) -> Result<(), SourcesRefusal> {
    let anchored = yaml
        .find_section_block("sources")
        .is_some_and(|block| yaml.has_anchor_or_alias(block));
    match anchored {
        true => Err(SourcesRefusal::AnchorOrAlias {
            file: file.to_path_buf(),
        }),
        false => Ok(()),
    }
}

/// What a bracket pair with nothing in it, or a bare `~`, says: no list yet.
fn is_empty_list(value: &str) -> bool {
    matches!(value, "[]" | "~" | "null")
}

impl FileContext<'_, '_> {
    /// The tables go under the source's `tables:`, or a `tables:` is added to it.
    fn add_to_entry(
        &self,
        entry: &Range<usize>,
        source: &SourceGroup,
    ) -> Result<Insertion, SourcesRefusal> {
        let yaml = &self.yaml;
        if yaml.is_written_in_braces(entry) {
            return Err(SourcesRefusal::SourceInBrackets {
                file: self.file.to_path_buf(),
                name: source.name.to_string(),
            });
        }
        let database = source.database.map(str::to_string);
        let to_add = TablesToAdd {
            group: source,
            database: database.or_else(|| read_database(yaml, entry)),
            key_indent: yaml.find_key_indent(entry),
        };
        match yaml.find_tables_key(entry) {
            None => Ok(self.add_tables_key(entry, &to_add)),
            Some(key) => self.add_to_tables(entry, key, &to_add),
        }
    }

    /// An entry without `tables:` gets the key at its end.
    fn add_tables_key(&self, entry: &Range<usize>, to_add: &TablesToAdd) -> Insertion {
        let indent = to_add.key_indent;
        let tables =
            self.write_tables(to_add, indent + self.writer.layout.tables_offset);
        let text = format!("{}tables:\n{tables}", pad(indent));
        self.insert_before(self.yaml.find_content_end(entry.clone()), text)
    }

    /// The tables at the end of the ones listed, or in the place of an empty list.
    fn add_to_tables(
        &self,
        entry: &Range<usize>,
        key: usize,
        to_add: &TablesToAdd,
    ) -> Result<Insertion, SourcesRefusal> {
        let yaml = &self.yaml;
        let first = to_add.key_indent + self.writer.layout.tables_offset;
        match yaml.find_value_of(key) {
            "" => {
                let under = yaml.find_block_under(key, entry.end);
                let indent = yaml.find_block_indent(under.clone()).unwrap_or(first);
                let end = yaml.find_content_end(key..under.end);
                Ok(self.insert_before(end, self.write_tables(to_add, indent)))
            }
            value if is_empty_list(value) => {
                let tables = self.write_tables(to_add, first);
                let text = format!("{}tables:\n{tables}", pad(to_add.key_indent));
                Ok(self.replace_line(key, text))
            }
            _ => Err(SourcesRefusal::TablesInBrackets {
                file: self.file.to_path_buf(),
                name: to_add.group.name.to_string(),
            }),
        }
    }

    fn write_tables(&self, to_add: &TablesToAdd, indent: usize) -> String {
        let database = to_add.database.as_deref();
        self.writer
            .write_tables(indent, &to_add.group.tables, database)
    }

    /// New entries at the end of the list, or the list itself at the end of the file.
    fn add_entries(
        &self,
        sources: &[SourceGroup],
    ) -> Result<Insertion, SourcesRefusal> {
        let yaml = &self.yaml;
        let Some((header, value)) = yaml.find_section_value("sources") else {
            let indent = self.writer.layout.item_indent;
            let list =
                format!("sources:\n{}", self.writer.write_entries(indent, sources));
            return Ok(self.append_section(list));
        };
        let indent = yaml
            .find_item_indent("sources")
            .unwrap_or(self.writer.layout.item_indent);
        let entries = self.writer.write_entries(indent, sources);
        match value {
            "" => {
                let end = yaml.find_section_end("sources").unwrap_or(header + 1);
                Ok(self.insert_before(end, entries))
            }
            value if is_empty_list(value) => {
                Ok(self.replace_line(header, format!("sources:\n{entries}")))
            }
            _ => Err(SourcesRefusal::SourcesInBrackets {
                file: self.file.to_path_buf(),
            }),
        }
    }

    /// The `sources:` list after the last line of the file that says something, set
    /// apart by a blank line; a file that says nothing yet starts with `version: 2`.
    fn append_section(&self, list: String) -> Insertion {
        let end = self.yaml.find_content_end(0..self.yaml.line_count());
        let text = match end {
            0 => format!("version: 2\n\n{list}"),
            _ => format!("\n{list}"),
        };
        self.insert_before(end, text)
    }

    /// `text`, whole lines, before the line `line`; at the end of the file when the
    /// file has no such line.
    fn insert_before(&self, line: usize, text: String) -> Insertion {
        if line < self.yaml.line_count() {
            let at = self.yaml.line_start(line);
            return Insertion {
                span: TextSpan::new(at, at),
                text,
            };
        }
        let at = self.text.len();
        let breaks = !self.text.is_empty() && !self.text.ends_with('\n');
        Insertion {
            span: TextSpan::new(at, at),
            text: if breaks { format!("\n{text}") } else { text },
        }
    }

    /// `text` in place of the line `line`.
    fn replace_line(&self, line: usize, text: String) -> Insertion {
        let from = self.yaml.line_start(line);
        let to = match line + 1 < self.yaml.line_count() {
            true => self.yaml.line_start(line + 1),
            false => self.text.len(),
        };
        Insertion {
            span: TextSpan::new(from, to),
            text,
        }
    }

    /// The insertions as edits, in the order of the file; several at one place are one
    /// edit, in the order they were made, and a file with `\r\n` keeps them.
    fn prepare_edits(&self, mut insertions: Vec<Insertion>) -> Vec<Edit> {
        insertions.sort_by_key(|insertion| insertion.span.start);
        let mut merged: Vec<Insertion> = Vec::new();
        for insertion in insertions {
            match merged.last_mut() {
                Some(last) if last.span.is_empty() && last.span == insertion.span => {
                    last.text.push_str(&insertion.text);
                }
                _ => merged.push(insertion),
            }
        }
        let windows = self.text.contains("\r\n");
        let sql = SqlText::new(self.text);
        merged
            .into_iter()
            .map(|insertion| {
                let text = match windows {
                    true => insertion.text.replace('\n', "\r\n"),
                    false => insertion.text,
                };
                Edit::replace(
                    self.file.to_path_buf(),
                    &sql,
                    insertion.span,
                    &text,
                    None,
                )
            })
            .collect()
    }
}
