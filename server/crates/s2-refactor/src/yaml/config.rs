//! The columns that the key settings and the indexes of a model's `config()` call list,
//! read from the template.

use super::{KEY_SETTINGS, KeyItem, read_list_items};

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
