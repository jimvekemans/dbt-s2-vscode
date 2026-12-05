//! Half-typed SQL to one parsed statement with a marker name at the cursor, or else
//! the tables the tokens around the cursor name.

use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{LocatedToken, ParsedSql, TextSpan, find_model_query, locate_tokens};

pub const CURSOR_MARKER: &str = "s2_cursor_marker";

/// The text after the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remainder<'a> {
    /// Typing top to bottom: nothing is known after the cursor.
    Absent,
    Present(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkerStep {
    AtOnce,
    AfterCut,
    TokenScan,
    Never,
}

#[derive(Debug, Clone)]
pub struct MarkedStatement {
    /// One query statement.
    pub parsed: ParsedSql,
    /// The marker in `parsed.text`.
    pub marker: TextSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedTable {
    /// Name parts without quotes; empty for a derived table.
    pub name: Vec<String>,
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScannedScope {
    pub tables: Vec<ScannedTable>,
    pub ctes: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum MarkerOutcome {
    Parsed {
        step: MarkerStep,
        statement: MarkedStatement,
    },
    Scanned(ScannedScope),
    Never,
}

impl MarkerOutcome {
    pub fn step(&self) -> MarkerStep {
        match self {
            MarkerOutcome::Parsed { step, .. } => *step,
            MarkerOutcome::Scanned(_) => MarkerStep::TokenScan,
            MarkerOutcome::Never => MarkerStep::Never,
        }
    }
}

/// `before` ends at the cursor. Tries the marker at once (closing what is open when
/// nothing follows), then with the unfinished expression cut, then scans tokens.
pub fn parse_with_cursor_marker(before: &str, remainder: Remainder) -> MarkerOutcome {
    let Some(all_before) = locate_tokens(before) else {
        return MarkerOutcome::Never;
    };
    let start = all_before
        .iter()
        .rposition(|located| located.token == Token::SemiColon)
        .map_or(0, |position| all_before[position].span.end);
    let before = &before[start..];
    let tokens = keep_significant(all_before, start);
    let after = match remainder {
        Remainder::Absent => None,
        Remainder::Present(text) => Some(isolate_statement_end(text)),
    };

    let qualifier_start = find_qualifier_start(&tokens, before.len());
    let cut = find_expression_start(&tokens, qualifier_start).map(|cut_at| {
        let head = format!("{} {}", &before[..cut_at], &before[qualifier_start..]);
        let kept: Vec<LocatedToken> = tokens
            .iter()
            .filter(|located| located.span.end <= cut_at)
            .cloned()
            .collect();
        (head, kept)
    });

    let mut attempts: Vec<(MarkerStep, String, String)> = Vec::new();
    let close_all = close_open_constructs(&tokens);
    match after {
        Some(after) => attempts.push((MarkerStep::AtOnce, before.into(), after.into())),
        None => attempts.push((MarkerStep::AtOnce, before.into(), close_all.clone())),
    }
    if let Some((head, kept)) = &cut {
        let tail = match after {
            Some(after) => after.to_string(),
            None => close_open_constructs(kept),
        };
        attempts.push((MarkerStep::AfterCut, head.clone(), tail));
    }
    if after.is_some() {
        attempts.push((MarkerStep::AfterCut, before.into(), close_all));
        if let Some((head, kept)) = &cut {
            let tail = close_open_constructs(kept);
            attempts.push((MarkerStep::AfterCut, head.clone(), tail));
        }
    }

    for (step, head, tail) in attempts {
        if let Some(statement) = parse_marked(&head, &tail) {
            return MarkerOutcome::Parsed { step, statement };
        }
    }

    let after_tokens = after
        .and_then(locate_tokens)
        .map(|located| keep_significant(located, 0));
    let scope = scan_enclosing_scope(&tokens, after_tokens.as_deref());
    match scope.tables.is_empty() && scope.ctes.is_empty() {
        true => MarkerOutcome::Never,
        false => MarkerOutcome::Scanned(scope),
    }
}

fn parse_marked(head: &str, tail: &str) -> Option<MarkedStatement> {
    let text = format!("{head}{CURSOR_MARKER}{tail}");
    let marker = TextSpan::new(head.len(), head.len() + CURSOR_MARKER.len());
    let parsed = s2_sql::parse_statements(&text);
    let one_query = parsed.problems.is_empty()
        && parsed.statements.len() == 1
        && find_model_query(&parsed).is_some();
    one_query.then_some(MarkedStatement { parsed, marker })
}

fn keep_significant(tokens: Vec<LocatedToken>, start: usize) -> Vec<LocatedToken> {
    tokens
        .into_iter()
        .filter(|located| located.span.start >= start)
        .filter(|located| !matches!(located.token, Token::Whitespace(_) | Token::EOF))
        .map(|located| LocatedToken {
            token: located.token,
            span: TextSpan::new(located.span.start - start, located.span.end - start),
        })
        .collect()
}

/// Up to the first `;`, the rest of the text when it does not tokenize.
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
enum Clause {
    From,
    Elsewhere,
}

/// The tables of the innermost query level around the cursor (its FROM and JOINs),
/// and the CTEs of the statement's `with` list.
fn scan_enclosing_scope(
    before: &[LocatedToken],
    after: Option<&[LocatedToken]>,
) -> ScannedScope {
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
        matches!(
            before.get(position + 1).map(|located| &located.token),
            Some(Token::Word(word)) if matches!(word.keyword, Keyword::SELECT | Keyword::WITH)
        )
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
    ScannedScope {
        tables: scan_tables(&level),
        ctes: scan_ctes(before),
    }
}

fn scan_tables(level: &[&Token]) -> Vec<ScannedTable> {
    let mut tables = Vec::new();
    let mut clause = Clause::Elsewhere;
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
                clause = Clause::From;
                true
            }
            Token::Word(word) if word.keyword == Keyword::JOIN => true,
            Token::Word(word) if FROM_END_KEYWORDS.contains(&word.keyword) => {
                clause = Clause::Elsewhere;
                false
            }
            Token::Comma => clause == Clause::From,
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
        Some(Token::Word(_)) => {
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
    let is_keyword = |token: Option<&&Token>, keyword: Keyword| matches!(token, Some(Token::Word(word)) if word.keyword == keyword);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn marked_text(outcome: &MarkerOutcome) -> String {
        match outcome {
            MarkerOutcome::Parsed { statement, .. } => {
                statement.parsed.text.as_str().to_string()
            }
            other => panic!("not parsed: {other:?}"),
        }
    }

    #[test]
    fn forward_select_list_parses_at_once() {
        let outcome = parse_with_cursor_marker("select a, ", Remainder::Absent);
        assert_eq!(outcome.step(), MarkerStep::AtOnce);
        assert_eq!(marked_text(&outcome), format!("select a, {CURSOR_MARKER}"));
    }

    #[test]
    fn forward_closes_parentheses_case_and_cast() {
        let outcome = parse_with_cursor_marker(
            "select coalesce(a, case when b > 0 then cast(",
            Remainder::Absent,
        );
        assert_eq!(outcome.step(), MarkerStep::AtOnce);
        assert_eq!(
            marked_text(&outcome),
            format!(
                "select coalesce(a, case when b > 0 then cast({CURSOR_MARKER} as char) end)"
            )
        );
    }

    #[test]
    fn forward_inside_a_cte_gets_a_final_select() {
        let outcome = parse_with_cursor_marker(
            "with x as (select a from t where ",
            Remainder::Absent,
        );
        assert_eq!(outcome.step(), MarkerStep::AtOnce);
        assert!(marked_text(&outcome).ends_with(") select 1"));
    }

    #[test]
    fn unfinished_between_is_cut() {
        let outcome = parse_with_cursor_marker(
            "select a from t where b = 1 and c between ",
            Remainder::Absent,
        );
        assert_eq!(outcome.step(), MarkerStep::AfterCut);
        assert_eq!(
            marked_text(&outcome),
            format!("select a from t where b = 1 and {CURSOR_MARKER}")
        );
    }

    #[test]
    fn cut_keeps_the_qualifier() {
        let outcome = parse_with_cursor_marker(
            "select a from t as o where o.b between o.",
            Remainder::Absent,
        );
        assert_eq!(outcome.step(), MarkerStep::AfterCut);
        assert!(marked_text(&outcome).ends_with(&format!("where o.{CURSOR_MARKER}")));
    }

    #[test]
    fn in_place_uses_the_text_after_the_cursor() {
        let outcome = parse_with_cursor_marker(
            "select a, ",
            Remainder::Present(" from t where c = 1; select 2"),
        );
        assert_eq!(outcome.step(), MarkerStep::AtOnce);
        assert_eq!(
            marked_text(&outcome),
            format!("select a, {CURSOR_MARKER} from t where c = 1")
        );
    }

    #[test]
    fn only_the_statement_around_the_cursor_is_parsed() {
        let outcome = parse_with_cursor_marker("set x = 1; select ", Remainder::Absent);
        assert_eq!(marked_text(&outcome), format!(" select {CURSOR_MARKER}"));
    }

    #[test]
    fn broken_text_falls_back_to_scanned_tables() {
        let outcome = parse_with_cursor_marker(
            "select a from s.t as x join u on x.a = u.a where b in in (",
            Remainder::Present(") garbage"),
        );
        let MarkerOutcome::Scanned(scope) = outcome else {
            panic!("expected a token scan, got {outcome:?}");
        };
        let names: Vec<(Vec<String>, Option<String>)> = scope
            .tables
            .into_iter()
            .map(|table| (table.name, table.alias))
            .collect();
        assert_eq!(
            names,
            vec![
                (vec!["s".into(), "t".into()], Some("x".into())),
                (vec!["u".into()], None),
            ]
        );
    }

    #[test]
    fn token_scan_reads_the_innermost_query_and_the_ctes() {
        let before = "with c1 as (select 1), c2 (k) as (select 2) select * from a \
                      where k in (select k from b as bb where k in in (";
        let outcome = parse_with_cursor_marker(before, Remainder::Absent);
        let MarkerOutcome::Scanned(scope) = outcome else {
            panic!("expected a token scan, got {outcome:?}");
        };
        assert_eq!(scope.ctes, vec!["c1".to_string(), "c2".to_string()]);
        assert_eq!(scope.tables.len(), 1);
        assert_eq!(scope.tables[0].alias.as_deref(), Some("bb"));
    }

    #[test]
    fn text_that_does_not_tokenize_is_never() {
        let outcome = parse_with_cursor_marker("select 'unclosed", Remainder::Absent);
        assert_eq!(outcome.step(), MarkerStep::Never);
    }
}
