//! Where a setting or a column is written: in a model's YAML entry, or in the
//! `{{ config(...) }}` call of its template. Line by line, not a YAML parser: the
//! files are dbt properties files, written in block style; an entry in flow style
//! (`- {name: x, ...}`) is found by its name.

use s2_sql::TextSpan;

/// Top-level sections whose list entries are nodes with a `name`.
const NODE_SECTIONS: &[&str] = &["models", "snapshots", "seeds"];

#[derive(Debug, Clone, Copy)]
struct Line<'a> {
    /// Byte offset of the line in the file.
    start: usize,
    text: &'a str,
    indent: usize,
}

impl<'a> Line<'a> {
    /// The text without indentation and without a trailing comment.
    fn content(&self) -> &'a str {
        strip_comment(&self.text[self.indent..])
    }

    fn is_blank(&self) -> bool {
        self.content().trim().is_empty()
    }

    fn span(&self, offset_in_line: usize, length: usize) -> TextSpan {
        TextSpan::new(
            self.start + offset_in_line,
            self.start + offset_in_line + length,
        )
    }
}

fn split_lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let indent = line.len() - line.trim_start_matches(' ').len();
        lines.push(Line {
            start,
            text: line,
            indent,
        });
        start += raw.len();
    }
    lines
}

/// Up to a `#` outside quotes that starts the line or follows a space.
fn strip_comment(text: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    for (offset, character) in text.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '#') if previous.is_whitespace() => return &text[..offset],
            _ => {}
        }
        previous = character;
    }
    text
}

fn unquote(value: &str) -> &str {
    value.trim().trim_matches(['"', '\''])
}

/// `key: rest` → the offset of `rest` in `content`, when the line starts with the key.
fn after_key(content: &str, key: &str) -> Option<usize> {
    let rest = content.strip_prefix(key)?;
    let rest_trimmed = rest.trim_start();
    let colon = rest_trimmed.strip_prefix(':')?;
    if !(colon.is_empty() || colon.starts_with(' ')) {
        return None;
    }
    Some(content.len() - colon.len())
}

/// The lines of the model's list entry, its `- name:` line first.
fn find_entry<'a>(lines: &[Line<'a>], model: &str) -> Option<Vec<Line<'a>>> {
    let mut section: Option<&str> = None;
    let mut item_indent: Option<usize> = None;
    let mut found: Option<(usize, usize)> = None;
    for (index, line) in lines.iter().enumerate() {
        if line.is_blank() {
            continue;
        }
        let content = line.content();
        if line.indent == 0 {
            if let Some((start, _)) = found {
                return Some(lines[start..index].to_vec());
            }
            section = content.trim_end().strip_suffix(':');
            item_indent = None;
            continue;
        }
        if let Some((start, dash)) = found {
            if line.indent <= dash {
                return Some(lines[start..index].to_vec());
            }
            continue;
        }
        if !section.is_some_and(|name| NODE_SECTIONS.contains(&name)) {
            continue;
        }
        let Some(item) = content.strip_prefix("- ") else {
            continue;
        };
        let indent = *item_indent.get_or_insert(line.indent);
        if line.indent != indent {
            continue;
        }
        if read_entry_name(item).map(|(name, _)| name) == Some(model) {
            found = Some((index, line.indent));
        }
    }
    found.map(|(start, _)| lines[start..].to_vec())
}

/// The name of a list item, `name: x` or `{name: x, ...}`, and its offset in `item`.
fn read_entry_name(item: &str) -> Option<(&str, usize)> {
    let trimmed = item.trim_start();
    let flow = trimmed.strip_prefix('{').map(str::trim_start);
    let rest = flow.unwrap_or(trimmed).strip_prefix("name:")?;
    let value = match flow {
        Some(_) => rest.split([',', '}']).next().unwrap_or(rest),
        None => rest,
    };
    let name = unquote(value);
    let at = item.len() - rest.len() + value.find(name)?;
    Some((name, at))
}

/// The model's name in the first line of its entry.
fn locate_entry_name(entry: &[Line]) -> Option<TextSpan> {
    let line = entry.first()?;
    let item = line.content().strip_prefix("- ")?;
    let (name, at) = read_entry_name(item)?;
    Some(line.span(line.indent + 2 + at, name.len()))
}

fn is_flow_entry(entry: &[Line]) -> bool {
    entry.first().is_some_and(|line| {
        line.content()
            .strip_prefix("- ")
            .is_some_and(|item| item.trim_start().starts_with('{'))
    })
}

/// `key:` anywhere in the entry, as in `config: {shard_key: x}`; with `item`, that
/// name after it on the same line.
fn find_inline_key(entry: &[Line], key: &str, item: Option<&str>) -> Option<TextSpan> {
    for line in entry {
        let content = line.content();
        let mut from = 0;
        while let Some(found) = find_word(&content[from..], key) {
            let at = from + found;
            from = at + key.len();
            let rest = &content[from..];
            let unquoted = rest.trim_start_matches(['"', '\'']);
            if !unquoted.trim_start().starts_with(':') {
                continue;
            }
            let key_span = line.span(line.indent + at, key.len());
            let Some(item) = item else {
                return Some(key_span);
            };
            return match find_word(rest, item) {
                Some(item_at) => {
                    Some(line.span(line.indent + from + item_at, item.len()))
                }
                None => Some(key_span),
            };
        }
    }
    None
}

/// Where a key starts on its line: after a `- ` when it opens a list item.
fn key_offset(line: &Line, key: &str) -> Option<(usize, usize)> {
    let content = line.content();
    let (shift, content) = match content.strip_prefix("- ") {
        Some(rest) => (2, rest),
        None => (0, content),
    };
    let value_at = after_key(content, key)?;
    Some((line.indent + shift, line.indent + shift + value_at))
}

/// The lines under `key_line` that are deeper than it.
fn block_under<'e, 'a>(entry: &'e [Line<'a>], key_index: usize) -> &'e [Line<'a>] {
    let indent = entry[key_index].indent;
    let end = entry[key_index + 1..]
        .iter()
        .position(|line| !line.is_blank() && line.indent <= indent)
        .map_or(entry.len(), |offset| key_index + 1 + offset);
    &entry[key_index + 1..end]
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// `word` as a whole word in `text`, first exactly, then without case.
fn find_word(text: &str, word: &str) -> Option<usize> {
    let bounded = |at: usize| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_word_character) && !after.is_some_and(is_word_character)
    };
    let exact = text
        .match_indices(word)
        .map(|(at, _)| at)
        .find(|at| bounded(*at));
    exact.or_else(|| {
        let lower = text.to_lowercase();
        let word = word.to_lowercase();
        if lower.len() != text.len() {
            return None;
        }
        lower
            .match_indices(&word)
            .map(|(at, _)| at)
            .find(|at| bounded(*at))
    })
}

/// `key` under the model's entry; with `item`, that column name inside the value.
pub fn locate_yaml_setting(
    yaml: &str,
    model: &str,
    key: &str,
    item: Option<&str>,
) -> Option<TextSpan> {
    let lines = split_lines(yaml);
    let entry = find_entry(&lines, model)?;
    let columns_at = entry
        .iter()
        .position(|line| key_offset(line, "columns").is_some());
    let skipped =
        columns_at.map(|index| (index, index + 1 + block_under(&entry, index).len()));
    let key_index = (0..entry.len()).find(|index| {
        let inside_columns =
            skipped.is_some_and(|(start, end)| *index > start && *index < end);
        !inside_columns && key_offset(&entry[*index], key).is_some()
    });
    let Some(key_index) = key_index else {
        let outside_columns: Vec<Line> = entry
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                !skipped.is_some_and(|(start, end)| *index > start && *index < end)
            })
            .map(|(_, line)| *line)
            .collect();
        return find_inline_key(&outside_columns, key, item);
    };
    let line = entry[key_index];
    let (key_at, value_at) = key_offset(&line, key)?;
    let key_span = line.span(key_at, key.len());
    let Some(item) = item else {
        return Some(key_span);
    };
    let value = &line.text[value_at..line.indent + line.content().len()];
    if let Some(at) = find_word(value, item) {
        return Some(line.span(value_at + at, item.len()));
    }
    for below in block_under(&entry, key_index) {
        let content = below.content();
        if let Some(at) = find_word(content, item) {
            return Some(below.span(below.indent + at, item.len()));
        }
    }
    Some(key_span)
}

/// The name of the column's entry under the model's `columns`.
pub fn locate_yaml_column(yaml: &str, model: &str, column: &str) -> Option<TextSpan> {
    let lines = split_lines(yaml);
    let entry = find_entry(&lines, model)?;
    if is_flow_entry(&entry) {
        return locate_entry_name(&entry);
    }
    let columns_at = entry
        .iter()
        .position(|line| key_offset(line, "columns").is_some())?;
    let under = block_under(&entry, columns_at);
    let item_indent = under.iter().find(|line| !line.is_blank())?.indent;
    for line in under.iter().filter(|line| line.indent == item_indent) {
        let Some((key_at, value_at)) = key_offset(line, "name") else {
            continue;
        };
        if key_at != line.indent + 2 {
            continue;
        }
        let value = &line.text[value_at..line.indent + line.content().len()];
        let name = unquote(value);
        if name.eq_ignore_ascii_case(column) {
            let at = value.find(name)?;
            return Some(line.span(value_at + at, name.len()));
        }
    }
    None
}

/// The arguments of the template's `config(...)` call inside `{{ }}`: their byte range.
fn find_config_arguments(template: &str) -> Option<TextSpan> {
    let mut from = 0;
    while let Some(found) = template[from..].find("config") {
        let at = from + found;
        from = at + "config".len();
        let before = template[..at].chars().next_back();
        if before.is_some_and(is_word_character) || before == Some('.') {
            continue;
        }
        let rest = &template[from..];
        let Some(open) = rest.trim_start().strip_prefix('(') else {
            continue;
        };
        let inside_braces = template[..at].rfind("{{").is_some_and(|opened| {
            template[..at]
                .rfind("}}")
                .is_none_or(|closed| closed < opened)
        });
        if !inside_braces {
            continue;
        }
        let start = template.len() - open.len();
        let end = find_closing(template, start, ')')?;
        return Some(TextSpan::new(start, end));
    }
    None
}

/// The offset of the bracket that closes the one before `start`, quotes skipped.
fn find_closing(text: &str, start: usize, closing: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (offset, character) in text[start..].char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') if depth > 0 => depth -= 1,
            (None, found) if found == closing && depth == 0 => {
                return Some(start + offset);
            }
            _ => {}
        }
    }
    None
}

/// After a `config()` key: the end of its value, before the `,` or `)` that ends it.
pub(crate) fn find_setting_value_end(
    template: &str,
    after_key: usize,
) -> Option<usize> {
    let value_start = after_key + template[after_key..].find('=')? + 1;
    let end = [
        find_closing(template, value_start, ','),
        find_closing(template, value_start, ')'),
    ]
    .into_iter()
    .flatten()
    .min()?;
    Some(value_start + template[value_start..end].trim_end().len())
}

/// `key=`, else a dictionary key `'key':` as in `meta={'dbt_s2': {'allow': [...]}}`:
/// where the key starts and where its value starts.
fn find_config_key(text: &str, key: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(found) = find_word(&text[from..], key) {
        let at = from + found;
        from = at + key.len();
        let rest = text[from..].trim_start();
        if rest.starts_with('=') && !rest.starts_with("==") {
            return Some((at, from + text[from..].find('=')? + 1));
        }
    }
    for quote in ['\'', '"'] {
        let quoted = format!("{quote}{key}{quote}");
        let Some(found) = text.find(&quoted) else {
            continue;
        };
        let after = found + quoted.len();
        if text[after..].trim_start().starts_with(':') {
            return Some((found + 1, after + text[after..].find(':')? + 1));
        }
    }
    None
}

/// `key=` inside the template's `{{ config(...) }}`; with `item`, that name in the value.
pub fn locate_config_call_setting(
    template: &str,
    key: &str,
    item: Option<&str>,
) -> Option<TextSpan> {
    let arguments = find_config_arguments(template)?;
    let text = &template[arguments.start..arguments.end];
    let (key_at, value_start) = find_config_key(text, key)?;
    let key_span = TextSpan::new(
        arguments.start + key_at,
        arguments.start + key_at + key.len(),
    );
    let Some(item) = item else {
        return Some(key_span);
    };
    let value_end = find_closing(text, value_start, ',').unwrap_or(text.len());
    let value = &text[value_start..value_end];
    match find_word(value, item) {
        Some(at) => {
            let start = arguments.start + value_start + at;
            Some(TextSpan::new(start, start + item.len()))
        }
        None => Some(key_span),
    }
}
