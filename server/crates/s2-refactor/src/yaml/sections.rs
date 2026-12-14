//! What the writers that add to a file need of its text: the top-level sections, the
//! names of their items, the keys of an entry, and whether anchors stand in it.

use std::ops::Range;

use super::{YamlText, key_of, read_name, unquote};

impl<'a> YamlText<'a> {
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
}

/// Whether a line writes a value that starts with `&anchor` or `*alias`.
pub(super) fn starts_a_value_with_anchor(code: &str) -> bool {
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
