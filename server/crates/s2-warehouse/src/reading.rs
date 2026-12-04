//! Strings, quoted names and comments as SingleStore finds them. The guard trusts the
//! parser only where both find the same ones: anywhere else the engine could run
//! text that the parser took for a string or a comment.
//!
//! Every rule here was measured on SingleStore 10.10; the statements and their
//! answers are in `fixtures/live/guard/engine_reading.json`.

use s2_sql::sqlparser::tokenizer::{Token, Whitespace};
use s2_sql::{LocatedToken, locate_tokens};

/// A stretch of text that is not code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stretch {
    kind: StretchKind,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StretchKind {
    Text,
    QuotedName,
    LineComment,
    BlockComment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backslash {
    Escapes,
    IsPlainText,
}

const PUNCTUATION: &str = "!$%&()*+,-./:;<=>?@[]^{|}~";

/// Byte offset of the first place SingleStore and the parser would read differently.
/// `None` when they agree, and when the parser cannot split the text into tokens.
pub(crate) fn find_reading_difference(sql: &str) -> Option<usize> {
    let tokens = locate_tokens(sql)?;
    let engine = match stretches_singlestore_sees(sql) {
        Ok(stretches) => stretches,
        Err(offset) => return Some(offset),
    };
    let parser = match stretches_the_parser_sees(sql, &tokens) {
        Ok(stretches) => stretches,
        Err(offset) => return Some(offset),
    };
    find_first_difference(&engine, &parser).or_else(|| find_fragile_text(sql, &engine))
}

/// Tab and the two line-end characters are the only ones both sides treat alike.
pub(crate) fn find_control_character(sql: &str) -> Option<usize> {
    sql.char_indices()
        .find(|(_, character)| {
            character.is_control() && !matches!(character, '\t' | '\n' | '\r')
        })
        .map(|(offset, _)| offset)
}

/// `Err` holds the start of a string or comment that never ends.
fn stretches_singlestore_sees(sql: &str) -> Result<Vec<Stretch>, usize> {
    let bytes = sql.as_bytes();
    let mut stretches = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let opened = match bytes[at] {
            b'\'' | b'"' => Some((
                StretchKind::Text,
                find_closing_quote(bytes, at, Backslash::Escapes),
            )),
            b'`' => Some((
                StretchKind::QuotedName,
                find_closing_quote(bytes, at, Backslash::IsPlainText),
            )),
            b'#' => Some((StretchKind::LineComment, Some(find_line_end(bytes, at)))),
            b'-' if starts_dash_comment(bytes, at) => {
                Some((StretchKind::LineComment, Some(find_line_end(bytes, at))))
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                Some((StretchKind::BlockComment, find_block_comment_end(bytes, at)))
            }
            _ => None,
        };
        match opened {
            None => at += 1,
            Some((_, None)) => return Err(at),
            Some((kind, Some(end))) => {
                stretches.push(Stretch {
                    kind,
                    start: at,
                    end,
                });
                at = end;
            }
        }
    }
    Ok(stretches)
}

/// A doubled quote stays inside; so does any character after a backslash where
/// backslash escapes.
fn find_closing_quote(
    bytes: &[u8],
    start: usize,
    backslash: Backslash,
) -> Option<usize> {
    let quote = bytes[start];
    let mut at = start + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if backslash == Backslash::Escapes => at += 2,
            byte if byte == quote && bytes.get(at + 1) == Some(&quote) => at += 2,
            byte if byte == quote => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

/// Two dashes start a comment only before a space, a tab, a line end or the end.
fn starts_dash_comment(bytes: &[u8], at: usize) -> bool {
    bytes.get(at + 1) == Some(&b'-')
        && matches!(bytes.get(at + 2), None | Some(b' ' | b'\t' | b'\n' | b'\r'))
}

/// A carriage return ends a line comment just as a line feed does.
fn find_line_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|byte| matches!(byte, b'\n' | b'\r'))
        .map_or(bytes.len(), |length| start + length)
}

/// Block comments do not nest, and `/*/` is not a whole one.
fn find_block_comment_end(bytes: &[u8], start: usize) -> Option<usize> {
    let body = start + 2;
    bytes
        .get(body..)?
        .windows(2)
        .position(|pair| pair == b"*/")
        .map(|length| body + length + 2)
}

/// `Err` holds the start of a token of a kind this reader does not know.
fn stretches_the_parser_sees(
    sql: &str,
    tokens: &[LocatedToken],
) -> Result<Vec<Stretch>, usize> {
    let mut stretches = Vec::new();
    for located in tokens {
        let start = located.span.start;
        let text = &sql[start..located.span.end];
        let stretch = match &located.token {
            Token::Whitespace(Whitespace::SingleLineComment { .. }) => Some((
                StretchKind::LineComment,
                0,
                text.trim_end_matches(['\r', '\n']).len(),
            )),
            Token::Whitespace(Whitespace::MultiLineComment(_)) => {
                Some((StretchKind::BlockComment, 0, text.len()))
            }
            Token::Whitespace(_) if is_plain_space(text) => None,
            Token::Word(word) if word.quote_style.is_some() => {
                Some((StretchKind::QuotedName, 0, text.len()))
            }
            Token::SingleQuotedString(_) | Token::DoubleQuotedString(_) => {
                Some((StretchKind::Text, 0, text.len()))
            }
            // One letter, then the quoted part: x'41', n'a', b'01'.
            Token::HexStringLiteral(_)
            | Token::NationalStringLiteral(_)
            | Token::SingleQuotedByteStringLiteral(_)
            | Token::DoubleQuotedByteStringLiteral(_) => {
                Some((StretchKind::Text, 1, text.len()))
            }
            Token::Word(_) | Token::Number(_, _) | Token::EOF => None,
            _ if is_plain_punctuation(text) => None,
            _ => return Err(start),
        };
        if let Some((kind, from, to)) = stretch {
            stretches.push(Stretch {
                kind,
                start: start + from,
                end: start + to,
            });
        }
    }
    Ok(stretches)
}

fn is_plain_space(text: &str) -> bool {
    text.chars()
        .all(|character| matches!(character, ' ' | '\t' | '\n' | '\r'))
}

fn is_plain_punctuation(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|character| PUNCTUATION.contains(character))
}

fn find_first_difference(engine: &[Stretch], parser: &[Stretch]) -> Option<usize> {
    let differing = engine
        .iter()
        .zip(parser)
        .find(|(seen, parsed)| seen != parsed)
        .map(|(seen, parsed)| match seen.start == parsed.start {
            true => seen.end.min(parsed.end),
            false => seen.start.min(parsed.start),
        });
    let shared = engine.len().min(parser.len());
    let unmatched = engine
        .get(shared)
        .or(parser.get(shared))
        .map(|stretch| stretch.start);
    differing.or(unmatched)
}

/// A string glued to a name (`b'…'`, `x'…'`, `as'…'`) must hold no backslash and no
/// quote: SingleStore ends some of these at the first quote and others not.
fn find_fragile_text(sql: &str, engine: &[Stretch]) -> Option<usize> {
    engine
        .iter()
        .filter(|stretch| stretch.kind == StretchKind::Text)
        .filter(|stretch| follows_a_name(sql, stretch.start))
        .find(|stretch| !is_plain_text(&sql[stretch.start..stretch.end]))
        .map(|stretch| stretch.start)
}

fn follows_a_name(sql: &str, start: usize) -> bool {
    sql[..start].chars().next_back().is_some_and(|character| {
        character.is_ascii_alphanumeric()
            || matches!(character, '_' | '$' | '@')
            || !character.is_ascii()
    })
}

fn is_plain_text(quoted: &str) -> bool {
    let quote = &quoted[..1];
    let inside = &quoted[1..quoted.len() - 1];
    !inside.contains('\\') && !inside.contains(quote)
}
