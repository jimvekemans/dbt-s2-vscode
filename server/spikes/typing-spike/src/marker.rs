//! What the keyword probes of `keywords` close: the parentheses, `case`s and `with`
//! lists left open. The marker procedure itself lives in `s2_sql` now.

use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::Token;

pub const CURSOR_MARKER: &str = s2_sql::CURSOR_MARKER;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CasePart {
    Case,
    When,
    ThenOrElse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueryBody {
    Plain,
    /// A `with` list whose final select is not written yet.
    WithPending,
    WithDone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CastType {
    Missing,
    Written,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParenStart {
    AfterCast,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    /// Decided by the token after the parenthesis.
    Unread(ParenStart),
    Query(QueryBody),
    Cast(CastType),
    Paren,
    Case(CasePart),
}

/// The parentheses, `case`s and `with` lists left open, fed one token at a time.
#[derive(Debug, Clone)]
pub struct OpenConstructs {
    top: QueryBody,
    stack: Vec<Open>,
    started: bool,
    previous: Keyword,
}

impl Default for OpenConstructs {
    fn default() -> OpenConstructs {
        OpenConstructs {
            top: QueryBody::Plain,
            stack: Vec::new(),
            started: false,
            previous: Keyword::NoKeyword,
        }
    }
}

impl OpenConstructs {
    pub fn update(&mut self, token: &Token) {
        let keyword = match token {
            Token::Word(word) => word.keyword,
            _ => Keyword::NoKeyword,
        };
        if !self.started {
            self.started = true;
            if keyword == Keyword::WITH {
                self.top = QueryBody::WithPending;
            }
        }
        if let Some(open) = self.stack.last_mut()
            && let Open::Unread(start) = *open
        {
            *open = match (keyword, start) {
                (Keyword::SELECT, _) => Open::Query(QueryBody::Plain),
                (Keyword::WITH, _) => Open::Query(QueryBody::WithPending),
                (_, ParenStart::AfterCast) => Open::Cast(CastType::Missing),
                (_, ParenStart::Plain) => Open::Paren,
            };
        }
        match token {
            Token::LParen => self.stack.push(Open::Unread(match self.previous {
                Keyword::CAST => ParenStart::AfterCast,
                _ => ParenStart::Plain,
            })),
            Token::RParen => {
                while let Some(open) = self.stack.pop() {
                    if !matches!(open, Open::Case(_)) {
                        break;
                    }
                }
            }
            Token::Word(_) => self.update_with_keyword(keyword),
            _ => {}
        }
        self.previous = keyword;
    }

    fn update_with_keyword(&mut self, keyword: Keyword) {
        match (keyword, self.stack.last_mut()) {
            (Keyword::CASE, _) => self.stack.push(Open::Case(CasePart::Case)),
            (Keyword::WHEN, Some(Open::Case(part))) => *part = CasePart::When,
            (Keyword::THEN | Keyword::ELSE, Some(Open::Case(part))) => {
                *part = CasePart::ThenOrElse
            }
            (Keyword::END, Some(Open::Case(_))) => {
                self.stack.pop();
            }
            (Keyword::AS, Some(Open::Cast(cast))) => *cast = CastType::Written,
            (Keyword::SELECT, Some(Open::Query(body)))
                if *body == QueryBody::WithPending =>
            {
                *body = QueryBody::WithDone
            }
            (Keyword::SELECT, None) if self.top == QueryBody::WithPending => {
                self.top = QueryBody::WithDone
            }
            _ => {}
        }
    }

    /// The text that closes what is open, innermost first.
    pub fn describe_closing(&self) -> String {
        let mut closing = String::new();
        for open in self.stack.iter().rev() {
            closing.push_str(match open {
                Open::Case(CasePart::Case) => " when 1 then 1 end",
                Open::Case(CasePart::When) => " then 1 end",
                Open::Case(CasePart::ThenOrElse) => " end",
                Open::Query(QueryBody::WithPending) => " select 1)",
                Open::Cast(CastType::Missing) | Open::Unread(ParenStart::AfterCast) => {
                    " as char)"
                }
                Open::Query(_) | Open::Cast(_) | Open::Paren => ")",
                Open::Unread(ParenStart::Plain) => ")",
            });
        }
        if self.top == QueryBody::WithPending {
            closing.push_str(" select 1");
        }
        closing
    }
}
