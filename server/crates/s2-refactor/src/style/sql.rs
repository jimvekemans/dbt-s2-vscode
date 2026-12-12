//! The compiled SQL as tokens that keep their text: where a word, a call or a comma
//! stands, found without a tree, so that a rewrite can be an edit of those places.

use s2_sql::sqlparser::ast::Expr;
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::parser::Parser;
use s2_sql::sqlparser::tokenizer::{Token, Tokenizer, Whitespace, Word};
use s2_sql::{
    LocatedToken, ParsedSql, RECURSION_LIMIT, Reading, TextSpan, find_overlong_chain,
    locate_tokens, parse_statements,
};

/// A position among the tokens that are neither white space nor comments.
pub(crate) type At = usize;

/// The arguments of a call, as the first and the last token of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Argument {
    pub first: At,
    pub last: At,
}

/// `name(` … `)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub name: At,
    pub open: At,
    pub close: At,
    pub arguments: Vec<Argument>,
}

pub(crate) struct Sql {
    text: String,
    tokens: Vec<LocatedToken>,
    /// Indexes into `tokens`.
    significant: Vec<usize>,
}

impl Sql {
    /// `None` when the text does not tokenize.
    pub fn read(text: &str) -> Option<Sql> {
        let tokens = locate_tokens(text)?;
        let significant = tokens
            .iter()
            .enumerate()
            .filter(|(_, located)| !matches!(located.token, Token::Whitespace(_)))
            .map(|(index, _)| index)
            .collect();
        Some(Sql {
            text: text.to_string(),
            tokens,
            significant,
        })
    }

    pub fn len(&self) -> usize {
        self.significant.len()
    }

    pub fn token(&self, at: At) -> &Token {
        &self.tokens[self.significant[at]].token
    }

    pub fn span(&self, at: At) -> TextSpan {
        self.tokens[self.significant[at]].span
    }

    /// From the start of `from` to the end of `to`.
    pub fn span_between(&self, from: At, to: At) -> TextSpan {
        TextSpan::new(self.span(from).start, self.span(to).end)
    }

    pub fn slice(&self, span: TextSpan) -> &str {
        self.text.get(span.start..span.end).unwrap_or_default()
    }

    pub fn written(&self, at: At) -> &str {
        self.slice(self.span(at))
    }

    /// The word at `at`, when it is not quoted.
    pub fn word(&self, at: At) -> Option<&Word> {
        match self
            .significant
            .get(at)
            .map(|index| &self.tokens[*index].token)
        {
            Some(Token::Word(word)) if word.quote_style.is_none() => Some(word),
            _ => None,
        }
    }

    pub fn is_word(&self, at: At, name: &str) -> bool {
        self.word(at)
            .is_some_and(|word| word.value.eq_ignore_ascii_case(name))
    }

    pub fn is_token(&self, at: At, token: &Token) -> bool {
        self.significant
            .get(at)
            .is_some_and(|index| self.tokens[*index].token == *token)
    }

    /// Whether the word is a method or a qualified name: `x.nvl(`.
    pub fn follows_a_period(&self, at: At) -> bool {
        at > 0 && self.is_token(at - 1, &Token::Period)
    }

    /// The `)` that closes the `(` at `open`.
    pub fn find_close(&self, open: At) -> Option<At> {
        if !self.is_token(open, &Token::LParen) {
            return None;
        }
        let mut depth = 0usize;
        for at in open..self.len() {
            match self.token(at) {
                Token::LParen => depth += 1,
                Token::RParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(at);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// The call whose name is at `name`: an unquoted word, a `(`, and its `)`.
    pub fn call_at(&self, name: At) -> Option<Call> {
        self.word(name)?;
        if self.follows_a_period(name) {
            return None;
        }
        let open = name + 1;
        let close = self.find_close(open)?;
        Some(Call {
            name,
            open,
            close,
            arguments: self.split_arguments(open, close),
        })
    }

    /// The tokens between the parentheses, cut at the commas of the first level.
    pub fn split_arguments(&self, open: At, close: At) -> Vec<Argument> {
        let mut arguments = Vec::new();
        let mut first = open + 1;
        let mut depth = 0usize;
        for at in open + 1..close {
            match self.token(at) {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                Token::Comma if depth == 0 => {
                    if at > first {
                        arguments.push(Argument {
                            first,
                            last: at - 1,
                        });
                    }
                    first = at + 1;
                }
                _ => {}
            }
        }
        if close > first {
            arguments.push(Argument {
                first,
                last: close - 1,
            });
        }
        arguments
    }

    /// The first word `name` of the first level of the tokens `from` to `to`.
    pub fn find_word_at_first_level(&self, from: At, to: At, name: &str) -> Option<At> {
        let mut depth = 0usize;
        for at in from..to {
            match self.token(at) {
                Token::LParen => depth += 1,
                Token::RParen => depth = depth.saturating_sub(1),
                _ if depth == 0 && self.is_word(at, name) => return Some(at),
                _ => {}
            }
        }
        None
    }

    /// Whether a comment stands between the tokens `from` and `to`.
    pub fn has_comment_between(&self, from: At, to: At) -> bool {
        let (start, end) = (self.significant[from], self.significant[to]);
        self.tokens[start..end].iter().any(|located| {
            matches!(
                located.token,
                Token::Whitespace(
                    Whitespace::SingleLineComment { .. }
                        | Whitespace::MultiLineComment(_)
                )
            )
        })
    }

    /// Every comment, with its span.
    pub fn find_comments(&self) -> Vec<(TextSpan, &Whitespace)> {
        self.tokens
            .iter()
            .filter_map(|located| match &located.token {
                Token::Whitespace(
                    comment @ (Whitespace::SingleLineComment { .. }
                    | Whitespace::MultiLineComment(_)),
                ) => Some((located.span, comment)),
                _ => None,
            })
            .collect()
    }

    /// What two texts share when they are the same apart from comments and layout.
    pub fn significant_tokens(&self) -> Vec<&Token> {
        self.significant
            .iter()
            .map(|index| &self.tokens[*index].token)
            .collect()
    }
}

/// A parsed expression, when the whole text is one.
pub(crate) fn parse_expression(text: &str) -> Option<Expr> {
    try_parse_expression(text).ok()
}

/// A parsed expression, or what the parser says when the whole text is not one.
pub(crate) fn try_parse_expression(text: &str) -> Result<Expr, String> {
    let dialect = SingleStoreDialect {};
    let tokens = Tokenizer::new(&dialect, text)
        .tokenize_with_location()
        .map_err(|error| error.to_string())?;
    // As `parse_statements` does: a chain of more operators makes a tree that is as
    // deep, and the walks of the tree recurse as deep.
    if find_overlong_chain(tokens.iter().map(|token| &token.token), Reading::Sql)
        .is_some()
    {
        return Err("it chains more operators than dbt S2 reads".to_string());
    }
    let mut parser = Parser::new(&dialect)
        .with_recursion_limit(RECURSION_LIMIT)
        .with_tokens_with_locations(tokens);
    let expression = parser.parse_expr().map_err(|error| error.to_string())?;
    match parser.peek_token().token == Token::EOF {
        true => Ok(expression),
        false => Err("it is more than one expression".to_string()),
    }
}

/// The compiled SQL of one render, read both ways.
pub(crate) struct Compiled {
    pub sql: Sql,
    pub parsed: ParsedSql,
}

impl Compiled {
    /// `None` when it does not tokenize or has a statement that does not parse.
    pub fn read(text: &str) -> Option<Compiled> {
        let sql = Sql::read(text)?;
        let parsed = parse_statements(text);
        parsed
            .problems
            .is_empty()
            .then_some(Compiled { sql, parsed })
    }
}
