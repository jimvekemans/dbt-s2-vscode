//! The text a YAML scalar stands for, read from how it is written (plain, quoted or a
//! block), and a description written as a scalar that reads back as the same text.

use std::iter::Peekable;
use std::str::Chars;

use crate::yaml_columns::write_scalar;

/// How a flow scalar is quoted, which decides its escapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quote {
    Plain,
    Single,
    Double,
}

/// What a block scalar does with the line break that ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chomp {
    Clip,
    Strip,
    Keep,
}

/// `|`, `>-`, `|2+`: how a block scalar starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockHeader {
    pub literal: bool,
    pub chomp: Chomp,
    /// The indent of the lines, counted from the key's, when the header says it.
    pub indent: Option<usize>,
    /// Bytes of the header itself.
    pub len: usize,
    /// Where a comment after the header starts.
    pub comment_at: Option<usize>,
}

/// The header of a block scalar at the start of `rest`; `None` when what stands after it
/// is neither blank nor a comment.
pub(crate) fn read_block_header(rest: &str) -> Option<BlockHeader> {
    let literal = match rest.chars().next()? {
        '|' => true,
        '>' => false,
        _ => return None,
    };
    let mut chomp = Chomp::Clip;
    let mut indent = None;
    let mut len = 1;
    for indicator in rest[1..].chars().take(2) {
        match indicator {
            '+' if chomp == Chomp::Clip => chomp = Chomp::Keep,
            '-' if chomp == Chomp::Clip => chomp = Chomp::Strip,
            '1'..='9' if indent.is_none() => {
                indent = indicator.to_digit(10).map(|digit| digit as usize)
            }
            _ => break,
        }
        len += 1;
    }
    let after = &rest[len..];
    let trimmed = after.trim_start();
    let comment_at = (after.len() > trimmed.len() && trimmed.starts_with('#'))
        .then(|| len + after.len() - trimmed.len());
    (trimmed.is_empty() || comment_at.is_some()).then_some(BlockHeader {
        literal,
        chomp,
        indent,
        len,
        comment_at,
    })
}

/// The text of a plain scalar written over one or more lines; `null` and `~` stand for no
/// text.
pub(crate) fn decode_plain(written: &str) -> Option<String> {
    let text = fold_flow(written, Quote::Plain)?;
    let is_null = matches!(text.as_str(), "~" | "null" | "Null" | "NULL");
    Some(if is_null { String::new() } else { text })
}

/// The text of a scalar in single quotes, `written` with its quotes.
pub(crate) fn decode_single_quoted(written: &str) -> Option<String> {
    let inner = written.strip_prefix('\'')?.strip_suffix('\'')?;
    fold_flow(inner, Quote::Single)
}

/// The text of a scalar in double quotes, `written` with its quotes.
pub(crate) fn decode_double_quoted(written: &str) -> Option<String> {
    let inner = written.strip_prefix('"')?.strip_suffix('"')?;
    fold_flow(inner, Quote::Double)
}

/// The text of a flow scalar: a line break between two lines of text is a space, one
/// between blank lines is itself, and white space around a break is not text.
fn fold_flow(written: &str, quote: Quote) -> Option<String> {
    let written = written.replace("\r\n", "\n");
    let mut text = String::with_capacity(written.len());
    // What an escape wrote stays, white space at its end included.
    let mut kept = 0;
    let mut chars = written.chars().peekable();
    while let Some(next) = chars.next() {
        match next {
            '\n' => fold_break(&mut text, kept, &mut chars),
            '\\' if quote == Quote::Double => {
                read_escape(&mut chars, &mut text)?;
                kept = text.len();
            }
            '\'' if quote == Quote::Single && chars.peek() == Some(&'\'') => {
                chars.next();
                text.push('\'');
            }
            other => text.push(other),
        }
    }
    Some(text)
}

fn fold_break(text: &mut String, kept: usize, chars: &mut Peekable<Chars>) {
    while text.len() > kept && text.ends_with([' ', '\t']) {
        text.pop();
    }
    let mut blank_lines = 0;
    loop {
        while chars.next_if(|next| matches!(next, ' ' | '\t')).is_some() {}
        match chars.next_if_eq(&'\n') {
            Some(_) => blank_lines += 1,
            None => break,
        }
    }
    match blank_lines {
        0 => text.push(' '),
        count => text.extend(std::iter::repeat_n('\n', count)),
    }
}

/// The characters a backslash and one letter stand for in a double-quoted scalar.
const LETTER_ESCAPES: [(char, char); 18] = [
    ('0', '\0'),
    ('a', '\u{7}'),
    ('b', '\u{8}'),
    ('t', '\t'),
    ('\t', '\t'),
    ('n', '\n'),
    ('v', '\u{b}'),
    ('f', '\u{c}'),
    ('r', '\r'),
    ('e', '\u{1b}'),
    (' ', ' '),
    ('"', '"'),
    ('/', '/'),
    ('\\', '\\'),
    ('N', '\u{85}'),
    ('_', '\u{a0}'),
    ('L', '\u{2028}'),
    ('P', '\u{2029}'),
];

/// One escape of a double-quoted scalar, the backslash read already.
fn read_escape(chars: &mut Peekable<Chars>, text: &mut String) -> Option<()> {
    let marker = chars.next()?;
    let written = match marker {
        'x' => read_code_point(chars, 2)?,
        'u' => read_code_point(chars, 4)?,
        'U' => read_code_point(chars, 8)?,
        '\n' => {
            // An escaped line break joins the lines without a space.
            while chars.next_if(|next| matches!(next, ' ' | '\t')).is_some() {}
            return Some(());
        }
        letter => find_letter_escape(letter)?,
    };
    text.push(written);
    Some(())
}

fn find_letter_escape(letter: char) -> Option<char> {
    LETTER_ESCAPES
        .iter()
        .find(|(marker, _)| *marker == letter)
        .map(|(_, written)| *written)
}

fn read_code_point(chars: &mut Peekable<Chars>, digits: usize) -> Option<char> {
    let mut value = 0u32;
    for _ in 0..digits {
        value = value.checked_mul(16)? + chars.next()?.to_digit(16)?;
    }
    char::from_u32(value)
}

/// The text of a block scalar: `written` runs from its header to its last line of text,
/// and `blank_lines` are the empty lines that follow, which `+` keeps.
pub(crate) fn decode_block(
    written: &str,
    key_indent: usize,
    blank_lines: usize,
) -> Option<String> {
    let written = written.replace("\r\n", "\n");
    let mut lines = written.split('\n');
    let header = read_block_header(lines.next()?)?;
    let content: Vec<&str> = lines.collect();
    let Some(indent) = find_block_indent(&header, &content, key_indent) else {
        return Some(finish_block(None, &header, blank_lines));
    };
    let lines: Vec<&str> = content
        .iter()
        .map(|line| strip_block_indent(line, indent))
        .collect();
    let body = match header.literal {
        true => lines.join("\n"),
        false => fold_block(&lines),
    };
    Some(finish_block(Some(body), &header, blank_lines))
}

fn find_block_indent(
    header: &BlockHeader,
    content: &[&str],
    key_indent: usize,
) -> Option<usize> {
    if let Some(shift) = header.indent {
        return Some(key_indent + shift);
    }
    let first = content.iter().find(|line| !line.trim().is_empty())?;
    Some(first.len() - first.trim_start_matches(' ').len())
}

fn strip_block_indent(line: &str, indent: usize) -> &str {
    let spaces = line.len() - line.trim_start_matches(' ').len();
    match spaces >= indent {
        true => &line[indent..],
        false => &line[spaces..],
    }
}

/// The lines of a `>` block: a line break between two lines of text is a space, and one
/// next to an indented line, or between blank lines, stays.
fn fold_block(lines: &[&str]) -> String {
    let mut body = String::new();
    let mut previous_indented: Option<bool> = None;
    let mut blank_lines = 0;
    for line in lines {
        if line.is_empty() {
            blank_lines += 1;
            continue;
        }
        let indented = line.starts_with([' ', '\t']);
        match previous_indented {
            None => body.extend(std::iter::repeat_n('\n', blank_lines)),
            Some(was) if was || indented => {
                body.push('\n');
                body.extend(std::iter::repeat_n('\n', blank_lines));
            }
            Some(_) if blank_lines == 0 => body.push(' '),
            Some(_) => body.extend(std::iter::repeat_n('\n', blank_lines)),
        }
        body.push_str(line);
        previous_indented = Some(indented);
        blank_lines = 0;
    }
    body
}

/// The text of a block, with the line break that ends it kept or not; `None` when the
/// block has no line of text.
fn finish_block(
    body: Option<String>,
    header: &BlockHeader,
    blank_lines: usize,
) -> String {
    let trailing = |count: usize| "\n".repeat(count);
    match (header.chomp, body) {
        (Chomp::Clip, Some(body)) => body + "\n",
        (Chomp::Keep, Some(body)) => body + "\n" + &trailing(blank_lines),
        (Chomp::Keep, None) => trailing(blank_lines),
        (_, body) => body.unwrap_or_default(),
    }
}

/// How a description is written after `description:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DescriptionForm {
    /// On the key's line: bare, or in double quotes when YAML would read it as something
    /// else.
    Line(String),
    /// A `|-` block: its lines of text, not yet indented.
    Block(Vec<String>),
}

/// Whether a text with line breaks may be written as a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockAllowed {
    Yes,
    No,
}

/// The form that reads back as exactly `text`: a block for text with line breaks that a
/// block keeps as they are, else one line in double quotes with its breaks escaped.
pub(crate) fn find_description_form(
    text: &str,
    block: BlockAllowed,
) -> DescriptionForm {
    match block == BlockAllowed::Yes && is_kept_by_a_block(text) {
        true => DescriptionForm::Block(text.split('\n').map(str::to_string).collect()),
        false => DescriptionForm::Line(write_scalar(text)),
    }
}

/// A `|-` block keeps the text of lines that start with a letter, a digit or a symbol and
/// end in one, with blank lines between. White space at the ends of a line, a first line
/// that starts with white space or is empty, a last line break and the characters some
/// readers take for line breaks are left to the quoted form.
fn is_kept_by_a_block(text: &str) -> bool {
    let is_odd = |character: char| {
        let is_break = matches!(character, '\u{2028}' | '\u{2029}' | '\u{feff}');
        is_break || (character.is_control() && !matches!(character, '\n' | '\t'))
    };
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or_default();
    text.contains('\n')
        && !first.is_empty()
        && !first.starts_with([' ', '\t'])
        && !text.ends_with('\n')
        && !text.contains(is_odd)
        && text
            .split('\n')
            .all(|line| !line.ends_with([' ', '\t']) && !line.starts_with('\t'))
}

/// The lines of a block, each at `indent`; an empty line stays empty.
pub(crate) fn indent_lines(lines: &[String], indent: usize) -> String {
    let pad = " ".repeat(indent);
    lines
        .iter()
        .map(|line| match line.is_empty() {
            true => String::new(),
            false => format!("{pad}{line}"),
        })
        .collect::<Vec<String>>()
        .join("\n")
}

/// The line or lines of a `description:` key at `indent`, each ending in a line break.
pub(crate) fn write_description_key(indent: usize, text: &str) -> String {
    let pad = " ".repeat(indent);
    match find_description_form(text, BlockAllowed::Yes) {
        DescriptionForm::Line(line) => format!("{pad}description: {line}\n"),
        DescriptionForm::Block(lines) => {
            format!(
                "{pad}description: |-\n{}\n",
                indent_lines(&lines, indent + 2)
            )
        }
    }
}
