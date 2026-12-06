//! Half-typed SQL with a marker name written at the cursor, then parsed: at once, after
//! the unfinished expression is cut, or else the tables the words around it name.

use sqlparser::keywords::Keyword;
use sqlparser::tokenizer::Token;

use crate::{LocatedToken, ParsedSql, TextSpan, find_model_query, locate_tokens};

/// Stands where the cursor is; a name, so it reads as SQL wherever a name can.
pub const CURSOR_MARKER: &str = "s2_cursor_marker";

#[derive(Debug, Clone)]
pub enum MarkedParse {
    Parsed(MarkedStatement),
    ParsedAfterCut(MarkedStatement),
    /// Neither parse worked: the tables and CTEs the words of the statement name.
    Unreadable(ScannedStatement),
    /// Inside a string, a comment or a number.
    NothingHere(Inert),
}

impl MarkedParse {
    pub fn place(&self) -> Option<&CursorPlace> {
        match self {
            MarkedParse::Parsed(statement) | MarkedParse::ParsedAfterCut(statement) => {
                Some(&statement.place)
            }
            MarkedParse::Unreadable(scanned) => Some(&scanned.place),
            MarkedParse::NothingHere(_) => None,
        }
    }

    pub fn statement(&self) -> Option<&MarkedStatement> {
        match self {
            MarkedParse::Parsed(statement) | MarkedParse::ParsedAfterCut(statement) => {
                Some(statement)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Inert {
    String,
    Comment,
    Number,
}

#[derive(Debug, Clone)]
pub struct MarkedStatement {
    /// One query statement with the marker in it.
    pub parsed: ParsedSql,
    /// The marker in `parsed.text`.
    pub marker: TextSpan,
    pub place: CursorPlace,
}

#[derive(Debug, Clone)]
pub struct ScannedStatement {
    pub tables: Vec<ScannedTable>,
    /// The statement's `with` list, in order.
    pub ctes: Vec<String>,
    pub place: CursorPlace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedTable {
    /// Name parts without quotes; empty for a derived table.
    pub name: Vec<String>,
    pub alias: Option<String>,
}

/// What the words before the cursor say, whatever the parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorPlace {
    /// The word being typed, in the text given; empty at the start of a word.
    pub typed: TextSpan,
    /// `a` of `a.▮`, `a`, `b` of `a.b.▮`; without quotes.
    pub qualifier: Vec<String>,
    pub clause: Clause,
    pub slot: Slot,
    /// The text from the start of the statement to the typed word.
    pub before: String,
    /// The call whose parentheses the cursor is in.
    pub call: Option<OpenCall>,
    /// The CTE whose body the cursor is in, the innermost one.
    pub cte: Option<String>,
    /// The significant tokens of `before`, so it is tokenized once.
    pub tokens: Vec<Token>,
    pub open_parenthesis: OpenParenthesis,
}

/// Right after `from (` or `join (` with nothing after it either: a subquery or a
/// join group may follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenParenthesis {
    QueryOrTables,
    Other,
}

/// The clause of the select the cursor is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Clause {
    /// Where a statement or a subquery starts.
    QueryStart,
    /// The names of a `with` list.
    CteList,
    SelectList,
    /// After FROM or JOIN.
    From,
    /// After ON or USING.
    JoinCondition,
    Where,
    GroupBy,
    Having,
    OrderBy,
    /// Inside `over (…)` or a WINDOW clause.
    Window,
    Limit,
}

/// What can be written at the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    /// A table, a column, an expression.
    Name,
    /// A name being made up: an alias, a CTE.
    NewName,
    /// After a finished operand: only words that continue the statement.
    Continuation,
}

/// The text after the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Remainder<'a> {
    /// Typing top to bottom: nothing is known after the cursor.
    Absent,
    Present(&'a str),
}

/// Parses the statement around `cursor` (a byte offset in `sql`) with the marker in
/// place of the word being typed.
pub fn parse_with_cursor_marker(sql: &str, cursor: usize) -> MarkedParse {
    let cursor = floor_char_boundary(sql, cursor.min(sql.len()));
    let before_cursor = &sql[..cursor];
    let Some(all_before) = locate_tokens(before_cursor) else {
        return MarkedParse::NothingHere(describe_unfinished(before_cursor));
    };
    if let Some(inert) = find_inert_end(&all_before, cursor) {
        return MarkedParse::NothingHere(inert);
    }
    let typed = locate_typed_word(&all_before, cursor);
    let statement_start = all_before
        .iter()
        .rposition(|located| located.token == Token::SemiColon)
        .map_or(0, |position| all_before[position].span.end);
    let before = &sql[statement_start..typed.start];
    let tokens = keep_significant(all_before, statement_start, typed.start);
    // At the start of a word the user inserts before it; inside one, replaces it.
    let word_end = match typed.is_empty() {
        true => cursor,
        false => extend_word(sql, cursor),
    };
    let after = isolate_statement_end(&sql[word_end..]);
    let shortened = shorten_to_enclosing_cte(&tokens, after);
    let remainder = match shortened.as_deref().unwrap_or(after) {
        after if after.trim().is_empty() => Remainder::Absent,
        after => Remainder::Present(after),
    };
    let place = CursorPlace {
        typed,
        qualifier: read_qualifier(&tokens),
        clause: locate_clause(&tokens),
        slot: locate_slot(&tokens),
        before: before.to_string(),
        call: find_open_call(&tokens),
        cte: find_enclosing_cte(&tokens),
        tokens: tokens.iter().map(|located| located.token.clone()).collect(),
        open_parenthesis: locate_open_parenthesis(&tokens, remainder),
    };
    parse_marked_attempts(before, &tokens, remainder, place)
}

/// `name as (` or `name (a, b) as (` of the innermost open parenthesis that has one.
fn find_enclosing_cte(tokens: &[LocatedToken]) -> Option<String> {
    let mut open: Vec<usize> = Vec::new();
    for (position, located) in tokens.iter().enumerate() {
        match located.token {
            Token::LParen => open.push(position),
            Token::RParen => {
                open.pop();
            }
            _ => {}
        }
    }
    open.iter().rev().find_map(|&position| {
        let before = position.checked_sub(1)?;
        if keyword_of(&tokens[before].token) != Keyword::AS {
            return None;
        }
        let mut name_at = before.checked_sub(1)?;
        if tokens[name_at].token == Token::RParen {
            name_at = tokens[..name_at]
                .iter()
                .rposition(|located| located.token == Token::LParen)?
                .checked_sub(1)?;
        }
        match &tokens[name_at].token {
            Token::Word(word) => Some(word.value.clone()),
            _ => None,
        }
    })
}

/// Inside a CTE of the statement's `with` list, what follows that CTE can be neither
/// seen nor needed: the text after the cursor ends with the CTE and `select 1`.
fn shorten_to_enclosing_cte(before: &[LocatedToken], after: &str) -> Option<String> {
    let starts_with_with = before
        .first()
        .is_some_and(|located| keyword_of(&located.token) == Keyword::WITH);
    if !starts_with_with {
        return None;
    }
    let mut depth = 0usize;
    for located in before {
        match located.token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            _ if depth == 0 && keyword_of(&located.token) == Keyword::SELECT => {
                return None;
            }
            _ => {}
        }
    }
    if depth == 0 {
        return None;
    }
    for located in locate_tokens(after)? {
        match located.token {
            Token::LParen => depth += 1,
            Token::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(format!("{} select 1", &after[..located.span.end]));
                }
            }
            _ => {}
        }
    }
    None
}

fn floor_char_boundary(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The text before the cursor does not tokenize: a string, a quoted name or a comment
/// is still open.
fn describe_unfinished(before: &str) -> Inert {
    let opened_comment = before.rfind("/*").is_some_and(|start| {
        !before[start..].contains("*/")
            && before[..start].matches('\'').count().is_multiple_of(2)
    });
    match opened_comment {
        true => Inert::Comment,
        false => Inert::String,
    }
}

/// A comment or a number that ends at the cursor is still being typed.
fn find_inert_end(tokens: &[LocatedToken], cursor: usize) -> Option<Inert> {
    use sqlparser::tokenizer::Whitespace;
    let last = tokens
        .iter()
        .rev()
        .find(|located| located.token != Token::EOF)?;
    if last.span.end != cursor {
        return None;
    }
    match &last.token {
        Token::Whitespace(Whitespace::SingleLineComment { .. }) => Some(Inert::Comment),
        Token::Number(..) => Some(Inert::Number),
        _ => None,
    }
}

/// The word that ends at the cursor; empty at the cursor when there is none.
fn locate_typed_word(tokens: &[LocatedToken], cursor: usize) -> TextSpan {
    let last = tokens
        .iter()
        .rev()
        .find(|located| located.token != Token::EOF);
    match last {
        Some(LocatedToken {
            token: Token::Word(word),
            span,
        }) if span.end == cursor && word.quote_style.is_none() => *span,
        _ => TextSpan::new(cursor, cursor),
    }
}

/// Past the letters of the word the cursor is in.
fn extend_word(sql: &str, cursor: usize) -> usize {
    let rest = &sql[cursor..];
    let length = rest
        .char_indices()
        .find(|(_, character)| !(character.is_alphanumeric() || *character == '_'))
        .map_or(rest.len(), |(at, _)| at);
    cursor + length
}

/// Significant tokens from `start` up to `end`, positions relative to `start`.
fn keep_significant(
    tokens: Vec<LocatedToken>,
    start: usize,
    end: usize,
) -> Vec<LocatedToken> {
    tokens
        .into_iter()
        .filter(|located| located.span.start >= start && located.span.end <= end)
        .filter(|located| !matches!(located.token, Token::Whitespace(_) | Token::EOF))
        .map(|located| LocatedToken {
            token: located.token,
            span: TextSpan::new(located.span.start - start, located.span.end - start),
        })
        .collect()
}

/// Up to the first `;`; the rest of the text when it does not tokenize.
fn isolate_statement_end(text: &str) -> &str {
    let Some(tokens) = locate_tokens(text) else {
        return text;
    };
    let end = tokens
        .iter()
        .find(|located| located.token == Token::SemiColon)
        .map_or(text.len(), |located| located.span.start);
    &text[..end]
}

fn keyword_of(token: &Token) -> Keyword {
    match token {
        Token::Word(word) if word.quote_style.is_none() => word.keyword,
        _ => Keyword::NoKeyword,
    }
}

fn read_qualifier(tokens: &[LocatedToken]) -> Vec<String> {
    let mut parts = Vec::new();
    let mut position = tokens.len();
    while position >= 2
        && tokens[position - 1].token == Token::Period
        && let Token::Word(word) = &tokens[position - 2].token
    {
        parts.insert(0, word.value.clone());
        position -= 2;
    }
    parts
}

/// What a parenthesis the cursor is in holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bracket {
    /// A subquery or a CTE body: clause words inside are its own.
    Query,
    /// `over (…)` or `window w as (…)`.
    Window,
    /// A query about to start: `as (`, `from (`, `exists (` with nothing in it yet.
    QueryToCome,
    /// Where a table is expected (after `from`, `join`, a comma of a FROM list or
    /// another such parenthesis) and no query starts: `join` and `on` inside are the
    /// clause words they are outside.
    JoinGroup,
    /// A call or a list: its words (`trim(x from y)`, `substring(x for 3)`) are the
    /// call's own; the clause is the one the call sits in.
    Call,
}

/// The innermost parenthesis still open before `end`.
fn find_open_paren(tokens: &[LocatedToken], end: usize) -> Option<usize> {
    let mut depth = 0usize;
    for position in (0..end).rev() {
        match tokens[position].token {
            Token::RParen => depth += 1,
            Token::LParen if depth > 0 => depth -= 1,
            Token::LParen => return Some(position),
            _ => {}
        }
    }
    None
}

fn classify_bracket(tokens: &[LocatedToken], open: usize, end: usize) -> Bracket {
    let opens_query = tokens.get(open + 1).is_some_and(|next| {
        open + 1 < end
            && matches!(keyword_of(&next.token), Keyword::SELECT | Keyword::WITH)
    });
    let previous = open
        .checked_sub(1)
        .map_or(Keyword::NoKeyword, |at| keyword_of(&tokens[at].token));
    let empty = open + 1 == end;
    let previous_token = open.checked_sub(1).map(|at| &tokens[at].token);
    match previous {
        _ if opens_query => Bracket::Query,
        Keyword::OVER => Bracket::Window,
        Keyword::AS if !empty => Bracket::Window,
        Keyword::AS | Keyword::EXISTS | Keyword::LATERAL if empty => {
            Bracket::QueryToCome
        }
        Keyword::FROM | Keyword::JOIN | Keyword::STRAIGHT_JOIN => Bracket::JoinGroup,
        _ => match previous_token {
            Some(Token::Comma) if read_clause(&tokens[..open]) == Clause::From => {
                Bracket::JoinGroup
            }
            Some(Token::LParen)
                if classify_bracket(tokens, open - 1, end) == Bracket::JoinGroup =>
            {
                Bracket::JoinGroup
            }
            _ => Bracket::Call,
        },
    }
}

/// The brackets around the cursor, innermost first, up to the query level it is in.
fn gather_brackets(tokens: &[LocatedToken]) -> Vec<(usize, Bracket)> {
    let mut found = Vec::new();
    let mut end = tokens.len();
    while let Some(open) = find_open_paren(tokens, end) {
        let bracket = classify_bracket(tokens, open, end);
        found.push((open, bracket));
        if bracket != Bracket::Call {
            break;
        }
        end = open;
    }
    found
}

fn locate_open_parenthesis(
    tokens: &[LocatedToken],
    remainder: Remainder,
) -> OpenParenthesis {
    let just_opened = matches!(
        gather_brackets(tokens).first(),
        Some((open, Bracket::JoinGroup)) if open + 1 == tokens.len()
    );
    match (just_opened, remainder) {
        (true, Remainder::Absent) => OpenParenthesis::QueryOrTables,
        _ => OpenParenthesis::Other,
    }
}

/// Out through the calls the cursor is in to the query level, then back to the clause
/// word of that level.
fn locate_clause(tokens: &[LocatedToken]) -> Clause {
    let brackets = gather_brackets(tokens);
    let level_end = brackets.last().map_or(tokens.len(), |(open, _)| *open);
    match brackets.last() {
        Some((_, Bracket::Window)) => return Clause::Window,
        Some((_, Bracket::QueryToCome)) => return Clause::QueryStart,
        Some((open, bracket @ (Bracket::Query | Bracket::JoinGroup))) => {
            let calls = brackets.len() - 1;
            let end = match calls {
                0 => tokens.len(),
                _ => brackets[calls - 1].0,
            };
            return match (bracket, read_clause(&tokens[open + 1..end])) {
                // At the start of a join group a table is written.
                (Bracket::JoinGroup, Clause::QueryStart) => Clause::From,
                (_, clause) => clause,
            };
        }
        _ => {}
    }
    read_clause(&tokens[..level_end])
}

/// The clause word nearest the end of one query level's tokens.
fn read_clause(tokens: &[LocatedToken]) -> Clause {
    let keyword_at = |at: Option<usize>| {
        at.map_or(Keyword::NoKeyword, |at| keyword_of(&tokens[at].token))
    };
    let mut depth = 0usize;
    for position in (0..tokens.len()).rev() {
        let token = &tokens[position].token;
        let previous = keyword_at(position.checked_sub(1));
        match token {
            Token::RParen => depth += 1,
            Token::LParen => depth = depth.saturating_sub(1),
            Token::Word(_) if depth == 0 => {
                let before_previous = keyword_at(position.checked_sub(2));
                let clause = match keyword_of(token) {
                    Keyword::SELECT => Some(Clause::SelectList),
                    // Not `is [not] distinct from`.
                    Keyword::FROM
                        if !(previous == Keyword::DISTINCT
                            && matches!(
                                before_previous,
                                Keyword::IS | Keyword::NOT
                            )) =>
                    {
                        Some(Clause::From)
                    }
                    Keyword::JOIN | Keyword::STRAIGHT_JOIN => Some(Clause::From),
                    Keyword::ON | Keyword::USING => Some(Clause::JoinCondition),
                    Keyword::WHERE | Keyword::QUALIFY => Some(Clause::Where),
                    Keyword::BY => match previous {
                        Keyword::GROUP => Some(Clause::GroupBy),
                        Keyword::ORDER => Some(Clause::OrderBy),
                        Keyword::PARTITION => Some(Clause::Window),
                        _ => None,
                    },
                    Keyword::HAVING => Some(Clause::Having),
                    Keyword::LIMIT | Keyword::OFFSET => Some(Clause::Limit),
                    Keyword::WINDOW => Some(Clause::Window),
                    Keyword::UNION
                    | Keyword::EXCEPT
                    | Keyword::INTERSECT
                    | Keyword::MINUS => Some(Clause::QueryStart),
                    Keyword::WITH => Some(Clause::CteList),
                    _ => None,
                };
                if let Some(clause) = clause {
                    return clause;
                }
            }
            _ => {}
        }
    }
    Clause::QueryStart
}

/// Inside a call, these words of its own syntax are followed by a value.
const CALL_WORDS: &[Keyword] = &[
    Keyword::FROM,
    Keyword::FOR,
    Keyword::IN,
    Keyword::USING,
    Keyword::SEPARATOR,
    Keyword::BY,
];

/// After these words a name can be written.
const NAME_BEFORE: &[Keyword] = &[
    Keyword::SELECT,
    Keyword::FROM,
    Keyword::JOIN,
    Keyword::STRAIGHT_JOIN,
    Keyword::ON,
    Keyword::WHERE,
    Keyword::QUALIFY,
    Keyword::AND,
    Keyword::OR,
    Keyword::XOR,
    Keyword::NOT,
    Keyword::BY,
    Keyword::HAVING,
    Keyword::CASE,
    Keyword::WHEN,
    Keyword::THEN,
    Keyword::ELSE,
    Keyword::LIKE,
    Keyword::ILIKE,
    Keyword::RLIKE,
    Keyword::REGEXP,
    Keyword::BETWEEN,
    Keyword::DISTINCT,
    Keyword::ALL,
    Keyword::INTERVAL,
    Keyword::DIV,
    Keyword::MOD,
    Keyword::ESCAPE,
    Keyword::ANY,
    Keyword::SOME,
    Keyword::RETURN,
    Keyword::LIMIT,
    Keyword::OFFSET,
];

/// After these a new name is made up.
const NEW_NAME_BEFORE: &[Keyword] = &[Keyword::AS, Keyword::WITH, Keyword::RECURSIVE];

fn locate_slot(tokens: &[LocatedToken]) -> Slot {
    let qualifier_parts = read_qualifier(tokens).len();
    if qualifier_parts > 0 {
        return Slot::Name;
    }
    let Some(last) = tokens.last() else {
        return Slot::Name;
    };
    let in_call = matches!(gather_brackets(tokens).first(), Some((_, Bracket::Call)));
    if in_call && CALL_WORDS.contains(&keyword_of(&last.token)) {
        return Slot::Name;
    }
    let previous = tokens.len().checked_sub(2).map(|at| &tokens[at].token);
    match &last.token {
        Token::Word(word) if word.quote_style.is_some() => Slot::Continuation,
        Token::Word(word) if NEW_NAME_BEFORE.contains(&word.keyword) => {
            // `cast(x as ▮`: a type, not a name; nothing is offered either way.
            Slot::NewName
        }
        Token::Word(word) if NAME_BEFORE.contains(&word.keyword) => Slot::Name,
        Token::Word(_) => Slot::Continuation,
        Token::Comma => match is_in_cte_list(tokens) {
            true => Slot::NewName,
            false => Slot::Name,
        },
        Token::Mul => match previous {
            None | Some(Token::Comma | Token::Period | Token::LParen) => {
                Slot::Continuation
            }
            Some(token) if keyword_of(token) == Keyword::SELECT => Slot::Continuation,
            _ => Slot::Name,
        },
        Token::Number(..)
        | Token::SingleQuotedString(_)
        | Token::DoubleQuotedString(_)
        | Token::NationalStringLiteral(_)
        | Token::HexStringLiteral(_)
        | Token::RParen
        | Token::Placeholder(_) => Slot::Continuation,
        _ => Slot::Name,
    }
}

/// A comma between CTEs: the `with` list at depth 0, no select since.
fn is_in_cte_list(tokens: &[LocatedToken]) -> bool {
    let mut depth = 0usize;
    for located in tokens.iter().rev() {
        match located.token {
            Token::RParen => depth += 1,
            Token::LParen if depth > 0 => depth -= 1,
            Token::LParen => return false,
            _ if depth > 0 => {}
            _ => match keyword_of(&located.token) {
                Keyword::WITH => return true,
                Keyword::SELECT | Keyword::FROM | Keyword::BY => return false,
                _ => {}
            },
        }
    }
    false
}

fn parse_marked_attempts(
    before: &str,
    tokens: &[LocatedToken],
    remainder: Remainder,
    place: CursorPlace,
) -> MarkedParse {
    let qualifier_start = find_qualifier_start(tokens, before.len());
    let cut = find_expression_start(tokens, qualifier_start).map(|cut_at| {
        let head = format!("{} {}", &before[..cut_at], &before[qualifier_start..]);
        let kept: Vec<LocatedToken> = tokens
            .iter()
            .filter(|located| located.span.end <= cut_at)
            .cloned()
            .collect();
        (head, kept)
    });

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Step {
        AtOnce,
        AfterCut,
    }
    let close_all = close_open_constructs(tokens);
    let mut attempts: Vec<(Step, String, String)> = Vec::new();
    match remainder {
        Remainder::Present(after) => {
            attempts.push((Step::AtOnce, before.into(), after.into()))
        }
        Remainder::Absent => {
            attempts.push((Step::AtOnce, before.into(), close_all.clone()))
        }
    }
    if let Some((head, kept)) = &cut {
        let tail = match remainder {
            Remainder::Present(after) => after.to_string(),
            Remainder::Absent => close_open_constructs(kept),
        };
        attempts.push((Step::AfterCut, head.clone(), tail));
    }
    // A new item typed in front of an existing one, which still lacks its comma.
    let joiner = match place.clause {
        Clause::SelectList | Clause::GroupBy | Clause::OrderBy | Clause::Window => ",",
        Clause::Where | Clause::Having | Clause::JoinCondition => " and",
        _ => "",
    };
    if let Remainder::Present(after) = remainder
        && place.slot == Slot::Name
        && !joiner.is_empty()
    {
        attempts.push((Step::AfterCut, before.into(), format!("{joiner} {after}")));
    }
    if let Remainder::Present(_) = remainder {
        attempts.push((Step::AfterCut, before.into(), close_all));
        if let Some((head, kept)) = &cut {
            attempts.push((Step::AfterCut, head.clone(), close_open_constructs(kept)));
        }
    }

    for (step, head, tail) in attempts {
        if let Some((parsed, marker)) = parse_marked(&head, &tail) {
            let statement = MarkedStatement {
                parsed,
                marker,
                place: place.clone(),
            };
            return match step {
                Step::AtOnce => MarkedParse::Parsed(statement),
                Step::AfterCut => MarkedParse::ParsedAfterCut(statement),
            };
        }
    }

    let after_tokens = match remainder {
        Remainder::Present(after) => locate_tokens(after)
            .map(|located| keep_significant(located, 0, after.len())),
        Remainder::Absent => None,
    };
    let (tables, ctes) = scan_enclosing_select(tokens, after_tokens.as_deref());
    MarkedParse::Unreadable(ScannedStatement {
        tables,
        ctes,
        place,
    })
}

fn parse_marked(head: &str, tail: &str) -> Option<(ParsedSql, TextSpan)> {
    let glued =
        tail.starts_with(|next: char| next.is_alphanumeric() || "_`'".contains(next));
    let gap = match glued {
        true => " ",
        false => "",
    };
    let text = format!("{head}{CURSOR_MARKER}{gap}{tail}");
    let marker = TextSpan::new(head.len(), head.len() + CURSOR_MARKER.len());
    let parsed = crate::parse_statements(&text);
    let one_query = parsed.problems.is_empty()
        && parsed.statements.len() == 1
        && find_model_query(&parsed).is_some();
    one_query.then_some((parsed, marker))
}

/// Where a trailing `a.` or `a.b.` starts; `end` when there is none.
fn find_qualifier_start(tokens: &[LocatedToken], end: usize) -> usize {
    let mut start = end;
    let mut position = tokens.len();
    while position >= 2
        && tokens[position - 1].token == Token::Period
        && matches!(tokens[position - 2].token, Token::Word(_))
    {
        start = tokens[position - 2].span.start;
        position -= 2;
    }
    start
}

const BOUNDARY_KEYWORDS: &[Keyword] = &[
    Keyword::SELECT,
    Keyword::DISTINCT,
    Keyword::FROM,
    Keyword::JOIN,
    Keyword::ON,
    Keyword::USING,
    Keyword::WHERE,
    Keyword::AND,
    Keyword::OR,
    Keyword::BY,
    Keyword::HAVING,
    Keyword::CASE,
    Keyword::WHEN,
    Keyword::THEN,
    Keyword::ELSE,
];

/// The end of the token that starts the expression around the cursor; `None` when
/// the expression is empty so far (a cut would change nothing).
fn find_expression_start(tokens: &[LocatedToken], cursor: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut first = true;
    for located in tokens.iter().rev() {
        if located.span.start >= cursor {
            continue;
        }
        let boundary = match &located.token {
            Token::RParen => {
                depth += 1;
                false
            }
            Token::LParen if depth > 0 => {
                depth -= 1;
                false
            }
            Token::LParen => true,
            Token::Comma => depth == 0,
            Token::Word(word) => {
                depth == 0 && BOUNDARY_KEYWORDS.contains(&word.keyword)
            }
            _ => false,
        };
        if boundary {
            return (!first).then_some(located.span.end);
        }
        first = false;
    }
    None
}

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
pub(crate) struct OpenConstructs {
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
    pub(crate) fn update(&mut self, token: &Token) {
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
    pub(crate) fn describe_closing(&self) -> String {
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

fn close_open_constructs(tokens: &[LocatedToken]) -> String {
    let mut open = OpenConstructs::default();
    for located in tokens {
        open.update(&located.token);
    }
    open.describe_closing()
}

const TABLE_STOP_KEYWORDS: &[Keyword] = &[
    Keyword::WHERE,
    Keyword::JOIN,
    Keyword::ON,
    Keyword::USING,
    Keyword::LEFT,
    Keyword::RIGHT,
    Keyword::INNER,
    Keyword::OUTER,
    Keyword::CROSS,
    Keyword::FULL,
    Keyword::NATURAL,
    Keyword::STRAIGHT_JOIN,
    Keyword::GROUP,
    Keyword::ORDER,
    Keyword::HAVING,
    Keyword::LIMIT,
    Keyword::UNION,
    Keyword::EXCEPT,
    Keyword::INTERSECT,
    Keyword::MINUS,
    Keyword::WINDOW,
    Keyword::OPTION,
];

const FROM_END_KEYWORDS: &[Keyword] = &[
    Keyword::WHERE,
    Keyword::GROUP,
    Keyword::ORDER,
    Keyword::HAVING,
    Keyword::LIMIT,
    Keyword::UNION,
    Keyword::EXCEPT,
    Keyword::INTERSECT,
    Keyword::MINUS,
    Keyword::SELECT,
    Keyword::ON,
    Keyword::USING,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanClause {
    From,
    Elsewhere,
}

/// The tables of the innermost select around the cursor (its FROM and JOINs), and the
/// CTEs of the statement's `with` list.
fn scan_enclosing_select(
    before: &[LocatedToken],
    after: Option<&[LocatedToken]>,
) -> (Vec<ScannedTable>, Vec<String>) {
    let mut open_parens: Vec<usize> = Vec::new();
    for (position, located) in before.iter().enumerate() {
        match located.token {
            Token::LParen => open_parens.push(position),
            Token::RParen => {
                open_parens.pop();
            }
            _ => {}
        }
    }
    let starts_query = |position: usize| {
        before.get(position + 1).is_some_and(|located| {
            matches!(keyword_of(&located.token), Keyword::SELECT | Keyword::WITH)
        })
    };
    let level_start = open_parens
        .iter()
        .rev()
        .find(|&&position| starts_query(position))
        .map_or(0, |position| position + 1);

    let mut level: Vec<&Token> = before[level_start..]
        .iter()
        .map(|located| &located.token)
        .collect();
    let mut depth = before[level_start..]
        .iter()
        .map(|located| match located.token {
            Token::LParen => 1,
            Token::RParen => -1,
            _ => 0,
        })
        .sum::<i64>();
    for located in after.unwrap_or_default() {
        match located.token {
            Token::LParen => depth += 1,
            Token::RParen => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            break;
        }
        level.push(&located.token);
    }
    (scan_tables(&level), scan_ctes(before))
}

fn scan_tables(level: &[&Token]) -> Vec<ScannedTable> {
    let mut tables = Vec::new();
    let mut clause = ScanClause::Elsewhere;
    let mut position = 0;
    while position < level.len() {
        let token = level[position];
        position += 1;
        let reads_table = match token {
            Token::LParen => {
                position = skip_group(level, position);
                false
            }
            Token::Word(word) if word.keyword == Keyword::FROM => {
                clause = ScanClause::From;
                true
            }
            Token::Word(word) if word.keyword == Keyword::JOIN => true,
            Token::Word(word) if FROM_END_KEYWORDS.contains(&word.keyword) => {
                clause = ScanClause::Elsewhere;
                false
            }
            Token::Comma => clause == ScanClause::From,
            _ => false,
        };
        if reads_table {
            let (table, next) = read_table(level, position);
            position = next;
            tables.extend(table);
        }
    }
    tables
}

fn read_table(level: &[&Token], mut position: usize) -> (Option<ScannedTable>, usize) {
    let mut name = Vec::new();
    match level.get(position) {
        Some(Token::LParen) => position = skip_group(level, position + 1),
        Some(Token::Word(word)) if word.value != CURSOR_MARKER => {
            while let Some(Token::Word(word)) = level.get(position) {
                name.push(word.value.clone());
                position += 1;
                match (level.get(position), level.get(position + 1)) {
                    (Some(Token::Period), Some(Token::Word(_))) => position += 1,
                    _ => break,
                }
            }
        }
        _ => return (None, position),
    }
    let mut alias = None;
    let after_as = matches!(level.get(position), Some(Token::Word(word)) if word.keyword == Keyword::AS);
    if after_as {
        position += 1;
    }
    if let Some(Token::Word(word)) = level.get(position) {
        let is_alias = after_as
            || word.quote_style.is_some()
            || !TABLE_STOP_KEYWORDS.contains(&word.keyword);
        if is_alias {
            alias = Some(word.value.clone());
            position += 1;
        }
    }
    (Some(ScannedTable { name, alias }), position)
}

/// From just inside an open parenthesis to just past its close.
fn skip_group(level: &[&Token], mut position: usize) -> usize {
    let mut depth = 1;
    while position < level.len() && depth > 0 {
        match level[position] {
            Token::LParen => depth += 1,
            Token::RParen => depth -= 1,
            _ => {}
        }
        position += 1;
    }
    position
}

fn scan_ctes(statement: &[LocatedToken]) -> Vec<String> {
    let tokens: Vec<&Token> = statement.iter().map(|located| &located.token).collect();
    let is_keyword = |token: Option<&&Token>, keyword: Keyword| {
        token.is_some_and(|token| keyword_of(token) == keyword)
    };
    if !is_keyword(tokens.first(), Keyword::WITH) {
        return Vec::new();
    }
    let mut position = 1;
    if is_keyword(tokens.get(position), Keyword::RECURSIVE) {
        position += 1;
    }
    let mut ctes = Vec::new();
    while let Some(Token::Word(name)) = tokens.get(position) {
        ctes.push(name.value.clone());
        position += 1;
        if tokens.get(position) == Some(&&Token::LParen) {
            position = skip_group(&tokens, position + 1);
        }
        if !is_keyword(tokens.get(position), Keyword::AS) {
            break;
        }
        position += 1;
        if tokens.get(position) != Some(&&Token::LParen) {
            break;
        }
        position = skip_group(&tokens, position + 1);
        if tokens.get(position) != Some(&&Token::Comma) {
            break;
        }
        position += 1;
    }
    ctes
}

/// A function call whose parentheses the cursor is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCall {
    /// As written, the last part of a dotted name.
    pub name: String,
    /// Commas before the cursor at the call's own level.
    pub argument: usize,
}

/// Parentheses that belong to syntax, not to a call.
const NOT_CALLS: &[Keyword] = &[
    Keyword::OVER,
    Keyword::IN,
    Keyword::EXISTS,
    Keyword::VALUES,
    Keyword::USING,
    Keyword::AS,
    Keyword::FROM,
    Keyword::JOIN,
    Keyword::ON,
    Keyword::WHERE,
    Keyword::AND,
    Keyword::OR,
    Keyword::NOT,
    Keyword::SELECT,
    Keyword::BY,
    Keyword::WINDOW,
    Keyword::WITHIN,
    Keyword::FILTER,
    Keyword::WHEN,
    Keyword::THEN,
    Keyword::ELSE,
];

/// The innermost call around the end of `before` (the text up to the cursor).
pub fn locate_open_call(before: &str) -> Option<OpenCall> {
    let tokens: Vec<LocatedToken> = locate_tokens(before)?
        .into_iter()
        .filter(|located| !matches!(located.token, Token::Whitespace(_) | Token::EOF))
        .collect();
    find_open_call(&tokens)
}

fn find_open_call(tokens: &[LocatedToken]) -> Option<OpenCall> {
    let mut depth = 0usize;
    let mut commas = 0usize;
    for position in (0..tokens.len()).rev() {
        match &tokens[position].token {
            Token::RParen => depth += 1,
            Token::LParen if depth > 0 => depth -= 1,
            Token::LParen => {
                let name = match position.checked_sub(1).map(|at| &tokens[at].token) {
                    Some(Token::Word(word))
                        if word.quote_style.is_none()
                            && !NOT_CALLS.contains(&word.keyword) =>
                    {
                        word.value.clone()
                    }
                    _ => {
                        commas = 0;
                        continue;
                    }
                };
                return Some(OpenCall {
                    name,
                    argument: commas,
                });
            }
            Token::Comma if depth == 0 => commas += 1,
            Token::Word(word)
                if depth == 0
                    && matches!(
                        word.keyword,
                        Keyword::SELECT | Keyword::FROM | Keyword::WHERE
                    ) =>
            {
                return None;
            }
            _ => {}
        }
    }
    None
}
