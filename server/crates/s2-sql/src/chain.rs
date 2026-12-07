//! A bound on how deep a statement's tree can get, read off its tokens before anything
//! walks the tree. The parser reads `a or b or c …` in a loop without recursing, so only
//! the tree it builds is deep, and printing, visiting and dropping that tree recurse.

use sqlparser::keywords::Keyword;
use sqlparser::tokenizer::{Token, TokenWithSpan};

/// The most operators that may chain, counted over the expression and the ones around it.
pub const MAX_CHAIN: usize = 5000;

/// What the tokens belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Sql,
    /// The inside of a `{{ }}` or `{% %}`: `.` and `if` chain there as well.
    Jinja,
}

pub const OVERLONG_CHAIN: &str = "expression chains more than 5000 operators";

/// The parser's message, with the place of the operator that is one too many.
pub(crate) fn refuse_overlong_chain(tokens: &[TokenWithSpan]) -> Result<(), String> {
    let found =
        find_overlong_chain(tokens.iter().map(|token| &token.token), Reading::Sql);
    match found.and_then(|index| tokens.get(index)) {
        Some(token) => {
            let at = token.span.start;
            Err(format!(
                "{OVERLONG_CHAIN} at Line: {}, Column: {}",
                at.line, at.column
            ))
        }
        None => Ok(()),
    }
}

pub(crate) fn is_overlong_chain_message(message: &str) -> bool {
    message.starts_with(OVERLONG_CHAIN)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opener {
    Group,
    Case,
}

#[derive(Debug)]
struct Level {
    opener: Opener,
    /// Operators since the last comma or clause word: siblings do not stack.
    links: usize,
    /// `union` and its kin chain across clauses.
    set_operations: usize,
}

/// A tree is never deeper than the operators it chains, so this over-counts (every
/// operator counts, not only those of one precedence) and never under-counts.
struct Chain {
    outermost: Level,
    inner: Vec<Level>,
    total: usize,
}

impl Chain {
    fn new() -> Chain {
        Chain {
            outermost: Level::new(Opener::Group),
            inner: Vec::new(),
            total: 0,
        }
    }

    fn current(&mut self) -> &mut Level {
        self.inner.last_mut().unwrap_or(&mut self.outermost)
    }

    fn add_link(&mut self) {
        self.current().links += 1;
        self.total += 1;
    }

    fn add_set_operation(&mut self) {
        self.current().set_operations += 1;
        self.total += 1;
    }

    fn reset_links(&mut self) {
        let level = self.current();
        let links = std::mem::take(&mut level.links);
        self.total -= links;
    }

    fn open(&mut self, opener: Opener) {
        self.inner.push(Level::new(opener));
    }

    /// Closes the innermost level of this kind, and what was left open inside it.
    fn close(&mut self, opener: Opener) {
        let Some(position) =
            self.inner.iter().rposition(|level| level.opener == opener)
        else {
            return;
        };
        for level in self.inner.drain(position..) {
            self.total -= level.links + level.set_operations;
        }
    }
}

impl Level {
    fn new(opener: Opener) -> Level {
        Level {
            opener,
            links: 0,
            set_operations: 0,
        }
    }
}

/// The index of the token at which the operators chained so far pass [`MAX_CHAIN`].
pub fn find_overlong_chain<'t>(
    tokens: impl IntoIterator<Item = &'t Token>,
    reading: Reading,
) -> Option<usize> {
    let mut chain = Chain::new();
    for (index, token) in tokens.into_iter().enumerate() {
        match token {
            Token::LParen | Token::LBrace => chain.open(Opener::Group),
            Token::LBracket => {
                chain.add_link();
                chain.open(Opener::Group);
            }
            Token::RParen | Token::RBracket | Token::RBrace => {
                chain.close(Opener::Group)
            }
            Token::Comma => chain.reset_links(),
            Token::Period if reading == Reading::Jinja => chain.add_link(),
            Token::Word(word) => read_word(&mut chain, word.keyword, reading),
            token if is_operand_or_inert(token) => {}
            _ => chain.add_link(),
        }
        if chain.total > MAX_CHAIN {
            return Some(index);
        }
    }
    None
}

/// How deep the parser recurses, as far as the tokens say: the groups open at once, and
/// a run of prefix operators (`not not not x`).
pub(crate) fn measure_nesting(tokens: &[TokenWithSpan]) -> usize {
    let (mut open, mut run, mut deepest) = (0usize, 0usize, 0usize);
    for token in tokens {
        match &token.token {
            Token::Whitespace(_) => continue,
            Token::LParen | Token::LBracket | Token::LBrace => open += 1,
            Token::RParen | Token::RBracket | Token::RBrace => {
                open = open.saturating_sub(1)
            }
            Token::Word(word) if word.keyword == Keyword::CASE => open += 1,
            Token::Word(word) if word.keyword == Keyword::END => {
                open = open.saturating_sub(1)
            }
            _ => {}
        }
        let is_prefix = match &token.token {
            Token::Word(word) => word.keyword == Keyword::NOT,
            other => matches!(other, Token::Minus | Token::Plus | Token::Tilde),
        };
        run = if is_prefix { run + 1 } else { 0 };
        deepest = deepest.max(open + run);
    }
    deepest
}

fn read_word(chain: &mut Chain, keyword: Keyword, reading: Reading) {
    match keyword {
        Keyword::AND
        | Keyword::OR
        | Keyword::XOR
        | Keyword::IS
        | Keyword::ISNULL
        | Keyword::NOTNULL
        | Keyword::IN
        | Keyword::LIKE
        | Keyword::ILIKE
        | Keyword::RLIKE
        | Keyword::REGEXP
        | Keyword::SIMILAR
        | Keyword::BETWEEN
        | Keyword::DIV
        | Keyword::MOD
        | Keyword::COLLATE
        | Keyword::AT
        | Keyword::OVERLAPS
        | Keyword::MEMBER => chain.add_link(),
        Keyword::IF | Keyword::ELSE if reading == Reading::Jinja => chain.add_link(),
        _ if reading == Reading::Jinja => {}
        Keyword::UNION | Keyword::INTERSECT | Keyword::EXCEPT | Keyword::MINUS => {
            chain.add_set_operation()
        }
        Keyword::CASE => chain.open(Opener::Case),
        Keyword::END => chain.close(Opener::Case),
        Keyword::WHEN
        | Keyword::THEN
        | Keyword::ELSE
        | Keyword::SELECT
        | Keyword::FROM
        | Keyword::WHERE
        | Keyword::GROUP
        | Keyword::HAVING
        | Keyword::ORDER
        | Keyword::LIMIT
        | Keyword::OFFSET
        | Keyword::JOIN
        | Keyword::ON
        | Keyword::USING
        | Keyword::WINDOW
        | Keyword::QUALIFY => chain.reset_links(),
        _ => {}
    }
}

fn is_operand_or_inert(token: &Token) -> bool {
    matches!(
        token,
        Token::EOF
            | Token::Number(..)
            | Token::Char(_)
            | Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
            | Token::TripleSingleQuotedString(_)
            | Token::TripleDoubleQuotedString(_)
            | Token::DollarQuotedString(_)
            | Token::SingleQuotedByteStringLiteral(_)
            | Token::DoubleQuotedByteStringLiteral(_)
            | Token::TripleSingleQuotedByteStringLiteral(_)
            | Token::TripleDoubleQuotedByteStringLiteral(_)
            | Token::SingleQuotedRawStringLiteral(_)
            | Token::DoubleQuotedRawStringLiteral(_)
            | Token::TripleSingleQuotedRawStringLiteral(_)
            | Token::TripleDoubleQuotedRawStringLiteral(_)
            | Token::NationalStringLiteral(_)
            | Token::QuoteDelimitedStringLiteral(_)
            | Token::NationalQuoteDelimitedStringLiteral(_)
            | Token::EscapedStringLiteral(_)
            | Token::UnicodeStringLiteral(_)
            | Token::HexStringLiteral(_)
            | Token::Whitespace(_)
            | Token::Period
            | Token::Colon
            | Token::SemiColon
            | Token::Backslash
            | Token::CopyData { .. }
            | Token::Placeholder(_)
    )
}
