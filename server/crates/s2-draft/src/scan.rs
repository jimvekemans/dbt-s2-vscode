//! Finds the tags of a template without rendering it.

use crate::check::BLOCK_WORDS;
use crate::{
    BlockRole, CallArgument, CalledName, Closing, JinjaScan, JinjaTag, TagKind,
    TextSpan,
};

/// Never panics: any text scans, an unfinished tag is `Unclosed`.
pub fn scan_jinja(text: &str) -> JinjaScan {
    let mut tags = Vec::new();
    let mut at = 0;
    while let Some(start) = find_opening(text, at) {
        let tag = read_tag(text, start);
        at = tag.span.end.max(start + 2);
        let opens_raw =
            tag.closing == Closing::Closed && tag.block_word.as_deref() == Some("raw");
        tags.push(tag);
        if opens_raw {
            match find_endraw(text, at) {
                Some(end) => {
                    let end_tag = read_tag(text, end);
                    at = end_tag.span.end;
                    tags.push(end_tag);
                }
                None => break,
            }
        }
    }
    JinjaScan { tags }
}

/// The next `{{`, `{%` or `{#` from `at`.
fn find_opening(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    (at..bytes.len().saturating_sub(1)).find(|&index| {
        bytes[index] == b'{' && matches!(bytes[index + 1], b'{' | b'%' | b'#')
    })
}

fn kind_of(opening: u8) -> TagKind {
    match opening {
        b'{' => TagKind::Expression,
        b'%' => TagKind::Statement,
        _ => TagKind::Comment,
    }
}

fn closing_of(kind: TagKind) -> &'static str {
    match kind {
        TagKind::Expression => "}}",
        TagKind::Statement => "%}",
        TagKind::Comment => "#}",
    }
}

fn read_tag(text: &str, start: usize) -> JinjaTag {
    let bytes = text.as_bytes();
    let kind = kind_of(bytes[start + 1]);
    let mut inner_start = start + 2;
    if matches!(bytes.get(inner_start), Some(b'-' | b'+')) {
        inner_start += 1;
    }
    let (end, closing) = match kind {
        TagKind::Comment => match text[inner_start..].find("#}") {
            Some(found) => (inner_start + found, Closing::Closed),
            None => (text.len(), Closing::Unclosed),
        },
        _ => find_closing(text, inner_start, closing_of(kind)),
    };
    let (inner_end, span_end) = match closing {
        Closing::Closed => {
            let inner_end = match bytes.get(end.wrapping_sub(1)) {
                Some(b'-' | b'+') if end > inner_start => end - 1,
                _ => end,
            };
            (inner_end, end + 2)
        }
        Closing::Unclosed => (end, end),
    };
    let inner = TextSpan::new(inner_start, inner_end.max(inner_start));
    let (block_word, block_role) = match kind {
        TagKind::Statement => read_block_word(text, inner),
        _ => (None, BlockRole::None),
    };
    let calls = match kind {
        TagKind::Comment => Vec::new(),
        _ => gather_calls(text, inner, block_word.as_deref()),
    };
    JinjaTag {
        kind,
        span: TextSpan::new(start, span_end),
        inner,
        closing,
        block_word,
        block_role,
        calls,
    }
}

/// The closing delimiter outside quotes; `Unclosed` at the end of the text or where
/// another tag opens first.
fn find_closing(text: &str, from: usize, closing: &str) -> (usize, Closing) {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut braces = 0usize;
    let mut index = from;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(open) => match byte {
                b'\\' => index += 1,
                b'\n' => quote = None,
                _ if byte == open => quote = None,
                _ => {}
            },
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'{' if matches!(bytes.get(index + 1), Some(b'{' | b'%' | b'#')) => {
                    return (index, Closing::Unclosed);
                }
                b'{' => braces += 1,
                b'}' if braces > 0 => braces -= 1,
                _ if bytes[index..].starts_with(closing.as_bytes()) => {
                    return (index, Closing::Closed);
                }
                _ => {}
            },
        }
        index += 1;
    }
    (text.len(), Closing::Unclosed)
}

/// Words of the template language itself, never macro names.
const JINJA_WORDS: &[&str] = &[
    "if", "elif", "else", "and", "or", "not", "in", "is", "for", "set", "with",
    "return", "do",
];

fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The first word, and whether it opens or closes a block.
fn read_block_word(text: &str, inner: TextSpan) -> (Option<String>, BlockRole) {
    let content = text[inner.start..inner.end].trim_start();
    let length = content
        .find(|character: char| !is_name_character(character))
        .unwrap_or(content.len());
    if length == 0 {
        return (None, BlockRole::None);
    }
    let word = content[..length].to_string();
    let role = match word.strip_prefix("end") {
        Some(opened) if BLOCK_WORDS.contains(&opened) => BlockRole::Closes,
        _ if word == "set" => match has_assignment(&content[length..]) {
            true => BlockRole::None,
            false => BlockRole::Opens,
        },
        _ if BLOCK_WORDS.contains(&word.as_str()) => BlockRole::Opens,
        _ => BlockRole::None,
    };
    (Some(word), role)
}

/// An `=` outside quotes that is not part of `==`, `!=`, `<=` or `>=`.
fn has_assignment(rest: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    let mut characters = rest.chars().peekable();
    while let Some(character) = characters.next() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '=') => {
                let compares = matches!(previous, '=' | '!' | '<' | '>')
                    || characters.peek() == Some(&'=');
                if !compares {
                    return true;
                }
            }
            _ => {}
        }
        previous = character;
    }
    false
}

/// Names followed by `(`, outside quotes; the name a `macro`, `test` or
/// `materialization` tag defines is no call.
fn gather_calls(
    text: &str,
    inner: TextSpan,
    block_word: Option<&str>,
) -> Vec<CalledName> {
    let content = &text[inner.start..inner.end];
    let mut calls = Vec::new();
    let mut quote: Option<char> = None;
    let mut name_start: Option<usize> = None;
    let mut skipped_definition =
        !matches!(block_word, Some("macro" | "test" | "materialization"));
    for (offset, character) in content.char_indices() {
        if let Some(open) = quote {
            if character == open {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => {
                quote = Some(character);
                name_start = None;
            }
            _ if is_name_character(character)
                || (character == '.' && name_start.is_some()) =>
            {
                if name_start.is_none() {
                    let after_dot = content[..offset].ends_with('.');
                    if !after_dot && !character.is_ascii_digit() {
                        name_start = Some(offset);
                    }
                }
            }
            '(' => {
                let Some(start) = name_start.take() else {
                    continue;
                };
                let name = content[start..offset].trim_end().trim_end_matches('.');
                if name.is_empty() || JINJA_WORDS.contains(&name) {
                    continue;
                }
                if !skipped_definition {
                    skipped_definition = true;
                    continue;
                }
                let at = TextSpan::new(
                    inner.start + start,
                    inner.start + start + name.len(),
                );
                let (arguments, close) =
                    read_arguments(text, inner.start + offset + 1, inner.end);
                calls.push(CalledName {
                    name: name.to_string(),
                    at,
                    arguments,
                    call: TextSpan::new(at.start, close),
                });
            }
            ' ' | '\t' | '\n' | '\r' if name_start.is_some() => {
                let rest = content[offset..].trim_start();
                if !rest.starts_with('(') {
                    name_start = None;
                }
            }
            _ => name_start = None,
        }
    }
    calls
}

/// Positional arguments up to the closing parenthesis; the offset after it.
fn read_arguments(text: &str, from: usize, end: usize) -> (Vec<CallArgument>, usize) {
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut argument_start = from;
    let mut close = end;
    for (offset, character) in text[from..end].char_indices() {
        let at = from + offset;
        if let Some(open) = quote {
            if character == open {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => quote = Some(character),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            ',' if depth == 0 => {
                arguments
                    .extend(read_argument(text, TextSpan::new(argument_start, at)));
                argument_start = at + 1;
            }
            ')' => {
                arguments
                    .extend(read_argument(text, TextSpan::new(argument_start, at)));
                close = at + 1;
                return (arguments, close);
            }
            _ => {}
        }
    }
    (arguments, close)
}

/// `None` for a keyword argument or an empty one.
fn read_argument(text: &str, span: TextSpan) -> Option<CallArgument> {
    let written = &text[span.start..span.end];
    let trimmed = written.trim();
    if trimmed.is_empty() {
        return None;
    }
    let start = span.start + (written.len() - written.trim_start().len());
    let at = TextSpan::new(start, start + trimmed.len());
    let quoted = trimmed.len() >= 2
        && (trimmed.starts_with('\'') && trimmed.ends_with('\'')
            || trimmed.starts_with('"') && trimmed.ends_with('"'));
    let keyword = trimmed
        .split_once('=')
        .is_some_and(|(name, _)| name.trim().chars().all(is_name_character) && !quoted);
    match (quoted, keyword) {
        (true, _) => Some(CallArgument::Text {
            value: trimmed[1..trimmed.len() - 1].to_string(),
            at: TextSpan::new(at.start + 1, at.end - 1),
        }),
        (false, true) => None,
        (false, false) => Some(CallArgument::Other { at }),
    }
}

/// The `{% endraw %}` after a raw body.
fn find_endraw(text: &str, from: usize) -> Option<usize> {
    let mut at = from;
    while let Some(found) = text[at..].find("{%") {
        let start = at + found;
        let rest = text[start + 2..]
            .trim_start_matches(['-', '+'])
            .trim_start();
        if rest.starts_with("endraw") {
            return Some(start);
        }
        at = start + 2;
    }
    None
}
