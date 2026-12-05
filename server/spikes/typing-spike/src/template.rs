//! The tokens of a dbt template: SQL tokens, comments and Jinja tags, in order; and
//! whether two templates have the same tokens up to what a formatter may change.

use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::{Token, Whitespace};
use s2_sql::{TextSpan, locate_tokens};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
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
pub struct TemplateToken {
    pub kind: TokenKind,
    /// As written in the template.
    pub text: String,
    pub span: TextSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefusalReason {
    UnclosedJinjaTag,
    UnclosedRawBlock,
    SqlTokenizerRefused,
    /// A SQL token boundary fell inside a Jinja tag.
    TagSplitBySql,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenComparison {
    Same,
    /// The index of the first token that differs.
    Different {
        at: usize,
    },
}

const PLACEHOLDER_PREFIX: &str = "s2jinja";

/// SQL is tokenised with each tag replaced by a placeholder name, so that a tag inside
/// a string, quoted name or comment stays inside it.
pub fn split_template_tokens(text: &str) -> Result<Vec<TemplateToken>, RefusalReason> {
    let pieces = split_jinja_pieces(text)?;
    let mut sql = String::with_capacity(text.len());
    let mut segments = Vec::with_capacity(pieces.len());
    for (index, piece) in pieces.iter().enumerate() {
        let start = sql.len();
        match piece {
            Piece::Sql(range) => sql.push_str(&text[range.start..range.end]),
            Piece::Jinja(_) => {
                sql.push_str(&format!("__{PLACEHOLDER_PREFIX}{index}__"))
            }
        }
        segments.push(Segment {
            in_sql: TextSpan::new(start, sql.len()),
            piece: *piece,
        });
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

/// Keywords and unquoted names ignore case, whitespace does not count, comments ignore
/// trailing spaces, and Jinja tags ignore how long their whitespace runs are.
pub fn check_same_tokens(
    before: &[TemplateToken],
    after: &[TemplateToken],
) -> TokenComparison {
    let pairs = before.iter().zip(after);
    for (at, (left, right)) in pairs.enumerate() {
        if left.kind != right.kind
            || prepare_compare_key(left) != prepare_compare_key(right)
        {
            return TokenComparison::Different { at };
        }
    }
    match before.len() == after.len() {
        true => TokenComparison::Same,
        false => TokenComparison::Different {
            at: before.len().min(after.len()),
        },
    }
}

fn prepare_compare_key(token: &TemplateToken) -> String {
    match token.kind {
        TokenKind::Keyword | TokenKind::Name => token.text.to_lowercase(),
        TokenKind::QuotedName | TokenKind::Literal | TokenKind::Symbol => {
            token.text.clone()
        }
        TokenKind::Comment => token.text.trim_end().to_string(),
        TokenKind::Jinja => collapse_whitespace(&token.text),
        TokenKind::Glued => match split_jinja_pieces(&token.text) {
            Ok(pieces) => pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Sql(range) => {
                        token.text[range.start..range.end].to_lowercase()
                    }
                    Piece::Jinja(range) => {
                        collapse_whitespace(&token.text[range.start..range.end])
                    }
                })
                .collect(),
            Err(_) => token.text.clone(),
        },
    }
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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
enum Piece {
    Sql(TextSpan),
    Jinja(TextSpan),
}

struct Segment {
    in_sql: TextSpan,
    piece: Piece,
}

/// A placeholder's start and end map to its tag's; a point inside it maps nowhere.
fn map_offset(segments: &[Segment], offset: usize) -> Result<usize, RefusalReason> {
    let found = segments
        .iter()
        .find(|segment| segment.in_sql.start <= offset && offset <= segment.in_sql.end);
    match found.map(|segment| (segment.in_sql, segment.piece)) {
        Some((in_sql, Piece::Sql(range))) => Ok(range.start + (offset - in_sql.start)),
        Some((in_sql, Piece::Jinja(range))) if offset == in_sql.start => {
            Ok(range.start)
        }
        Some((in_sql, Piece::Jinja(range))) if offset == in_sql.end => Ok(range.end),
        Some(_) => Err(RefusalReason::TagSplitBySql),
        None if segments.is_empty() && offset == 0 => Ok(0),
        None => Err(RefusalReason::TagSplitBySql),
    }
}

/// Jinja tags and the SQL text between them; the body of `{% raw %}` is SQL text.
fn split_jinja_pieces(text: &str) -> Result<Vec<Piece>, RefusalReason> {
    let bytes = text.as_bytes();
    let mut pieces = Vec::new();
    let mut sql_start = 0;
    let mut position = 0;
    while position + 1 < bytes.len() {
        let opener = (bytes[position], bytes[position + 1]);
        let closer: &[u8] = match opener {
            (b'{', b'{') => b"}}",
            (b'{', b'%') => b"%}",
            (b'{', b'#') => b"#}",
            _ => {
                position += 1;
                continue;
            }
        };
        let end = find_tag_end(bytes, position + 2, closer, opener.1 != b'#')
            .ok_or(RefusalReason::UnclosedJinjaTag)?;
        if sql_start < position {
            pieces.push(Piece::Sql(TextSpan::new(sql_start, position)));
        }
        pieces.push(Piece::Jinja(TextSpan::new(position, end)));
        let opens_raw = read_block_name(&text[position..end]) == Some("raw");
        position = end;
        sql_start = end;
        if opens_raw {
            let (body_end, tag) =
                find_endraw(text, position).ok_or(RefusalReason::UnclosedRawBlock)?;
            if position < body_end {
                pieces.push(Piece::Sql(TextSpan::new(position, body_end)));
            }
            pieces.push(Piece::Jinja(tag));
            position = tag.end;
            sql_start = tag.end;
        }
    }
    if sql_start < text.len() {
        pieces.push(Piece::Sql(TextSpan::new(sql_start, text.len())));
    }
    Ok(pieces)
}

/// Just past `closer`, skipping quoted strings when `quotes` apply.
fn find_tag_end(
    bytes: &[u8],
    mut position: usize,
    closer: &[u8],
    quotes: bool,
) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while position < bytes.len() {
        let byte = bytes[position];
        match quote {
            Some(_) if byte == b'\\' => position += 1,
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if quotes && (byte == b'\'' || byte == b'"') => quote = Some(byte),
            None if bytes[position..].starts_with(closer) => {
                return Some(position + closer.len());
            }
            None => {}
        }
        position += 1;
    }
    None
}

/// `raw` for `{% raw %}` or `{%- raw -%}`.
fn read_block_name(tag: &str) -> Option<&str> {
    let inner = tag.strip_prefix("{%")?.strip_suffix("%}")?;
    let inner = inner
        .trim_start_matches(['-', '+'])
        .trim_end_matches(['-', '+']);
    inner.split_whitespace().next()
}

/// Where the raw body ends and the `endraw` tag.
fn find_endraw(text: &str, from: usize) -> Option<(usize, TextSpan)> {
    let mut search = from;
    while let Some(offset) = text[search..].find("{%") {
        let start = search + offset;
        let end = start + text[start..].find("%}")? + 2;
        if read_block_name(&text[start..end]) == Some("endraw") {
            return Some((start, TextSpan::new(start, end)));
        }
        search = start + 2;
    }
    None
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

    fn same(before: &str, after: &str) -> bool {
        let before = split_template_tokens(before).unwrap();
        let after = split_template_tokens(after).unwrap();
        check_same_tokens(&before, &after) == TokenComparison::Same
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

    #[test]
    fn formatting_liberties_keep_the_tokens_the_same() {
        assert!(same(
            "select a,b from t -- c  \n{{ ref( 'x' ) }}",
            "SELECT\n    a,\n    b\nFROM T -- c\n{{  ref(  'x'  )  }}"
        ));
    }

    #[test]
    fn real_changes_make_the_tokens_differ() {
        assert!(!same("select a, b from t", "select a b from t"));
        assert!(!same("select 'a'", "select 'A'"));
        assert!(!same("select `A`", "select `a`"));
        assert!(!same("select {{ x }}", "select {{x}}"));
        assert!(!same("select stg_{{ x }}", "select stg_ {{ x }}"));
        assert!(!same("-- a\nselect 1", "select 1"));
    }
}
