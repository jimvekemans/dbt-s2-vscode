use sqlparser::ast::{Expr, SelectItem, SetExpr, Spanned};
use sqlparser::dialect::SingleStoreDialect;
use sqlparser::parser::Parser;

use super::*;

fn statement_texts(parsed: &ParsedSql) -> Vec<&str> {
    parsed
        .statements
        .iter()
        .map(|statement| parsed.text.slice(statement.span))
        .collect()
}

#[test]
fn parse_statements_keeps_good_statements_when_one_is_broken() {
    let parsed =
        parse_statements("set session a = 1;\nselect from from;\nselect b from t;");
    assert_eq!(parsed.statements.len(), 2);
    assert_eq!(parsed.problems.len(), 1);
    let problem = &parsed.problems[0];
    assert_eq!(
        parsed.text.slice(problem.statement_span),
        "select from from"
    );
    assert!(
        problem.message.contains(" at Line: 2, Column: "),
        "{}",
        problem.message
    );
    let error_offset = problem.error_offset.unwrap();
    assert!(problem.statement_span.start <= error_offset);
    assert!(error_offset < problem.statement_span.end);
    assert_eq!(statement_texts(&parsed)[1], "select b from t");
}

#[test]
fn parse_statements_reads_colon_gt_casts_and_materialize_hint() {
    let parsed = parse_statements(
        "select with (materialize = off) a :> int, b !:> decimal(18,2), j::$k from t",
    );
    assert_eq!(parsed.problems, Vec::new());
    let sql = parsed.statements[0].statement.to_string();
    assert!(sql.contains("WITH (materialize = off)"), "{sql}");
    assert!(sql.contains("a :> INT"), "{sql}");
    assert!(sql.contains("b !:> DECIMAL(18,2)"), "{sql}");
}

#[test]
fn parse_statements_reads_expressions_nested_deeper_than_the_default_limit() {
    let depth = 80;
    let sql = format!("select {}1{} as x", "(".repeat(depth), ")".repeat(depth));
    let with_default_limit = Parser::parse_sql(&SingleStoreDialect {}, &sql);
    assert!(with_default_limit.is_err());
    let parsed = parse_statements(&sql);
    assert_eq!(parsed.problems, Vec::new());
    assert_eq!(parsed.statements.len(), 1);
}

#[test]
fn parse_statements_does_not_split_on_semicolons_in_strings_or_comments() {
    let parsed = parse_statements("select ';' as a -- ; not here\n; /* ; */ select 2");
    assert_eq!(parsed.problems, Vec::new());
    assert_eq!(
        statement_texts(&parsed),
        vec!["select ';' as a", "select 2"]
    );
}

#[test]
fn parse_statements_skips_empty_statements_and_comment_only_text() {
    let parsed = parse_statements(";; -- only a comment\n;\nselect 1;\n/* trailing */");
    assert_eq!(parsed.problems, Vec::new());
    assert_eq!(statement_texts(&parsed), vec!["select 1"]);
}

#[test]
fn parse_statements_reports_trailing_tokens_as_a_problem() {
    let parsed = parse_statements("select a b c from t; select 2");
    assert_eq!(parsed.statements.len(), 1);
    assert_eq!(parsed.problems.len(), 1);
    let problem = &parsed.problems[0];
    assert!(
        problem.message.contains("end of statement"),
        "{}",
        problem.message
    );
    assert_eq!(problem.error_offset, Some("select a b ".len()));
}

#[test]
fn parse_statements_reports_tokenizer_errors_with_their_location() {
    let parsed = parse_statements("select 1;\nselect 'unterminated");
    assert_eq!(parsed.statements.len(), 0);
    assert_eq!(parsed.problems.len(), 1);
    assert!(parsed.problems[0].error_offset.is_some());
}

#[test]
fn parse_statements_keeps_parser_spans_relative_to_the_whole_text() {
    let parsed = parse_statements("select 1;\nselect café,\n  b from t");
    let Statement::Query(query) = &parsed.statements[1].statement else {
        panic!("not a query");
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        panic!("not a select");
    };
    let SelectItem::UnnamedExpr(Expr::Identifier(b)) = &select.projection[1] else {
        panic!("not an identifier");
    };
    let located = locate_span(&parsed.text, b.span).unwrap();
    assert_eq!(located.start, "select 1;\nselect café,\n  ".len());
    assert_eq!(parsed.text.slice(located), "b");
    assert!(locate_span(&parsed.text, query.span()).is_some());
}

#[test]
fn find_model_query_skips_set_session_header_statements() {
    let parsed = parse_statements(
        "set session sql_select_limit = 10;\nset @x = 1;\nwith c as (select 1 as a) select a from c",
    );
    assert_eq!(parsed.problems, Vec::new());
    let query = find_model_query(&parsed).unwrap();
    assert!(query.to_string().starts_with("WITH c AS"), "{query}");
}

#[test]
fn find_model_query_is_none_when_the_model_query_is_broken() {
    let parsed = parse_statements("set session a = 1;\nselect from from");
    assert!(find_model_query(&parsed).is_none());
}

#[test]
fn locate_tokens_gives_byte_spans_across_lines_and_multibyte_text() {
    let sql = "select 'é',\n  x -- note\nfrom t";
    let tokens = locate_tokens(sql).unwrap();
    let texts: Vec<&str> = tokens
        .iter()
        .map(|located| &sql[located.span.start..located.span.end])
        .collect();
    assert_eq!(texts.concat(), sql);
    assert!(texts.contains(&"'é'"));
    assert!(texts.contains(&"-- note"));
    assert_eq!(texts.last(), Some(&"t"));
}

mod cursor;
mod statements;
