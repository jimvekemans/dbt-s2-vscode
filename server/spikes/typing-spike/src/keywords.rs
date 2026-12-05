//! Which keywords the parser accepts at the end of a prefix: parse the prefix plus the
//! keyword, then again with the keyword as a quoted name; accepted when the first gets
//! past the keyword and the two outcomes differ.

use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::keywords::{ALL_KEYWORDS, Keyword};
use s2_sql::sqlparser::parser::Parser;
use s2_sql::sqlparser::tokenizer::{Location, Span, Token, TokenWithSpan, Tokenizer};
use s2_sql::{RECURSION_LIMIT, extract_error_location};

use crate::marker::{CURSOR_MARKER, OpenConstructs};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixReduction {
    Whole,
    /// Only the enclosing query; every closed subquery and CTE body before the cursor
    /// becomes `(select 1)`.
    EnclosingQuery,
}

/// Words that start or continue a clause, an operator or an expression; only those the
/// parser knows as keywords are kept.
const CURATED_WORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "group",
    "by",
    "having",
    "order",
    "limit",
    "offset",
    "union",
    "all",
    "distinct",
    "distinctrow",
    "except",
    "intersect",
    "minus",
    "with",
    "recursive",
    "as",
    "on",
    "using",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "outer",
    "cross",
    "natural",
    "straight_join",
    "lateral",
    "and",
    "or",
    "not",
    "xor",
    "is",
    "null",
    "true",
    "false",
    "unknown",
    "in",
    "exists",
    "between",
    "like",
    "ilike",
    "rlike",
    "regexp",
    "escape",
    "case",
    "when",
    "then",
    "else",
    "end",
    "cast",
    "convert",
    "interval",
    "div",
    "mod",
    "asc",
    "desc",
    "nulls",
    "first",
    "last",
    "over",
    "partition",
    "rows",
    "range",
    "unbounded",
    "preceding",
    "following",
    "current",
    "row",
    "window",
    "filter",
    "within",
    "collate",
    "binary",
    "date",
    "time",
    "timestamp",
    "datetime",
    "year",
    "month",
    "day",
    "hour",
    "minute",
    "second",
    "week",
    "quarter",
    "microsecond",
    "extract",
    "substring",
    "trim",
    "position",
    "leading",
    "trailing",
    "both",
    "for",
    "any",
    "some",
    "sounds",
    "match",
    "against",
    "default",
    "values",
    "into",
    "insert",
    "update",
    "delete",
    "set",
    "replace",
    "create",
    "table",
    "view",
    "temporary",
    "if",
    "lock",
    "share",
    "mode",
    "skip",
    "nowait",
    "of",
    "option",
    "rollup",
    "cube",
    "grouping",
    "sets",
    "qualify",
    "fetch",
    "next",
    "only",
    "ties",
    "percent",
    "separator",
    "char",
    "character",
    "decimal",
    "signed",
    "unsigned",
    "integer",
    "int",
    "bigint",
    "float",
    "double",
    "json",
    "text",
    "varchar",
    "boolean",
    "array",
    "key",
    "force",
    "ignore",
    "use",
    "index",
    "high_priority",
    "sql_no_cache",
    "sql_calc_found_rows",
    "straight",
    "semi",
    "anti",
    "apply",
    "tablesample",
    "at",
    "zone",
    "localtime",
    "current_date",
    "current_time",
    "current_timestamp",
    "now",
    "unix_timestamp",
    "utc_timestamp",
    "global",
    "session",
    "local",
    "approx",
    "regexp_like",
];

pub fn gather_curated_keywords() -> Vec<&'static str> {
    CURATED_WORDS
        .iter()
        .copied()
        .filter(|word| ALL_KEYWORDS.contains(&word.to_uppercase().as_str()))
        .collect()
}

pub fn gather_all_keywords() -> Vec<String> {
    ALL_KEYWORDS
        .iter()
        .map(|word| word.to_lowercase())
        .collect()
}

/// The keywords of `candidates` (lowercase) the parser accepts right after `prefix`.
/// Each probe is the prefix, the keyword, a continuation (the cursor marker as an
/// operand, or what the keyword needs next) and what closes the constructs left open:
/// the parser reads a keyword it cannot complete as a name, which would hide it.
pub fn gather_accepted_keywords<'k>(
    prefix: &str,
    reduction: PrefixReduction,
    candidates: &[&'k str],
) -> Vec<&'k str> {
    let Some(tokens) = prepare_prefix_tokens(prefix, reduction) else {
        return Vec::new();
    };
    gather_accepted_after(&tokens, candidates)
}

/// As [`gather_accepted_keywords`], on prefix tokens already prepared.
pub fn gather_accepted_after<'k>(
    tokens: &[TokenWithSpan],
    candidates: &[&'k str],
) -> Vec<&'k str> {
    let mut open = OpenConstructs::default();
    for token in tokens {
        open.update(&token.token);
    }
    let end = tokens
        .last()
        .map_or(Location::new(1, 1), |token| token.span.end);
    candidates
        .iter()
        .copied()
        .filter(|keyword| accepts_keyword(tokens, &open, end, keyword))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The statement as SQL without backticks.
    Parsed(String),
    /// The message without its location or backticks.
    Failed { past_keyword: bool, message: String },
}

/// What follows the keyword in a probe; `@` is the cursor marker.
fn prepare_continuation(keyword: &str) -> &'static str {
    match keyword {
        "group" | "order" | "partition" | "cluster" | "sort" | "distribute" => " by @",
        "is" => " null",
        "in" => " (@)",
        "between" => " @ and @",
        "exists" => " (select 1)",
        "cast" => " (@ as char)",
        "extract" => " (day from @)",
        "convert" | "substring" | "trim" | "position" | "if" | "char" => " (@)",
        _ => " @",
    }
}

fn accepts_keyword(
    tokens: &[TokenWithSpan],
    open: &OpenConstructs,
    end: Location,
    keyword: &str,
) -> bool {
    let continuation = prepare_continuation(keyword).replace('@', CURSOR_MARKER);
    let dialect = SingleStoreDialect {};
    let continuation_tokens = Tokenizer::new(&dialect, &continuation)
        .tokenize()
        .unwrap_or_default();
    let word = Token::make_word(keyword, None);
    let mut open = open.clone();
    open.update(&word);
    for token in &continuation_tokens {
        open.update(token);
    }
    let tail = format!("{continuation}{}", open.describe_closing());
    let as_keyword = parse_probe(tokens, end, word, &tail);
    let gets_past = match &as_keyword {
        Outcome::Parsed(_) => true,
        Outcome::Failed { past_keyword, .. } => *past_keyword,
    };
    gets_past
        && as_keyword
            != parse_probe(tokens, end, Token::make_word(keyword, Some('`')), &tail)
}

/// `tokens`, then `word` and `tail`, all on the last line.
fn parse_probe(
    tokens: &[TokenWithSpan],
    end: Location,
    word: Token,
    tail: &str,
) -> Outcome {
    let line = end.line;
    let word_start = end.column + 1;
    let word_text = word.to_string();
    let mut column = word_start + word_text.chars().count() as u64;
    let mut probe = Vec::with_capacity(tokens.len() + 16);
    probe.extend_from_slice(tokens);
    let at = |from: u64, to: u64| {
        Span::new(Location::new(line, from), Location::new(line, to))
    };
    probe.push(TokenWithSpan::new(word, at(word_start, column)));
    let dialect = SingleStoreDialect {};
    for token in Tokenizer::new(&dialect, tail)
        .tokenize()
        .unwrap_or_default()
    {
        let width = token.to_string().chars().count() as u64;
        if !matches!(token, Token::Whitespace(_)) {
            probe.push(TokenWithSpan::new(token, at(column, column + width)));
        }
        column += width;
    }
    probe.push(TokenWithSpan::new(Token::EOF, at(column, column)));

    let mut parser = Parser::new(&dialect)
        .with_recursion_limit(RECURSION_LIMIT)
        .with_tokens_with_locations(probe);
    let failed = |message: String| {
        let past_keyword = match extract_error_location(&message) {
            Some(at) => at.line > line || (at.line == line && at.column > word_start),
            None => !message.contains(&format!("found: {word_text}")),
        };
        let message = match message.rsplit_once(" at Line: ") {
            Some((text, _)) => text.to_string(),
            None => message,
        };
        Outcome::Failed {
            past_keyword,
            message: message.replace('`', ""),
        }
    };
    match parser.parse_statement() {
        Ok(statement) => match &parser.peek_token().token {
            Token::EOF => Outcome::Parsed(statement.to_string().replace('`', "")),
            next => {
                let next_at = parser.peek_token().span.start;
                failed(format!(
                    "Expected: end of statement, found: {next} at Line: {}, Column: {}",
                    next_at.line, next_at.column
                ))
            }
        },
        Err(error) => failed(error.to_string()),
    }
}

fn prepare_prefix_tokens(
    prefix: &str,
    reduction: PrefixReduction,
) -> Option<Vec<TokenWithSpan>> {
    let tokens = tokenize_statement_prefix(prefix)?;
    Some(match reduction {
        PrefixReduction::Whole => tokens,
        PrefixReduction::EnclosingQuery => reduce_to_enclosing_query(tokens),
    })
}

/// Significant tokens of the statement the prefix ends in.
pub fn tokenize_statement_prefix(prefix: &str) -> Option<Vec<TokenWithSpan>> {
    let dialect = SingleStoreDialect {};
    let tokens = Tokenizer::new(&dialect, prefix)
        .tokenize_with_location()
        .ok()?;
    let statement_start = tokens
        .iter()
        .rposition(|token| token.token == Token::SemiColon)
        .map_or(0, |position| position + 1);
    let tokens: Vec<TokenWithSpan> = tokens
        .into_iter()
        .skip(statement_start)
        .filter(|token| !matches!(token.token, Token::Whitespace(_)))
        .collect();
    Some(tokens)
}

fn starts_query(tokens: &[TokenWithSpan], open_paren: usize) -> bool {
    matches!(
        tokens.get(open_paren + 1).map(|token| &token.token),
        Some(Token::Word(word)) if matches!(word.keyword, Keyword::SELECT | Keyword::WITH)
    )
}

fn reduce_to_enclosing_query(tokens: Vec<TokenWithSpan>) -> Vec<TokenWithSpan> {
    let mut open_parens = Vec::new();
    for (position, token) in tokens.iter().enumerate() {
        match token.token {
            Token::LParen => open_parens.push(position),
            Token::RParen => {
                open_parens.pop();
            }
            _ => {}
        }
    }
    let start = open_parens
        .iter()
        .rev()
        .find(|&&position| starts_query(&tokens, position))
        .map_or(0, |position| position + 1);

    let mut reduced = Vec::with_capacity(tokens.len() - start);
    let mut position = start;
    while position < tokens.len() {
        if tokens[position].token == Token::LParen
            && starts_query(&tokens, position)
            && let Some(close) = find_closing_paren(&tokens, position)
        {
            let open_span = tokens[position].span;
            reduced.push(tokens[position].clone());
            reduced.push(TokenWithSpan::new(Token::make_keyword("select"), open_span));
            reduced.push(TokenWithSpan::new(
                Token::Number("1".into(), false),
                open_span,
            ));
            reduced.push(tokens[close].clone());
            position = close + 1;
            continue;
        }
        reduced.push(tokens[position].clone());
        position += 1;
    }
    reduced
}

fn find_closing_paren(tokens: &[TokenWithSpan], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (position, token) in tokens.iter().enumerate().skip(open) {
        match token.token {
            Token::LParen => depth += 1,
            Token::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(position);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(prefix: &str, reduction: PrefixReduction) -> Vec<&'static str> {
        gather_accepted_keywords(prefix, reduction, &gather_curated_keywords())
    }

    #[test]
    fn after_a_table_the_clauses_and_joins_are_accepted() {
        let found = accepted("select a from t ", PrefixReduction::Whole);
        for keyword in ["where", "join", "left", "group", "order", "limit", "union"] {
            assert!(found.contains(&keyword), "{keyword} missing from {found:?}");
        }
        assert!(!found.contains(&"select"));
        assert!(!found.contains(&"then"));
    }

    #[test]
    fn a_keyword_read_as_a_name_is_not_accepted() {
        // `select date` parses as a column named date; `select year` likewise.
        let found = accepted("select a, ", PrefixReduction::Whole);
        assert!(!found.contains(&"year"), "{found:?}");
        assert!(found.contains(&"case"));
        assert!(found.contains(&"null"));
    }

    #[test]
    fn inside_a_case_then_and_operators_are_accepted() {
        let found = accepted("select case when a ", PrefixReduction::Whole);
        assert!(found.contains(&"then"));
        assert!(found.contains(&"is"));
        assert!(found.contains(&"between"));
        assert!(!found.contains(&"from"));
    }

    #[test]
    fn the_reduction_keeps_only_the_enclosing_query() {
        let prefix = "with x as (select a from b) select * from x where k in (select k from (select 1) as d ";
        let tokens =
            prepare_prefix_tokens(prefix, PrefixReduction::EnclosingQuery).unwrap();
        let text: Vec<String> =
            tokens.iter().map(|token| token.token.to_string()).collect();
        assert_eq!(text.join(" "), "select k from ( select 1 ) as d");
    }

    #[test]
    fn the_reduction_does_not_change_the_answer() {
        let prefix = "with x as (select a from b where c = 1) select * from x as y ";
        assert_eq!(
            accepted(prefix, PrefixReduction::Whole),
            accepted(prefix, PrefixReduction::EnclosingQuery)
        );
    }

    #[test]
    fn only_the_last_statement_counts() {
        let found = accepted("select 1; select a from t ", PrefixReduction::Whole);
        assert!(found.contains(&"where"));
    }

    #[test]
    fn the_skeleton_does_not_change_the_answer() {
        let prefixes = [
            "with x as (select a from b) select a, b, case when c between 1 and ",
            "select a from t join u on t.k = u.k and u.j in (1, 2, 3) ",
            "select a from t where a = 1 group by a, b ",
            "select coalesce(a, b, c), count(distinct d) over (partition by e, ",
            "select a from t union all select b from u where b is ",
            "select cast(a as ",
            "with x as (select 1), y as (select a from t where ",
        ];
        for prefix in prefixes {
            let tokens = tokenize_statement_prefix(prefix).unwrap();
            let skeleton = crate::skeleton::prepare_skeleton(&tokens);
            assert_eq!(
                accepted(prefix, PrefixReduction::Whole),
                gather_accepted_after(&skeleton.tokens, &gather_curated_keywords()),
                "{prefix}"
            );
        }
    }
}
