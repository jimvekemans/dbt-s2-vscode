//! Which keywords the parser accepts at the end of a prefix. Each word is tried twice
//! after the skeleton of the prefix: as a keyword, then as a quoted name; it is
//! accepted when the first gets past the word and the two outcomes differ.

use sqlparser::dialect::SingleStoreDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Location, Span, Token, TokenWithSpan, Tokenizer};

use crate::cursor::{CURSOR_MARKER, CursorPlace, OpenConstructs};
use crate::skeleton::prepare_skeleton;
use crate::text::tokenizable;
use crate::{RECURSION_LIMIT, extract_error_location};

/// The words asked about: those completion offers, alone or as the first word of a
/// longer form (`group` for `group by`).
pub const FOLLOWING_KEYWORDS: &[&str] = &[
    "from",
    "on",
    "using",
    "asc",
    "desc",
    "where",
    "group",
    "order",
    "limit",
    "join",
    "left",
    "inner",
    "cross",
    "right",
    "full",
    "having",
    "union",
    "when",
    "then",
    "else",
    "end",
    "and",
    "or",
    "is",
    "in",
    "between",
    "like",
    "over",
    "partition",
    "rows",
    "range",
    "select",
    "all",
    "case",
    "cast",
    "distinct",
    "exists",
    "interval",
    "not",
    "null",
];

/// The words of [`FOLLOWING_KEYWORDS`] the statement can continue with after
/// `text_before_cursor`, asked on its skeleton; none when it does not tokenize.
pub fn gather_following_keywords(text_before_cursor: &str) -> Vec<&'static str> {
    let Some(tokens) = tokenize_statement_prefix(text_before_cursor) else {
        return Vec::new();
    };
    gather_accepted_after(&prepare_skeleton(&tokens), FOLLOWING_KEYWORDS)
}

/// As [`gather_following_keywords`], on the tokens the marker parse already read.
pub fn gather_following_keywords_at(place: &CursorPlace) -> Vec<&'static str> {
    let tokens: Vec<TokenWithSpan> = place
        .tokens
        .iter()
        .map(|token| TokenWithSpan::new(token.clone(), Span::empty()))
        .collect();
    gather_accepted_after(&prepare_skeleton(&tokens), FOLLOWING_KEYWORDS)
}

/// As [`gather_following_keywords`], on the whole prefix: slow on a long statement. What
/// the skeleton is measured against.
pub fn gather_following_keywords_unreduced(
    text_before_cursor: &str,
) -> Vec<&'static str> {
    let Some(tokens) = tokenize_statement_prefix(text_before_cursor) else {
        return Vec::new();
    };
    gather_accepted_after(&tokens, FOLLOWING_KEYWORDS)
}

/// Significant tokens of the statement the prefix ends in.
fn tokenize_statement_prefix(prefix: &str) -> Option<Vec<TokenWithSpan>> {
    let dialect = SingleStoreDialect {};
    let tokens = Tokenizer::new(&dialect, &tokenizable(prefix))
        .tokenize_with_location()
        .ok()?;
    let statement_start = tokens
        .iter()
        .rposition(|token| token.token == Token::SemiColon)
        .map_or(0, |position| position + 1);
    let tokens = tokens
        .into_iter()
        .skip(statement_start)
        .filter(|token| !matches!(token.token, Token::Whitespace(_) | Token::EOF))
        .collect();
    Some(tokens)
}

fn gather_accepted_after(
    tokens: &[TokenWithSpan],
    candidates: &[&'static str],
) -> Vec<&'static str> {
    let mut open = OpenConstructs::default();
    for token in tokens {
        open.update(&token.token);
    }
    let end = tokens
        .last()
        .map_or(Location::new(1, 1), |token| token.span.end);
    candidates
        .iter()
        .copied()
        .filter(|keyword| accepts_keyword(tokens, &open, end, keyword))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The statement as SQL without backticks.
    Parsed(String),
    /// The message without its location or backticks.
    Failed { past_keyword: bool, message: String },
}

/// What follows the keyword in a probe; `@` is the cursor marker.
fn prepare_continuation(keyword: &str) -> &'static str {
    match keyword {
        "group" | "order" | "partition" => " by @",
        "is" => " null",
        "in" => " (@)",
        "between" => " @ and @",
        "exists" => " (select 1)",
        "cast" => " (@ as char)",
        // `group by all`, `select all`, `union all`: nothing needs to follow.
        "all" => "",
        _ => " @",
    }
}

fn accepts_keyword(
    tokens: &[TokenWithSpan],
    open: &OpenConstructs,
    end: Location,
    keyword: &str,
) -> bool {
    let continuation = prepare_continuation(keyword).replace('@', CURSOR_MARKER);
    let dialect = SingleStoreDialect {};
    let continuation_tokens = Tokenizer::new(&dialect, &continuation)
        .tokenize()
        .unwrap_or_default();
    let word = Token::make_word(keyword, None);
    let mut open = open.clone();
    open.update(&word);
    for token in &continuation_tokens {
        open.update(token);
    }
    let tail = format!("{continuation}{}", open.describe_closing());
    let as_keyword = parse_probe(tokens, end, word, &tail);
    let gets_past = match &as_keyword {
        Outcome::Parsed(_) => true,
        Outcome::Failed { past_keyword, .. } => *past_keyword,
    };
    gets_past
        && as_keyword
            != parse_probe(tokens, end, Token::make_word(keyword, Some('`')), &tail)
}

/// `tokens`, then `word` and `tail`, all on the last line.
fn parse_probe(
    tokens: &[TokenWithSpan],
    end: Location,
    word: Token,
    tail: &str,
) -> Outcome {
    let line = end.line;
    let word_start = end.column + 1;
    let word_text = word.to_string();
    let mut column = word_start + word_text.chars().count() as u64;
    let mut probe = Vec::with_capacity(tokens.len() + 16);
    probe.extend_from_slice(tokens);
    let at = |from: u64, to: u64| {
        Span::new(Location::new(line, from), Location::new(line, to))
    };
    probe.push(TokenWithSpan::new(word, at(word_start, column)));
    let dialect = SingleStoreDialect {};
    for token in Tokenizer::new(&dialect, tail)
        .tokenize()
        .unwrap_or_default()
    {
        let width = token.to_string().chars().count() as u64;
        if !matches!(token, Token::Whitespace(_)) {
            probe.push(TokenWithSpan::new(token, at(column, column + width)));
        }
        column += width;
    }
    probe.push(TokenWithSpan::new(Token::EOF, at(column, column)));

    let failed = |message: String| {
        let past_keyword = match extract_error_location(&message) {
            Some(at) => at.line > line || (at.line == line && at.column > word_start),
            None => !message.contains(&format!("found: {word_text}")),
        };
        let message = match message.rsplit_once(" at Line: ") {
            Some((text, _)) => text.to_string(),
            None => message,
        };
        Outcome::Failed {
            past_keyword,
            message: message.replace('`', ""),
        }
    };
    if let Err(message) = crate::chain::refuse_overlong_chain(&probe) {
        return failed(message);
    }
    let mut parser = Parser::new(&dialect)
        .with_recursion_limit(RECURSION_LIMIT)
        .with_tokens_with_locations(probe);
    match parser.parse_statement() {
        Ok(statement) => match &parser.peek_token().token {
            Token::EOF => Outcome::Parsed(statement.to_string().replace('`', "")),
            next => {
                let next_at = parser.peek_token().span.start;
                failed(format!(
                    "Expected: end of statement, found: {next} at Line: {}, Column: {}",
                    next_at.line, next_at.column
                ))
            }
        },
        Err(error) => failed(error.to_string()),
    }
}
