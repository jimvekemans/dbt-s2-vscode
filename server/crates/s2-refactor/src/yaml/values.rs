//! Where the value of a key stands in a properties file, in what style it is written and
//! what text it holds, and the names of the tests an entry lists.

use std::ops::Range;

use s2_sql::TextSpan;

use super::scalar::{
    decode_block, decode_double_quoted, decode_plain, decode_single_quoted,
    read_block_header,
};
use super::sections::starts_a_value_with_anchor;
use super::{YamlText, key_of, unquote};

/// How the value of a key is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScalarStyle {
    /// Nothing after the colon.
    Empty,
    Plain,
    SingleQuoted,
    DoubleQuoted,
    /// A `|` block.
    Literal,
    /// A `>` block.
    Folded,
}

impl ScalarStyle {
    pub(crate) fn is_block(self) -> bool {
        matches!(self, ScalarStyle::Literal | ScalarStyle::Folded)
    }
}

/// Where the value of one key is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValueSpan {
    pub style: ScalarStyle,
    /// The value, from its first character to the end of its last line of text: a block
    /// starts at its header. An empty value is the place right after the colon.
    pub span: TextSpan,
    /// A comment that belongs to the value: after it on its last line, or, for a block,
    /// after its header, inside `span`.
    pub comment: Option<TextSpan>,
    /// The lines the value takes, the key's first.
    pub lines: Range<usize>,
    pub key_indent: usize,
    /// The text starts on the line after the key's.
    pub starts_below: bool,
    /// The empty lines after a block, which `|+` keeps.
    pub blank_lines_after: usize,
}

/// Where a value starts: its line, the indent of its key and its first character.
#[derive(Clone, Copy)]
struct Start {
    line: usize,
    key_indent: usize,
    at: usize,
}

/// What a scan of a value found, before it is tied to its key.
struct Extent {
    style: ScalarStyle,
    start: usize,
    end: usize,
    last_line: usize,
    comment: Option<TextSpan>,
    blank_lines_after: usize,
}

impl<'a> YamlText<'a> {
    /// The text of a span.
    pub fn slice(&self, span: TextSpan) -> &'a str {
        &self.text[span.start..span.end]
    }

    /// The line of `key:` among the keys of an entry itself: one that stands at the entry's
    /// own indent, not one inside what the entry holds.
    pub fn find_key_line(&self, entry: &Range<usize>, key: &str) -> Option<usize> {
        let indent = self.find_key_indent(entry);
        entry.clone().find(|index| {
            self.indent(*index) == indent && key_of(self.code(*index)) == Some(key)
        })
    }

    /// The value written after the key of the line, whatever its style; `None` when the
    /// value is no text: a list, a mapping, a tag, an alias, or a quote that does not end.
    pub fn find_value_span(&self, key_line: usize) -> Option<ValueSpan> {
        let line = self.lines[key_line];
        let key = key_of(self.code(key_line))?;
        let after_colon = line.start + line.indent + key.len() + 1;
        let tail = &self.text[after_colon..line.end];
        let value_at =
            after_colon + tail.len() - tail.trim_start_matches([' ', '\t']).len();
        let start = Start {
            line: key_line,
            key_indent: line.indent,
            at: value_at,
        };
        let extent = match self.text[value_at..line.end].chars().next() {
            None | Some('#') => self.scan_below(start, after_colon)?,
            Some(_) => self.scan_value(start)?,
        };
        let starts_below = extent.style != ScalarStyle::Empty
            && self.line_at(extent.start) != key_line;
        Some(ValueSpan {
            style: extent.style,
            span: TextSpan::new(extent.start, extent.end),
            comment: extent.comment,
            lines: key_line..extent.last_line + 1,
            key_indent: line.indent,
            starts_below,
            blank_lines_after: extent.blank_lines_after,
        })
    }

    /// The text a value stands for; `None` when it is written in a way that does not read.
    pub fn read_value(&self, value: &ValueSpan) -> Option<String> {
        let written = self.slice(value.span);
        match value.style {
            ScalarStyle::Empty => Some(String::new()),
            ScalarStyle::Plain => decode_plain(written),
            ScalarStyle::SingleQuoted => decode_single_quoted(written),
            ScalarStyle::DoubleQuoted => decode_double_quoted(written),
            ScalarStyle::Literal | ScalarStyle::Folded => {
                decode_block(written, value.key_indent, value.blank_lines_after)
            }
        }
    }

    /// Whether an anchor or an alias stands in the structure of these lines; the lines of
    /// a text, a block or a scalar over several lines are text, whatever they start with.
    pub fn has_anchor_or_alias_in_structure(&self, lines: Range<usize>) -> bool {
        let mut text_until = lines.start;
        for index in lines {
            if index < text_until {
                continue;
            }
            if starts_a_value_with_anchor(self.code(index)) {
                return true;
            }
            text_until = index + 1 + self.count_text_lines_after(index);
        }
        false
    }

    /// The names of the tests the entry lists under `tests:` and `data_tests:`: a test
    /// written as a mapping is named by its key.
    pub fn find_test_names(&self, entry: &Range<usize>) -> Vec<String> {
        ["tests", "data_tests"]
            .iter()
            .filter_map(|key| self.find_key_line(entry, key))
            .flat_map(|line| self.read_test_names(line, entry.end))
            .collect()
    }

    fn read_test_names(&self, key_line: usize, limit: usize) -> Vec<String> {
        let value = self.find_value_of(key_line);
        if let Some(list) = value.strip_prefix('[') {
            let list = list.strip_suffix(']').unwrap_or(list);
            return split_flow_items(list)
                .into_iter()
                .filter_map(name_of_test)
                .collect();
        }
        if !value.is_empty() {
            return name_of_test(value).into_iter().collect();
        }
        let under = self.find_block_under(key_line, limit);
        let Some(indent) = under
            .clone()
            .find(|index| self.code(*index).starts_with("- "))
            .map(|index| self.indent(index))
        else {
            return Vec::new();
        };
        under
            .filter(|index| self.indent(*index) == indent)
            .filter_map(|index| self.code(index).strip_prefix("- "))
            .filter_map(|item| name_of_test(item.trim_start()))
            .collect()
    }

    /// The lines after this one that are text of its value, not structure.
    fn count_text_lines_after(&self, index: usize) -> usize {
        let code = self.code(index);
        let item = code.strip_prefix("- ").map_or(code, str::trim_start);
        let Some(key) = key_of(item) else {
            return 0;
        };
        if item[key.len() + 1..].trim().is_empty() {
            return 0;
        }
        let column = self.indent(index) + code.len() - item.len();
        (index + 1..self.lines.len())
            .take_while(|next| {
                self.line_text(*next).trim().is_empty() || self.indent(*next) > column
            })
            .count()
    }

    fn line_at(&self, offset: usize) -> usize {
        self.lines
            .partition_point(|line| line.start <= offset)
            .saturating_sub(1)
    }

    /// What the value that starts there is: its style, and where it ends.
    fn scan_value(&self, start: Start) -> Option<Extent> {
        let mut written = self.text[start.at..].chars();
        let first = written.next()?;
        let second = written.next();
        match first {
            '|' | '>' => self.scan_block(start),
            '"' => self.scan_double(start.at),
            '\'' => self.scan_single(start.at),
            '[' | '{' | '&' | '*' | '!' | '%' | '@' | '`' => None,
            '-' | '?' | ':' if second.is_none_or(char::is_whitespace) => None,
            _ => self.scan_plain(start),
        }
    }

    /// Nothing after the colon: an empty value, or text that starts on a line below.
    fn scan_below(&self, key: Start, after_colon: usize) -> Option<Extent> {
        let line = self.lines[key.line];
        let tail = &self.text[after_colon..line.end];
        let comment = tail
            .find('#')
            .map(|offset| TextSpan::new(after_colon + offset, line.end));
        let next = (key.line + 1..self.lines.len()).find(|index| {
            let body = self.line_text(*index).trim_start();
            !body.is_empty() && !body.starts_with('#')
        });
        let Some(below) = next.filter(|index| self.indent(*index) > key.key_indent)
        else {
            return Some(Extent {
                style: ScalarStyle::Empty,
                start: after_colon,
                end: after_colon,
                last_line: key.line,
                comment,
                blank_lines_after: 0,
            });
        };
        let text = self.line_text(below);
        let body = text.trim_start();
        let is_mapping = !body.starts_with(['"', '\'']) && key_of(body).is_some();
        if is_mapping || body.starts_with(['|', '>']) {
            return None;
        }
        self.scan_value(Start {
            line: below,
            key_indent: key.key_indent,
            at: self.lines[below].start + text.len() - body.len(),
        })
    }

    fn scan_block(&self, start: Start) -> Option<Extent> {
        let line = self.lines[start.line];
        let header = read_block_header(&self.text[start.at..line.end])?;
        let mut last = None;
        let mut next = start.line + 1;
        while next < self.lines.len() {
            if !self.line_text(next).trim().is_empty() {
                if self.indent(next) <= start.key_indent {
                    break;
                }
                last = Some(next);
            }
            next += 1;
        }
        let last_line = last.unwrap_or(start.line);
        let comment = header
            .comment_at
            .filter(|_| last.is_some())
            .map(|offset| TextSpan::new(start.at + offset, line.end));
        Some(Extent {
            style: match header.literal {
                true => ScalarStyle::Literal,
                false => ScalarStyle::Folded,
            },
            start: start.at,
            end: last.map_or(start.at + header.len, |index| self.lines[index].end),
            last_line,
            comment,
            blank_lines_after: next - last_line - 1,
        })
    }

    fn scan_double(&self, at: usize) -> Option<Extent> {
        let bytes = self.text.as_bytes();
        let mut position = at + 1;
        loop {
            match *bytes.get(position)? {
                b'\\' => position += 2,
                b'"' => break,
                _ => position += 1,
            }
        }
        self.finish_quoted(ScalarStyle::DoubleQuoted, at, position + 1)
    }

    fn scan_single(&self, at: usize) -> Option<Extent> {
        let bytes = self.text.as_bytes();
        let mut position = at + 1;
        loop {
            match *bytes.get(position)? {
                b'\'' if bytes.get(position + 1) == Some(&b'\'') => position += 2,
                b'\'' => break,
                _ => position += 1,
            }
        }
        self.finish_quoted(ScalarStyle::SingleQuoted, at, position + 1)
    }

    /// A quoted value ends at its closing quote; only blank or a comment may follow it.
    fn finish_quoted(
        &self,
        style: ScalarStyle,
        at: usize,
        end: usize,
    ) -> Option<Extent> {
        let last_line = self.line_at(end - 1);
        let rest = self.text.get(end..self.lines[last_line].end)?;
        let comment = match rest.trim().is_empty() {
            true => None,
            false => {
                let body = rest.trim_start();
                let separated = body.len() < rest.len() && body.starts_with('#');
                let from = end + rest.len() - body.len();
                Some(separated.then(|| TextSpan::new(from, end + rest.len()))?)
            }
        };
        Some(Extent {
            style,
            start: at,
            end,
            last_line,
            comment,
            blank_lines_after: 0,
        })
    }

    /// A plain value ends where its line does, or on the last line after it that is
    /// indented deeper than the key; a comment ends it.
    fn scan_plain(&self, start: Start) -> Option<Extent> {
        let first = self.lines[start.line];
        let (mut end, mut comment) =
            split_comment(&self.text[start.at..first.end], start.at);
        let mut last_line = start.line;
        let mut next = start.line + 1;
        while comment.is_none() && next < self.lines.len() {
            let text = self.line_text(next);
            let body = text.trim_start();
            let continues =
                self.indent(next) > start.key_indent && !body.starts_with('#');
            if !body.is_empty() && !continues {
                break;
            }
            if continues && !body.is_empty() {
                let from = self.lines[next].start + text.len() - body.len();
                (end, comment) =
                    split_comment(&self.text[from..self.lines[next].end], from);
                last_line = next;
            }
            next += 1;
        }
        Some(Extent {
            style: ScalarStyle::Plain,
            start: start.at,
            end,
            last_line,
            comment,
            blank_lines_after: 0,
        })
    }
}

/// Where the text of a line ends, and its comment: a `#` after white space.
fn split_comment(text: &str, base: usize) -> (usize, Option<TextSpan>) {
    let comment_at = text
        .char_indices()
        .find(|(index, character)| {
            *character == '#' && text[..*index].ends_with([' ', '\t'])
        })
        .map(|(index, _)| index);
    match comment_at {
        Some(index) => (
            base + text[..index].trim_end().len(),
            Some(TextSpan::new(base + index, base + text.len())),
        ),
        None => (base + text.trim_end().len(), None),
    }
}

/// The items of a list in brackets, split at the commas that are not inside quotes,
/// brackets or braces.
fn split_flow_items(list: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (offset, character) in list.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '[' | '{') => depth += 1,
            (None, ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                items.push(&list[start..offset]);
                start = offset + 1;
            }
            _ => {}
        }
    }
    items.push(&list[start..]);
    items
}

/// The name of a test as written: a word, or the key of a mapping.
fn name_of_test(item: &str) -> Option<String> {
    let item = item.trim();
    let named = match item.strip_prefix('{') {
        Some(inside) => inside.trim_start().split(':').next().unwrap_or_default(),
        None => key_of(item).unwrap_or(item),
    };
    let named = named.trim();
    let name = unquote(named).unwrap_or(named);
    (!name.is_empty()).then(|| name.to_string())
}
