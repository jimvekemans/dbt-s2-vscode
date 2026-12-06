//! The tokens of a dbt template: SQL tokens, comments and Jinja tags, in order (lifted
//! from `spikes/typing-spike`, tags found by `s2_draft::scan_jinja`).

use s2_draft::{Closing, JinjaTag, scan_jinja};
use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::{Token, Whitespace};
use s2_sql::{TextSpan, locate_tokens};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TokenKind {
    Keyword,
    Name,
    QuotedName,
    Literal,
    Symbol,
    Comment,
    Jinja,
    /// SQL text and Jinja tags with no space between, e.g. `stg_{{ var('x') }}`.
    Glued,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TemplateToken {
    pub(crate) kind: TokenKind,
    /// As written in the template.
    pub(crate) text: String,
    pub(crate) span: TextSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RefusalReason {
    UnclosedJinjaTag,
    UnclosedRawBlock,
    SqlTokenizerRefused,
    /// A SQL token boundary fell inside a Jinja tag.
    TagSplitBySql,
}

const PLACEHOLDER_PREFIX: &str = "s2jinja";

/// SQL is tokenised with each tag replaced by a placeholder name, so that a tag inside
/// a string, quoted name or comment stays inside it. A space stands beside a tag where
/// its `-` strips the white space on that side, so that white space there never counts.
pub(crate) fn split_template_tokens(
    text: &str,
) -> Result<Vec<TemplateToken>, RefusalReason> {
    let pieces = split_jinja_pieces(text)?;
    let mut sql = String::with_capacity(text.len());
    let mut segments = Vec::with_capacity(pieces.len());
    let mut add = |sql: &mut String, added: &str, maps_to: MapsTo| {
        let start = sql.len();
        sql.push_str(added);
        segments.push(Segment {
            in_sql: TextSpan::new(start, sql.len()),
            maps_to,
        });
    };
    for (index, piece) in pieces.iter().enumerate() {
        match *piece {
            Piece::Sql(range) => {
                // The tokenizer reads the inside of `/*! … */` as SQL; as one comment
                // it is compared in place, word by word. Same length, same offsets.
                let masked = text[range.start..range.end].replace("/*!", "/*~");
                add(&mut sql, &masked, MapsTo::Text(range))
            }
            Piece::Jinja(range) => {
                let tag = &text[range.start..range.end];
                if tag.get(2..3) == Some("-") {
                    add(&mut sql, " ", MapsTo::Point(range.start));
                }
                let placeholder = format!("__{PLACEHOLDER_PREFIX}{index}__");
                add(&mut sql, &placeholder, MapsTo::Tag(range));
                if tag.len() >= 5 && tag.get(tag.len() - 3..tag.len() - 2) == Some("-")
                {
                    add(&mut sql, " ", MapsTo::Point(range.end));
                }
            }
        }
    }
    let located = locate_tokens(&sql).ok_or(RefusalReason::SqlTokenizerRefused)?;

    let mut tokens = Vec::new();
    for token in located {
        let kind = match &token.token {
            Token::Whitespace(Whitespace::SingleLineComment { .. })
            | Token::Whitespace(Whitespace::MultiLineComment(_)) => TokenKind::Comment,
            Token::Whitespace(_) | Token::EOF => continue,
            Token::Word(word) => {
                classify_word(word, &sql[token.span.start..token.span.end])
            }
            Token::Number(..)
            | Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
            | Token::NationalStringLiteral(_)
            | Token::HexStringLiteral(_) => TokenKind::Literal,
            _ => TokenKind::Symbol,
        };
        let start = map_offset(&segments, token.span.start)?;
        let end = map_offset(&segments, token.span.end)?;
        let kind = match (
            kind,
            sql[token.span.start..token.span.end].contains(PLACEHOLDER_PREFIX),
        ) {
            (TokenKind::Keyword | TokenKind::Name | TokenKind::Symbol, true) => {
                TokenKind::Glued
            }
            (kind, _) => kind,
        };
        let text = match kind {
            // The tokenizer counts the line break after `--` as part of the comment.
            TokenKind::Comment => {
                text[start..end].trim_end_matches(['\n', '\r']).to_string()
            }
            _ => text[start..end].to_string(),
        };
        tokens.push(TemplateToken {
            kind,
            span: TextSpan::new(start, start + text.len()),
            text,
        });
    }
    Ok(tokens)
}

fn classify_word(
    word: &s2_sql::sqlparser::tokenizer::Word,
    written: &str,
) -> TokenKind {
    let is_placeholder = word.quote_style.is_none()
        && written.starts_with(&format!("__{PLACEHOLDER_PREFIX}"))
        && written.ends_with("__")
        && written[2 + PLACEHOLDER_PREFIX.len()..written.len() - 2]
            .chars()
            .all(|character| character.is_ascii_digit());
    match (is_placeholder, word.quote_style, word.keyword) {
        (true, _, _) => TokenKind::Jinja,
        (false, Some(_), _) => TokenKind::QuotedName,
        (false, None, Keyword::NoKeyword) => TokenKind::Name,
        (false, None, _) => TokenKind::Keyword,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Piece {
    Sql(TextSpan),
    Jinja(TextSpan),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MapsTo {
    Text(TextSpan),
    Tag(TextSpan),
    /// An added space: all of it is one point of the text.
    Point(usize),
}

struct Segment {
    in_sql: TextSpan,
    maps_to: MapsTo,
}

/// A placeholder's start and end map to its tag's; a point inside it maps nowhere.
fn map_offset(segments: &[Segment], offset: usize) -> Result<usize, RefusalReason> {
    let found = segments
        .iter()
        .find(|segment| segment.in_sql.start <= offset && offset <= segment.in_sql.end);
    match found.map(|segment| (segment.in_sql, segment.maps_to)) {
        Some((in_sql, MapsTo::Text(range))) => {
            Ok(range.start + (offset - in_sql.start))
        }
        Some((in_sql, MapsTo::Tag(range))) if offset == in_sql.start => Ok(range.start),
        Some((in_sql, MapsTo::Tag(range))) if offset == in_sql.end => Ok(range.end),
        Some((_, MapsTo::Point(at))) => Ok(at),
        Some(_) => Err(RefusalReason::TagSplitBySql),
        None if segments.is_empty() && offset == 0 => Ok(0),
        None => Err(RefusalReason::TagSplitBySql),
    }
}

/// Jinja tags and the SQL text between them; the body of `{% raw %}` is SQL text.
pub(crate) fn split_jinja_pieces(text: &str) -> Result<Vec<Piece>, RefusalReason> {
    let scan = scan_jinja(text);
    if scan.tags.iter().any(|tag| tag.closing == Closing::Unclosed) {
        return Err(RefusalReason::UnclosedJinjaTag);
    }
    let opens_raw = |tag: &JinjaTag| tag.block_word.as_deref() == Some("raw");
    if scan.tags.last().is_some_and(opens_raw) {
        return Err(RefusalReason::UnclosedRawBlock);
    }
    let mut pieces = Vec::with_capacity(scan.tags.len() * 2 + 1);
    let mut sql_start = 0;
    for tag in &scan.tags {
        if sql_start < tag.span.start {
            pieces.push(Piece::Sql(TextSpan::new(sql_start, tag.span.start)));
        }
        pieces.push(Piece::Jinja(tag.span));
        sql_start = tag.span.end;
    }
    if sql_start < text.len() {
        pieces.push(Piece::Sql(TextSpan::new(sql_start, text.len())));
    }
    Ok(pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds_and_texts(text: &str) -> Vec<(TokenKind, String)> {
        split_template_tokens(text)
            .unwrap()
            .into_iter()
            .map(|token| (token.kind, token.text))
            .collect()
    }

    #[test]
    fn tags_comments_and_sql_come_in_order() {
        let tokens = kinds_and_texts(
            "{{ config(materialized='view') }}\n-- note\nselect a from {{ ref('x') }} {# c #}",
        );
        let kinds: Vec<TokenKind> = tokens.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Jinja,
                TokenKind::Comment,
                TokenKind::Keyword,
                TokenKind::Name,
                TokenKind::Keyword,
                TokenKind::Jinja,
                TokenKind::Jinja,
            ]
        );
        assert_eq!(tokens[1].1, "-- note");
        assert_eq!(tokens[5].1, "{{ ref('x') }}");
    }

    #[test]
    fn closers_inside_tag_strings_do_not_end_the_tag() {
        let tokens =
            kinds_and_texts("select {{ \"}}\" ~ '%}' }} , {%- set x = '}}' -%}");
        assert_eq!(
            tokens[1],
            (TokenKind::Jinja, "{{ \"}}\" ~ '%}' }}".to_string())
        );
        assert_eq!(
            tokens[3],
            (TokenKind::Jinja, "{%- set x = '}}' -%}".to_string())
        );
    }

    #[test]
    fn jinja_inside_a_string_or_quoted_name_stays_inside_it() {
        let tokens = kinds_and_texts("select '{{ var(\"d\") }}' as `c_{{ n }}`");
        assert_eq!(
            tokens[1],
            (TokenKind::Literal, "'{{ var(\"d\") }}'".to_string())
        );
        assert_eq!(
            tokens[3],
            (TokenKind::QuotedName, "`c_{{ n }}`".to_string())
        );
    }

    #[test]
    fn raw_blocks_are_sql_text() {
        let tokens = kinds_and_texts("{% raw %} select '{{' {% endraw %}");
        let kinds: Vec<TokenKind> = tokens.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Jinja,
                TokenKind::Keyword,
                TokenKind::Literal,
                TokenKind::Jinja
            ]
        );
    }

    #[test]
    fn a_tag_glued_to_a_name_is_one_token() {
        let tokens = kinds_and_texts("select * from stg_{{ var('s') }}_x");
        assert_eq!(
            tokens[3],
            (TokenKind::Glued, "stg_{{ var('s') }}_x".to_string())
        );
    }

    #[test]
    fn refusals_say_why() {
        assert_eq!(
            split_template_tokens("select {{ a"),
            Err(RefusalReason::UnclosedJinjaTag)
        );
        assert_eq!(
            split_template_tokens("{% raw %} x"),
            Err(RefusalReason::UnclosedRawBlock)
        );
        assert_eq!(
            split_template_tokens("select 'open"),
            Err(RefusalReason::SqlTokenizerRefused)
        );
    }
}
