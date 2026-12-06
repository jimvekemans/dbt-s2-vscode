//! The names SingleStore gives select items written without an alias.

use s2_sql::sqlparser::ast::{Expr, Select, UnaryOperator, Value};
use s2_sql::sqlparser::tokenizer::{Location, Span, Token, Whitespace};
use s2_sql::{LocatedToken, SqlText, TextSpan, locate_span};

/// SingleStore cuts longer derived names to this many bytes.
const MAX_NAME_BYTES: usize = 256;

/// Words between `select` and the first item.
const SELECT_MODIFIERS: &[&str] = &[
    "ALL",
    "DISTINCT",
    "DISTINCTROW",
    "HIGH_PRIORITY",
    "STRAIGHT_JOIN",
    "SQL_SMALL_RESULT",
    "SQL_BIG_RESULT",
    "SQL_BUFFER_RESULT",
    "SQL_NO_CACHE",
    "SQL_CALC_FOUND_ROWS",
];

const SET_OPERATORS: &[&str] = &["UNION", "EXCEPT", "MINUS", "INTERSECT"];

/// Words that end the select list outside parentheses; all reserved in SingleStore,
/// so never a bare column name.
const PROJECTION_ENDS: &[&str] = &[
    "FROM",
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "UNION",
    "EXCEPT",
    "INTERSECT",
    "MINUS",
    "INTO",
    "WINDOW",
    "OPTION",
    "FOR",
    "LOCK",
];

/// The query text and its tokens, to recover select items as written.
pub(crate) struct SourceText<'t> {
    text: &'t SqlText,
    tokens: Vec<LocatedToken>,
}

impl<'t> SourceText<'t> {
    pub fn new(text: &'t SqlText) -> SourceText<'t> {
        SourceText {
            text,
            tokens: s2_sql::locate_tokens(text.as_str()).unwrap_or_default(),
        }
    }

    /// Each select item as written, from its first token to the comma or clause after
    /// it, comments kept; all `None` when the items cannot be told apart.
    pub fn gather_item_texts(&self, select: &Select) -> Vec<Option<String>> {
        let unknown = vec![None; select.projection.len()];
        let Some(first) = self.first_item_token(select) else {
            return unknown;
        };
        let spans = self.split_items(first);
        if spans.len() != select.projection.len() {
            return unknown;
        }
        spans
            .into_iter()
            .map(|span| Some(self.text.slice(span).trim_end().to_string()))
            .collect()
    }

    fn first_item_token(&self, select: &Select) -> Option<usize> {
        let select_at = locate_span(self.text, select.select_token.0.span)?;
        // Tokens are in text order.
        let found = self
            .tokens
            .partition_point(|located| located.span.start < select_at.start);
        let at_select = self.tokens.get(found)?.span.start == select_at.start;
        let mut index = at_select.then_some(found)? + 1;
        loop {
            index = self.skip_insignificant(index);
            match self.tokens.get(index).map(|located| &located.token) {
                Some(Token::Word(word))
                    if word.quote_style.is_none()
                        && is_one_of(&word.value, SELECT_MODIFIERS) =>
                {
                    index += 1;
                }
                Some(Token::Word(word))
                    if word.quote_style.is_none()
                        && word.value.eq_ignore_ascii_case("WITH") =>
                {
                    let open = self.skip_insignificant(index + 1);
                    index = self.skip_parenthesized(open)?;
                }
                Some(_) => return Some(index),
                None => return None,
            }
        }
    }

    fn split_items(&self, first: usize) -> Vec<TextSpan> {
        let mut spans = Vec::new();
        let mut item_start: Option<usize> = None;
        let mut item_end = first;
        let mut depth = 0usize;
        for located in &self.tokens[first..] {
            let ends_item = match &located.token {
                Token::Comma if depth == 0 => true,
                Token::RParen if depth == 0 => true,
                Token::SemiColon | Token::EOF => true,
                Token::Word(word) if depth == 0 => {
                    word.quote_style.is_none()
                        && is_one_of(&word.value, PROJECTION_ENDS)
                }
                _ => false,
            };
            if ends_item {
                if let Some(start) = item_start.take() {
                    spans.push(TextSpan::new(start, item_end));
                }
                if located.token != Token::Comma {
                    return spans;
                }
                continue;
            }
            match located.token {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                _ => {}
            }
            if item_start.is_none() && !is_insignificant(&located.token) {
                item_start = Some(located.span.start);
            }
            item_end = located.span.end;
        }
        if let Some(start) = item_start {
            spans.push(TextSpan::new(start, item_end));
        }
        spans
    }

    /// The DISTINCT keyword right after `select`.
    pub fn locate_distinct(&self, select: &Select) -> Option<Span> {
        let select_at = locate_span(self.text, select.select_token.0.span)?;
        let index = self
            .tokens
            .iter()
            .position(|located| located.span.start == select_at.start)?;
        let next = self.tokens.get(self.skip_insignificant(index + 1))?;
        match &next.token {
            Token::Word(word)
                if word.quote_style.is_none()
                    && is_one_of(&word.value, &["DISTINCT", "DISTINCTROW"]) =>
            {
                Some(self.to_span(next.span))
            }
            _ => None,
        }
    }

    /// The first UNION, EXCEPT, MINUS or INTERSECT after the left part.
    pub fn locate_set_operator(&self, left: Span) -> Option<Span> {
        let left_at = locate_span(self.text, left)?;
        let operator = self.tokens.iter().find(|located| {
            located.span.start >= left_at.end
                && matches!(&located.token, Token::Word(word)
                    if word.quote_style.is_none()
                        && is_one_of(&word.value, SET_OPERATORS))
        })?;
        Some(self.to_span(operator.span))
    }

    /// Without the whitespace a located token carries after it.
    fn to_span(&self, located: TextSpan) -> Span {
        let text = self.text.slice(located);
        let end = located.start + text.trim_end().len();
        let start = self.text.line_column(located.start);
        let end = self.text.line_column(end);
        Span::new(
            Location::new(start.line, start.column),
            Location::new(end.line, end.column),
        )
    }

    fn skip_insignificant(&self, mut index: usize) -> usize {
        while self
            .tokens
            .get(index)
            .is_some_and(|located| is_insignificant(&located.token))
        {
            index += 1;
        }
        index
    }

    /// The index after the `)` that closes the `(` at `open`.
    fn skip_parenthesized(&self, open: usize) -> Option<usize> {
        if self.tokens.get(open)?.token != Token::LParen {
            return None;
        }
        let mut depth = 0usize;
        for (index, located) in self.tokens.iter().enumerate().skip(open) {
            match located.token {
                Token::LParen => depth += 1,
                Token::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index + 1);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

fn is_one_of(word: &str, list: &[&str]) -> bool {
    list.iter().any(|listed| listed.eq_ignore_ascii_case(word))
}

fn is_insignificant(token: &Token) -> bool {
    matches!(
        token,
        Token::Whitespace(
            Whitespace::Space
                | Whitespace::Newline
                | Whitespace::Tab
                | Whitespace::SingleLineComment { .. }
                | Whitespace::MultiLineComment(_)
        )
    )
}

/// A column keeps its name as written, a string literal is named by its value,
/// `null`, `true` and `false` in capitals, anything else by its text as written.
/// Parentheses and a unary `+` around those do not count.
pub(crate) fn name_unaliased(expr: &Expr, item_text: Option<&str>) -> String {
    let core = strip_name_neutral(expr);
    let derived = match core {
        Expr::Identifier(ident) => return ident.value.clone(),
        Expr::CompoundIdentifier(parts) => {
            return parts
                .last()
                .map(|part| part.value.clone())
                .unwrap_or_default();
        }
        Expr::Value(value) => match &value.value {
            Value::SingleQuotedString(text) | Value::DoubleQuotedString(text) => {
                text.clone()
            }
            Value::Null => "NULL".to_string(),
            Value::Boolean(true) => "TRUE".to_string(),
            Value::Boolean(false) => "FALSE".to_string(),
            Value::Number(number, _) => number.to_string(),
            _ => written_or_displayed(expr, item_text),
        },
        _ => written_or_displayed(expr, item_text),
    };
    truncate_name(derived)
}

fn strip_name_neutral(expr: &Expr) -> &Expr {
    match expr {
        Expr::Nested(inner) => strip_name_neutral(inner),
        Expr::UnaryOp {
            op: UnaryOperator::Plus,
            expr: inner,
        } => strip_name_neutral(inner),
        other => other,
    }
}

fn written_or_displayed(expr: &Expr, item_text: Option<&str>) -> String {
    item_text
        .map(str::to_string)
        .unwrap_or_else(|| expr.to_string())
}

fn truncate_name(mut name: String) -> String {
    if name.len() > MAX_NAME_BYTES {
        let mut cut = MAX_NAME_BYTES;
        while !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name.truncate(cut);
    }
    name
}
