//! Words, brackets, strings and comments of SQL, with Jinja tags as single pieces.
//! Not sqlparser's tokenizer: that refuses a text with an unterminated string or
//! comment, and these answers must not wait for the text to be finished.

use s2_draft::{JinjaTag, TagKind, scan_jinja};
use s2_sql::TextSpan;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bracket {
    Round,
    Square,
    Curly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LexemeKind {
    Word,
    QuotedName,
    Text,
    Number,
    LineComment,
    BlockComment,
    Open(Bracket),
    Close(Bracket),
    Semicolon,
    Dot,
    Comma,
    /// `:>` or `!:>`
    CastOperator,
    Operator,
    Jinja(TagKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lexeme {
    pub kind: LexemeKind,
    pub at: TextSpan,
}

impl Lexeme {
    pub fn is_comment(&self) -> bool {
        matches!(
            self.kind,
            LexemeKind::LineComment
                | LexemeKind::BlockComment
                | LexemeKind::Jinja(TagKind::Comment)
        )
    }

    pub fn is_word(&self, text: &str, word: &str) -> bool {
        self.kind == LexemeKind::Word
            && text[self.at.start..self.at.end].eq_ignore_ascii_case(word)
    }
}

/// SQL without Jinja: compiled SQL.
pub(crate) fn lex_sql(sql: &str) -> Vec<Lexeme> {
    Lexer::new(sql, &[]).lex_all()
}

/// A template: each Jinja tag is one lexeme, and a tag inside a string or comment stays
/// part of it.
pub(crate) fn lex_template(template: &str) -> (Vec<Lexeme>, Vec<JinjaTag>) {
    let tags = scan_jinja(template).tags;
    let lexemes = Lexer::new(template, &tags).lex_all();
    (lexemes, tags)
}

/// The template with every Jinja tag replaced by spaces, byte for byte, line breaks
/// kept: SQL positions stay template positions.
pub fn blank_jinja(template: &str) -> String {
    let mut blanked = String::with_capacity(template.len());
    let mut at = 0;
    for tag in scan_jinja(template).tags {
        blanked.push_str(&template[at..tag.span.start]);
        for character in template[tag.span.start..tag.span.end].chars() {
            match character {
                '\n' | '\r' => blanked.push(character),
                _ => blanked.extend(std::iter::repeat_n(' ', character.len_utf8())),
            }
        }
        at = tag.span.end;
    }
    blanked.push_str(&template[at..]);
    blanked
}

struct Lexer<'t> {
    text: &'t str,
    tags: &'t [JinjaTag],
    next_tag: usize,
    at: usize,
}

impl<'t> Lexer<'t> {
    fn new(text: &'t str, tags: &'t [JinjaTag]) -> Lexer<'t> {
        Lexer {
            text,
            tags,
            next_tag: 0,
            at: 0,
        }
    }

    fn lex_all(mut self) -> Vec<Lexeme> {
        let mut lexemes = Vec::new();
        while let Some(character) = self.text[self.at..].chars().next() {
            let start = self.at;
            if let Some(tag) = self.find_tag_at(start) {
                self.at = tag.span.end.max(start + 1);
                lexemes.push(Lexeme {
                    kind: LexemeKind::Jinja(tag.kind),
                    at: TextSpan::new(start, self.at),
                });
                continue;
            }
            let rest = &self.text[start..];
            let kind = match character {
                _ if character.is_whitespace() => {
                    self.at += character.len_utf8();
                    continue;
                }
                '-' if s2_sql::starts_dash_comment(rest) => self.read_line_comment(),
                '#' => self.read_line_comment(),
                '/' if rest.starts_with("/*") => self.read_block_comment(),
                '\'' | '"' => self.read_quoted(character, LexemeKind::Text),
                '`' => self.read_quoted(character, LexemeKind::QuotedName),
                '!' if rest.starts_with("!:>") => {
                    self.read_fixed(3, LexemeKind::CastOperator)
                }
                ':' if rest.starts_with(":>") => {
                    self.read_fixed(2, LexemeKind::CastOperator)
                }
                '(' => self.read_fixed(1, LexemeKind::Open(Bracket::Round)),
                '[' => self.read_fixed(1, LexemeKind::Open(Bracket::Square)),
                '{' => self.read_fixed(1, LexemeKind::Open(Bracket::Curly)),
                ')' => self.read_fixed(1, LexemeKind::Close(Bracket::Round)),
                ']' => self.read_fixed(1, LexemeKind::Close(Bracket::Square)),
                '}' => self.read_fixed(1, LexemeKind::Close(Bracket::Curly)),
                ';' => self.read_fixed(1, LexemeKind::Semicolon),
                '.' => self.read_fixed(1, LexemeKind::Dot),
                ',' => self.read_fixed(1, LexemeKind::Comma),
                _ if character.is_ascii_digit() => self.read_while(
                    |c| c.is_alphanumeric() || c == '.',
                    LexemeKind::Number,
                ),
                _ if is_word_character(character) => {
                    self.read_while(is_word_character, LexemeKind::Word)
                }
                _ => self.read_fixed(character.len_utf8(), LexemeKind::Operator),
            };
            lexemes.push(Lexeme {
                kind,
                at: TextSpan::new(start, self.at),
            });
        }
        lexemes
    }

    /// The tag that starts exactly here; tags are visited in text order.
    fn find_tag_at(&mut self, offset: usize) -> Option<&'t JinjaTag> {
        while self
            .tags
            .get(self.next_tag)
            .is_some_and(|tag| tag.span.start < offset)
        {
            self.next_tag += 1;
        }
        let tag = self.tags.get(self.next_tag)?;
        (tag.span.start == offset).then_some(tag)
    }

    fn read_fixed(&mut self, length: usize, kind: LexemeKind) -> LexemeKind {
        self.at += length;
        kind
    }

    fn read_while(
        &mut self,
        accepts: impl Fn(char) -> bool,
        kind: LexemeKind,
    ) -> LexemeKind {
        let rest = &self.text[self.at..];
        let length = rest
            .char_indices()
            .find(|(_, character)| !accepts(*character))
            .map_or(rest.len(), |(offset, _)| offset);
        self.at += length;
        kind
    }

    /// Up to the next line break, a tag inside included.
    fn read_line_comment(&mut self) -> LexemeKind {
        while let Some(character) = self.text[self.at..].chars().next() {
            if let Some(tag) = self.find_tag_at(self.at) {
                self.at = tag.span.end.max(self.at + 1);
                continue;
            }
            if character == '\n' {
                break;
            }
            self.at += character.len_utf8();
        }
        LexemeKind::LineComment
    }

    /// Up to `*/`, or the end of the text.
    fn read_block_comment(&mut self) -> LexemeKind {
        self.at += 2;
        while let Some(character) = self.text[self.at..].chars().next() {
            if let Some(tag) = self.find_tag_at(self.at) {
                self.at = tag.span.end.max(self.at + 1);
                continue;
            }
            if self.text[self.at..].starts_with("*/") {
                self.at += 2;
                break;
            }
            self.at += character.len_utf8();
        }
        LexemeKind::BlockComment
    }

    /// Up to the closing quote; without one before the end of the text, up to the end
    /// of the first line (the string is still being typed).
    fn read_quoted(&mut self, quote: char, kind: LexemeKind) -> LexemeKind {
        let start = self.at;
        self.at += 1;
        let mut first_line_end = None;
        while let Some(character) = self.text[self.at..].chars().next() {
            if let Some(tag) = self.find_tag_at(self.at) {
                self.at = tag.span.end.max(self.at + 1);
                continue;
            }
            let rest = &self.text[self.at..];
            match character {
                '\\' if quote != '`' => {
                    self.at += 1;
                    if let Some(escaped) = self.text[self.at..].chars().next() {
                        self.at += escaped.len_utf8();
                    }
                }
                _ if character == quote && rest[1..].starts_with(quote) => self.at += 2,
                _ if character == quote => {
                    self.at += 1;
                    return kind;
                }
                '\n' => {
                    first_line_end.get_or_insert(self.at);
                    self.at += 1;
                }
                _ => self.at += character.len_utf8(),
            }
        }
        if let Some(end) = first_line_end {
            self.at = end.max(start + 1);
            let at = self.at;
            self.next_tag = self.tags.partition_point(|tag| tag.span.start < at);
        }
        kind
    }
}

/// For each lexeme, the index of the bracket it closes or opens. A closer of another
/// kind than the innermost opener closes the nearest opener of its kind, leaving the
/// ones between unclosed; a closer without opener pairs with nothing.
pub(crate) fn pair_brackets(lexemes: &[Lexeme]) -> Vec<Option<usize>> {
    let mut partners = vec![None; lexemes.len()];
    let mut open: Vec<(usize, Bracket)> = Vec::new();
    for (index, lexeme) in lexemes.iter().enumerate() {
        match lexeme.kind {
            LexemeKind::Open(bracket) => open.push((index, bracket)),
            LexemeKind::Close(bracket) => {
                let Some(found) =
                    open.iter().rposition(|(_, opened)| *opened == bracket)
                else {
                    continue;
                };
                let (opener, _) = open[found];
                open.truncate(found);
                partners[opener] = Some(index);
                partners[index] = Some(opener);
            }
            _ => {}
        }
    }
    partners
}

pub(crate) fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}
