//! `- name: ▮` under a model's `columns:` in a YAML file: the columns the model returns
//! that the YAML does not list yet, in the model's order.

use s2_sql::TextSpan;

use crate::words;
use crate::{
    Candidate, CandidateKind, CompletionList, InsertFormat, NextList, Subject, World,
};

struct Line<'y> {
    start: usize,
    text: &'y str,
}

impl<'y> Line<'y> {
    fn indent(&self) -> usize {
        self.text.len() - self.text.trim_start().len()
    }

    fn is_blank(&self) -> bool {
        let trimmed = self.text.trim();
        trimmed.is_empty() || trimmed.starts_with('#')
    }

    /// `X` of `- name: X` or `name: X`.
    fn read_name(&self) -> Option<&'y str> {
        let text: &'y str = self.text;
        let trimmed = text.trim_start();
        let trimmed = trimmed.strip_prefix("- ").unwrap_or(trimmed).trim_start();
        let value = trimmed.strip_prefix("name:")?.trim();
        Some(value.trim_matches(['\'', '"']))
    }
}

fn split_lines(yaml: &str) -> Vec<Line<'_>> {
    let mut start = 0;
    yaml.split('\n')
        .map(|text| {
            let line = Line {
                start,
                text: text.strip_suffix('\r').unwrap_or(text),
            };
            start += text.len() + 1;
            line
        })
        .collect()
}

pub(crate) fn gather_yaml_candidates(
    yaml: &str,
    offset: usize,
    world: &World,
) -> CompletionList {
    let lines = split_lines(yaml);
    let Some(current) = lines.iter().rposition(|line| {
        line.start <= offset && offset <= line.start + line.text.len()
    }) else {
        return CompletionList::empty(words::NOT_A_COLUMN_LIST);
    };
    let line = &lines[current];
    let before = &line.text[..offset - line.start];
    let Some(typed) = read_typed_name(before) else {
        return CompletionList::empty(words::NOT_A_COLUMN_LIST);
    };
    let dash = line.indent();
    let Some(columns_key) = (0..current)
        .rev()
        .find(|&at| !lines[at].is_blank() && lines[at].indent() < dash)
        .filter(|&at| lines[at].text.trim() == "columns:")
    else {
        return CompletionList::empty(words::NOT_A_COLUMN_LIST);
    };
    let key_indent = lines[columns_key].indent();
    let Some(model) = find_entry_name(&lines, columns_key, key_indent) else {
        return CompletionList::empty(words::NOT_A_COLUMN_LIST);
    };
    let listed: Vec<&str> = lines[columns_key + 1..]
        .iter()
        .enumerate()
        .take_while(|(_, other)| other.is_blank() || other.indent() > key_indent)
        .filter(|(index, other)| {
            columns_key + 1 + index != current && other.indent() == dash
        })
        .filter_map(|(_, other)| other.read_name())
        .collect();
    let Some(info) = world.find_model(model) else {
        return CompletionList::empty(words::describe_no_such_model(model));
    };
    if info.columns.is_empty() {
        return CompletionList::empty(words::describe_unknown_columns(model));
    }
    let replaces = TextSpan::new(offset - typed.len(), offset);
    let items = info
        .columns
        .iter()
        .filter(|column| {
            !listed
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&column.name))
        })
        .map(|column| Candidate {
            label: column.name.clone(),
            grey: column.data_type.clone().unwrap_or_default(),
            insert: column.name.clone(),
            format: InsertFormat::Text,
            replaces,
            filter: column.name.clone(),
            rank: 0,
            kind: CandidateKind::Column,
            next: NextList::Stays,
            subject: Subject::ModelColumn {
                model: info.name.clone(),
                column: column.name.clone(),
            },
        })
        .collect();
    CompletionList::of(items, || words::describe_all_listed(&info.name))
}

/// The name typed so far after `- name:`.
fn read_typed_name(before: &str) -> Option<&str> {
    let rest = before.trim_start().strip_prefix('-')?.trim_start();
    let rest = rest.strip_prefix("name:")?;
    let typed = rest.trim_start();
    typed
        .chars()
        .all(|character| character.is_alphanumeric() || character == '_')
        .then_some(typed)
}

/// The `name` of the list entry that holds the key at `key_line`.
fn find_entry_name<'y>(
    lines: &[Line<'y>],
    key_line: usize,
    key_indent: usize,
) -> Option<&'y str> {
    for at in (0..key_line).rev() {
        let line = &lines[at];
        if line.is_blank() {
            continue;
        }
        let trimmed = line.text.trim_start();
        if line.indent() == key_indent && trimmed.starts_with("name:") {
            return line.read_name();
        }
        if line.indent() < key_indent {
            return match trimmed.starts_with("- ") {
                true => line.read_name().or_else(|| {
                    lines[at + 1..key_line]
                        .iter()
                        .find(|later| {
                            later.indent() == key_indent && later.read_name().is_some()
                        })
                        .and_then(Line::read_name)
                }),
                false => None,
            };
        }
    }
    None
}
