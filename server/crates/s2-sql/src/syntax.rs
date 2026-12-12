//! A statement the parser refuses, told in a person's words. A repair is only named
//! when the parser confirms it: the statement with the repair parses, or fails
//! strictly later.

use sqlparser::keywords::Keyword;
use sqlparser::tokenizer::Token;

use crate::chain::is_overlong_chain_message;
use crate::names::edit_distance;
use crate::statements::{
    describe_missing_delimiter, find_delimiter_at, parse_statement_alone,
};
use crate::{LocatedToken, SqlText, TextSpan, extract_error_location, locate_tokens};

/// One span of the text replaced by a new text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFix {
    pub title: String,
    pub replace: TextSpan,
    pub with: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxProblemKind {
    MissingComma,
    CommaTooMany,
    SomethingMissing,
    UnclosedParenthesis,
    ParenthesisTooMany,
    MisspeltKeyword,
    /// A statement of a body that no `;` ends.
    MissingSemicolon,
    /// The text of a procedure, function or pipeline ends inside a body.
    BlockNotClosed,
    /// A text or a quoted name that never ends.
    TextNotClosed,
    /// A statement that should end at the delimiter and does not.
    DelimiterMissing,
    /// The parser's own words.
    Other,
}

/// Positions are in the text that was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxProblem {
    pub kind: SyntaxProblemKind,
    pub message: String,
    pub at: TextSpan,
    pub related: Vec<(TextSpan, String)>,
    pub fix: Option<TextFix>,
}

/// At most this many repairs are parsed for one broken statement.
pub const MAX_REPAIR_PARSES: usize = 12;

/// Stands in for a missing value; no keyword, so it reads as a name anywhere.
const PLACEHOLDER: &str = "s2_missing_value";

const UNCLOSED_PARENTHESIS_RELATED: &str = "This `(` is not closed.";

/// Words a misspelling is compared with.
const COMMON_KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "GROUP",
    "ORDER",
    "BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "OUTER",
    "FULL",
    "CROSS",
    "NATURAL",
    "ON",
    "USING",
    "AS",
    "AND",
    "OR",
    "NOT",
    "IN",
    "IS",
    "NULL",
    "LIKE",
    "BETWEEN",
    "EXISTS",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "DISTINCT",
    "UNION",
    "ALL",
    "EXCEPT",
    "INTERSECT",
    "MINUS",
    "WITH",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "REPLACE",
    "CREATE",
    "TABLE",
    "VIEW",
    "DROP",
    "ALTER",
    "TRUNCATE",
    "OVER",
    "PARTITION",
    "ROWS",
    "RANGE",
    "ASC",
    "DESC",
    "INTERVAL",
    "CAST",
    "PROCEDURE",
    "FUNCTION",
    "BEGIN",
    "RETURN",
    "RETURNS",
    "DECLARE",
    "CALL",
    "ECHO",
    "PRIMARY",
    "KEY",
    "SHARD",
    "SORT",
    "INDEX",
    "UNIQUE",
    "DEFAULT",
    "TEMPORARY",
    "REFERENCE",
    "ROLLUP",
    "WINDOW",
    "DUPLICATE",
];

/// Keywords that end a value rather than start one.
const CLAUSE_KEYWORDS: &[Keyword] = &[
    Keyword::SELECT,
    Keyword::FROM,
    Keyword::WHERE,
    Keyword::GROUP,
    Keyword::ORDER,
    Keyword::BY,
    Keyword::HAVING,
    Keyword::LIMIT,
    Keyword::OFFSET,
    Keyword::JOIN,
    Keyword::INNER,
    Keyword::LEFT,
    Keyword::RIGHT,
    Keyword::OUTER,
    Keyword::FULL,
    Keyword::CROSS,
    Keyword::NATURAL,
    Keyword::STRAIGHT_JOIN,
    Keyword::ON,
    Keyword::USING,
    Keyword::AS,
    Keyword::AND,
    Keyword::OR,
    Keyword::XOR,
    Keyword::NOT,
    Keyword::IN,
    Keyword::IS,
    Keyword::LIKE,
    Keyword::BETWEEN,
    Keyword::WHEN,
    Keyword::THEN,
    Keyword::ELSE,
    Keyword::END,
    Keyword::UNION,
    Keyword::EXCEPT,
    Keyword::INTERSECT,
    Keyword::MINUS,
    Keyword::WITH,
    Keyword::INTO,
    Keyword::VALUES,
    Keyword::SET,
    Keyword::OVER,
    Keyword::PARTITION,
    Keyword::ASC,
    Keyword::DESC,
    Keyword::DISTINCT,
    Keyword::ALL,
    Keyword::WINDOW,
    Keyword::OPTION,
];

/// The parser's message in today's form: no position, `found` in backticks.
pub fn standardize_syntax_message(message: &str) -> String {
    let text = match message.find(" at Line: ") {
        Some(position) => &message[..position],
        None => message,
    };
    let text = text
        .trim_start_matches("sql parser error: ")
        .replace("Expected: ", "expected ");
    let text = match text.rsplit_once(", found: ") {
        Some((expected, found)) => format!("{expected}, found `{found}`"),
        None => text,
    };
    // Words a message never uses.
    let text = text
        .replace("token", "symbol")
        .replace(" scope modifier", " modifier");
    format!("SQL syntax error: {text}")
}

/// The message for a `(` that is not closed before `stop`, or at the end; `line` is
/// the line of the `(`, as the reader counts.
pub fn describe_unclosed_parenthesis(stop: Option<&str>, line: u64) -> String {
    match stop {
        Some(word) => {
            format!(
                "Expected `)` before `{word}`: the `(` on line {line} is not closed."
            )
        }
        None => {
            format!("Expected `)` at the end: the `(` on line {line} is not closed.")
        }
    }
}

/// A repair to try, and what it means when the parser confirms it.
struct Candidate {
    replace: TextSpan,
    with: String,
    problem: SyntaxProblem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Parses,
    FailsLater,
    Refused,
}

/// `statement` is the span of the broken statement in `text`; `message` the parser's.
pub(crate) fn describe_syntax_problem(
    text: &SqlText,
    statement: TextSpan,
    message: &str,
) -> SyntaxProblem {
    let source = text.slice(statement);
    let stop_offset = extract_error_location(message)
        .and_then(|location| text.byte_offset(location))
        .filter(|offset| statement.start <= *offset && *offset <= statement.end)
        .map(|offset| offset - statement.start);
    let tokens: Vec<LocatedToken> = locate_tokens(source)
        .unwrap_or_default()
        .into_iter()
        .filter(|located| !matches!(located.token, Token::Whitespace(_) | Token::EOF))
        .collect();
    let routine = creates_routine(source);
    if routine
        && let Some(problem) =
            describe_routine_break(text, statement, &tokens, message, stop_offset)
    {
        return problem;
    }
    let fallback = || {
        let at = match stop_offset.and_then(|offset| find_token_at(&tokens, offset)) {
            Some(index) => tokens[index].span,
            // The text does not tokenize: the place is where the reader stopped.
            None if tokens.is_empty() => {
                stop_offset.map_or(TextSpan::new(0, source.len()), |offset| {
                    let width =
                        source[offset..].chars().next().map_or(0, char::len_utf8);
                    TextSpan::new(offset, offset + width)
                })
            }
            None => tokens
                .last()
                .filter(|_| message.contains("found: EOF"))
                .or(tokens.first())
                .map_or(TextSpan::new(0, source.len()), |located| located.span),
        };
        SyntaxProblem {
            kind: SyntaxProblemKind::Other,
            message: standardize_syntax_message(message),
            at: shift_span(at, statement.start),
            related: Vec::new(),
            fix: None,
        }
    };
    let Some(stop_offset) = stop_offset.filter(|_| !is_overlong_chain_message(message))
    else {
        return fallback();
    };
    let stop = match message.contains("found: EOF") {
        true => tokens.len(),
        false => match find_token_at(&tokens, stop_offset) {
            Some(index) => align_with_found(source, &tokens, index, message),
            None => return fallback(),
        },
    };
    let reader = StatementReader {
        text,
        statement_start: statement.start,
        source,
        tokens: &tokens,
        stop,
        wants_semicolon: routine && message.contains("Expected: ;,"),
    };
    let candidates = reader.prepare_candidates();
    let original_stop = match stop {
        index if index == tokens.len() => source.len(),
        index => tokens[index].span.start,
    };
    let mut first_later: Option<SyntaxProblem> = None;
    for candidate in candidates.into_iter().take(MAX_REPAIR_PARSES) {
        match judge_candidate(source, &candidate, original_stop) {
            Verdict::Parses => {
                return shift_problem(candidate.problem, statement.start);
            }
            Verdict::FailsLater if first_later.is_none() => {
                first_later = Some(candidate.problem)
            }
            _ => {}
        }
    }
    match first_later {
        Some(problem) => shift_problem(problem, statement.start),
        None => fallback(),
    }
}

/// The significant token that starts at `offset`, else the first after it.
fn find_token_at(tokens: &[LocatedToken], offset: usize) -> Option<usize> {
    tokens.iter().position(|located| located.span.end > offset)
}

/// Some messages place the error after the token they name: the named one is the stop.
fn align_with_found(
    source: &str,
    tokens: &[LocatedToken],
    index: usize,
    message: &str,
) -> usize {
    let Some((_, found)) = message.rsplit_once("found: ") else {
        return index;
    };
    let found = found.split(" at Line: ").next().unwrap_or(found);
    let written = |at: usize| &source[tokens[at].span.start..tokens[at].span.end];
    match index.checked_sub(1) {
        Some(previous)
            if !written(index).eq_ignore_ascii_case(found)
                && written(previous).eq_ignore_ascii_case(found) =>
        {
            previous
        }
        _ => index,
    }
}

fn shift_span(span: TextSpan, by: usize) -> TextSpan {
    TextSpan::new(span.start + by, span.end + by)
}

fn shift_problem(mut problem: SyntaxProblem, by: usize) -> SyntaxProblem {
    problem.at = shift_span(problem.at, by);
    for (span, _) in &mut problem.related {
        *span = shift_span(*span, by);
    }
    if let Some(fix) = &mut problem.fix {
        fix.replace = shift_span(fix.replace, by);
    }
    problem
}

/// Parses the statement with the repair; later means past where the original stopped.
fn judge_candidate(
    source: &str,
    candidate: &Candidate,
    original_stop: usize,
) -> Verdict {
    let repaired = format!(
        "{}{}{}",
        &source[..candidate.replace.start],
        candidate.with,
        &source[candidate.replace.end..]
    );
    let message = match parse_statement_alone(&repaired) {
        Ok(_) => return Verdict::Parses,
        Err(message) => message,
    };
    let repaired_text = SqlText::new(&repaired);
    let Some(stop) = extract_error_location(&message)
        .and_then(|location| repaired_text.byte_offset(location))
    else {
        return Verdict::Refused;
    };
    let grown = candidate.with.len() as isize - candidate.replace.len() as isize;
    let moved_stop = match original_stop >= candidate.replace.end {
        true => original_stop.saturating_add_signed(grown),
        false => original_stop.min(candidate.replace.start + candidate.with.len()),
    };
    let ended_at_the_end = original_stop == source.len()
        && stop == repaired.len()
        && message.contains("found: EOF");
    match stop > moved_stop || ended_at_the_end {
        true => Verdict::FailsLater,
        false => Verdict::Refused,
    }
}

struct StatementReader<'r> {
    text: &'r SqlText,
    statement_start: usize,
    source: &'r str,
    /// Significant tokens only, spans in `source`.
    tokens: &'r [LocatedToken],
    /// Where the parser stopped; `tokens.len()` at the end.
    stop: usize,
    /// The parser wanted a `;` of a body.
    wants_semicolon: bool,
}

impl StatementReader<'_> {
    fn slice(&self, span: TextSpan) -> &str {
        &self.source[span.start..span.end]
    }

    fn written(&self, index: usize) -> &str {
        self.slice(self.tokens[index].span)
    }

    fn is_at_end(&self) -> bool {
        self.stop == self.tokens.len()
    }

    fn previous(&self) -> Option<usize> {
        self.stop.checked_sub(1)
    }

    fn prepare_candidates(&self) -> Vec<Candidate> {
        let mut candidates = Vec::new();
        candidates.extend(self.propose_semicolons());
        candidates.extend(self.propose_dropped_parenthesis());
        candidates.extend(self.propose_keywords());
        candidates.extend(self.propose_dropped_comma());
        candidates.extend(self.propose_commas());
        candidates.extend(self.propose_closing_parenthesis());
        candidates.extend(self.propose_placeholder());
        candidates
    }

    /// A `;` after the word before the stop, where the parser wanted one; before the
    /// word that starts a statement when that is the word before the stop, which the
    /// parser took for the end of the statement before it.
    fn propose_semicolons(&self) -> Vec<Candidate> {
        let Some(previous) = self.previous().filter(|_| self.wants_semicolon) else {
            return Vec::new();
        };
        let starts_statement = matches!(
            &self.tokens[previous].token,
            Token::Word(word) if word.quote_style.is_none()
                && BODY_STATEMENT_STARTS.contains(&word.value.to_ascii_uppercase().as_str())
        );
        let mut places = vec![previous];
        if starts_statement && previous > 0 {
            places.insert(0, previous - 1);
        }
        places
            .into_iter()
            .map(|index| {
                let after = self.tokens[index].span;
                Candidate {
                    replace: TextSpan::new(after.end, after.end),
                    with: ";".to_string(),
                    problem: SyntaxProblem {
                        kind: SyntaxProblemKind::MissingSemicolon,
                        message: format!(
                            "A `;` is missing after `{}`.",
                            self.written(index)
                        ),
                        at: after,
                        related: Vec::new(),
                        fix: None,
                    },
                }
            })
            .collect()
    }

    /// The first `)` a bracket count shows as extra, up to the stop.
    fn propose_dropped_parenthesis(&self) -> Option<Candidate> {
        let mut depth = 0usize;
        let end = (self.stop + 1).min(self.tokens.len());
        for located in &self.tokens[..end] {
            match located.token {
                Token::LParen => depth += 1,
                Token::RParen if depth == 0 => {
                    return Some(Candidate {
                        replace: located.span,
                        with: String::new(),
                        problem: SyntaxProblem {
                            kind: SyntaxProblemKind::ParenthesisTooMany,
                            message: "This `)` closes nothing.".to_string(),
                            at: located.span,
                            related: Vec::new(),
                            fix: None,
                        },
                    });
                }
                Token::RParen => depth -= 1,
                _ => {}
            }
        }
        None
    }

    /// The word the parser stopped on, or the one before it, read as a misspelt
    /// keyword.
    fn propose_keywords(&self) -> Vec<Candidate> {
        let mut candidates = Vec::new();
        let indexes = [Some(self.stop), self.previous()];
        for index in indexes.into_iter().flatten() {
            let Some(located) = self.tokens.get(index) else {
                continue;
            };
            let Token::Word(word) = &located.token else {
                continue;
            };
            if word.keyword != Keyword::NoKeyword || word.quote_style.is_some() {
                continue;
            }
            for keyword in find_near_keywords(&word.value) {
                let keyword = match_case(keyword, &word.value);
                let written = self.written(index).to_string();
                candidates.push(Candidate {
                    replace: located.span,
                    with: keyword.clone(),
                    problem: SyntaxProblem {
                        kind: SyntaxProblemKind::MisspeltKeyword,
                        message: format!(
                            "`{written}` is not SQL here. Did you mean `{keyword}`?"
                        ),
                        at: located.span,
                        related: Vec::new(),
                        fix: Some(TextFix {
                            title: format!("Change to `{keyword}`"),
                            replace: located.span,
                            with: keyword,
                        }),
                    },
                });
            }
        }
        candidates
    }

    /// A comma just before the word the parser stopped on.
    fn propose_dropped_comma(&self) -> Option<Candidate> {
        let previous = self.previous()?;
        if self.is_at_end() || self.tokens[previous].token != Token::Comma {
            return None;
        }
        let comma = self.tokens[previous].span;
        let next = self.written(self.stop);
        Some(Candidate {
            replace: comma,
            with: String::new(),
            problem: SyntaxProblem {
                kind: SyntaxProblemKind::CommaTooMany,
                message: format!(
                    "Remove the comma before `{next}`, or add a column after it."
                ),
                at: comma,
                related: Vec::new(),
                fix: None,
            },
        })
    }

    /// A comma between two values that stand side by side, nearest the stop first.
    fn propose_commas(&self) -> Vec<Candidate> {
        let mut candidates = Vec::new();
        for right in [Some(self.stop), self.previous()].into_iter().flatten() {
            let Some(left) = right.checked_sub(1) else {
                continue;
            };
            let Some(right_token) = self.tokens.get(right) else {
                continue;
            };
            let left_token = &self.tokens[left];
            if !ends_value(&left_token.token) || !starts_value(&right_token.token) {
                continue;
            }
            let value = self.find_value_start(left);
            let written = self.slice(TextSpan::new(value, left_token.span.end));
            let written = written.split_whitespace().collect::<Vec<_>>().join(" ");
            candidates.push(Candidate {
                replace: TextSpan::new(left_token.span.end, left_token.span.end),
                with: ",".to_string(),
                problem: SyntaxProblem {
                    kind: SyntaxProblemKind::MissingComma,
                    message: format!("A comma is missing after `{written}`."),
                    at: left_token.span,
                    related: Vec::new(),
                    fix: None,
                },
            });
        }
        candidates
    }

    /// Where the value that ends with token `last` starts: a dotted name, or a call.
    fn find_value_start(&self, last: usize) -> usize {
        let mut index = last;
        if self.tokens[index].token == Token::RParen {
            let mut depth = 0usize;
            while index > 0 {
                match self.tokens[index].token {
                    Token::RParen => depth += 1,
                    Token::LParen => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                index -= 1;
            }
            if index > 0 && matches!(self.tokens[index - 1].token, Token::Word(_)) {
                index -= 1;
            }
        }
        while index >= 2
            && self.tokens[index - 1].token == Token::Period
            && matches!(self.tokens[index - 2].token, Token::Word(_))
        {
            index -= 2;
        }
        self.tokens[index].span.start
    }

    /// The innermost `(` still open where the parser stopped.
    fn find_unclosed_parenthesis(&self) -> Option<TextSpan> {
        let mut open: Vec<TextSpan> = Vec::new();
        for located in &self.tokens[..self.stop] {
            match located.token {
                Token::LParen => open.push(located.span),
                Token::RParen => {
                    open.pop();
                }
                _ => {}
            }
        }
        open.pop()
    }

    fn propose_closing_parenthesis(&self) -> Option<Candidate> {
        let opening = self.find_unclosed_parenthesis()?;
        let line = self.text_line(opening.start);
        let (insert_at, at, stop_word) = match self.tokens.get(self.stop) {
            Some(located) => (
                located.span.start,
                located.span,
                Some(self.written(self.stop)),
            ),
            None => {
                let last = self.tokens.last()?.span;
                (last.end, last, None)
            }
        };
        Some(Candidate {
            replace: TextSpan::new(insert_at, insert_at),
            with: ")".to_string(),
            problem: SyntaxProblem {
                kind: SyntaxProblemKind::UnclosedParenthesis,
                message: describe_unclosed_parenthesis(stop_word, line),
                at,
                related: vec![(opening, UNCLOSED_PARENTHESIS_RELATED.to_string())],
                fix: None,
            },
        })
    }

    /// The line of a statement offset, counted in the whole text.
    fn text_line(&self, offset: usize) -> u64 {
        self.text.line_column(self.statement_start + offset).line
    }

    /// A value right after the word before the stop.
    fn propose_placeholder(&self) -> Option<Candidate> {
        let previous = self.previous()?;
        let after = self.tokens[previous].span;
        let written = self.written(previous);
        Some(Candidate {
            replace: TextSpan::new(after.end, after.end),
            with: format!(" {PLACEHOLDER}"),
            problem: SyntaxProblem {
                kind: SyntaxProblemKind::SomethingMissing,
                message: format!("Something is missing after `{written}`."),
                at: after,
                related: Vec::new(),
                fix: None,
            },
        })
    }
}

/// Whether the statement creates a procedure, a function or a pipeline, or alters a
/// pipeline: read from its first words, since a statement that does not tokenize has
/// no tokens.
fn creates_routine(source: &str) -> bool {
    let mut words = source
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_uppercase);
    match words.next().as_deref() {
        Some("CREATE") => words
            .find(|word| {
                !matches!(
                    word.as_str(),
                    "OR" | "REPLACE" | "TEMPORARY" | "EXTERNAL" | "AGGREGATOR"
                )
            })
            .is_some_and(|word| {
                matches!(word.as_str(), "PROCEDURE" | "FUNCTION" | "PIPELINE")
            }),
        Some("ALTER") => words.next().as_deref() == Some("PIPELINE"),
        _ => false,
    }
}

/// Words that start a statement.
const STATEMENT_STARTS: [&str; 12] = [
    "CREATE",
    "DROP",
    "ALTER",
    "DELIMITER",
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "CALL",
    "SET",
    "USE",
    "GRANT",
];

/// Words that start a statement of a body.
const BODY_STATEMENT_STARTS: [&str; 17] = [
    "ECHO", "CALL", "INSERT", "UPDATE", "DELETE", "SELECT", "SET", "RETURN", "IF",
    "FOR", "WHILE", "LOOP", "CASE", "RAISE", "LEAVE", "EXIT", "CONTINUE",
];

/// A break of a procedure, function or pipeline that has a sentence of its own.
fn describe_routine_break(
    text: &SqlText,
    statement: TextSpan,
    tokens: &[LocatedToken],
    message: &str,
    stop_offset: Option<usize>,
) -> Option<SyntaxProblem> {
    let source = text.slice(statement);
    if message.contains("Unterminated string literal") {
        let offset = stop_offset?;
        let quote = source[offset..].chars().next()?;
        let message = match quote {
            '\'' | '"' => format!(
                "This `{quote}` starts a text that never ends. Write a closing `{quote}` \
                 where it ends."
            ),
            '`' => {
                "This backtick starts a name that never ends. Write a closing backtick \
                    where it ends."
                    .to_string()
            }
            _ => return None,
        };
        return Some(SyntaxProblem {
            kind: SyntaxProblemKind::TextNotClosed,
            message,
            at: shift_span(
                TextSpan::new(offset, offset + quote.len_utf8()),
                statement.start,
            ),
            related: Vec::new(),
            fix: None,
        });
    }
    if message.contains("found: EOF") {
        return describe_open_block(text, statement, tokens);
    }
    describe_missing_end_delimiter(text, statement, tokens, stop_offset)
}

/// Whether the word at `at` stands where a statement can start: after a `;`, a `:` (a
/// label), or the word that opens a body (`BEGIN`, `THEN`, `ELSE`, `LOOP`, `DO`). An `IF`
/// anywhere else is the function `IF(a, b, c)`, or the `IF` of `END IF`.
fn starts_a_statement(tokens: &[LocatedToken], at: usize) -> bool {
    let Some(before) = at.checked_sub(1).and_then(|previous| tokens.get(previous))
    else {
        return true;
    };
    match &before.token {
        Token::SemiColon | Token::Colon => true,
        Token::Word(word) if word.quote_style.is_none() => {
            ["BEGIN", "THEN", "ELSE", "LOOP", "DO"]
                .iter()
                .any(|opener| word.value.eq_ignore_ascii_case(opener))
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Begin,
    If,
    Loop,
    Case,
}

/// The nearest block that the tokens open and do not close.
fn find_open_block(tokens: &[LocatedToken]) -> Option<(Block, TextSpan)> {
    let word_at = |at: usize| match tokens.get(at).map(|located| &located.token) {
        Some(Token::Word(word)) if word.quote_style.is_none() => {
            Some(word.value.to_ascii_uppercase())
        }
        _ => None,
    };
    let mut open: Vec<(Block, TextSpan)> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let span = tokens[at].span;
        match word_at(at).as_deref() {
            Some("BEGIN") => open.push((Block::Begin, span)),
            Some("CASE") => open.push((Block::Case, span)),
            Some("LOOP") if at == 0 || word_at(at - 1).as_deref() != Some("END") => {
                open.push((Block::Loop, span));
            }
            Some("IF") if starts_a_statement(tokens, at) => {
                let negated =
                    matches!(word_at(at + 1).as_deref(), Some("EXISTS" | "NOT"));
                let has_then = tokens[at + 1..]
                    .iter()
                    .take_while(|located| located.token != Token::SemiColon)
                    .any(|located| {
                        matches!(&located.token, Token::Word(word)
                            if word.value.eq_ignore_ascii_case("THEN"))
                    });
                if has_then && !negated {
                    open.push((Block::If, span));
                }
            }
            Some("END") => {
                let closes = match word_at(at + 1).as_deref() {
                    Some("IF") => Some(Block::If),
                    Some("LOOP") => Some(Block::Loop),
                    _ => None,
                };
                match closes {
                    Some(block) => {
                        if open.last().is_some_and(|(top, _)| *top == block) {
                            open.pop();
                        }
                        at += 1;
                    }
                    None => {
                        if open.last().is_some_and(|(top, _)| {
                            matches!(top, Block::Begin | Block::Case)
                        }) {
                            open.pop();
                        }
                        if word_at(at + 1).as_deref() == Some("CASE") {
                            at += 1;
                        }
                    }
                }
            }
            _ => {}
        }
        at += 1;
    }
    open.pop()
}

/// The text ends inside a body: the nearest block that is not closed.
fn describe_open_block(
    text: &SqlText,
    statement: TextSpan,
    tokens: &[LocatedToken],
) -> Option<SyntaxProblem> {
    let (block, opener) = find_open_block(tokens)?;
    let written = text.slice(shift_span(opener, statement.start)).to_string();
    let closing = match block {
        Block::Begin | Block::Case => "END",
        Block::If => "END IF",
        Block::Loop => "END LOOP",
    };
    let closing = match written.chars().any(char::is_lowercase) {
        true => closing.to_lowercase(),
        false => closing.to_string(),
    };
    let line = text.line_column(statement.start + opener.start).line;
    Some(SyntaxProblem {
        kind: SyntaxProblemKind::BlockNotClosed,
        message: format!(
            "Expected `{closing}` at the end: the `{written}` on line {line} is not closed."
        ),
        at: shift_span(tokens.last()?.span, statement.start),
        related: vec![(
            shift_span(opener, statement.start),
            format!("This `{written}` is not closed."),
        )],
        fix: None,
    })
}

/// A body that ends in `END` and goes on with another statement: where the delimiter
/// of the text, or a `;`, was left out.
fn describe_missing_end_delimiter(
    text: &SqlText,
    statement: TextSpan,
    tokens: &[LocatedToken],
    stop_offset: Option<usize>,
) -> Option<SyntaxProblem> {
    let stop = find_token_at(tokens, stop_offset?)?;
    let previous = stop.checked_sub(1)?;
    let word = |at: usize| match &tokens[at].token {
        Token::Word(word) if word.quote_style.is_none() => Some(word.value.clone()),
        _ => None,
    };
    let starts_statement = word(stop).is_some_and(|found| {
        STATEMENT_STARTS.contains(&found.to_ascii_uppercase().as_str())
    });
    if !starts_statement || !word(previous)?.eq_ignore_ascii_case("END") {
        return None;
    }
    let found = text.slice(shift_span(tokens[stop].span, statement.start));
    match find_delimiter_at(text.as_str(), statement.start) {
        Some((delimiter, at)) => {
            let (message, related) =
                describe_missing_delimiter(text, &delimiter, at, Some(found));
            Some(SyntaxProblem {
                kind: SyntaxProblemKind::DelimiterMissing,
                message,
                at: shift_span(tokens[stop].span, statement.start),
                related: vec![related],
                fix: None,
            })
        }
        None => Some(SyntaxProblem {
            kind: SyntaxProblemKind::MissingSemicolon,
            message: format!(
                "A `;` is missing after `{}`.",
                text.slice(shift_span(tokens[previous].span, statement.start))
            ),
            at: shift_span(tokens[previous].span, statement.start),
            related: Vec::new(),
            fix: None,
        }),
    }
}

fn ends_value(token: &Token) -> bool {
    match token {
        Token::Word(word) => !CLAUSE_KEYWORDS.contains(&word.keyword),
        Token::Number(..)
        | Token::SingleQuotedString(_)
        | Token::DoubleQuotedString(_)
        | Token::RParen => true,
        _ => false,
    }
}

fn starts_value(token: &Token) -> bool {
    match token {
        Token::Word(word) => {
            word.keyword == Keyword::NoKeyword
                || !CLAUSE_KEYWORDS.contains(&word.keyword)
                    && word.keyword != Keyword::NULL
        }
        Token::Number(..)
        | Token::SingleQuotedString(_)
        | Token::DoubleQuotedString(_) => true,
        _ => false,
    }
}

/// At most two keywords within one edit of a short word, two of a longer one.
fn find_near_keywords(word: &str) -> Vec<&'static str> {
    let length = word.chars().count();
    if length < 3 {
        return Vec::new();
    }
    let limit = match length {
        ..=4 => 1,
        _ => 2,
    };
    let upper = word.to_ascii_uppercase();
    let mut near: Vec<(usize, &'static str)> = COMMON_KEYWORDS
        .iter()
        .map(|keyword| (edit_distance(&upper, keyword), *keyword))
        .filter(|(distance, _)| (1..=limit).contains(distance))
        .collect();
    near.sort_by_key(|(distance, _)| *distance);
    near.into_iter()
        .take(2)
        .map(|(_, keyword)| keyword)
        .collect()
}

/// In the case the user writes: `selct` → `select`, `SELCT` → `SELECT`.
fn match_case(keyword: &str, written: &str) -> String {
    let has_lower = written.chars().any(char::is_lowercase);
    let has_upper = written.chars().any(char::is_uppercase);
    match (has_lower, has_upper) {
        (false, true) => keyword.to_string(),
        (true, true) if written.starts_with(char::is_uppercase) => {
            let lower = keyword.to_lowercase();
            let mut characters = lower.chars();
            characters
                .next()
                .map(|first| first.to_uppercase().chain(characters).collect())
                .unwrap_or_default()
        }
        _ => keyword.to_lowercase(),
    }
}
