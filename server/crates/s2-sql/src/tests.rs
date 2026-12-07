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
mod dialect;
mod routines;
mod statements;

fn chain_of(operator: &str, links: usize) -> String {
    format!("select 1 {}", format!("{operator} 1 ").repeat(links))
}

#[test]
fn parse_statements_refuses_a_chain_longer_than_the_limit_without_walking_it() {
    for operator in ["+", "||", "and", "or", "=", "is not", "->", "in", "like"] {
        let sql = chain_of(operator, MAX_CHAIN + 1);
        let parsed = parse_statements(&sql);
        assert!(parsed.statements.is_empty(), "{operator}");
        let [problem] = parsed.problems.as_slice() else {
            panic!("{operator}: {:?}", parsed.problems);
        };
        assert!(
            problem
                .message
                .starts_with("expression chains more than 5000 operators"),
            "{operator}: {}",
            problem.message
        );
        let error_offset = problem.error_offset.unwrap();
        assert!(error_offset > sql.len() / 2, "{operator}: {error_offset}");
    }
}

#[test]
fn parse_statements_refuses_a_union_chain_and_a_cast_chain() {
    let unions = format!("select 1 {}", "union all select 1 ".repeat(MAX_CHAIN + 1));
    let casts = format!("select 1{}", "::int".repeat(MAX_CHAIN + 1));
    let subscripts = format!("select a{}", "[1]".repeat(MAX_CHAIN + 1));
    for sql in [unions, casts, subscripts] {
        let parsed = parse_statements(&sql);
        assert_eq!(parsed.statements.len(), 0);
        assert!(parsed.problems[0].message.contains("chains more than"));
    }
}

#[test]
fn parse_statements_reads_a_chain_at_the_limit() {
    run_with_large_stack(|| {
        let sql = chain_of("+", MAX_CHAIN);
        let parsed = parse_statements(&sql);
        assert_eq!(parsed.problems, Vec::new());
        let printed = parsed.statements[0].statement.to_string();
        assert!(
            printed.starts_with("SELECT 1 + 1 + 1"),
            "{}",
            &printed[..40]
        );
    });
}

#[test]
fn parse_statements_counts_the_operators_around_an_expression_too() {
    let inner = "1 + ".repeat(MAX_CHAIN / 2 + 1);
    let sql = format!("select ({inner}1) + ({inner}1)");
    assert_eq!(parse_statements(&sql).problems, Vec::new());
    let nested = format!("select 1 + ({inner}1 + ({inner}1))");
    let parsed = parse_statements(&nested);
    assert!(parsed.problems[0].message.contains("chains more than"));
}

#[test]
fn parse_statements_counts_siblings_apart() {
    let items = "a + b + c, ".repeat(MAX_CHAIN);
    let joins = "join t on t.a = u.a and t.b = u.b ".repeat(MAX_CHAIN);
    let branches = "when a = 1 and b = 2 then 1 ".repeat(MAX_CHAIN);
    let cases = "1 + case when a then b end + ".repeat(MAX_CHAIN / 2);
    for sql in [
        format!("select {items} 1 from t {joins} where a or b or c"),
        format!("select case {branches} else 0 end from t"),
        format!("select {cases} 1 from t"),
    ] {
        assert_eq!(
            parse_statements(&sql).problems,
            Vec::new(),
            "{}",
            &sql[..60]
        );
    }
}

#[test]
fn parse_statements_counts_a_chain_across_the_cases_in_it() {
    let sql = format!(
        "select {}1 from t",
        "1 + case when a then b end + ".repeat(MAX_CHAIN)
    );
    let parsed = parse_statements(&sql);
    assert!(parsed.problems[0].message.contains("chains more than"));
}

#[test]
fn parse_statements_tolerantly_says_where_the_chain_is_too_long() {
    let sql = chain_of("or", MAX_CHAIN + 1);
    let outcomes = parse_statements_tolerantly(&sql);
    let [StatementOutcome::Broken { problem, .. }] = outcomes.as_slice() else {
        panic!("{outcomes:?}");
    };
    assert_eq!(
        problem.message,
        "SQL syntax error: expression chains more than 5000 operators"
    );
    assert_eq!(problem.kind, SyntaxProblemKind::Other);
    assert_eq!(problem.fix, None);
    assert_eq!(&sql[problem.at.start..problem.at.end], "or");
    assert!(problem.at.start > sql.len() - 20, "{:?}", problem.at);
}

#[test]
fn parse_statements_tolerantly_names_the_nesting_the_parser_dropped() {
    run_with_large_stack(|| {
        for (kind, sql) in [
            ("not", format!("select {}a from t", "not ".repeat(2000))),
            (
                "case",
                format!(
                    "select {}1{}",
                    "case when 1 = 1 then ".repeat(2000),
                    " end".repeat(2000)
                ),
            ),
            ("not, just over", format!("select {}a", "not ".repeat(300))),
            ("negation", format!("select {}1", "- ".repeat(400))),
            (
                "parentheses",
                format!("select {}1{}", "(".repeat(400), ")".repeat(400)),
            ),
        ] {
            let outcomes = parse_statements_tolerantly(&sql);
            let [StatementOutcome::Broken { problem, .. }] = outcomes.as_slice() else {
                panic!("{kind}: {outcomes:?}");
            };
            assert_eq!(
                problem.message,
                "SQL syntax error: expression nested deeper than 300 levels",
                "{kind}"
            );
        }
    });
}

#[test]
fn parse_statements_tolerantly_keeps_the_parsers_words_in_a_deep_statement() {
    run_with_large_stack(|| {
        let sql = format!("select {}a from t where", "not ".repeat(100));
        let outcomes = parse_statements_tolerantly(&sql);
        let [StatementOutcome::Broken { problem, .. }] = outcomes.as_slice() else {
            panic!("{outcomes:?}");
        };
        assert!(
            !problem.message.contains("nested deeper"),
            "{}",
            problem.message
        );
        let ok = format!("select {}a from t", "not ".repeat(250));
        assert!(matches!(
            parse_statements_tolerantly(&ok)[..],
            [StatementOutcome::Parsed { .. }]
        ));
    });
}

#[test]
fn a_string_that_never_ends_is_named_at_its_quote() {
    for (sql, quote) in [
        ("select 'abc from t", 7),
        ("select 1,\n  \"abc from t", 12),
        ("select 1; select \"abc", 17),
    ] {
        let outcomes = parse_statements_tolerantly(sql);
        let problems: Vec<&SyntaxProblem> = outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                StatementOutcome::Broken { problem, .. } => Some(problem),
                StatementOutcome::Parsed { .. } => None,
            })
            .collect();
        let [problem] = problems.as_slice() else {
            panic!("{sql}: {outcomes:?}");
        };
        assert_eq!(problem.at, TextSpan::new(quote, quote + 1), "{sql}");
        assert!(problem.message.starts_with("SQL syntax error: "), "{sql}");
    }
}

#[test]
fn a_leading_byte_order_mark_is_no_part_of_the_first_word() {
    let sql = "\u{feff}with a as (select 1 as x)\nselect x from a";
    let parsed = parse_statements(sql);
    assert_eq!(parsed.problems, Vec::new());
    let outcomes = parse_statements_tolerantly(sql);
    assert!(matches!(outcomes[..], [StatementOutcome::Parsed { .. }]));
    let tokens = locate_tokens(sql).unwrap();
    let words: Vec<&str> = tokens
        .iter()
        .map(|located| &sql[located.span.start..located.span.end])
        .collect();
    assert_eq!(words.concat(), sql);
    assert_eq!(words[1], "with");
    // The mark counts as the one column it is, as in the text the editor holds.
    let broken = "\u{feff}select a from";
    let outcomes = parse_statements_tolerantly(broken);
    let [StatementOutcome::Broken { problem, .. }] = outcomes.as_slice() else {
        panic!("{broken}");
    };
    assert_eq!(&broken[problem.at.start..problem.at.end], "from");
    assert_eq!(
        SqlText::new(broken).line_column(problem.at.start).column,
        11
    );
}
