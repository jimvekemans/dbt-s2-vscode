use super::*;
use crate::statements::{parse_statement_alone, parse_statement_at};

/// `models/marts/customer_orders.sql` of `lint_vault` with its `ref`s replaced by
/// table names and its chunk macros removed; the lines stay where they are.
pub(crate) const CUSTOMER_ORDERS: &str = r#"with customers as (
    select * from hub_customer

),
details as (
    select * from sat_customer

),
links as (
    select * from link_customer_order
    where dv_load_ts >= '2020-01-01'

),
orders as (
    select * from sat_order
),
countries as (
    select * from ref_country
),
joined as (
    select
        customers.hub_customer_hkey,
        customers.customer_bk,
        details.customer_name,
        countries.country_name,
        orders.amount,
        orders.order_ts,
        row_number() over (
            partition by customers.hub_customer_hkey
            order by orders.order_ts desc
        ) as order_rank
    from customers
    join details on details.hub_customer_hkey = customers.hub_customer_hkey
    join links on links.hub_customer_hkey = customers.hub_customer_hkey
    join orders on orders.hub_order_hkey = links.hub_order_hkey
    left join countries on countries.country_code = details.country_code
)
select
    hub_customer_hkey,
    customer_bk,
    customer_name,
    country_name,
    count(*) as order_count,
    sum(amount) as total_amount,
    max(case when order_rank = 1 then order_ts end) as last_order_ts
from joined
group by hub_customer_hkey, customer_bk, customer_name, country_name
"#;

/// The model with line `line` (1-based) replaced.
pub(crate) fn change_line(line: usize, new_text: &str) -> String {
    CUSTOMER_ORDERS
        .lines()
        .enumerate()
        .map(|(index, text)| match index + 1 == line {
            true => new_text.to_string(),
            false => text.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn texts(sql: &str) -> Vec<String> {
    split_statements(sql)
        .into_iter()
        .map(|statement| {
            assert_eq!(
                &sql[statement.span.start..statement.span.end],
                statement.text
            );
            statement.text
        })
        .collect()
}

fn problems(sql: &str) -> Vec<SyntaxProblem> {
    parse_statements_tolerantly(sql)
        .into_iter()
        .filter_map(|outcome| match outcome {
            StatementOutcome::Broken { problem, .. } => Some(problem),
            StatementOutcome::Parsed { .. } => None,
        })
        .collect()
}

fn only_problem(sql: &str) -> SyntaxProblem {
    let mut found = problems(sql);
    assert_eq!(found.len(), 1, "{found:#?}");
    found.remove(0)
}

/// `line:column-line:column`, 1-based, end exclusive.
fn place(sql: &str, span: TextSpan) -> String {
    let text = SqlText::new(sql);
    let start = text.line_column(span.start);
    let end = text.line_column(span.end);
    format!(
        "{}:{}-{}:{}",
        start.line, start.column, end.line, end.column
    )
}

#[test]
fn statements_are_cut_outside_strings_parentheses_and_blocks() {
    let sql = r#"select ';' as a, "x;y", `c;d` from t -- ; no
; /* ; */ select (1; 2);
create procedure p() as declare x int = 1; begin
  if x > 1 then echo select case when x = 1 then 1 end; end if;
  begin x = 2; end;
end;
create function f() returns int as begin return 1; end;
select 'it''s;', 'back\';slash' # ; hash
"#;
    assert_eq!(
        texts(sql),
        vec![
            "select ';' as a, \"x;y\", `c;d` from t",
            "select (1; 2)",
            "create procedure p() as declare x int = 1; begin\n  if x > 1 then echo select case when x = 1 then 1 end; end if;\n  begin x = 2; end;\nend",
            "create function f() returns int as begin return 1; end",
            "select 'it''s;', 'back\\';slash'",
        ]
    );
}

#[test]
fn empty_statements_and_trailing_comments_are_nothing() {
    assert_eq!(
        texts(";; -- only\n;\nselect 1;\n/* trailing */ "),
        vec!["select 1"]
    );
    assert!(parse_statements_tolerantly("-- nothing\n;  ;").is_empty());
}

#[test]
fn a_delimiter_line_changes_the_terminator() {
    let sql = "select 1;\nDELIMITER //\ncreate procedure p() as begin select 1; select 2; end //\nselect 3; select 4 //\ndelimiter ;\nselect 5; select 6";
    assert_eq!(
        texts(sql),
        vec![
            "select 1",
            "create procedure p() as begin select 1; select 2; end",
            "select 3; select 4",
            "select 5",
            "select 6",
        ]
    );
    let outcomes = parse_statements_tolerantly(sql);
    assert!(matches!(outcomes[1], StatementOutcome::Parsed { .. }));
}

#[test]
fn two_dashes_start_a_comment_only_before_a_space_or_a_control_character() {
    assert_eq!(
        texts("select 2 --1; select 78 as marker"),
        vec!["select 2 --1", "select 78 as marker"]
    );
    for after in ["x", "\u{a0}x", "\u{2003}x", "\u{3000}x", "-x", "+"] {
        let sql = format!("select 1 --{after}; select 2");
        assert_eq!(
            texts(&sql),
            vec![format!("select 1 --{after}"), "select 2".to_string()],
            "{sql:?}"
        );
    }
    assert_eq!(
        texts("select 1 --"),
        vec!["select 1"],
        "the end of the text"
    );
    assert_eq!(
        texts("select 1 --; select 2"),
        vec!["select 1 --", "select 2"]
    );
    for after in [" x", "\tx", "\u{1}x", "\u{b}x", "\u{7f}x"] {
        let sql = format!("select 1 --{after}; select 2");
        assert_eq!(texts(&sql), vec!["select 1"], "{sql:?}");
    }
    assert_eq!(
        texts("select 1 --\nx; select 2"),
        vec!["select 1 --\nx", "select 2"],
        "the line ends the comment"
    );
}

#[test]
fn a_byte_order_mark_is_no_part_of_the_first_statement() {
    let plain = "DELIMITER //\ncreate procedure p() as begin select 1; select 2; end //\nDELIMITER ;\nselect 5; select 6";
    let marked = format!("\u{feff}{plain}");
    assert_eq!(texts(&marked), texts(plain));
    let mark = '\u{feff}'.len_utf8();
    let spans = |sql: &str| -> Vec<TextSpan> {
        split_statements(sql)
            .iter()
            .map(|found| found.span)
            .collect()
    };
    for (marked, plain) in spans(&marked).iter().zip(spans(plain)) {
        assert_eq!(
            (marked.start, marked.end),
            (plain.start + mark, plain.end + mark),
            "the text keeps its positions"
        );
    }
    assert!(
        parse_statements_tolerantly(&marked)
            .iter()
            .all(|outcome| matches!(outcome, StatementOutcome::Parsed { .. })),
        "{:#?}",
        parse_statements_tolerantly(&marked)
    );
    assert_eq!(
        texts("\u{feff}select 1; select 2"),
        vec!["select 1", "select 2"]
    );
    assert_eq!(
        split_statements("\u{feff}select 1")[0].span,
        TextSpan::new(mark, mark + "select 1".len())
    );
    assert_eq!(texts("\u{feff}"), Vec::<String>::new());
}

#[test]
fn a_broken_statement_costs_one_error() {
    let sql = "select 1;\nselect a b c from t;\nselect 3";
    let outcomes = parse_statements_tolerantly(sql);
    assert_eq!(outcomes.len(), 3);
    let broken: Vec<&TextSpan> = outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            StatementOutcome::Broken { span, .. } => Some(span),
            StatementOutcome::Parsed { .. } => None,
        })
        .collect();
    assert_eq!(broken.len(), 1);
    assert_eq!(&sql[broken[0].start..broken[0].end], "select a b c from t");
}

#[test]
fn a_broken_procedure_body_does_not_break_the_next_statement() {
    let sql = "create procedure p() as begin\n  selct 1;\n  echo select 2;\nend;\nselect 3 from t";
    let outcomes = parse_statements_tolerantly(sql);
    assert_eq!(outcomes.len(), 2);
    assert!(matches!(outcomes[0], StatementOutcome::Broken { .. }));
    let StatementOutcome::Parsed { statement, span } = &outcomes[1] else {
        panic!("{outcomes:#?}");
    };
    assert_eq!(&sql[span.start..span.end], "select 3 from t");
    assert_eq!(statement.to_string(), "SELECT 3 FROM t");
}

#[test]
fn parsed_statements_keep_positions_in_the_whole_text() {
    use sqlparser::ast::Spanned;
    let sql = "select 1;\n  select café,\n  b from t";
    let outcomes = parse_statements_tolerantly(sql);
    let StatementOutcome::Parsed { statement, .. } = &outcomes[1] else {
        panic!("{outcomes:#?}");
    };
    let located = locate_span(&SqlText::new(sql), statement.span()).unwrap();
    assert_eq!(&sql[located.start..located.end], "select café,\n  b from t");
}

#[test]
fn a_missing_comma_is_named_after_the_word_before_it() {
    let sql = change_line(26, "        orders.amount");
    let problem = only_problem(&sql);
    assert_eq!(problem.message, "A comma is missing after `orders.amount`.");
    assert_eq!(place(&sql, problem.at), "26:16-26:22");
    assert_eq!(problem.kind, SyntaxProblemKind::MissingComma);
    let problem = only_problem("select count(*) sum(a) from t");
    assert_eq!(problem.message, "A comma is missing after `count(*)`.");
}

#[test]
fn a_comma_before_from_is_one_too_many() {
    let sql = change_line(31, "        ) as order_rank,");
    let problem = only_problem(&sql);
    assert_eq!(
        problem.message,
        "Remove the comma before `from`, or add a column after it."
    );
    assert_eq!(place(&sql, problem.at), "31:24-31:25");
}

#[test]
fn an_unfinished_clause_says_what_it_follows() {
    let sql = change_line(36, "    left join countries on");
    let problem = only_problem(&sql);
    assert_eq!(problem.message, "Something is missing after `on`.");
    assert_eq!(place(&sql, problem.at), "36:25-36:27");
    let typed_to_here = CUSTOMER_ORDERS
        .split_inclusive('\n')
        .take(35)
        .collect::<String>()
        + "    left join countries on";
    let problem = only_problem(&typed_to_here);
    assert_eq!(problem.message, "Something is missing after `on`.");
    let problem = only_problem("select a from t where");
    assert_eq!(problem.message, "Something is missing after `where`.");
}

#[test]
fn an_unclosed_parenthesis_points_at_its_opening() {
    let sql = change_line(37, "");
    let problem = only_problem(&sql);
    assert_eq!(
        problem.message,
        "Expected `)` before `select`: the `(` on line 20 is not closed."
    );
    assert_eq!(place(&sql, problem.at), "38:1-38:7");
    assert_eq!(problem.related.len(), 1);
    assert_eq!(place(&sql, problem.related[0].0), "20:11-20:12");
    assert_eq!(problem.related[0].1, "This `(` is not closed.");
    let problem = only_problem("select a from t where (a = 1");
    assert_eq!(problem.message, golden_blocks("also said")[0]);
}

#[test]
fn a_closing_parenthesis_too_many_is_named() {
    let sql = change_line(37, "))");
    let problem = only_problem(&sql);
    assert_eq!(problem.message, "This `)` closes nothing.");
    assert_eq!(place(&sql, problem.at), "37:2-37:3");
}

#[test]
fn a_misspelt_keyword_gets_its_suggestion() {
    let sql = change_line(38, "selct");
    let problem = only_problem(&sql);
    assert_eq!(
        problem.message,
        "`selct` is not SQL here. Did you mean `select`?"
    );
    assert_eq!(place(&sql, problem.at), "38:1-38:6");
    let fix = problem.fix.unwrap();
    assert_eq!(fix.title, "Change to `select`");
    assert_eq!((fix.replace, fix.with.as_str()), (problem.at, "select"));
    let problem = only_problem("SELECT a FORM t");
    assert_eq!(
        problem.message,
        "`FORM` is not SQL here. Did you mean `FROM`?"
    );
    let problem = only_problem("select a from t wher a = 1");
    assert_eq!(
        problem.message,
        "`wher` is not SQL here. Did you mean `where`?"
    );
}

#[test]
fn anything_else_keeps_the_parsers_words() {
    let sql = "select a from t limit 1 over";
    let problem = only_problem(sql);
    assert_eq!(problem.kind, SyntaxProblemKind::Other);
    assert_eq!(
        problem.message,
        "SQL syntax error: expected end of statement, found `over`"
    );
    assert_eq!(&sql[problem.at.start..problem.at.end], "over");
    assert_eq!(
        standardize_syntax_message(
            "No infix parser for token Foo at Line: 1, Column: 2"
        ),
        "SQL syntax error: No infix parser for symbol Foo"
    );
    let problem = only_problem("select 'unterminated");
    assert!(
        problem.message.starts_with("SQL syntax error: "),
        "{}",
        problem.message
    );
}

#[test]
fn the_scratch_example_has_two_errors() {
    let sql = "select 1; selct 2; select 3 from; select 4";
    let outcomes = parse_statements_tolerantly(sql);
    assert_eq!(outcomes.len(), 4);
    let found = problems(sql);
    assert_eq!(found.len(), 2);
    assert_eq!(&sql[found[0].at.start..found[0].at.end], "selct");
    assert_eq!(found[1].message, "Something is missing after `from`.");
    assert_eq!(&sql[found[1].at.start..found[1].at.end], "from");
}

/// The repair a problem claims, applied to its statement.
fn apply_claimed_repair(sql: &str, problem: &SyntaxProblem) -> Option<String> {
    let at = problem.at;
    let (replace, with) = match problem.kind {
        SyntaxProblemKind::MisspeltKeyword => {
            let fix = problem.fix.as_ref()?;
            (fix.replace, fix.with.clone())
        }
        SyntaxProblemKind::MissingComma => (TextSpan::new(at.end, at.end), ",".into()),
        SyntaxProblemKind::CommaTooMany | SyntaxProblemKind::ParenthesisTooMany => {
            (at, String::new())
        }
        SyntaxProblemKind::UnclosedParenthesis
            if problem.message.contains("at the end") =>
        {
            (TextSpan::new(at.end, at.end), ")".into())
        }
        SyntaxProblemKind::UnclosedParenthesis => {
            (TextSpan::new(at.start, at.start), ")".into())
        }
        SyntaxProblemKind::SomethingMissing => {
            (TextSpan::new(at.end, at.end), " s2_missing_value".into())
        }
        SyntaxProblemKind::MissingSemicolon => {
            (TextSpan::new(at.end, at.end), ";".into())
        }
        SyntaxProblemKind::BlockNotClosed
        | SyntaxProblemKind::TextNotClosed
        | SyntaxProblemKind::DelimiterMissing
        | SyntaxProblemKind::Other => return None,
    };
    Some(format!(
        "{}{}{}",
        &sql[..replace.start],
        with,
        &sql[replace.end..]
    ))
}

/// Where the first broken statement stops, as an offset; `None` when all parse.
fn first_stop(sql: &str) -> Option<usize> {
    let text = SqlText::new(sql);
    parse_statements_tolerantly(sql)
        .into_iter()
        .find_map(|outcome| match outcome {
            StatementOutcome::Broken { span, .. } => {
                let message = parse_statement_at(&text, span).err()?;
                Some(
                    extract_error_location(&message)
                        .and_then(|location| text.byte_offset(location))
                        .unwrap_or(span.end),
                )
            }
            StatementOutcome::Parsed { .. } => None,
        })
}

#[test]
fn a_claimed_repair_always_parses() {
    let tokens: Vec<LocatedToken> = locate_tokens(CUSTOMER_ORDERS)
        .unwrap()
        .into_iter()
        .filter(|located| {
            !matches!(located.token, sqlparser::tokenizer::Token::Whitespace(_))
        })
        .collect();
    let mut claimed = 0;
    for located in &tokens {
        let sql = format!(
            "{}{}",
            &CUSTOMER_ORDERS[..located.span.start],
            &CUSTOMER_ORDERS[located.span.end..]
        );
        for problem in problems(&sql) {
            let Some(repaired) = apply_claimed_repair(&sql, &problem) else {
                continue;
            };
            claimed += 1;
            let before = first_stop(&sql).unwrap();
            let grown = repaired.len() as isize - sql.len() as isize;
            if let Some(after) = first_stop(&repaired) {
                assert!(
                    after as isize - grown > before as isize
                        || (before == sql.trim_end().len()
                            && after >= repaired.trim_end().len()),
                    "{problem:?} does not repair:\n{sql}"
                );
            }
        }
    }
    assert!(claimed > tokens.len() / 2, "{claimed} of {}", tokens.len());
}

fn fixture_models() -> Vec<(std::path::PathBuf, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut found = Vec::new();
    let mut directories = vec![root];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|extension| extension == "sql")
                && path.components().any(|part| part.as_os_str() == "models")
            {
                let text = std::fs::read_to_string(&path).unwrap();
                found.push((path, text));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn half_typed_text_never_panics() {
    let models = fixture_models();
    assert!(models.len() > 20);
    for (_, text) in models
        .iter()
        .chain([(Default::default(), CUSTOMER_ORDERS.to_string())].iter())
    {
        let mut cuts: Vec<usize> = match locate_tokens(text) {
            Some(tokens) => tokens.iter().map(|located| located.span.end).collect(),
            None => text.char_indices().map(|(offset, _)| offset).collect(),
        };
        cuts.push(text.len());
        for cut in cuts {
            let prefix = &text[..cut];
            split_statements(prefix);
            parse_statements_tolerantly(prefix);
        }
    }
}

#[test]
fn near_names_are_one_or_two_edits_away() {
    let known: Vec<String> =
        ["hub_customer_hkey", "customer_bk", "amount", "customers"]
            .iter()
            .map(|name| name.to_string())
            .collect();
    assert_eq!(
        find_nearest("hub_custmer_hkey", &known),
        Some("hub_customer_hkey")
    );
    assert_eq!(find_nearest("amont", &known), Some("amount"));
    assert_eq!(find_nearest("CUSTMERS", &known), Some("customers"));
    assert_eq!(find_nearest("customer_key", &known), None);
    assert_eq!(edit_distance("form", "from"), 1);
}

/// The fenced blocks of one section of `fixtures/edit/goldens/errors.md`, in order.
pub(crate) fn golden_blocks(section: &str) -> Vec<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/edit/goldens/errors.md");
    let text = std::fs::read_to_string(path).unwrap();
    let section = text
        .split(&format!("\n## {section}\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no section {section}"));
    let section = section.split("\n## ").next().unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .map(|block| block.trim_end().to_string())
        .collect()
}

#[test]
fn every_syntax_golden_matches() {
    let blocks = golden_blocks("sql-syntax");
    let cases = [
        (change_line(26, "        orders.amount"), "26:16-26:22", 0),
        (
            change_line(31, "        ) as order_rank,"),
            "31:24-31:25",
            1,
        ),
        (
            change_line(36, "    left join countries on"),
            "36:25-36:27",
            2,
        ),
        (change_line(37, ""), "38:1-38:7", 3),
        (change_line(37, "))"), "37:2-37:3", 5),
        (change_line(38, "selct"), "38:1-38:6", 6),
        ("select a from t limit 1 over".to_string(), "1:25-1:29", 8),
    ];
    for (sql, expected_place, block) in cases {
        let problem = only_problem(&sql);
        assert_eq!(problem.message, blocks[block]);
        assert_eq!(place(&sql, problem.at), expected_place, "{}", blocks[block]);
    }
    let unclosed = only_problem(&change_line(37, ""));
    assert_eq!(unclosed.related[0].1, blocks[4]);
    let misspelt = only_problem(&change_line(38, "selct"));
    assert_eq!(misspelt.fix.unwrap().title, blocks[7]);
    let scratch = problems("select 1; selct 2; select 3 from; select 4");
    assert_eq!(scratch[1].message, blocks[9]);
    assert_eq!(blocks.len(), 10);
}

/// The parser stops at `over` and no repair helps: the costliest case.
#[test]
fn a_long_broken_statement_is_described_in_bounded_time() {
    let select = "select a.col_one, b.col_two, sum(c.amount) as total from t1 a \
                  join t2 b on a.id = b.id join t3 c on c.id = b.id where a.x > 1 \
                  group by a.col_one, b.col_two";
    let mut sql = String::new();
    while sql.len() < 90_000 {
        sql.push_str(select);
        sql.push_str("\nunion all\n");
    }
    sql.push_str("select a from t limit 1 over");
    let started = std::time::Instant::now();
    assert!(parse_statement_alone(&sql).is_err());
    let one_parse = started.elapsed();
    let started = std::time::Instant::now();
    let problem = only_problem(&sql);
    let describing = started.elapsed();
    assert_eq!(problem.kind, SyntaxProblemKind::Other);
    assert!(
        describing < one_parse * (MAX_REPAIR_PARSES as u32 + 2),
        "one parse {one_parse:?}, describing {describing:?}"
    );
}
