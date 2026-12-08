//! Cutting a text into statements the way SingleStore's client does, then parsing each
//! one alone, so a broken statement costs one problem and hides nothing else.

use sqlparser::dialect::SingleStoreDialect;
use sqlparser::parser::{Parser, ParserError};
use sqlparser::tokenizer::{Location, Span, Token, TokenWithSpan, Tokenizer};

use crate::syntax::{SyntaxProblem, SyntaxProblemKind, describe_syntax_problem};
use crate::text::tokenizable;
use crate::{
    RECURSION_LIMIT, SqlText, Statement, TextSpan, describe_parser_error, locate_tokens,
};

/// One statement as written: from its first to its last word, without terminator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementText {
    pub span: TextSpan,
    pub text: String,
}

/// A statement parsed alone.
#[derive(Debug, Clone)]
pub enum StatementOutcome {
    Parsed {
        statement: Box<Statement>,
        span: TextSpan,
    },
    Broken {
        problem: SyntaxProblem,
        span: TextSpan,
    },
}

impl StatementOutcome {
    pub fn span(&self) -> TextSpan {
        match self {
            StatementOutcome::Parsed { span, .. }
            | StatementOutcome::Broken { span, .. } => *span,
        }
    }
}

/// Cut at the terminator outside parentheses, strings, quoted names, comments and the
/// `BEGIN … END` body of a procedure or function. A `DELIMITER x` line changes the
/// terminator; statements holding only comments are left out.
pub fn split_statements(sql: &str) -> Vec<StatementText> {
    let mut cutter = Cutter::new(sql);
    cutter.cut_all();
    cutter
        .found
        .into_iter()
        .map(|span| StatementText {
            span,
            text: sql[span.start..span.end].to_string(),
        })
        .collect()
}

/// What a `DELIMITER` line sets for the text after it, and where its word is written;
/// `None` where `;` ends a statement.
pub(crate) fn find_delimiter_at(
    sql: &str,
    offset: usize,
) -> Option<(String, TextSpan)> {
    let mut cutter = Cutter::new(sql);
    cutter.cut_all();
    let (_, delimiter, at) = cutter
        .changes
        .iter()
        .rev()
        .find(|(from, _, _)| *from <= offset)?;
    (delimiter != ";").then(|| (delimiter.clone(), *at))
}

/// The sentence of a statement that should end at the delimiter and does not.
pub(crate) fn describe_missing_delimiter(
    text: &SqlText,
    delimiter: &str,
    at: TextSpan,
    before: Option<&str>,
) -> (String, (TextSpan, String)) {
    let line = text.line_column(at.start).line;
    let where_it_is = match before {
        Some(word) => format!("before `{word}`"),
        None => "at the end".to_string(),
    };
    (
        format!(
            "Expected `{delimiter}` {where_it_is}: after `DELIMITER {delimiter}` on line \
             {line}, a statement ends at `{delimiter}`."
        ),
        (at, format!("A statement ends at this `{delimiter}`.")),
    )
}

/// The last statement of the text when a `DELIMITER` line makes `//` or the like end
/// a statement and the text ends before that statement reaches it. A statement that
/// does not parse says what is wrong with it instead.
pub fn find_unclosed_delimiter(sql: &str) -> Option<SyntaxProblem> {
    let mut cutter = Cutter::new(sql);
    cutter.cut_all();
    let last = *cutter.found.last()?;
    if !cutter.ended_open || cutter.delimiter == ";" {
        return None;
    }
    let text = SqlText::new(sql);
    parse_statement_at(&text, last).ok()?;
    let (_, delimiter, at) = cutter.changes.last()?.clone();
    let end = locate_tokens(&sql[last.start..last.end])?
        .into_iter()
        .rfind(|located| !matches!(located.token, Token::Whitespace(_) | Token::EOF))
        .map(|located| {
            TextSpan::new(
                last.start + located.span.start,
                last.start + located.span.end,
            )
        })?;
    let (message, related) = describe_missing_delimiter(&text, &delimiter, at, None);
    Some(SyntaxProblem {
        kind: SyntaxProblemKind::DelimiterMissing,
        message,
        at: end,
        related: vec![related],
        fix: None,
    })
}

/// Each statement parsed alone with the SingleStore dialect; a broken one becomes a
/// syntax problem in a person's words.
pub fn parse_statements_tolerantly(sql: &str) -> Vec<StatementOutcome> {
    let text = SqlText::new(sql);
    split_statements(sql)
        .into_iter()
        .map(
            |statement| match parse_statement_at(&text, statement.span) {
                Ok(parsed) => StatementOutcome::Parsed {
                    statement: Box::new(parsed),
                    span: statement.span,
                },
                Err(message) => StatementOutcome::Broken {
                    problem: describe_syntax_problem(&text, statement.span, &message),
                    span: statement.span,
                },
            },
        )
        .collect()
}

/// Parses one statement of `text` with positions in the whole text.
pub(crate) fn parse_statement_at(
    text: &SqlText,
    span: TextSpan,
) -> Result<Statement, String> {
    let start = text.line_column(span.start);
    let shift = |location: Location| match location.line {
        0 => location,
        1 => Location::new(start.line, location.column + start.column - 1),
        line => Location::new(line + start.line - 1, location.column),
    };
    let dialect = SingleStoreDialect {};
    let mut tokens = Vec::new();
    Tokenizer::new(&dialect, &tokenizable(text.slice(span)))
        .tokenize_with_location_into_buf_with_mapper(&mut tokens, |token| {
            TokenWithSpan::new(
                token.token,
                Span::new(shift(token.span.start), shift(token.span.end)),
            )
        })
        .map_err(|error| {
            let at = shift(error.location);
            format!("{}{at}", error.message)
        })?;
    parse_tokens(&dialect, tokens)
}

/// Parses a text of one statement on its own, positions from its start.
pub(crate) fn parse_statement_alone(sql: &str) -> Result<Statement, String> {
    let dialect = SingleStoreDialect {};
    let tokens = Tokenizer::new(&dialect, &tokenizable(sql))
        .tokenize_with_location()
        .map_err(|error| error.to_string())?;
    parse_tokens(&dialect, tokens)
}

/// The parser's recursion limit costs a little more than a level per level of nesting.
const NESTING_CLOSE_TO_THE_LIMIT: usize = RECURSION_LIMIT - 10;

pub(crate) fn parse_tokens(
    dialect: &SingleStoreDialect,
    mut tokens: Vec<TokenWithSpan>,
) -> Result<Statement, String> {
    // An explicit EOF with a location, so "found: EOF" errors say where.
    let end = tokens
        .last()
        .map_or(Span::empty().end, |token| token.span.end);
    tokens.push(TokenWithSpan::new(Token::EOF, Span::new(end, end)));
    crate::chain::refuse_overlong_chain(&tokens)?;
    let nested_to_the_limit =
        crate::chain::measure_nesting(&tokens) >= NESTING_CLOSE_TO_THE_LIMIT;
    match parse_within(dialect, tokens) {
        // The parser drops its recursion error in a few places (a `not` or `case` that
        // is too deep) and fails further on with words about something else.
        Err(_) if nested_to_the_limit => {
            Err(describe_parser_error(ParserError::RecursionLimitExceeded))
        }
        outcome => outcome,
    }
}

fn parse_within(
    dialect: &SingleStoreDialect,
    tokens: Vec<TokenWithSpan>,
) -> Result<Statement, String> {
    let mut parser = Parser::new(dialect)
        .with_recursion_limit(RECURSION_LIMIT)
        .with_tokens_with_locations(tokens);
    let statement = parser.parse_statement().map_err(describe_parser_error)?;
    let next = parser.peek_token();
    if next.token != Token::EOF {
        return Err(format!(
            "Expected: end of statement, found: {}{}",
            next.token, next.span.start
        ));
    }
    Ok(statement)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Begin,
    Case,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Routine {
    Undecided,
    Yes,
    No,
}

/// What the statement being read has opened so far.
#[derive(Debug)]
struct OpenStatement {
    first: Option<usize>,
    last_end: usize,
    depth: usize,
    words: usize,
    first_word_is_create: bool,
    routine: Routine,
    declare_open: bool,
    blocks: Vec<Block>,
}

impl OpenStatement {
    fn new() -> OpenStatement {
        OpenStatement {
            first: None,
            last_end: 0,
            depth: 0,
            words: 0,
            first_word_is_create: false,
            routine: Routine::Undecided,
            declare_open: false,
            blocks: Vec::new(),
        }
    }

    fn is_inside_body(&self) -> bool {
        self.routine == Routine::Yes && (!self.blocks.is_empty() || self.declare_open)
    }
}

struct Cutter<'s> {
    sql: &'s str,
    /// Where the text starts: after a byte order mark.
    start: usize,
    at: usize,
    delimiter: String,
    /// Each `DELIMITER` line: where it ends, what it sets, and where that is written.
    changes: Vec<(usize, String, TextSpan)>,
    /// A statement was still open where the text ended.
    ended_open: bool,
    open: OpenStatement,
    found: Vec<TextSpan>,
}

impl<'s> Cutter<'s> {
    fn new(sql: &'s str) -> Cutter<'s> {
        let start = sql.len() - sql.strip_prefix('\u{feff}').unwrap_or(sql).len();
        Cutter {
            sql,
            start,
            at: start,
            delimiter: ";".to_string(),
            changes: Vec::new(),
            ended_open: false,
            open: OpenStatement::new(),
            found: Vec::new(),
        }
    }

    fn rest(&self) -> &'s str {
        &self.sql[self.at..]
    }

    fn cut_all(&mut self) {
        while self.at < self.sql.len() {
            if self.open.first.is_none() && self.read_delimiter_line() {
                continue;
            }
            if self.rest().starts_with(self.delimiter.as_str()) && self.may_cut() {
                self.at += self.delimiter.len();
                self.close_statement();
                continue;
            }
            self.read_piece();
        }
        self.ended_open = self.open.first.is_some();
        self.close_statement();
    }

    /// A custom terminator cuts wherever it stands; `;` only outside open constructs.
    fn may_cut(&self) -> bool {
        self.delimiter != ";" || (self.open.depth == 0 && !self.open.is_inside_body())
    }

    fn close_statement(&mut self) {
        if let Some(first) = self.open.first {
            self.found.push(TextSpan::new(first, self.open.last_end));
        }
        self.open = OpenStatement::new();
    }

    /// `DELIMITER x` at the start of a line, before any statement text.
    fn read_delimiter_line(&mut self) -> bool {
        let line_start = self.sql[..self.at]
            .rfind('\n')
            .map_or(self.start, |found| found + 1);
        if !self.sql[line_start..self.at].trim().is_empty() {
            return false;
        }
        let rest = self.rest();
        let Some(keyword) = rest.get(..9) else {
            return false;
        };
        if !keyword.eq_ignore_ascii_case("delimiter") {
            return false;
        }
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let line = &rest[9..line_end];
        if !line.starts_with([' ', '\t']) {
            return false;
        }
        let Some(delimiter) = line.split_whitespace().next() else {
            return false;
        };
        let lead = line.len() - line.trim_start().len();
        let word_at = self.at + 9 + lead;
        self.delimiter = delimiter.to_string();
        self.at += line_end;
        self.changes.push((
            self.at,
            self.delimiter.clone(),
            TextSpan::new(word_at, word_at + delimiter.len()),
        ));
        true
    }

    fn read_piece(&mut self) {
        let rest = self.rest();
        let Some(character) = rest.chars().next() else {
            return;
        };
        let start = self.at;
        let length = match character {
            _ if character.is_whitespace() => {
                self.at += character.len_utf8();
                return;
            }
            '#' => measure_line_comment(rest),
            '-' if starts_dash_comment(rest) => measure_line_comment(rest),
            '/' if rest.starts_with("/*") => {
                rest.find("*/").map_or(rest.len(), |found| found + 2)
            }
            '\'' | '"' | '`' => measure_quoted(rest, character),
            _ if is_word_character(character) => {
                let length = rest
                    .find(|next: char| !is_word_character(next))
                    .unwrap_or(rest.len());
                self.read_word(&rest[..length], start + length);
                length
            }
            '(' => {
                self.open.depth += 1;
                1
            }
            ')' => {
                self.open.depth = self.open.depth.saturating_sub(1);
                1
            }
            _ => character.len_utf8(),
        };
        let is_comment = matches!(character, '#')
            || (character == '-' && starts_dash_comment(rest))
            || (character == '/' && rest.starts_with("/*"));
        self.at += length;
        if !is_comment {
            self.open.first.get_or_insert(start);
            self.open.last_end = self.at;
        }
    }

    fn read_word(&mut self, word: &str, end: usize) {
        let open = &mut self.open;
        open.words += 1;
        let upper = word.to_ascii_uppercase();
        if open.words == 1 {
            open.first_word_is_create = upper == "CREATE";
        }
        if open.routine == Routine::Undecided {
            open.routine = match (upper.as_str(), open.first_word_is_create, open.words)
            {
                ("PROCEDURE" | "FUNCTION", true, _) => Routine::Yes,
                (_, false, _) | (_, _, 7..) => Routine::No,
                _ => Routine::Undecided,
            };
            return;
        }
        if open.routine != Routine::Yes {
            return;
        }
        match upper.as_str() {
            "DECLARE" if open.blocks.is_empty() => open.declare_open = true,
            "BEGIN" => {
                open.declare_open = false;
                open.blocks.push(Block::Begin);
            }
            "CASE" => open.blocks.push(Block::Case),
            "END" => {
                let next = peek_word(&self.sql[end..]).to_ascii_uppercase();
                if !matches!(next.as_str(), "IF" | "LOOP" | "WHILE" | "REPEAT" | "FOR")
                {
                    open.blocks.pop();
                }
            }
            _ => {}
        }
    }
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// SingleStore reads `--` as a comment only before a space, a control character or the
/// end; a wide or non-breaking space is no space to it.
pub fn starts_dash_comment(rest: &str) -> bool {
    rest.strip_prefix("--").is_some_and(|after| {
        after
            .chars()
            .next()
            .is_none_or(|next| next == ' ' || next.is_ascii_control())
    })
}

fn measure_line_comment(rest: &str) -> usize {
    rest.find('\n').unwrap_or(rest.len())
}

/// Up to and with the closing quote; doubled quotes and backslashes escape.
fn measure_quoted(rest: &str, quote: char) -> usize {
    let mut characters = rest.char_indices().skip(1).peekable();
    while let Some((offset, character)) = characters.next() {
        match character {
            '\\' if quote != '`' => {
                characters.next();
            }
            _ if character == quote => match characters.peek() {
                Some((_, next)) if *next == quote => {
                    characters.next();
                }
                _ => return offset + character.len_utf8(),
            },
            _ => {}
        }
    }
    rest.len()
}

/// The next word after whitespace and comments.
fn peek_word(rest: &str) -> &str {
    let mut rest = rest;
    loop {
        let trimmed = rest.trim_start();
        if trimmed.starts_with('#') || starts_dash_comment(trimmed) {
            rest = &trimmed[measure_line_comment(trimmed)..];
        } else if trimmed.starts_with("/*") {
            rest = trimmed.find("*/").map_or("", |found| &trimmed[found + 2..]);
        } else {
            let length = trimmed
                .find(|next: char| !is_word_character(next))
                .unwrap_or(trimmed.len());
            return &trimmed[..length];
        }
    }
}
