//! SingleStore SQL text to statements with byte spans, plus position maths.

mod text;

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
    ParsedSql {
        text: SqlText::new(sql),
        statements: Vec::new(),
        problems: Vec::new(),
    } // dummy
}

/// The model's query: the last query statement, after any `sql_header` statements.
pub fn find_model_query(parsed: &ParsedSql) -> Option<&Query> {
    let _ = parsed;
    None // dummy
}
