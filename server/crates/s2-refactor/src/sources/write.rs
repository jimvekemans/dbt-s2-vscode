//! Writing the YAML of the tables to declare: the lines of a new file, and the splices
//! that add them to a file as it is, in the layout the file has.

use std::ops::Range;
use std::path::Path;

use s2_catalog::Column;

use super::find::{read_database, read_warehouse_columns};
use super::words::{SourceToAdd, SourcesRefusal};
use crate::World;
use crate::changes::{Edit, NewFile};
use crate::splice::{self, FileLines, Splice};
use crate::yaml::{ColumnEntry, YamlText};
use crate::yaml_columns::{ColumnStyle, ColumnToWrite, column_lines, write_scalar};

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
                description: None,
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
pub(super) fn write_new_file(
    world: &World,
    file: &Path,
    items: &[&SourceToAdd],
) -> NewFile {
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

pub(super) fn write_in_file(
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
    ) -> Result<Splice, SourcesRefusal> {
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
    fn add_tables_key(&self, entry: &Range<usize>, to_add: &TablesToAdd) -> Splice {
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
    ) -> Result<Splice, SourcesRefusal> {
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
    fn add_entries(&self, sources: &[SourceGroup]) -> Result<Splice, SourcesRefusal> {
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
    fn append_section(&self, list: String) -> Splice {
        let end = self.yaml.find_content_end(0..self.yaml.line_count());
        let text = match end {
            0 => format!("version: 2\n\n{list}"),
            _ => format!("\n{list}"),
        };
        self.insert_before(end, text)
    }

    /// `text`, whole lines, before the line `line`; at the end of the file when the
    /// file has no such line.
    fn insert_before(&self, line: usize, text: String) -> Splice {
        FileLines::new(&self.yaml, self.text).insert_before(line, text)
    }

    /// `text` in place of the line `line`.
    fn replace_line(&self, line: usize, text: String) -> Splice {
        FileLines::new(&self.yaml, self.text).replace(line, text)
    }

    /// The insertions as edits, in the order of the file; several at one place are one
    /// edit, in the order they were made, and a file with `\r\n` keeps them.
    fn prepare_edits(&self, insertions: Vec<Splice>) -> Vec<Edit> {
        splice::prepare_edits(self.file, self.text, insertions)
    }
}
