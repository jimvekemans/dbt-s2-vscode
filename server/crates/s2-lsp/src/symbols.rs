//! The names of the project for Go to Symbol in Workspace, and the `{% docs %}` blocks
//! links lead to; gathered once per read of the project.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use lsp_types::{Location, Position, Range, SymbolInformation, SymbolKind as LspKind};
use s2_catalog::SchemaLookup;
use s2_outline::{
    Owner, ProjectSymbol, SymbolKind, SymbolTable, describe_kind, search_symbols,
};
use s2_project::{NodeKind, ProjectNode};

use crate::analysis::{ProjectIndex, find_yaml_line};
use crate::paths::uri_from_path;

/// Go to Symbol lists at most this many.
const MOST_SYMBOLS: usize = 200;

#[derive(Default)]
pub struct ProjectSymbols {
    pub table: SymbolTable,
    /// By name: the file, project-relative, and the 0-based line of `{% docs name %}`.
    pub docs: HashMap<String, (PathBuf, u32)>,
}

pub fn gather_project_symbols(
    index: &ProjectIndex,
    packages: Option<&Path>,
) -> ProjectSymbols {
    let mut source_lines: HashMap<PathBuf, SourceLines> = HashMap::new();
    let mut symbols = Vec::new();
    for node in index.project.snapshot.enabled_nodes() {
        symbols.extend(describe_node(index, node, &mut source_lines));
    }
    for (name, path, line) in index.macro_definitions() {
        let Some(relative) = index.relative_path(path) else {
            continue;
        };
        if is_package_file(&relative, packages) {
            continue;
        }
        symbols.push(ProjectSymbol {
            name: name.to_string(),
            kind: SymbolKind::Macro,
            container: None,
            file: display_path(&relative),
            line: Some(line + 1),
        });
    }
    ProjectSymbols {
        table: SymbolTable::new(symbols),
        docs: gather_doc_blocks(&index.root),
    }
}

fn is_package_file(relative: &Path, packages: Option<&Path>) -> bool {
    let first = relative.components().next();
    let named = |name: &str| first == Some(Component::Normal(name.as_ref()));
    named("dbt_packages")
        || named("dbt_modules")
        || packages.is_some_and(|folder| {
            !folder.as_os_str().is_empty() && relative.starts_with(folder)
        })
}

/// The node and each of its columns.
fn describe_node(
    index: &ProjectIndex,
    node: &ProjectNode,
    source_lines: &mut HashMap<PathBuf, SourceLines>,
) -> Vec<ProjectSymbol> {
    let (kind, owner) = match node.kind {
        NodeKind::Model => (SymbolKind::Model, Owner::Model),
        NodeKind::Source => (SymbolKind::Source, Owner::Source),
        NodeKind::Seed => (SymbolKind::Seed, Owner::Seed),
        NodeKind::Snapshot => (SymbolKind::Snapshot, Owner::Snapshot),
    };
    let mut found = Vec::new();
    if node.kind == NodeKind::Source {
        let Some(yaml_path) = &node.yaml_path else {
            return found;
        };
        let lines = source_lines.entry(yaml_path.clone()).or_insert_with(|| {
            let yaml = std::fs::read_to_string(index.root.join(yaml_path));
            read_source_lines(&yaml.unwrap_or_default())
        });
        let source = source_name_of(node);
        let file = display_path(yaml_path);
        let table = lines.find_table(&source, &node.name);
        found.push(ProjectSymbol {
            name: node.name.clone(),
            kind,
            container: Some(source.clone()),
            file: file.clone(),
            line: table.map(|table| table.line + 1),
        });
        for column in gather_columns(index, node) {
            let line =
                table.and_then(|table| table.columns.get(&column.to_lowercase()));
            found.push(ProjectSymbol {
                name: column,
                kind: SymbolKind::Column(owner),
                container: Some(format!("{source}.{}", node.name)),
                file: file.clone(),
                line: line.map(|line| line + 1),
            });
        }
        return found;
    }
    let Some(path) = &node.file_path else {
        return found;
    };
    let file = display_path(path);
    found.push(ProjectSymbol {
        name: node.name.clone(),
        kind,
        container: None,
        file: file.clone(),
        line: None,
    });
    for column in gather_columns(index, node) {
        found.push(ProjectSymbol {
            name: column,
            kind: SymbolKind::Column(owner),
            container: Some(node.name.clone()),
            file: file.clone(),
            line: None,
        });
    }
    found
}

/// What the catalog knows; a source's YAML when the catalog has nothing.
fn gather_columns(index: &ProjectIndex, node: &ProjectNode) -> Vec<String> {
    match index.project.catalog.find_relation(&node.relation) {
        Some((_, schema)) if !schema.columns.is_empty() => schema
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect(),
        _ => node
            .declared_columns
            .iter()
            .map(|column| column.name.clone())
            .collect(),
    }
}

/// Where each table and column of a sources YAML is written.
#[derive(Debug, Default)]
struct SourceLines {
    /// By source and table, lower case.
    tables: HashMap<(String, String), TableLines>,
}

#[derive(Debug, Default)]
struct TableLines {
    /// 0-based.
    line: u32,
    /// By column, lower case; the first one written.
    columns: HashMap<String, u32>,
}

impl SourceLines {
    fn find_table(&self, source: &str, table: &str) -> Option<&TableLines> {
        self.tables
            .get(&(source.to_lowercase(), table.to_lowercase()))
    }
}

/// What the entries under a key are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entries {
    Sources,
    Tables,
    Columns,
}

/// An entry (`- `) whose name has not been read yet, or has been.
struct OpenEntry {
    entries: Option<Entries>,
    /// The line of its dash, 0-based.
    line: u32,
    /// Where its keys are written.
    key_indent: usize,
    named: bool,
}

/// What the lines read so far say: the source and the table that entries belong to.
#[derive(Default)]
struct SourceReader {
    found: SourceLines,
    source: String,
    table: Option<(String, String)>,
}

impl SourceReader {
    fn read_name(&mut self, entries: Option<Entries>, name: String, line: u32) {
        match entries {
            Some(Entries::Sources) => {
                self.source = name;
                self.table = None;
            }
            Some(Entries::Tables) => {
                let key = (self.source.clone(), name);
                self.found
                    .tables
                    .entry(key.clone())
                    .or_insert_with(|| TableLines {
                        line,
                        columns: HashMap::new(),
                    });
                self.table = Some(key);
            }
            Some(Entries::Columns) => {
                let table = self
                    .table
                    .as_ref()
                    .and_then(|key| self.found.tables.get_mut(key));
                if let Some(table) = table {
                    table.columns.entry(name).or_insert(line);
                }
            }
            None => {}
        }
    }
}

/// `x` of `name: x`, lower case, without a comment or quotes.
fn read_entry_name(content: &str) -> Option<String> {
    let value = content.strip_prefix("name:")?;
    let value = value.split(" #").next().unwrap_or(value);
    Some(value.trim().trim_matches(['"', '\'']).to_lowercase())
}

/// One pass over the lines: a table belongs to the source entry above it, a column to
/// the table entry above it. An entry is where its dash is, whichever key is first.
fn read_source_lines(yaml: &str) -> SourceLines {
    let mut reader = SourceReader::default();
    let mut blocks: Vec<(usize, Entries)> = Vec::new();
    let mut open: Vec<OpenEntry> = Vec::new();
    for (index, line) in yaml.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - trimmed.len();
        let is_entry = trimmed.starts_with("- ");
        while let Some((_, left)) =
            blocks.pop_if(|(key, _)| *key > indent || (*key == indent && !is_entry))
        {
            if left == Entries::Tables {
                reader.table = None;
            }
        }
        while open.last().is_some_and(|entry| entry.key_indent > indent) {
            open.pop();
        }
        let content = trimmed
            .strip_prefix("- ")
            .map_or(trimmed, |rest| rest.trim_start());
        let line_number = index as u32;
        if is_entry {
            let mut entry = OpenEntry {
                entries: blocks.last().map(|(_, entries)| *entries),
                line: line_number,
                key_indent: line.len() - content.len(),
                named: false,
            };
            if let Some(name) = read_entry_name(content) {
                reader.read_name(entry.entries, name, line_number);
                entry.named = true;
            }
            open.push(entry);
            continue;
        }
        if let Some(name) = read_entry_name(content) {
            if let Some(entry) = open
                .last_mut()
                .filter(|entry| entry.key_indent == indent && !entry.named)
            {
                reader.read_name(entry.entries, name, entry.line);
                entry.named = true;
            }
            continue;
        }
        let without_comment = content.split(" #").next().unwrap_or(content);
        let kind = match without_comment.trim_end() {
            "sources:" => Some(Entries::Sources),
            "tables:" => Some(Entries::Tables),
            "columns:" => Some(Entries::Columns),
            _ => None,
        };
        if let Some(kind) = kind {
            blocks.push((indent, kind));
        }
    }
    reader.found
}

/// `raw` of `source.project.raw.table`.
pub fn source_name_of(node: &ProjectNode) -> String {
    node.id.0.split('.').nth(2).unwrap_or_default().to_string()
}

/// The 0-based line of `- name: <source>`, or of its table under it.
pub fn find_source_line(yaml: &str, source: &str, table: Option<&str>) -> Option<u32> {
    let source_line = find_yaml_line(yaml, source, None)?;
    let Some(table) = table else {
        return Some(source_line);
    };
    let rest: String = yaml
        .lines()
        .skip(source_line as usize + 1)
        .map(|line| format!("{line}\n"))
        .collect();
    find_yaml_line(&rest, table, None).map(|line| line + source_line + 1)
}

pub fn find_column_line(
    yaml: &str,
    source: &str,
    table: &str,
    column: &str,
) -> Option<u32> {
    let table_line = find_source_line(yaml, source, Some(table))?;
    let rest: String = yaml
        .lines()
        .skip(table_line as usize)
        .map(|line| format!("{line}\n"))
        .collect();
    find_yaml_line(&rest, table, Some(column)).map(|line| line + table_line)
}

pub fn display_path(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `{% docs name %}` in the Markdown files of the project and its packages.
fn gather_doc_blocks(root: &Path) -> HashMap<String, (PathBuf, u32)> {
    let mut docs = HashMap::new();
    let mut folders = vec![(root.to_path_buf(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let skipped = name.starts_with('.') || name == "target" || name == "logs";
            if is_dir && !skipped && depth < 6 {
                folders.push((path, depth + 1));
            } else if !is_dir && name.ends_with(".md") {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                for (line, block) in find_doc_blocks(&text) {
                    docs.entry(block).or_insert((relative.clone(), line));
                }
            }
        }
    }
    docs
}

fn find_doc_blocks(text: &str) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut rest = line;
        while let Some(open) = rest.find("{%") {
            let after = rest[open + 2..].trim_start_matches('-').trim_start();
            if let Some(named) = after.strip_prefix("docs ") {
                let name: String = named
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    found.push((index as u32, name));
                }
            }
            rest = &rest[open + 2..];
        }
    }
    found
}

/// The answer to `workspace/symbol`.
#[allow(deprecated)]
pub fn answer_workspace_symbols(
    symbols: &ProjectSymbols,
    root: &Path,
    query: &str,
) -> Vec<SymbolInformation> {
    search_symbols(query, &symbols.table, MOST_SYMBOLS)
        .into_iter()
        .filter_map(|symbol| {
            let line = symbol.line.map_or(0, |line| line.saturating_sub(1));
            let at = Position::new(line, 0);
            Some(SymbolInformation {
                name: symbol.display_name(),
                kind: kind_of(symbol.kind),
                tags: None,
                deprecated: None,
                location: Location {
                    uri: uri_from_path(&root.join(&symbol.file)).parse().ok()?,
                    range: Range::new(at, at),
                },
                container_name: Some(describe_kind(symbol.kind).to_string()),
            })
        })
        .collect()
}

pub fn kind_of(kind: SymbolKind) -> LspKind {
    match kind {
        SymbolKind::Model => LspKind::CLASS,
        SymbolKind::Source => LspKind::STRUCT,
        SymbolKind::Seed => LspKind::FILE,
        SymbolKind::Snapshot => LspKind::OBJECT,
        SymbolKind::Macro => LspKind::FUNCTION,
        SymbolKind::Column(_) => LspKind::FIELD,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// 2,000 models of 17 or 18 columns: 35,000 columns.
    fn prepare_large_project() -> ProjectSymbols {
        let mut symbols = Vec::new();
        for model in 0..2_000 {
            let name = format!("sat_customer_detail_{model:04}");
            let file = format!("models/raw_vault/{name}.sql");
            symbols.push(ProjectSymbol {
                name: name.clone(),
                kind: SymbolKind::Model,
                container: None,
                file: file.clone(),
                line: None,
            });
            let columns = if model < 1_000 { 17 } else { 18 };
            for column in 0..columns {
                symbols.push(ProjectSymbol {
                    name: format!("customer_attribute_{column:02}"),
                    kind: SymbolKind::Column(Owner::Model),
                    container: Some(name.clone()),
                    file: file.clone(),
                    line: None,
                });
            }
        }
        ProjectSymbols {
            table: SymbolTable::new(symbols),
            docs: HashMap::new(),
        }
    }

    #[test]
    fn workspace_symbols_answer_in_time_on_a_large_project() {
        let symbols = prepare_large_project();
        assert_eq!(symbols.table.len(), 2_000 + 35_000);
        let root = Path::new("/project");
        for query in [
            "sat",
            "detail_1",
            "zzz",
            "sat_c.attr",
            "detail_0042.customer",
        ] {
            let started = Instant::now();
            let found = answer_workspace_symbols(&symbols, root, query);
            let took = started.elapsed();
            assert!(found.len() <= MOST_SYMBOLS, "{query}");
            assert!(took < Duration::from_millis(100), "{query}: {took:?}");
        }
        let found =
            answer_workspace_symbols(&symbols, root, "detail_0042.attribute_03");
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].name,
            "sat_customer_detail_0042.customer_attribute_03"
        );
    }

    #[test]
    fn a_docs_block_is_found_by_its_name() {
        let text = "Intro\n{% docs customer %}\nA customer.\n{% enddocs %}\n{%- docs order -%}x{% enddocs %}\n";
        assert_eq!(
            find_doc_blocks(text),
            [(1, "customer".to_string()), (4, "order".to_string())]
        );
    }

    const SOURCES_YAML: &str = "version: 2\n\nsources:\n  - name: raw\n    description: x\n    tables:\n      - name: orders\n        columns:\n          - name: id\n          - name: \"Total\" # sum\n        meta:\n          tags: []\n      - name: items\n  - name: other\n    tables:\n    - name: orders\n      columns:\n      - name: id\n";

    #[test]
    fn every_line_of_a_sources_yaml_is_read_in_one_pass() {
        let lines = read_source_lines(SOURCES_YAML);
        let orders = lines.find_table("RAW", "orders").unwrap();
        assert_eq!(orders.line, 6);
        assert_eq!(orders.columns["id"], 8);
        assert_eq!(orders.columns["total"], 9);
        assert_eq!(lines.find_table("raw", "items").unwrap().line, 12);
        let other = lines.find_table("other", "orders").unwrap();
        assert_eq!((other.line, other.columns["id"]), (15, 17));
        assert!(lines.find_table("raw", "nothing").is_none());
        for (source, table, column) in
            [("raw", "orders", "id"), ("other", "orders", "id")]
        {
            let table_line = find_source_line(SOURCES_YAML, source, Some(table));
            let found = lines.find_table(source, table).map(|found| found.line);
            assert_eq!(table_line, found, "{source}.{table}");
            let column_line = find_column_line(SOURCES_YAML, source, table, column);
            let found = lines
                .find_table(source, table)
                .map(|found| found.columns[column]);
            assert_eq!(column_line, found, "{source}.{table}.{column}");
        }
    }

    /// A sources file of 400 tables with 40 columns each: 33,000 lines.
    #[test]
    fn a_large_sources_yaml_is_read_in_a_blink() {
        let mut yaml = String::from("sources:\n  - name: raw\n    tables:\n");
        for table in 0..400 {
            yaml.push_str(&format!("      - name: t{table}\n        columns:\n"));
            for column in 0..40 {
                yaml.push_str(&format!(
                    "          - name: c{column}\n            data_type: int\n"
                ));
            }
        }
        let started = Instant::now();
        let lines = read_source_lines(&yaml);
        let took = started.elapsed();
        assert_eq!(lines.tables.len(), 400);
        assert_eq!(lines.find_table("raw", "t399").unwrap().columns.len(), 40);
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn a_source_table_is_found_under_its_source() {
        let yaml = "sources:\n  - name: raw\n    tables:\n      - name: orders\n  - name: other\n    tables:\n      - name: orders\n";
        assert_eq!(find_source_line(yaml, "raw", None), Some(1));
        assert_eq!(find_source_line(yaml, "raw", Some("orders")), Some(3));
        assert_eq!(find_source_line(yaml, "other", Some("orders")), Some(6));
    }

    #[test]
    fn a_name_that_is_not_on_the_line_of_its_dash_is_read() {
        let yaml = "sources:\n  - description: x\n    name: raw\n    tables:\n      - description: y\n        meta:\n          name: not_this\n        name: orders\n        columns:\n          - description: z\n            name: id\n          - data_type: int\n            name: total\n      - name: items\n  - name: other\n    tables:\n      - name: orders\n";
        let lines = read_source_lines(yaml);
        let orders = lines.find_table("raw", "orders").unwrap();
        assert_eq!(orders.line, 4);
        assert_eq!(orders.columns["id"], 9);
        assert_eq!(orders.columns["total"], 11);
        assert_eq!(orders.columns.len(), 2);
        assert_eq!(lines.find_table("raw", "items").unwrap().line, 13);
        assert_eq!(lines.find_table("other", "orders").unwrap().line, 16);
        assert!(lines.find_table("raw", "not_this").is_none());
        assert_eq!(lines.tables.len(), 3);
    }

    #[test]
    fn the_columns_of_a_later_models_block_do_not_belong_to_the_last_source_table() {
        let yaml = "sources:\n  - name: raw\n    tables:\n      - name: orders\n        columns:\n          - name: id\nmodels:\n  - name: m\n    columns:\n      - name: x\n";
        let lines = read_source_lines(yaml);
        let orders = lines.find_table("raw", "orders").unwrap();
        assert_eq!(orders.columns.keys().collect::<Vec<_>>(), ["id"]);
    }

    #[test]
    fn a_key_with_a_comment_after_it_still_opens_its_entries() {
        let yaml = "sources: # these\n  - name: raw # the source\n    tables: # all of them\n      - name: orders\n        columns: # some\n          - name: id\n";
        let lines = read_source_lines(yaml);
        let orders = lines.find_table("raw", "orders").unwrap();
        assert_eq!((orders.line, orders.columns["id"]), (3, 5));
    }
}
