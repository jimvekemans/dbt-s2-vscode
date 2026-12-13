//! Where a column is written in a properties file: its entry, the key settings that
//! list columns, the tests that name them. Line by line, as the files are written:
//! block style, lists in blocks or in brackets, names plain or quoted.

mod scalar;
mod values;

use std::ops::Range;
use std::path::Path;

use s2_sql::TextSpan;

use crate::names::{find_words, same_column};

pub(crate) use scalar::{
    BlockAllowed, DescriptionForm, find_description_form, indent_lines,
    write_description_key,
};
pub(crate) use values::{ScalarStyle, ValueSpan};

/// The keys that hold column names of a model.
pub(crate) const KEY_SETTINGS: &[&str] = &[
    "unique_key",
    "shard_key",
    "sort_key",
    "primary_key",
    "unique_table_key",
    "fulltext_key",
];

/// The arguments of a test that name columns of the model.
const TEST_COLUMNS: &[&str] = &["combination_of_columns", "column_name"];

#[derive(Debug, Clone, Copy)]
struct Line {
    start: usize,
    /// Without the line end.
    end: usize,
    indent: usize,
    /// The end of what is written before a comment.
    code_end: usize,
}

pub(crate) struct YamlText<'a> {
    text: &'a str,
    lines: Vec<Line>,
}

/// A name written in a place the key says is a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyItem {
    pub key: String,
    pub name: String,
    /// Inside the quotes when it is quoted.
    pub span: TextSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TestTarget {
    Model(String),
    Source(String, String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Relationship {
    pub to: TestTarget,
    /// The name inside the quotes of `to: ref('…')`.
    pub to_name: TextSpan,
    pub field: Option<KeyItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ColumnEntry {
    pub name: String,
    pub name_span: TextSpan,
    pub lines: Range<usize>,
}

impl<'a> YamlText<'a> {
    pub fn new(text: &'a str) -> YamlText<'a> {
        let mut lines = Vec::new();
        // A byte order mark is no part of the first line: what is written there reads as
        // if it were not.
        let mark = text
            .strip_prefix('\u{feff}')
            .map_or(0, |_| '\u{feff}'.len_utf8());
        let mut start = mark;
        for raw in text[mark..].split_inclusive('\n') {
            let line = raw.trim_end_matches(['\n', '\r']);
            let indent = line.len() - line.trim_start_matches(' ').len();
            let code_end = start + find_comment(line).unwrap_or(line.len());
            lines.push(Line {
                start,
                end: start + line.len(),
                indent,
                code_end: code_end.max(start + indent),
            });
            start += raw.len();
        }
        YamlText { text, lines }
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn line_start(&self, index: usize) -> usize {
        self.lines[index].start
    }

    pub fn line_text(&self, index: usize) -> &'a str {
        &self.text[self.lines[index].start..self.lines[index].end]
    }

    /// What is written on the line: after the indent, before a comment.
    fn code(&self, index: usize) -> &'a str {
        let line = &self.lines[index];
        &self.text[line.start + line.indent..line.code_end]
    }

    fn is_blank(&self, index: usize) -> bool {
        self.code(index).trim().is_empty()
    }

    fn indent(&self, index: usize) -> usize {
        self.lines[index].indent
    }

    /// The lines of the list entry named `name` under a top-level `section:`.
    pub fn find_entry(&self, section: &str, name: &str) -> Option<Range<usize>> {
        let (first, last) = self.find_section(section)?;
        self.find_item_named(first..last, name)
    }

    /// The lines of the table `table` of the source `source`.
    pub fn find_table_entry(&self, source: &str, table: &str) -> Option<Range<usize>> {
        let entry = self.find_entry("sources", source)?;
        let tables = (entry.start..entry.end)
            .find(|index| key_of(self.code(*index)) == Some("tables"))?;
        let under = self.find_block_under(tables, entry.end);
        self.find_item_named(under, table)
    }

    fn find_section(&self, section: &str) -> Option<(usize, usize)> {
        let first = (0..self.lines.len()).find(|index| {
            self.indent(*index) == 0 && key_of(self.code(*index)) == Some(section)
        })?;
        let last = (first + 1..self.lines.len())
            .find(|index| !self.is_blank(*index) && self.indent(*index) == 0)
            .unwrap_or(self.lines.len());
        Some((first + 1, last))
    }

    /// The lines under the line `key`, up to `limit`: the deeper ones, and the dashes
    /// at the key's own indent.
    pub fn find_block_under(&self, key: usize, limit: usize) -> Range<usize> {
        let indent = self.indent(key);
        let end = (key + 1..limit)
            .find(|index| {
                if self.is_blank(*index) {
                    return false;
                }
                let deeper = self.indent(*index) > indent;
                let dash = self.indent(*index) == indent
                    && self.code(*index).starts_with("- ");
                !(deeper || dash)
            })
            .unwrap_or(limit);
        key + 1..end
    }

    pub fn find_item_named(
        &self,
        within: Range<usize>,
        name: &str,
    ) -> Option<Range<usize>> {
        let mut item_indent: Option<usize> = None;
        let mut found: Option<usize> = None;
        for index in within.clone() {
            if self.is_blank(index) {
                continue;
            }
            if let Some(start) = found {
                let dash = self.indent(start);
                if self.indent(index) <= dash {
                    return Some(start..index);
                }
                continue;
            }
            let Some(item) = self.code(index).strip_prefix("- ") else {
                continue;
            };
            let indent = *item_indent.get_or_insert(self.indent(index));
            if self.indent(index) != indent {
                continue;
            }
            if read_name(item).is_some_and(|(written, _)| written == name) {
                found = Some(index);
            }
        }
        found.map(|start| start..within.end)
    }

    /// The line of `key:` in an entry and what is written after the colon.
    pub fn find_key_value(
        &self,
        entry: Range<usize>,
        key: &str,
    ) -> Option<(usize, &'a str)> {
        let line = entry
            .clone()
            .find(|index| key_of(self.code(*index)) == Some(key))?;
        let code = self.code(line);
        let value = code.split_once(':').map_or("", |(_, value)| value.trim());
        Some((line, value))
    }

    /// The line of the `columns:` of the entry itself, not of a constraint or an index
    /// inside it.
    pub fn find_columns_key(&self, entry: &Range<usize>) -> Option<usize> {
        let indent = self.find_key_indent(entry);
        entry.clone().find(|index| {
            self.indent(*index) == indent
                && key_of(self.code(*index)) == Some("columns")
        })
    }

    /// The `- name: x` items of the block `columns:` of an entry.
    pub fn find_columns(&self, entry: Range<usize>) -> Vec<ColumnEntry> {
        let Some(columns) = self.find_columns_key(&entry) else {
            return Vec::new();
        };
        let under = self.find_block_under(columns, entry.end);
        let mut found = Vec::new();
        let mut item_indent = None;
        let mut current: Option<ColumnEntry> = None;
        for index in under.clone() {
            if self.is_blank(index) {
                continue;
            }
            let indent = *item_indent.get_or_insert(self.indent(index));
            let item = match self.indent(index) == indent {
                true => self.code(index).strip_prefix("- "),
                false => None,
            };
            let Some(item) = item else {
                if let Some(column) = current.as_mut() {
                    column.lines.end = index + 1;
                }
                continue;
            };
            if let Some(done) = current.take() {
                found.push(done);
            }
            let Some((name, at)) = read_name(item) else {
                continue;
            };
            let start = self.lines[index].start + self.indent(index) + 2 + at;
            current = Some(ColumnEntry {
                name: name.to_string(),
                name_span: TextSpan::new(start, start + name.len()),
                lines: index..index + 1,
            });
        }
        found.extend(current);
        found
    }

    /// The names a key setting lists, in the entry outside its `columns:` block, and
    /// the `columns:` of its `indexes:` and `constraints:`.
    pub fn find_key_items(&self, entry: Range<usize>) -> Vec<KeyItem> {
        let skipped = self
            .find_columns_key(&entry)
            .map(|index| self.find_block_under(index, entry.end));
        let outside = |index: usize| {
            !skipped.as_ref().is_some_and(|under| under.contains(&index))
        };
        let mut found = Vec::new();
        for index in entry.clone().filter(|index| outside(*index)) {
            let Some(key) = key_of(self.code(index)) else {
                continue;
            };
            if KEY_SETTINGS.contains(&key) || TEST_COLUMNS.contains(&key) {
                found.extend(self.read_key_items(index, entry.end, key));
            }
            if key == "indexes" || key == "constraints" {
                for inner in self.find_block_under(index, entry.end) {
                    if key_of_after_dash(self.code(inner)) == Some("columns") {
                        found.extend(self.read_key_items(inner, entry.end, key));
                    }
                }
            }
        }
        found
    }

    /// The names a key lists: inline, in brackets, or in a block below.
    fn read_key_items(&self, line: usize, limit: usize, label: &str) -> Vec<KeyItem> {
        let code = self.code(line);
        let at = self.lines[line].start + self.indent(line);
        let after_key = code.find(':').map_or(code.len(), |colon| colon + 1);
        let mut items = Vec::new();
        let value = &code[after_key..];
        let value_at = at + after_key;
        if !value.trim().is_empty() {
            self.read_value_items(value, value_at, label, &mut items);
            return items;
        }
        for below in self.find_block_under(line, limit) {
            let code = self.code(below);
            let Some(rest) = code.strip_prefix("- ") else {
                continue;
            };
            let at = self.lines[below].start + self.indent(below) + 2;
            self.read_value_items(rest, at, label, &mut items);
        }
        items
    }

    /// One scalar or a list in brackets; `at` is where `value` starts in the text.
    fn read_value_items(
        &self,
        value: &str,
        at: usize,
        label: &str,
        items: &mut Vec<KeyItem>,
    ) {
        read_list_items(value, at, label, items);
    }

    /// Every test in the file whose name says it is a `relationships` test
    /// (`relationships`, `dbt_utils.relationships_where`), in block or flow style.
    pub fn find_relationships(&self) -> Vec<Relationship> {
        let mut found = Vec::new();
        for index in 0..self.lines.len() {
            let code = self.code(index);
            let Some(item) = code.strip_prefix("- ") else {
                continue;
            };
            let test = item.trim_start();
            let Some(name) = key_of(test) else {
                continue;
            };
            if !is_relationships_test(name) {
                continue;
            }
            let mut to = None;
            let mut field = None;
            let value = &test[name.len() + 1..];
            if value.trim_start().starts_with('{') {
                let value_at =
                    self.lines[index].start + self.indent(index) + code.len()
                        - value.len();
                read_flow_test(value, value_at, &mut to, &mut field);
            }
            for inner in self.find_deeper(index) {
                let Some(key) = key_of_after_dash(self.code(inner)) else {
                    continue;
                };
                match key {
                    "to" => to = self.read_target(inner),
                    "field" => {
                        field = self
                            .read_key_items(inner, self.lines.len(), "field")
                            .into_iter()
                            .next();
                    }
                    _ => {}
                }
            }
            if let Some((target, to_name)) = to {
                found.push(Relationship {
                    to: target,
                    to_name,
                    field,
                });
            }
        }
        found
    }

    /// The lines deeper than the line `key`, up to the first that is not.
    fn find_deeper(&self, key: usize) -> Range<usize> {
        let indent = self.indent(key);
        let end = (key + 1..self.lines.len())
            .find(|index| !self.is_blank(*index) && self.indent(*index) <= indent)
            .unwrap_or(self.lines.len());
        key + 1..end
    }

    /// `ref('name')`, `ref('package', 'name')` or `source('source', 'table')` after
    /// `to:`; the span is the model's name.
    fn read_target(&self, line: usize) -> Option<(TestTarget, TextSpan)> {
        let code = self.code(line);
        let colon = code.find(':')?;
        let at = self.lines[line].start + self.indent(line) + colon + 1;
        read_target_value(&code[colon + 1..], at)
    }

    /// Whole-word places of `word` on the lines of `lines`.
    pub fn find_word_places(&self, lines: Range<usize>, word: &str) -> Vec<TextSpan> {
        let mut found = Vec::new();
        for index in lines {
            let code = self.code(index);
            let base = self.lines[index].start + self.indent(index);
            for at in find_words(code, word) {
                found.push(TextSpan::new(base + at, base + at + word.len()));
            }
        }
        found
    }

    /// The line `offset` is on.
    pub fn find_line_of(&self, offset: usize) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| line.start <= offset && offset <= line.end)
    }

    /// The entry (model or source table) the line is in, with its section.
    pub fn find_entry_at(&self, line: usize) -> Option<(String, String, Range<usize>)> {
        for section in ["models", "snapshots", "seeds"] {
            let Some((first, last)) = self.find_section(section) else {
                continue;
            };
            if !(first..last).contains(&line) {
                continue;
            }
            for index in first..last {
                let Some(item) = self.code(index).strip_prefix("- ") else {
                    continue;
                };
                let Some((name, _)) = read_name(item) else {
                    continue;
                };
                if self.indent(index) != self.item_indent(first, last) {
                    continue;
                }
                if let Some(entry) = self.find_entry(section, name)
                    && entry.contains(&line)
                {
                    return Some((section.to_string(), name.to_string(), entry));
                }
            }
        }
        None
    }

    /// Whether the file has a top-level `section:`.
    pub fn has_section(&self, section: &str) -> bool {
        self.find_section(section).is_some()
    }

    /// The line after the last line of the section that is not blank.
    pub fn find_section_end(&self, section: &str) -> Option<usize> {
        let (first, last) = self.find_section(section)?;
        let end = (first..last).rev().find(|index| !self.is_blank(*index));
        Some(end.map_or(first, |index| index + 1))
    }

    /// The lines of a top-level section, its `section:` line first.
    pub fn find_section_block(&self, section: &str) -> Option<Range<usize>> {
        let (first, last) = self.find_section(section)?;
        Some(first - 1..last)
    }

    /// The line of the top-level `section:` and what is written after its colon.
    pub fn find_section_value(&self, section: &str) -> Option<(usize, &'a str)> {
        let (first, _) = self.find_section(section)?;
        let code = self.code(first - 1);
        let value = code.split_once(':').map_or("", |(_, value)| value.trim());
        Some((first - 1, value))
    }

    /// The names of the items of a top-level section, in the order they are written.
    pub fn find_item_names(&self, section: &str) -> Vec<String> {
        match self.find_section(section) {
            Some((first, last)) => self.find_item_names_in(first..last),
            None => Vec::new(),
        }
    }

    /// The names of the items that start at the indent of the first one of `within`.
    pub fn find_item_names_in(&self, within: Range<usize>) -> Vec<String> {
        let mut item_indent: Option<usize> = None;
        let mut names = Vec::new();
        for index in within.filter(|index| !self.is_blank(*index)) {
            let Some(item) = self.code(index).strip_prefix("- ") else {
                continue;
            };
            let indent = *item_indent.get_or_insert(self.indent(index));
            if self.indent(index) != indent {
                continue;
            }
            if let Some((name, _)) = read_name(item) {
                names.push(name.to_string());
            }
        }
        names
    }

    /// The line after the last line of `lines` that is not blank.
    pub fn find_content_end(&self, lines: Range<usize>) -> usize {
        let start = lines.start;
        let last = lines.rev().find(|index| !self.is_blank(*index));
        last.map_or(start, |index| index + 1)
    }

    /// The indent of the first list item of the file, whatever section it is in.
    pub fn find_first_item_indent(&self) -> Option<usize> {
        (0..self.lines.len())
            .find(|index| self.code(*index).starts_with("- "))
            .map(|index| self.indent(index))
    }

    /// The line of the `tables:` key of a source's entry, at the entry's key indent.
    pub fn find_tables_key(&self, entry: &Range<usize>) -> Option<usize> {
        let indent = self.find_key_indent(entry);
        entry.clone().find(|index| {
            self.indent(*index) == indent && key_of(self.code(*index)) == Some("tables")
        })
    }

    /// What is written after `key:` in an entry, unquoted; the entry's own keys only.
    pub fn find_key_text(&self, entry: &Range<usize>, key: &str) -> Option<String> {
        let indent = self.find_key_indent(entry);
        let line = entry.clone().find(|index| {
            self.indent(*index) == indent && key_of(self.code(*index)) == Some(key)
        })?;
        let value = self.code(line).split_once(':')?.1.trim();
        let text = unquote(value).unwrap_or(value);
        (!text.is_empty()).then(|| text.to_string())
    }

    /// Whether the entry is written in braces: `- {name: raw, tables: []}`.
    pub fn is_written_in_braces(&self, entry: &Range<usize>) -> bool {
        self.code(entry.start)
            .strip_prefix("- ")
            .is_some_and(|item| item.trim_start().starts_with('{'))
    }

    /// Whether a value of these lines starts with an anchor (`&name`) or an alias
    /// (`*name`), the merge key's included.
    pub fn has_anchor_or_alias(&self, lines: Range<usize>) -> bool {
        lines
            .into_iter()
            .any(|index| starts_a_value_with_anchor(self.code(index)))
    }

    /// What is written after the colon of the line `index`, before a comment.
    pub fn find_value_of(&self, index: usize) -> &'a str {
        self.code(index)
            .split_once(':')
            .map_or("", |(_, value)| value.trim())
    }

    /// The indent of the first line of `lines` that is not blank.
    pub fn find_block_indent(&self, lines: Range<usize>) -> Option<usize> {
        lines
            .into_iter()
            .find(|index| !self.is_blank(*index))
            .map(|index| self.indent(index))
    }

    /// Whether the entry has the key among its own, whatever is written after it.
    pub fn has_key(&self, entry: &Range<usize>, key: &str) -> bool {
        let indent = self.find_key_indent(entry);
        entry.clone().any(|index| {
            self.indent(index) == indent && key_of(self.code(index)) == Some(key)
        })
    }

    /// The key a line writes after its indent, as `key` of `key: value`.
    pub fn find_key_of_line(&self, index: usize) -> Option<&'a str> {
        key_of(self.code(index))
    }

    /// The indent of the items of the section.
    pub fn find_item_indent(&self, section: &str) -> Option<usize> {
        let (first, last) = self.find_section(section)?;
        (first..last)
            .find(|index| self.code(*index).starts_with("- "))
            .map(|index| self.indent(index))
    }

    /// The indent of the keys under an entry's `- name:` line.
    pub fn find_key_indent(&self, entry: &Range<usize>) -> usize {
        entry
            .clone()
            .skip(1)
            .find(|index| !self.is_blank(*index))
            .map_or(self.indent(entry.start) + 2, |index| self.indent(index))
    }

    /// The source and table whose entry holds the line.
    pub fn find_table_entry_at(
        &self,
        line: usize,
    ) -> Option<(String, String, Range<usize>)> {
        let (first, last) = self.find_section("sources")?;
        let indent = self.item_indent(first, last);
        for index in first..last {
            let Some(item) = self.code(index).strip_prefix("- ") else {
                continue;
            };
            let Some((source, _)) = read_name(item) else {
                continue;
            };
            if self.indent(index) != indent {
                continue;
            }
            let Some(entry) = self.find_entry("sources", source) else {
                continue;
            };
            if !entry.contains(&line) {
                continue;
            }
            let tables = entry
                .clone()
                .find(|at| key_of(self.code(*at)) == Some("tables"))?;
            let under = self.find_block_under(tables, entry.end);
            let table_indent = self.item_indent(under.start, under.end);
            for at in under.clone() {
                let Some(item) = self.code(at).strip_prefix("- ") else {
                    continue;
                };
                let Some((table, _)) = read_name(item) else {
                    continue;
                };
                if self.indent(at) != table_indent {
                    continue;
                }
                if let Some(range) = self.find_item_named(under.clone(), table)
                    && range.contains(&line)
                {
                    return Some((source.to_string(), table.to_string(), range));
                }
            }
        }
        None
    }

    /// The name in the first line of an entry, as `- name: x`.
    pub fn find_entry_name(&self, entry: &Range<usize>) -> Option<(String, TextSpan)> {
        let line = entry.start;
        let item = self.code(line).strip_prefix("- ")?;
        let (name, at) = read_name(item)?;
        let start = self.lines[line].start + self.indent(line) + 2 + at;
        Some((name.to_string(), TextSpan::new(start, start + name.len())))
    }

    fn item_indent(&self, first: usize, last: usize) -> usize {
        (first..last)
            .find(|index| !self.is_blank(*index))
            .map_or(0, |index| self.indent(index))
    }
}

/// Whether a line writes a value that starts with `&anchor` or `*alias`.
fn starts_a_value_with_anchor(code: &str) -> bool {
    let mut rest = code.trim_start();
    while let Some(after) = rest.strip_prefix("- ") {
        rest = after.trim_start();
    }
    let value = match key_of(rest) {
        Some(key) => rest[key.len() + 1..].trim_start(),
        None => rest,
    };
    value.strip_prefix(['&', '*']).is_some_and(|after| {
        after.starts_with(|c: char| c.is_alphanumeric() || c == '_')
    })
}

/// A properties file: `.yml` or `.yaml`.
pub(crate) fn is_yaml_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext == "yml" || ext == "yaml")
}

fn is_relationships_test(name: &str) -> bool {
    name.rsplit('.')
        .next()
        .is_some_and(|last| last.starts_with("relationships"))
}

/// The target of `to:`, its value written at `at`.
fn read_target_value(value: &str, at: usize) -> Option<(TestTarget, TextSpan)> {
    let lead = value.len() - value.trim_start().len();
    let trimmed = value.trim();
    let (value, value_at) = match unquote(trimmed) {
        Some(inner) => (inner, at + lead + 1),
        None => (trimmed, at + lead),
    };
    let open = value.find('(')?;
    let function = value[..open].trim();
    let arguments = value[open + 1..].trim_end().strip_suffix(')')?;
    let base = value_at + open + 1;
    let mut names = Vec::new();
    let mut offset = 0;
    for part in arguments.split(',') {
        let lead = part.len() - part.trim_start().len();
        let name = unquote(part.trim())?;
        let start = base + offset + lead + 1;
        names.push((name.to_string(), TextSpan::new(start, start + name.len())));
        offset += part.len() + 1;
    }
    match (function, names.as_slice()) {
        ("ref", [(name, span)]) | ("ref", [_, (name, span)]) => {
            Some((TestTarget::Model(name.clone()), *span))
        }
        ("source", [(source, _), (table, span)]) => {
            Some((TestTarget::Source(source.clone(), table.clone()), *span))
        }
        _ => None,
    }
}

/// `{to: ref('x'), field: y}`, written at `at`.
fn read_flow_test(
    value: &str,
    at: usize,
    to: &mut Option<(TestTarget, TextSpan)>,
    field: &mut Option<KeyItem>,
) {
    let Some(open) = value.find('{') else {
        return;
    };
    let inner_at = open + 1;
    let inner = &value[inner_at..];
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (offset, character) in inner.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']') if depth > 0 => depth -= 1,
            (None, '}') if depth > 0 => depth -= 1,
            (None, ',') if depth == 0 => {
                parts.push((start, offset));
                start = offset + 1;
            }
            (None, '}') => {
                parts.push((start, offset));
                start = inner.len();
                break;
            }
            _ => {}
        }
    }
    if start < inner.len() {
        parts.push((start, inner.len()));
    }
    for (start, end) in parts {
        let part = &inner[start..end];
        let Some((key, rest)) = part.split_once(':') else {
            continue;
        };
        let rest_at = at + inner_at + start + key.len() + 1;
        match key.trim() {
            "to" => *to = read_target_value(rest, rest_at),
            "field" => {
                let mut items = Vec::new();
                read_list_items(rest, rest_at, "field", &mut items);
                *field = items.into_iter().next();
            }
            _ => {}
        }
    }
}

/// One scalar or a list in brackets; `at` is where `value` starts in the text.
pub(crate) fn read_list_items(
    value: &str,
    at: usize,
    label: &str,
    items: &mut Vec<KeyItem>,
) {
    let trimmed = value.trim_start();
    let lead = value.len() - trimmed.len();
    let inner = trimmed.trim_end();
    let (inner, offset) = match inner.strip_prefix('[') {
        Some(list) => {
            let list = list.strip_suffix(']').unwrap_or(list);
            (list, at + lead + 1)
        }
        None => (inner, at + lead),
    };
    let mut part_start = 0;
    let mut quote: Option<char> = None;
    let mut parts = Vec::new();
    for (position, character) in inner.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, ',') => {
                parts.push((part_start, position));
                part_start = position + 1;
            }
            _ => {}
        }
    }
    parts.push((part_start, inner.len()));
    for (start, end) in parts {
        let part = &inner[start..end];
        let lead = part.len() - part.trim_start().len();
        let word = part.trim();
        let (word, shift) = match unquote(word) {
            Some(content) => (content, lead + 1),
            None => (word, lead),
        };
        if word.is_empty()
            || word.contains(|c: char| c.is_whitespace() || "{}:".contains(c))
        {
            continue;
        }
        let begin = offset + start + shift;
        items.push(KeyItem {
            key: label.to_string(),
            name: word.to_string(),
            span: TextSpan::new(begin, begin + word.len()),
        });
    }
}

/// `key` of `key: value` or `key:`.
fn key_of(code: &str) -> Option<&str> {
    let (key, rest) = code.split_once(':')?;
    let ok = rest.is_empty() || rest.starts_with(' ');
    (ok && !key.contains(' ') && !key.starts_with('-')).then_some(key)
}

fn key_of_after_dash(code: &str) -> Option<&str> {
    key_of(code.strip_prefix("- ").map_or(code, str::trim_start))
}

/// The name of an item, `name: x`, and where it starts in `item`.
fn read_name(item: &str) -> Option<(&str, usize)> {
    let trimmed = item.trim_start();
    let lead = item.len() - trimmed.len();
    let flow = trimmed.strip_prefix('{').map(str::trim_start);
    let rest = flow.unwrap_or(trimmed).strip_prefix("name:")?;
    let value = match flow {
        Some(_) => rest.split([',', '}']).next().unwrap_or(rest),
        None => rest,
    };
    let name = unquote(value.trim()).unwrap_or(value.trim());
    let offset = item.len() - rest.len() + value.find(name)?;
    let _ = lead;
    Some((name, offset))
}

/// The inside of a quoted word.
fn unquote(word: &str) -> Option<&str> {
    ['"', '\''].iter().find_map(|quote| {
        word.strip_prefix(*quote)
            .and_then(|rest| rest.strip_suffix(*quote))
    })
}

/// Where a `#` outside quotes starts a comment.
fn find_comment(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    for (offset, character) in text.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '#') if previous.is_whitespace() => return Some(offset),
            _ => {}
        }
        previous = character;
    }
    None
}

/// The column entry of a model entry whose name is `column`.
pub(crate) fn find_column_entry<'e>(
    columns: &'e [ColumnEntry],
    column: &str,
) -> Option<&'e ColumnEntry> {
    columns
        .iter()
        .find(|entry| same_column(&entry.name, column))
}

/// The columns the key settings of the `config()` call of a template list.
pub(crate) fn find_config_items(template: &str) -> Vec<KeyItem> {
    let mut items = Vec::new();
    for tag in s2_draft::scan_jinja(template).tags {
        for called in tag.calls.iter().filter(|called| called.name == "config") {
            let call = &template[called.at.start..called.call.end];
            for key in KEY_SETTINGS {
                let Some(value_at) = find_config_value(call, key) else {
                    continue;
                };
                let value = read_config_value(&call[value_at..]);
                read_list_items(value, called.at.start + value_at, key, &mut items);
            }
            if let Some(value_at) = find_config_value(call, "indexes") {
                let value = read_config_value(&call[value_at..]);
                read_index_columns(value, called.at.start + value_at, &mut items);
            }
        }
    }
    items
}

/// The names of `'columns': [...]` in the value of `indexes=`, written at `at`.
fn read_index_columns(value: &str, at: usize, items: &mut Vec<KeyItem>) {
    for found in crate::names::find_words(value, "columns") {
        let rest = &value[found + "columns".len()..];
        let rest = rest.strip_prefix(['\'', '"']).unwrap_or(rest);
        let Some(after) = rest.trim_start().strip_prefix(':') else {
            continue;
        };
        let list = after.trim_start();
        let list_at = value.len() - list.len();
        let Some(close) = list.starts_with('[').then(|| list.find(']')).flatten()
        else {
            continue;
        };
        read_list_items(&list[..=close], at + list_at, "indexes", items);
    }
}

/// Where the value of `key=` starts in the text of a call.
fn find_config_value(call: &str, key: &str) -> Option<usize> {
    for at in crate::names::find_words(call, key) {
        let rest = &call[at + key.len()..];
        let trimmed = rest.trim_start();
        if let Some(value) = trimmed.strip_prefix('=')
            && !value.starts_with('=')
        {
            return Some(call.len() - value.len());
        }
    }
    None
}

/// The value up to the `,` or `)` that ends it, outside quotes and brackets.
fn read_config_value(rest: &str) -> &str {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (offset, character) in rest.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') if depth > 0 => depth -= 1,
            (None, ',' | ')') if depth == 0 => return &rest[..offset],
            _ => {}
        }
    }
    rest
}
