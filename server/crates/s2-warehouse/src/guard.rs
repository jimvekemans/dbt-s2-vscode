//! The guard: the only way to turn user SQL into a [`ReadOnlySql`].

use std::fmt;
use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{Query, Select, SetExpr, Statement, Visit, Visitor};
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{locate_tokens, parse_statements};

use crate::reading::{find_control_character, find_reading_difference};
use crate::statements::StatementKind;

/// SQL that may be sent. Only the guard and the typed builders of this crate create
/// one, so holding one proves it was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlySql {
    text: String,
    kind: StatementKind,
}

impl ReadOnlySql {
    pub(crate) fn new(text: String, kind: StatementKind) -> ReadOnlySql {
        ReadOnlySql { text, kind }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn kind(&self) -> StatementKind {
        self.kind
    }
}

impl fmt::Display for ReadOnlySql {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason {
    ExecutableComment,
    ReadDifferently {
        line: usize,
        column: usize,
        near: String,
    },
    Unreadable {
        parser_message: String,
    },
    Empty,
    SeveralStatements {
        count: usize,
    },
    NotAQuery {
        keyword: String,
    },
    DataChangeInsideQuery {
        keyword: String,
    },
    WritesResult,
    LocksRows {
        clause: String,
    },
    UnsupportedClause {
        clause: String,
    },
}

impl RefusalReason {
    /// The name used in `fixtures/live/guard/attack_list.sql` and in reports.
    pub fn code(&self) -> &'static str {
        match self {
            RefusalReason::ExecutableComment => "executable_comment",
            RefusalReason::ReadDifferently { .. } => "read_differently",
            RefusalReason::Unreadable { .. } => "unreadable",
            RefusalReason::Empty => "empty",
            RefusalReason::SeveralStatements { .. } => "several_statements",
            RefusalReason::NotAQuery { .. } => "not_a_query",
            RefusalReason::DataChangeInsideQuery { .. } => "data_change_inside_query",
            RefusalReason::WritesResult => "writes_result",
            RefusalReason::LocksRows { .. } => "locks_rows",
            RefusalReason::UnsupportedClause { .. } => "unsupported_clause",
        }
    }
}

impl fmt::Display for RefusalReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefusalReason::SeveralStatements { count } => write!(
                f,
                "this is {count} statements. dbt S2 sends one SELECT at a time."
            ),
            RefusalReason::Empty => write!(f, "there is no statement to run."),
            RefusalReason::NotAQuery { keyword } => write!(
                f,
                "this statement starts with {keyword}. dbt S2 only sends SELECT."
            ),
            RefusalReason::DataChangeInsideQuery { keyword } => write!(
                f,
                "this query changes data ({keyword} inside it). dbt S2 only sends SELECT."
            ),
            RefusalReason::WritesResult => write!(
                f,
                "this SELECT writes its result somewhere (INTO). dbt S2 only sends a \
                 SELECT that returns rows."
            ),
            RefusalReason::LocksRows { clause } => {
                write!(
                    f,
                    "this SELECT locks rows ({clause}). dbt S2 does not send it."
                )
            }
            RefusalReason::UnsupportedClause { clause } => {
                write!(f, "this SELECT uses {clause}, which dbt S2 does not send.")
            }
            RefusalReason::ExecutableComment => write!(
                f,
                "this SQL contains /*!, a comment that SingleStore and dbt S2 read \
                 differently."
            ),
            RefusalReason::ReadDifferently { line, column, near } => write!(
                f,
                "SingleStore and dbt S2 read this SQL differently at line {line}, \
                 column {column} (near {near}). dbt S2 does not send it."
            ),
            RefusalReason::Unreadable { parser_message } => {
                write!(f, "dbt S2 could not read this SQL ({parser_message}).")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct NotReadOnly {
    pub reason: RefusalReason,
}

impl From<RefusalReason> for NotReadOnly {
    fn from(reason: RefusalReason) -> Self {
        NotReadOnly { reason }
    }
}

/// One SELECT, nothing that writes, locks or hides code; what is sent is the text of
/// that statement only, without leading or trailing comments and `;`.
pub fn prepare_read_only_statement(sql: &str) -> Result<ReadOnlySql, NotReadOnly> {
    let sent = check_and_cut(sql)?;
    let sent_again = check_and_cut(&sent)?;
    if sent_again != sent {
        return Err(unreadable("its text changes when it is read a second time").into());
    }
    Ok(ReadOnlySql::new(sent, StatementKind::Select))
}

fn check_and_cut(sql: &str) -> Result<String, RefusalReason> {
    // The parser expands `/*! … */` into tokens and the engine ignores it.
    if sql.contains("/*!") {
        return Err(RefusalReason::ExecutableComment);
    }
    if let Some(offset) = find_control_character(sql) {
        return Err(read_differently(sql, offset));
    }
    let parsed = parse_statements(sql);
    match parsed.statements.len() + parsed.problems.len() {
        0 => return Err(RefusalReason::Empty),
        1 => {}
        count => return Err(RefusalReason::SeveralStatements { count }),
    }
    if let Some(problem) = parsed.problems.first() {
        return Err(unreadable(&problem.message));
    }
    if let Some(offset) = find_reading_difference(sql) {
        return Err(read_differently(sql, offset));
    }
    let statement = &parsed.statements[0].statement;
    let Statement::Query(_) = statement else {
        return Err(RefusalReason::NotAQuery {
            keyword: first_keyword(sql),
        });
    };
    if let ControlFlow::Break(reason) = statement.visit(&mut ReadOnlyWalk::default()) {
        return Err(reason);
    }
    cut_statement_text(sql).ok_or_else(|| unreadable("no statement text"))
}

fn unreadable(message: &str) -> RefusalReason {
    RefusalReason::Unreadable {
        parser_message: message.to_string(),
    }
}

fn read_differently(sql: &str, offset: usize) -> RefusalReason {
    let before = &sql[..offset];
    let line_start = before.rfind('\n').map_or(0, |line_end| line_end + 1);
    RefusalReason::ReadDifferently {
        line: before.matches('\n').count() + 1,
        column: before[line_start..].chars().count() + 1,
        near: show_text(&sql[offset..]),
    }
}

/// The next few characters, the invisible ones spelled out.
fn show_text(text: &str) -> String {
    let shown: String = text
        .chars()
        .take(12)
        .map(|character| match character {
            ' ' => " ".to_string(),
            invisible if invisible.is_control() || invisible.is_whitespace() => {
                invisible.escape_default().to_string()
            }
            visible => visible.to_string(),
        })
        .collect();
    match shown.is_empty() {
        true => "the end".to_string(),
        false => shown,
    }
}

/// From the first significant token to the last one before the terminating `;` or
/// the end; comments and whitespace around it are not sent.
fn cut_statement_text(sql: &str) -> Option<String> {
    let tokens = locate_tokens(sql)?;
    let significant: Vec<_> = tokens
        .iter()
        .filter(|located| !is_insignificant(&located.token))
        .collect();
    let first = significant.first()?;
    let last = significant
        .iter()
        .rev()
        .find(|located| !matches!(located.token, Token::SemiColon))?;
    let end = trim_trailing_whitespace(sql, first.span.start, last.span.end);
    Some(sql[first.span.start..end].to_string())
}

fn is_insignificant(token: &Token) -> bool {
    matches!(token, Token::Whitespace(_) | Token::EOF)
}

/// A located token's span runs up to the next token, whitespace included.
fn trim_trailing_whitespace(sql: &str, start: usize, end: usize) -> usize {
    start + sql[start..end].trim_end().len()
}

fn first_keyword(sql: &str) -> String {
    let tokens = locate_tokens(sql).unwrap_or_default();
    tokens
        .iter()
        .find(|located| !is_insignificant(&located.token))
        .map(|located| located.token.to_string().to_uppercase())
        .unwrap_or_default()
}

/// Walks the whole tree: one statement node, every query and select checked.
#[derive(Default)]
struct ReadOnlyWalk {
    statements: usize,
}

impl Visitor for ReadOnlyWalk {
    type Break = RefusalReason;

    fn pre_visit_statement(
        &mut self,
        statement: &Statement,
    ) -> ControlFlow<RefusalReason> {
        self.statements += 1;
        match self.statements {
            1 => ControlFlow::Continue(()),
            _ => ControlFlow::Break(RefusalReason::DataChangeInsideQuery {
                keyword: statement_keyword(statement),
            }),
        }
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<RefusalReason> {
        match check_query(query) {
            Some(reason) => ControlFlow::Break(reason),
            None => ControlFlow::Continue(()),
        }
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<RefusalReason> {
        match select.into {
            Some(_) => ControlFlow::Break(RefusalReason::WritesResult),
            None => ControlFlow::Continue(()),
        }
    }
}

fn check_query(query: &Query) -> Option<RefusalReason> {
    if query.into.is_some() {
        return Some(RefusalReason::WritesResult);
    }
    if let Some(lock) = query.locks.first() {
        return Some(RefusalReason::LocksRows {
            clause: lock.to_string().to_uppercase(),
        });
    }
    if let Some(for_clause) = &query.for_clause {
        let words: Vec<String> = for_clause
            .to_string()
            .split_whitespace()
            .take(2)
            .map(str::to_uppercase)
            .collect();
        return Some(RefusalReason::UnsupportedClause {
            clause: words.join(" "),
        });
    }
    if query.settings.is_some() {
        return Some(unsupported("SETTINGS"));
    }
    if query.format_clause.is_some() {
        return Some(unsupported("FORMAT"));
    }
    if !query.pipe_operators.is_empty() {
        return Some(unsupported("pipe operators (|>)"));
    }
    check_query_body(&query.body)
}

fn unsupported(clause: &str) -> RefusalReason {
    RefusalReason::UnsupportedClause {
        clause: clause.to_string(),
    }
}

/// Only bodies that return rows; nested queries are checked by the walk itself.
fn check_query_body(body: &SetExpr) -> Option<RefusalReason> {
    match body {
        SetExpr::Select(_)
        | SetExpr::Query(_)
        | SetExpr::Values(_)
        | SetExpr::Table(_) => None,
        SetExpr::SetOperation { left, right, .. } => {
            check_query_body(left).or_else(|| check_query_body(right))
        }
        SetExpr::Insert(statement)
        | SetExpr::Update(statement)
        | SetExpr::Delete(statement)
        | SetExpr::Merge(statement) => Some(RefusalReason::DataChangeInsideQuery {
            keyword: statement_keyword(statement),
        }),
    }
}

fn statement_keyword(statement: &Statement) -> String {
    let text = statement.to_string();
    text.split_whitespace()
        .next()
        .unwrap_or_default()
        .to_uppercase()
}
