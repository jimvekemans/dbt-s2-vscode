//! SingleStore SQL text to statements with byte spans, plus position maths.

mod text;

use sqlparser::dialect::SingleStoreDialect;
use sqlparser::parser::{Parser, ParserError};
use sqlparser::tokenizer::{Span, Token, TokenWithSpan, Tokenizer};

pub use sqlparser;
pub use sqlparser::ast::{Query, Statement};
pub use text::{
    LineColumn, SqlText, TextSpan, Utf16Position, extract_error_location, locate_span,
};

/// The parser's default (50) is too low for generated SQL with long `case` chains.
pub const RECURSION_LIMIT: usize = 300;

#[derive(Debug, Clone)]
pub struct ParsedStatement {
    pub statement: Statement,
    /// From the first to the last token of the statement, without the `;`.
    pub span: TextSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlProblem {
    pub message: String,
    pub statement_span: TextSpan,
    pub error_offset: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ParsedSql {
    pub text: SqlText,
    pub statements: Vec<ParsedStatement>,
    pub problems: Vec<SqlProblem>,
}

/// Parses statement by statement, so one broken statement does not lose the others.
pub fn parse_statements(sql: &str) -> ParsedSql {
    let text = SqlText::new(sql);
    let dialect = SingleStoreDialect {};
    let tokens = match Tokenizer::new(&dialect, sql).tokenize_with_location() {
        Ok(tokens) => tokens,
        Err(error) => {
            let whole_text = TextSpan::new(0, sql.len());
            let problem = prepare_problem(&text, error.to_string(), whole_text);
            return ParsedSql {
                text,
                statements: Vec::new(),
                problems: vec![problem],
            };
        }
    };

    let mut statements = Vec::new();
    let mut problems = Vec::new();
    for statement_tokens in split_at_semicolons(tokens) {
        let Some(span) = locate_statement(&text, &statement_tokens) else {
            continue;
        };
        match parse_one_statement(&dialect, statement_tokens) {
            Ok(statement) => statements.push(ParsedStatement { statement, span }),
            Err(message) => problems.push(prepare_problem(&text, message, span)),
        }
    }
    ParsedSql {
        text,
        statements,
        problems,
    }
}

/// The model's query: the last query statement, after any `sql_header` statements.
pub fn find_model_query(parsed: &ParsedSql) -> Option<&Query> {
    parsed
        .statements
        .iter()
        .rev()
        .find_map(|parsed_statement| match &parsed_statement.statement {
            Statement::Query(query) => Some(query.as_ref()),
            _ => None,
        })
}

/// The tokenizer already skips semicolons inside strings and comments.
fn split_at_semicolons(tokens: Vec<TokenWithSpan>) -> Vec<Vec<TokenWithSpan>> {
    let mut statements = Vec::new();
    let mut current = Vec::new();
    for token in tokens {
        match token.token {
            Token::SemiColon => statements.push(std::mem::take(&mut current)),
            _ => current.push(token),
        }
    }
    statements.push(current);
    statements
}

/// `None` when the statement holds only whitespace and comments.
fn locate_statement(text: &SqlText, tokens: &[TokenWithSpan]) -> Option<TextSpan> {
    let mut significant = tokens
        .iter()
        .filter(|token| !matches!(token.token, Token::Whitespace(_)));
    let first = significant.next()?;
    let last = significant.next_back().unwrap_or(first);
    locate_span(text, Span::new(first.span.start, last.span.end))
}

fn parse_one_statement(
    dialect: &SingleStoreDialect,
    mut tokens: Vec<TokenWithSpan>,
) -> Result<Statement, String> {
    // An explicit EOF with a location, so "found: EOF" errors say where.
    let end = tokens
        .last()
        .map_or(Span::empty().end, |token| token.span.end);
    tokens.push(TokenWithSpan::new(Token::EOF, Span::new(end, end)));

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

fn describe_parser_error(error: ParserError) -> String {
    match error {
        ParserError::ParserError(message) | ParserError::TokenizerError(message) => {
            message
        }
        ParserError::RecursionLimitExceeded => {
            format!("expression nested deeper than {RECURSION_LIMIT} levels")
        }
    }
}

fn prepare_problem(
    text: &SqlText,
    message: String,
    statement_span: TextSpan,
) -> SqlProblem {
    let error_offset = extract_error_location(&message)
        .and_then(|location| text.byte_offset(location));
    SqlProblem {
        message,
        statement_span,
        error_offset,
    }
}

#[cfg(test)]
mod tests;
