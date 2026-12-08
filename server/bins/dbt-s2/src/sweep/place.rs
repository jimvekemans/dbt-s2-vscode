//! The kind of place a request was asked at, for the report of a panic: a kind, never
//! text of the project.

use super::sample::FileKind;

/// What the text around a position is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Context {
    /// Code: SQL, or YAML outside a comment or a string.
    Plain,
    /// A SQL, YAML or Jinja comment.
    Comment,
    String,
    /// Inside `{{ }}` or `{% %}`.
    JinjaTag,
}

impl Context {
    pub fn name(self) -> &'static str {
        match self {
            Context::Plain => "plain",
            Context::Comment => "comment",
            Context::String => "string",
            Context::JinjaTag => "Jinja tag",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// A request about a whole file.
    File(FileKind),
    At {
        file: FileKind,
        context: Context,
        /// Whether the line of the position has a character outside ASCII.
        non_ascii_line: bool,
    },
}

impl Place {
    pub fn describe(self) -> String {
        match self {
            Place::File(file) => format!("{}, whole file", file.name()),
            Place::At {
                file,
                context,
                non_ascii_line,
            } => format!(
                "{}, {}, {}",
                file.name(),
                context.name(),
                match non_ascii_line {
                    true => "non-ASCII line",
                    false => "ASCII line",
                }
            ),
        }
    }
}

/// Where in `text` a position is: a line and a character in UTF-16 units, both from 0.
/// A position past the end of its line or of the text is at the end.
pub fn find_place(text: &str, line: u32, character: u32, file: FileKind) -> Place {
    let line_text = text.split('\n').nth(line as usize);
    let offset = find_offset(text, line, character);
    Place::At {
        file,
        context: find_context(&text[..offset], file),
        non_ascii_line: line_text.is_some_and(|found| !found.is_ascii()),
    }
}

fn find_offset(text: &str, line: u32, character: u32) -> usize {
    let mut start = 0;
    for _ in 0..line {
        match text[start..].find('\n') {
            Some(found) => start += found + 1,
            None => return text.len(),
        }
    }
    let end = text[start..]
        .find('\n')
        .map_or(text.len(), |found| start + found);
    let mut units = 0;
    for (at, found) in text[start..end].char_indices() {
        if units >= character as usize {
            return start + at;
        }
        units += found.len_utf16();
    }
    end
}

enum State {
    Plain,
    LineComment,
    BlockComment,
    Quote(u8),
    /// Inside a Jinja tag, until its closing delimiter.
    Tag {
        closing: &'static [u8],
        comment: bool,
    },
}

/// A scan of the text before a position. Jinja comes first: dbt renders it before
/// anything else reads the text, in comments and strings too.
fn find_context(before: &str, file: FileKind) -> Context {
    let yaml = file == FileKind::Yaml;
    let bytes = before.as_bytes();
    let mut state = State::Plain;
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if let State::Tag { closing, .. } = state {
            match rest.starts_with(closing) {
                true => {
                    state = State::Plain;
                    at += closing.len();
                }
                false => at += 1,
            }
            continue;
        }
        let opened = [
            (&b"{{"[..], &b"}}"[..], false),
            (&b"{%"[..], &b"%}"[..], false),
            (&b"{#"[..], &b"#}"[..], true),
        ]
        .into_iter()
        .find(|(opening, _, _)| rest.starts_with(opening));
        if let Some((opening, closing, comment)) = opened {
            state = State::Tag { closing, comment };
            at += opening.len();
            continue;
        }
        let byte = bytes[at];
        let after_space = at == 0 || b" \t\r\n[{,:-".contains(&bytes[at - 1]);
        let after_blank = at == 0 || b" \t\r\n".contains(&bytes[at - 1]);
        match state {
            State::Plain => match byte {
                b'#' if yaml && after_blank => state = State::LineComment,
                b'-' if !yaml && rest.starts_with(b"--") => {
                    state = State::LineComment;
                    at += 1;
                }
                b'/' if !yaml && rest.starts_with(b"/*") => {
                    state = State::BlockComment;
                    at += 1;
                }
                b'\'' | b'"' if !yaml || after_space => state = State::Quote(byte),
                b'`' if !yaml => state = State::Quote(byte),
                _ => {}
            },
            State::LineComment => {
                if byte == b'\n' {
                    state = State::Plain;
                }
            }
            State::BlockComment => {
                if rest.starts_with(b"*/") {
                    state = State::Plain;
                    at += 1;
                }
            }
            State::Quote(_) if yaml && byte == b'\n' => state = State::Plain,
            State::Quote(_) if byte == b'\\' => at += 1,
            State::Quote(quote) if byte == quote => match rest.get(1) {
                Some(&next) if next == quote => at += 1,
                _ => state = State::Plain,
            },
            State::Quote(_) | State::Tag { .. } => {}
        }
        at += 1;
    }
    match state {
        State::Plain => Context::Plain,
        State::LineComment | State::BlockComment => Context::Comment,
        State::Quote(_) => Context::String,
        State::Tag { comment: true, .. } => Context::Comment,
        State::Tag { comment: false, .. } => Context::JinjaTag,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The place of `▮` in `text`, as the editor counts the position.
    fn place_of(marked: &str, file: FileKind) -> Place {
        let offset = marked.find('▮').unwrap();
        let text = marked.replacen('▮', "", 1);
        let before = &text[..offset];
        let line = before.matches('\n').count() as u32;
        let from = before.rfind('\n').map_or(0, |found| found + 1);
        let character = before[from..].encode_utf16().count() as u32;
        find_place(&text, line, character, file)
    }

    fn context_of(marked: &str, file: FileKind) -> Context {
        match place_of(marked, file) {
            Place::At { context, .. } => context,
            Place::File(_) => unreachable!(),
        }
    }

    #[test]
    fn sql_is_plain_in_a_comment_in_a_string_or_in_a_tag() {
        let sql = |marked: &str| context_of(marked, FileKind::Model);
        assert_eq!(sql("select ▮a from t"), Context::Plain);
        assert_eq!(sql("select 1 -- a ▮ b"), Context::Comment);
        assert_eq!(sql("select 1 -- a\nfrom ▮t"), Context::Plain);
        assert_eq!(sql("select /* a\nb ▮ */ 1"), Context::Comment);
        assert_eq!(sql("select /* a */ ▮1"), Context::Plain);
        assert_eq!(sql("select 'a ▮ b'"), Context::String);
        assert_eq!(sql("select 'it''s ▮'"), Context::String);
        assert_eq!(sql("select 'a' ▮ 1"), Context::Plain);
        assert_eq!(sql("select \"a ▮\""), Context::String);
        assert_eq!(sql("select `a ▮`"), Context::String);
        assert_eq!(sql("select {{ ref('a') ▮ }}"), Context::JinjaTag);
        assert_eq!(sql("select {{ ref('a') }} ▮"), Context::Plain);
        assert_eq!(sql("{% if x ▮ %}"), Context::JinjaTag);
        assert_eq!(sql("{%- set a = '}}' ▮ -%}"), Context::JinjaTag);
        assert_eq!(sql("{%- set a = '}}' -%} ▮"), Context::Plain);
        assert_eq!(sql("{# a ▮ #}"), Context::Comment);
        assert_eq!(sql("{# a #} ▮"), Context::Plain);
        assert_eq!(sql("-- {{ a ▮ }}"), Context::JinjaTag);
        assert_eq!(sql("select '{{ a ▮ }}'"), Context::JinjaTag);
        assert_eq!(sql("select {{ a ▮"), Context::JinjaTag);
    }

    #[test]
    fn a_comment_starts_by_the_kind_of_file() {
        assert_eq!(find_context("a # b ", FileKind::Yaml), Context::Comment);
        assert_eq!(find_context("a # b ", FileKind::Macro), Context::Plain);
        assert_eq!(find_context("a -- b ", FileKind::Macro), Context::Comment);
        assert_eq!(find_context("a -- b ", FileKind::Yaml), Context::Plain);
    }

    #[test]
    fn yaml_has_hash_comments_and_quotes_that_end_with_their_line() {
        let yaml = |marked: &str| context_of(marked, FileKind::Yaml);
        assert_eq!(yaml("name: ▮a"), Context::Plain);
        assert_eq!(yaml("name: a # b ▮"), Context::Comment);
        assert_eq!(yaml("# b ▮"), Context::Comment);
        assert_eq!(yaml("name: a#b▮"), Context::Plain);
        assert_eq!(yaml("name: 'a ▮'"), Context::String);
        assert_eq!(yaml("name: \"a ▮\""), Context::String);
        assert_eq!(yaml("name: it's\nother: ▮a"), Context::Plain);
        assert_eq!(yaml("name: 'a\nother: ▮a"), Context::Plain);
        assert_eq!(yaml("description: '{{ doc('a') ▮ }}'"), Context::JinjaTag);
        assert_eq!(yaml("select --a ▮"), Context::Plain);
    }

    #[test]
    fn the_line_of_a_place_says_whether_it_holds_non_ascii_text() {
        let non_ascii = |marked: &str| match place_of(marked, FileKind::Model) {
            Place::At { non_ascii_line, .. } => non_ascii_line,
            Place::File(_) => unreachable!(),
        };
        assert!(!non_ascii("select a▮\nfrom é"));
        assert!(non_ascii("select a\nfrom ▮é"));
        assert!(non_ascii("select '€' ▮"));
        assert!(non_ascii("select '😀'▮\r\nfrom t"));
        assert!(!non_ascii("select 1\r\nfrom ▮t"));
    }

    #[test]
    fn a_position_is_found_by_utf16_units_and_clamped_at_the_end() {
        // The two units of the emoji: inside it counts as before it.
        let text = "-- 😀 a\nselect 1";
        for (line, character, expected) in [
            (0, 3, Context::Comment),
            (0, 4, Context::Comment),
            (0, 5, Context::Comment),
            (0, 200, Context::Comment),
            (1, 0, Context::Plain),
            (1, 200, Context::Plain),
            (9, 0, Context::Plain),
        ] {
            let place = find_place(text, line, character, FileKind::Model);
            let Place::At { context, .. } = place else {
                unreachable!()
            };
            assert_eq!(context, expected, "{line}:{character}");
        }
        let past = find_place(text, 9, 0, FileKind::Model);
        assert!(matches!(
            past,
            Place::At {
                non_ascii_line: false,
                ..
            }
        ));
        assert!(matches!(
            find_place("", 0, 0, FileKind::Model),
            Place::At {
                context: Context::Plain,
                non_ascii_line: false,
                ..
            }
        ));
    }

    #[test]
    fn a_place_is_described_by_kinds_only() {
        let place = Place::At {
            file: FileKind::Macro,
            context: Context::JinjaTag,
            non_ascii_line: true,
        };
        assert_eq!(place.describe(), "macro, Jinja tag, non-ASCII line");
        assert_eq!(Place::File(FileKind::Yaml).describe(), "yaml, whole file");
    }
}
