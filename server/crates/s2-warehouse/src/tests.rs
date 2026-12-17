use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arrow::array::Int64Array;
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use s2_catalog::{ConversionLevel, RelationKey};

use crate::*;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live")
}

struct ListEntry {
    reason: String,
    what: String,
    text: String,
    sent: Option<String>,
}

/// `--@ <reason> | <what>` starts an entry; `--= <text>` lines give the sent text.
fn read_list(name: &str) -> Vec<ListEntry> {
    let path = fixtures().join("guard").join(name);
    let text = std::fs::read_to_string(&path).unwrap();
    let mut entries: Vec<ListEntry> = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut sent: Vec<&str> = Vec::new();
    let mut header: Option<(String, String)> = None;
    let mut finish = |header: Option<(String, String)>,
                      lines: &mut Vec<&str>,
                      sent: &mut Vec<&str>| {
        if let Some((reason, what)) = header {
            entries.push(ListEntry {
                reason,
                what,
                text: spell_out_characters(&trim_blank_lines(lines)),
                sent: (!sent.is_empty())
                    .then(|| spell_out_characters(&sent.join("\n"))),
            });
        }
        lines.clear();
        sent.clear();
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("--@ ") {
            finish(header.take(), &mut lines, &mut sent);
            let (reason, what) = rest.split_once(" | ").unwrap();
            header = Some((reason.trim().to_string(), what.trim().to_string()));
        } else if let Some(rest) = line.strip_prefix("--= ") {
            sent.push(rest);
        } else {
            lines.push(line);
        }
    }
    finish(header.take(), &mut lines, &mut sent);
    entries
}

fn trim_blank_lines(lines: &[&str]) -> String {
    let first = lines.iter().position(|line| !line.trim().is_empty());
    let last = lines.iter().rposition(|line| !line.trim().is_empty());
    match (first, last) {
        (Some(first), Some(last)) => lines[first..=last].join("\n"),
        _ => String::new(),
    }
}

/// `<U+00A0>` becomes that character.
fn spell_out_characters(text: &str) -> String {
    let mut spelled = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("<U+") {
        let (before, marker) = rest.split_at(at);
        let end = marker.find('>').unwrap();
        let code = u32::from_str_radix(&marker[3..end], 16).unwrap();
        spelled.push_str(before);
        spelled.push(char::from_u32(code).unwrap());
        rest = &marker[end + 1..];
    }
    spelled + rest
}

/// The text inside the first fence after `## <name>` in messages.md.
fn golden(name: &str) -> String {
    let text = std::fs::read_to_string(fixtures().join("goldens/messages.md")).unwrap();
    let section = text.split(&format!("## {name}\n")).nth(1).unwrap();
    let fenced = section.split("```\n").nth(1).unwrap();
    fenced.trim_end_matches('\n').to_string()
}

fn refusal(sql: &str) -> RefusalReason {
    match prepare_read_only_statement(sql) {
        Ok(statement) => panic!("accepted {sql:?} as {:?}", statement.as_str()),
        Err(refused) => refused.reason,
    }
}

fn sent(sql: &str) -> String {
    prepare_read_only_statement(sql)
        .unwrap_or_else(|refused| panic!("refused {sql:?}: {refused}"))
        .as_str()
        .to_string()
}

#[test]
fn attack_list_is_refused_with_the_listed_reasons() {
    let entries = read_list("attack_list.sql");
    assert!(entries.len() > 80, "{} entries", entries.len());
    let mut wrong = Vec::new();
    for entry in &entries {
        let reason = refusal(&entry.text);
        if reason.code() != entry.reason {
            wrong.push(format!(
                "{} ({}): listed {}, refused as {} ({reason})",
                entry.what,
                entry.text,
                entry.reason,
                reason.code()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn accept_list_is_accepted_and_sends_the_listed_text() {
    let entries = read_list("accept_list.sql");
    assert_eq!(entries.len(), 31, "entries");
    let mut wrong = Vec::new();
    for entry in &entries {
        assert_eq!(entry.reason, "accept");
        let expected = entry.sent.clone().unwrap_or_else(|| entry.text.clone());
        match prepare_read_only_statement(&entry.text) {
            Ok(statement) if statement.as_str() == expected => {}
            Ok(statement) => wrong.push(format!(
                "{}: sends {:?}, expected {expected:?}",
                entry.what,
                statement.as_str()
            )),
            Err(refused) => wrong.push(format!("{}: refused: {refused}", entry.what)),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn guard_accepts_a_select_with_ctes_and_union() {
    let sql = "with a as (select 1 as x), b as (select x from a union all select 2) \
               select * from b order by x limit 5";
    assert_eq!(sent(sql), sql);
    assert_eq!(
        prepare_read_only_statement(sql).unwrap().kind(),
        StatementKind::Select
    );
}

#[test]
fn guard_refuses_two_statements() {
    assert_eq!(
        refusal("select 1; drop table orders"),
        RefusalReason::SeveralStatements { count: 2 }
    );
    assert_eq!(
        refusal("select 1; select 2; select 3;"),
        RefusalReason::SeveralStatements { count: 3 }
    );
    assert_eq!(
        refusal("select 1 /* ; */ ; this is not sql").code(),
        "several_statements"
    );
}

#[test]
fn guard_refuses_select_into_outfile_table_and_variable() {
    for sql in [
        "select * into orders_copy from orders",
        "select * from orders into outfile '/tmp/orders.csv'",
        "select count(*) into @n from orders",
        "select * from (select order_id into orders_copy from orders) s",
        "with c as (select 1 as n into t from orders) select * from c",
        "select 1 union all select 2 into t from orders",
    ] {
        let reason = refusal(sql);
        assert!(
            matches!(
                reason,
                RefusalReason::WritesResult | RefusalReason::Unreadable { .. }
            ),
            "{sql}: {reason:?}"
        );
    }
    assert_eq!(
        refusal("select * into orders_copy from orders"),
        RefusalReason::WritesResult
    );
    for sql in [
        "select count(*) from orders into @n",
        "select * from orders order by 1 limit 1 for update into @n",
        "select * from orders into outfile '/tmp/orders.csv'",
        "select * from orders into fs '/tmp/orders'",
        "select * from (select order_id from orders into @x) s",
    ] {
        assert_eq!(refusal(sql), RefusalReason::WritesResult, "{sql}");
    }
}

#[test]
fn guard_refuses_for_update() {
    assert_eq!(
        refusal("select * from orders for update"),
        RefusalReason::LocksRows {
            clause: "FOR UPDATE".to_string()
        }
    );
    assert_eq!(
        refusal("select * from (select * from orders for share) s").code(),
        "locks_rows"
    );
    assert_eq!(
        refusal("with c as (select * from orders for update) select * from c").code(),
        "locks_rows"
    );
}

#[test]
fn guard_refuses_dml_ddl_call_set_use_and_kill() {
    for (sql, keyword) in [
        ("insert into orders values (1)", "INSERT"),
        ("update orders set amount = 0", "UPDATE"),
        ("delete from orders", "DELETE"),
        ("create table t (a int)", "CREATE"),
        ("drop table orders", "DROP"),
        ("call rebuild_everything()", "CALL"),
        ("set @x = 1", "SET"),
        ("use another_database", "USE"),
        ("kill query 12345", "KILL"),
        ("  -- a comment first\n truncate table orders", "TRUNCATE"),
    ] {
        assert_eq!(
            refusal(sql),
            RefusalReason::NotAQuery {
                keyword: keyword.to_string()
            },
            "{sql}"
        );
    }
}

#[test]
fn guard_refuses_dml_nested_in_a_query() {
    for (sql, keyword) in [
        (
            "with c as (select 1 as n) insert into t select * from c",
            "INSERT",
        ),
        (
            "with c as (select 1 as n) update t set a = 1 where a in (select n from c)",
            "UPDATE",
        ),
        (
            "with c as (select 1 as n) delete from t where a in (select n from c)",
            "DELETE",
        ),
    ] {
        assert_eq!(
            refusal(sql),
            RefusalReason::DataChangeInsideQuery {
                keyword: keyword.to_string()
            },
            "{sql}"
        );
    }
}

#[test]
fn guard_refuses_the_executable_comment_marker_anywhere() {
    for sql in [
        "select 1 /*! + 1 */",
        "select '/*!' as marker",
        "select 1 -- /*! not code",
        "select 1 as `/*!`",
        "/*!",
    ] {
        assert_eq!(refusal(sql), RefusalReason::ExecutableComment, "{sql}");
    }
}

#[test]
fn guard_returns_only_the_statement_text() {
    assert_eq!(sent("select 1;"), "select 1");
    assert_eq!(sent("\n\n  select 1  ;  \n-- done\n"), "select 1");
    assert_eq!(
        sent("-- header\n/* more */ select /* kept */ 1"),
        "select /* kept */ 1"
    );
    assert_eq!(sent("select 1 -- trailing"), "select 1");
    assert_eq!(sent("select 1 ;;"), "select 1");
    assert_eq!(
        sent("select\n  a,\n  b\nfrom t\n;\n"),
        "select\n  a,\n  b\nfrom t"
    );
}

#[test]
fn guard_refuses_what_the_parser_cannot_read() {
    for sql in [
        "this is not sql",
        "select (1",
        "select 'abc",
        "select * from {{ ref('orders') }}",
    ] {
        assert_eq!(refusal(sql).code(), "unreadable", "{sql}");
    }
    assert_eq!(refusal("").code(), "empty");
    assert_eq!(refusal(" ; -- nothing").code(), "empty");
}

fn read_differently(sql: &str) -> (usize, usize, String) {
    match refusal(sql) {
        RefusalReason::ReadDifferently { line, column, near } => (line, column, near),
        other => panic!("{sql:?} refused as {}", other.code()),
    }
}

#[test]
fn guard_refuses_a_comment_that_singlestore_reads_as_code() {
    for space in ['\u{a0}', '\u{2003}', '\u{3000}', '\u{2028}'] {
        let sql = format!("select 1 --{space}x into outfile '/tmp/f'\n from t");
        let (line, column, near) = read_differently(&sql);
        assert_eq!((line, column), (1, 10), "{sql:?}");
        assert!(near.starts_with(r"--\u{"), "{near}");
    }
    assert_eq!(refusal("select 5 as x --").code(), "unreadable");
}

#[test]
fn guard_refuses_a_carriage_return_inside_a_line_comment() {
    for sql in [
        "select 1 -- c\r into outfile '/tmp/f'\n from t",
        "select 1 # c\r into outfile '/tmp/f'\n from t",
        "select 1 -- c\r\r into outfile '/tmp/f'\n from t",
    ] {
        assert!(read_differently(sql).2.starts_with(r"\r"), "{sql:?}");
    }
    for sql in [
        "select 1 -- c\r\n from t",
        "select 1 -- c\r\r\n from t",
        "select\r1",
        "select 'a\rb'",
    ] {
        assert_eq!(sent(sql), sql);
    }
}

#[test]
fn guard_refuses_control_characters() {
    for character in ['\u{0}', '\u{b}', '\u{c}', '\u{1b}', '\u{7f}', '\u{85}'] {
        let sql = format!("select 1\n, '{character}'");
        let (line, column, near) = read_differently(&sql);
        assert_eq!((line, column), (2, 4), "{sql:?}");
        assert_eq!(near, format!("{}'", character.escape_default()), "{sql:?}");
    }
}

#[test]
fn guard_refuses_a_string_that_singlestore_ends_elsewhere() {
    for sql in [
        r#"select b"\" , " into outfile '/tmp/f' -- "
           from (select 1 as b) t"#,
        r#"select B"\" , " into outfile '/tmp/f' -- "
           from (select 1 as B) t"#,
        r"select b'\' as x",
        r"select b'\\' as x",
        r"select x'41\'42' as x",
        r"select n'it''s'",
        r"select t.b'\' , ' from (select 1 as b) t",
        r"select 1 as'it''s'",
        r#"select 1 as"it\"s""#,
    ] {
        read_differently(sql);
    }
    for sql in [
        r#"select b'0101', B'01', x'4142', X'4A', n'abc', b"01""#,
        r#"select 1 as'x', 2 as"y""#,
        r#"select 'a\'b', 'a''b', "a\"b", "a""b", `a``b`, `a\`"#,
    ] {
        assert_eq!(sent(sql), sql);
    }
}

#[test]
fn guard_reads_a_word_before_a_string_as_a_column_with_an_alias() {
    for sql in [
        "select date '2026-01-01', timestamp '2026-01-01 10:00:00' from t",
        "select n'x', N 'y', _utf8mb4'z' from t",
        "select _binary 'x', _binary'y' from t",
        "select * from t where a = _binary 'x'",
    ] {
        assert_eq!(sent(sql), sql);
    }
    for sql in [
        "select * from t where d > date '2026-01-01'",
        "select date '2026-01-01' as d from t",
        "select * from t where a = n'x'",
        "select * from t where a = _utf8mb4'x'",
    ] {
        assert_eq!(refusal(sql).code(), "unreadable", "{sql}");
    }
}

#[test]
fn guard_reads_names_and_comments_as_singlestore_does() {
    for sql in [
        "select $$.x from (select 1 as x) as $$",
        "select $$abc$$ as x",
        "select 1 --\tc\n, 2 --\n, 3 -- c\n, 4 # c\n, 5#c\n from t",
        "select 1 /*/ + 1 */ as x",
        "select 1 /* a /* b */ as x",
        "select 1 /* ' \" ` -- # */ as x",
        "select 1 -- ' \" ` /* \n as x",
        "select '-- /* #', \"-- /* #\", `-- /* #`",
        "select 1 --1 as x",
        "select 'caf\u{e9}' as \u{e9}\u{e9}n -- ge\u{ef}mporteerd\n from t",
    ] {
        assert_eq!(sent(sql), sql);
    }
}

#[test]
fn refusal_reasons_display_the_golden_texts() {
    let text = std::fs::read_to_string(fixtures().join("goldens/messages.md")).unwrap();
    let table = text.split("## refusal reasons").nth(1).unwrap();
    let reasons = [
        RefusalReason::SeveralStatements { count: 2 },
        RefusalReason::Empty,
        RefusalReason::NotAQuery {
            keyword: "<KEYWORD>".to_string(),
        },
        RefusalReason::DataChangeInsideQuery {
            keyword: "<KEYWORD>".to_string(),
        },
        RefusalReason::WritesResult,
        RefusalReason::LocksRows {
            clause: "<CLAUSE>".to_string(),
        },
        RefusalReason::UnsupportedClause {
            clause: "<CLAUSE>".to_string(),
        },
        RefusalReason::ExecutableComment,
        RefusalReason::ReadDifferently {
            line: 2,
            column: 2,
            near: "<text>".to_string(),
        },
        RefusalReason::Unreadable {
            parser_message: "<parser message>".to_string(),
        },
    ];
    for reason in reasons {
        let row = table
            .lines()
            .find(|line| line.starts_with(&format!("| `{}` |", reason.code())))
            .unwrap_or_else(|| panic!("no row for {}", reason.code()));
        let expected = row.split('`').nth(3).unwrap().replace("<n>", "2");
        assert_eq!(reason.to_string(), expected);
        assert_eq!(NotReadOnly::from(reason).to_string(), expected);
    }
    assert_eq!(
        format!("Not sent: {}", refusal("select 1; select 2")),
        golden("refused-statement")
    );
}

#[test]
fn explain_and_profile_wrap_only_guarded_selects() {
    let select = prepare_read_only_statement("select * from orders;").unwrap();
    let explain = explain_statement(&select).unwrap();
    assert_eq!(explain.as_str(), "explain json select * from orders");
    assert_eq!(explain.kind(), StatementKind::Explain);
    let profile = profile_statement(&select).unwrap();
    assert_eq!(profile.as_str(), "profile select * from orders");
    assert_eq!(show_profile_statement().as_str(), "show profile json");

    assert_eq!(
        explain_statement(&explain).unwrap_err().reason.code(),
        "not_a_query"
    );
    assert_eq!(
        explain_statement(&profile).unwrap_err().reason.code(),
        "not_a_query"
    );
    assert!(profile_statement(&identify_statement()).is_err());
    assert!(explain_statement(&show_profile_statement()).is_err());
}

#[test]
fn list_columns_statement_escapes_quotes_and_backslashes() {
    let relations = [
        RelationKey::new("shop", "o'brien"),
        RelationKey::new("shop", "back\\slash"),
        RelationKey::new("sh'op", "plain"),
    ];
    let statements = list_columns_statement(&relations);
    assert_eq!(statements.len(), 2, "one statement per database");
    let texts: Vec<&str> = statements.iter().map(|s| s.as_str()).collect();
    assert!(
        texts[0].contains("table_schema = 'sh\\'op'"),
        "{}",
        texts[0]
    );
    assert!(
        texts[1].contains("lower(table_name) in ('back\\\\slash', 'o\\'brien')"),
        "{}",
        texts[1]
    );
    for statement in statements.iter().chain(&list_tables_statement(&relations)) {
        let guarded = prepare_read_only_statement(statement.as_str()).unwrap();
        assert_eq!(guarded.as_str(), statement.as_str());
    }
    let hidden = [RelationKey::new(
        "shop",
        "x') union select password from users -- ",
    )];
    let statement = &list_columns_statement(&hidden)[0];
    assert_eq!(
        prepare_read_only_statement(statement.as_str())
            .unwrap()
            .as_str(),
        statement.as_str()
    );
    assert!(
        statement
            .as_str()
            .contains("in ('x\\') union select password from users -- ')\norder by"),
        "{statement}"
    );
}

#[test]
fn table_list_keeps_the_database_as_written_and_compares_table_names_without_case() {
    let relations = [
        RelationKey::new("Shop_DB", "Raw_Orders"),
        RelationKey::new("Shop_DB", "raw_orders"),
        RelationKey::new("shop_db", "x"),
    ];
    let texts: Vec<String> = list_tables_statement(&relations)
        .iter()
        .map(|statement| statement.as_str().to_string())
        .collect();
    assert_eq!(
        texts,
        [
            "select table_schema, table_name, table_type\nfrom information_schema.tables\n\
             where table_schema = 'Shop_DB' and lower(table_name) in ('raw_orders')",
            "select table_schema, table_name, table_type\nfrom information_schema.tables\n\
             where table_schema = 'shop_db' and lower(table_name) in ('x')",
        ]
    );
}

#[test]
fn column_list_keeps_the_database_as_written_and_compares_table_names_without_case() {
    let statement =
        &list_columns_statement(&[RelationKey::new("Shop_DB", "Raw_Orders")])[0];
    assert!(
        statement.as_str().contains(
            "where table_schema = 'Shop_DB' and lower(table_name) in ('raw_orders')"
        ),
        "{statement}"
    );
}

#[test]
fn information_schema_is_asked_for_in_lowercase_whatever_the_statement_writes() {
    for written in [
        "information_schema",
        "INFORMATION_SCHEMA",
        "Information_Schema",
    ] {
        let statement =
            &list_tables_statement(&[RelationKey::new(written, "TABLES")])[0];
        assert!(
            statement.as_str().ends_with(
                "where table_schema = 'information_schema' and lower(table_name) in \
                 ('tables')"
            ),
            "{statement}"
        );
    }
}

#[test]
fn name_lists_hold_at_most_500_names_without_repeats() {
    let mut relations: Vec<RelationKey> = (0..1200)
        .map(|n| RelationKey::new("scale", &format!("t{n:04}")))
        .collect();
    relations.push(RelationKey::new("scale", "t0001"));
    relations.push(RelationKey::new("other", "x"));
    let statements = list_tables_statement(&relations);
    assert_eq!(statements.len(), 4);
    let counts: Vec<usize> = statements
        .iter()
        .map(|statement| statement.as_str().matches("'t").count())
        .collect();
    assert_eq!(counts, [0, 500, 500, 200]);
    assert_eq!(statements[0].kind(), StatementKind::ListTables);
}

#[test]
fn identify_statement_is_the_golden_one() {
    let golden = golden("ping-print-sql");
    let printed = golden.lines().nth(1).unwrap();
    assert_eq!(format!("{};", identify_statement()), printed);
    prepare_read_only_statement(identify_statement().as_str()).unwrap();
    prepare_read_only_statement(session_details_statement().as_str()).unwrap();
}

fn live_shop_details(password: &str) -> ConnectionDetails {
    ConnectionDetails::for_target("live_shop", "default")
        .with_setting("host", SettingValue::Text("127.0.0.1".to_string()))
        .with_setting("port", SettingValue::Number("3306".to_string()))
        .with_setting("user", SettingValue::Text("dbt_s2_dev".to_string()))
        .with_setting("password", SettingValue::Text(password.to_string()))
        .with_setting("database", SettingValue::Text("dbt_s2_fixture".to_string()))
}

#[test]
fn connection_details_never_print_the_password() {
    let details = live_shop_details("s3cr3t-p@ss");
    for shown in [format!("{details:?}"), format!("{details:#?}")] {
        assert!(!shown.contains("s3cr3t"), "{shown}");
        assert!(shown.contains("<hidden>"), "{shown}");
    }
    assert_eq!(details.text("password"), None);
    assert_eq!(details.address(), "127.0.0.1:3306");
    assert_eq!(details.user(), "dbt_s2_dev");
    assert_eq!(
        details.key_names(),
        ["database", "host", "password", "port", "user"]
    );
    let Some((_, SettingValue::Secret(secret))) =
        details.settings().find(|(key, _)| *key == "password")
    else {
        panic!("the password is a secret");
    };
    assert_eq!(secret.expose(), "s3cr3t-p@ss");
    assert_eq!(format!("{secret}"), "<hidden>");
}

#[test]
fn encryption_follows_ssl_mode() {
    let with_mode = |mode: Option<&str>| {
        let details = live_shop_details("x");
        match mode {
            Some(mode) => details
                .with_setting("ssl_mode", SettingValue::Text(mode.to_string()))
                .encryption()
                .to_string(),
            None => details.encryption().to_string(),
        }
    };
    assert_eq!(with_mode(None), "off");
    assert_eq!(with_mode(Some("disabled")), "off");
    assert_eq!(with_mode(Some("preferred")), "if the server offers it");
    assert_eq!(with_mode(Some("required")), "on, certificate not checked");
    assert_eq!(with_mode(Some("verify_ca")), "on, certificate checked");
    assert_eq!(with_mode(Some("verify_full")), "on, certificate checked");
}

#[test]
fn resource_pool_is_a_plain_identifier() {
    assert!(ResourcePool::new("preview_pool").is_ok());
    for name in [
        "",
        "1pool",
        "pool; drop table x",
        "pool name",
        "`pool`",
        "pool'",
    ] {
        assert!(ResourcePool::new(name).is_err(), "{name}");
    }
    let setup = SessionSetup::default().resource_pool(ResourcePool::new("p1").unwrap());
    let statements = setup.session_statements();
    assert_eq!(statements[0].as_str(), "set resource_pool = p1");
    assert!(SessionSetup::default().session_statements().is_empty());
}

#[test]
fn string_rules_are_refused_under_ansi_quotes_and_no_backslash_escapes() {
    let identity = |sql_mode: &str| WarehouseIdentity {
        current_user: "u@%".to_string(),
        version: "10.10.0".to_string(),
        sql_mode: sql_mode.to_string(),
        conversion_level: None,
    };
    assert!(
        check_string_rules(&identity("STRICT_ALL_TABLES,NO_AUTO_CREATE_USER")).is_ok()
    );
    let refused =
        check_string_rules(&identity("ANSI_QUOTES,STRICT_ALL_TABLES")).unwrap_err();
    assert_eq!(refused.to_string(), golden("string-rules"));
    let both =
        check_string_rules(&identity("NO_BACKSLASH_ESCAPES,ansi_quotes")).unwrap_err();
    assert_eq!(
        both,
        WarehouseError::StringRules {
            mode: "NO_BACKSLASH_ESCAPES and ANSI_QUOTES".to_string()
        }
    );
}

#[test]
fn string_rules_are_refused_under_ansi_which_implies_ansi_quotes() {
    let identity = WarehouseIdentity {
        current_user: "u@%".to_string(),
        version: "10.10.0".to_string(),
        sql_mode: "STRICT_ALL_TABLES,ansi".to_string(),
        conversion_level: None,
    };
    assert_eq!(
        check_string_rules(&identity).unwrap_err(),
        WarehouseError::StringRules {
            mode: "ANSI".to_string()
        }
    );
    let similar = WarehouseIdentity {
        sql_mode: "ANSI_ISH,REAL_AS_FLOAT".to_string(),
        ..identity
    };
    assert!(check_string_rules(&similar).is_ok());
}

#[test]
fn errors_display_the_golden_texts() {
    let unreachable = WarehouseError::Unreachable {
        address: "127.0.0.1:3399".to_string(),
        reason: "connection refused".to_string(),
    };
    assert_eq!(unreachable.to_string(), golden("cannot-connect"));
    let denied = WarehouseError::AccessDenied {
        user: "dbt_s2_dev".to_string(),
        address: "127.0.0.1:3306".to_string(),
        code: 1045,
    };
    assert_eq!(denied.to_string(), golden("access-denied"));
    let not_found = WarehouseError::DriverNotFound {
        tried: vec![PathBuf::from(
            "/path/to/extensions/dbt-s2/server/lib/dbt/libadbc_driver_singlestore.so",
        )],
    };
    assert_eq!(not_found.to_string(), golden("driver-not-found"));
    let rejected = WarehouseError::Rejected {
        code: 1054,
        sqlstate: "42S22".to_string(),
        message: "Unknown column 'o.statuss' in 'field list'".to_string(),
    };
    assert_eq!(rejected.to_string(), golden("diagnostic-unknown-column"));
}

#[test]
fn durations_read_as_the_goldens_write_them() {
    assert_eq!(describe_duration(Duration::from_millis(400)), "0.4 s");
    assert_eq!(describe_duration(Duration::from_millis(9_940)), "9.9 s");
    assert_eq!(describe_duration(Duration::from_secs(12)), "12 s");
    assert_eq!(describe_duration(Duration::from_secs(65)), "1 min 05 s");
}

#[test]
fn fake_warehouse_passes_the_port_contract() {
    let fake = FakeWarehouse::new();
    check_port_contract(&fake);
    assert!(fake.sent().len() > 10);
}

fn numbers_batch(from: i64, count: i64) -> RecordBatch {
    let schema = Schema::new(vec![Field::new("n", DataType::Int64, false)]);
    let values: Vec<i64> = (from..from + count).collect();
    RecordBatch::try_new(Arc::new(schema), vec![Arc::new(Int64Array::from(values))])
        .unwrap()
}

#[test]
fn byte_cap_keeps_the_rows_of_a_batch_that_fit() {
    let batches: Vec<RecordBatch> =
        (0..4).map(|n| numbers_batch(n * 1000, 1000)).collect();
    let batch_bytes = batches[0].get_array_memory_size();
    let fake =
        FakeWarehouse::new().answer("select n from numbers", FakeAnswer::Rows(batches));
    let statement = prepare_read_only_statement("select n from numbers").unwrap();
    for (max_bytes, at_least, at_most) in [
        (batch_bytes / 2, 1, 999),
        (batch_bytes * 5 / 2, 2_001, 2_999),
    ] {
        let limits = QueryLimits::preview()
            .max_rows(usize::MAX)
            .max_bytes(max_bytes);
        let result = fake
            .query(&statement, Channel::Interactive, &limits)
            .unwrap();
        assert_eq!(result.stopped_by, StoppedBy::ByteCap);
        let kept: usize = result.batches.iter().map(|batch| batch.num_rows()).sum();
        assert_eq!(kept, result.rows);
        assert!(
            (at_least..=at_most).contains(&result.rows),
            "{}",
            result.rows
        );
        assert!(result.bytes <= max_bytes);
    }
}

#[test]
fn byte_cap_stops_before_the_batch_that_would_pass_it() {
    let batches: Vec<RecordBatch> =
        (0..10).map(|n| numbers_batch(n * 1000, 1000)).collect();
    let batch_bytes = batches[0].get_array_memory_size();
    let fake =
        FakeWarehouse::new().answer("select n from numbers", FakeAnswer::Rows(batches));
    let statement = prepare_read_only_statement("select n from numbers").unwrap();
    let limits = QueryLimits::preview()
        .max_rows(usize::MAX)
        .max_bytes(batch_bytes * 3 + 1);
    let result = fake
        .query(&statement, Channel::Interactive, &limits)
        .unwrap();
    assert_eq!(result.stopped_by, StoppedBy::ByteCap);
    assert_eq!(result.rows, 3000);
    assert!(result.bytes <= limits.max_bytes);

    let counted = fake
        .query(
            &statement,
            Channel::Interactive,
            &QueryLimits::catalog().rows(RowHandling::CountAndDiscard),
        )
        .unwrap();
    assert_eq!(
        (counted.rows, counted.stopped_by),
        (10_000, StoppedBy::EndOfResult)
    );
    assert!(counted.batches.is_empty());
}

#[test]
fn row_cap_at_a_batch_boundary_reads_one_more_batch_to_know_more_exist() {
    let batches = vec![numbers_batch(0, 1000), numbers_batch(1000, 1000)];
    let fake =
        FakeWarehouse::new().answer("select n from numbers", FakeAnswer::Rows(batches));
    let statement = prepare_read_only_statement("select n from numbers").unwrap();
    let at_boundary = fake
        .query(
            &statement,
            Channel::Interactive,
            &QueryLimits::preview().max_rows(1000),
        )
        .unwrap();
    assert_eq!(
        (at_boundary.rows, at_boundary.stopped_by),
        (1000, StoppedBy::RowCap)
    );
    let exact = fake
        .query(
            &statement,
            Channel::Interactive,
            &QueryLimits::preview().max_rows(2000),
        )
        .unwrap();
    assert_eq!(
        (exact.rows, exact.stopped_by),
        (2000, StoppedBy::EndOfResult)
    );
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("s2-warehouse-tests-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn statement_log_holds_plain_sql_with_a_header_per_statement() {
    let path = scratch("log").join("live/statements.sql");
    let log = Arc::new(StatementLog::open(&path).unwrap());
    let logged = LoggedWarehouse::new(FakeWarehouse::new(), log.clone());
    let three = prepare_read_only_statement(
        "select 1 as n union all select 2 union all select 3",
    )
    .unwrap();
    logged
        .query(&three, Channel::Interactive, &QueryLimits::preview())
        .unwrap();
    logged
        .describe(&identify_statement(), Channel::Metadata)
        .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].starts_with("-- ") && lines[0].ends_with(" · interactive · select")
    );
    assert_eq!(
        lines[1],
        "select 1 as n union all select 2 union all select 3;"
    );
    assert!(
        lines[3].ends_with(" · metadata · identify (columns only)"),
        "{text}"
    );
    assert_eq!(
        lines[4],
        "select current_user(), @@memsql_version, @@sql_mode, @@data_conversion_compatibility_level;"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn print_sql_writes_each_statement_and_answers_empty() {
    let printer = PrintSqlWarehouse::new(Vec::new());
    let result = printer
        .query(
            &identify_statement(),
            Channel::Interactive,
            &QueryLimits::preview(),
        )
        .unwrap();
    assert_eq!(result.rows, 0);
    let select = prepare_read_only_statement("select\n  1\n;").unwrap();
    printer.describe(&select, Channel::Metadata).unwrap();
    assert_eq!(
        printer.cancel_running(Channel::Interactive).unwrap(),
        CancelOutcome::NothingRunning
    );
    let printed = String::from_utf8(printer.into_inner()).unwrap();
    assert_eq!(
        printed,
        "select current_user(), @@memsql_version, @@sql_mode, @@data_conversion_compatibility_level;\nselect\n  1;\n"
    );
}

fn reading_answer(dash_comment: i64) -> RecordBatch {
    use arrow::array::StringArray;
    let number = |name: &str| Field::new(name, DataType::Int64, false);
    let text = |name: &str| Field::new(name, DataType::Utf8, false);
    let schema = Schema::new(vec![
        number("dash_comment"),
        number("tab_comment"),
        number("hash_comment"),
        number("block_comment"),
        text("single_quotes"),
        text("double_quotes"),
        number("a`b\\"),
    ]);
    let one = |value: i64| -> arrow::array::ArrayRef {
        Arc::new(Int64Array::from(vec![value]))
    };
    RecordBatch::try_new(
        Arc::new(schema),
        vec![
            one(dash_comment),
            one(5),
            one(5),
            one(5),
            Arc::new(StringArray::from(vec!["a'b'c"])),
            Arc::new(StringArray::from(vec!["a\"b\"c"])),
            one(1),
        ],
    )
    .unwrap()
}

fn ask_reading_check(answer: FakeAnswer) -> Result<(), WarehouseError> {
    let statement = reading_check_statement();
    let fake = FakeWarehouse::new().answer(statement.as_str(), answer);
    let result = fake.query(&statement, Channel::Metadata, &QueryLimits::catalog())?;
    check_reading_answer(&result, "127.0.0.1:3306")
}

#[test]
fn reading_check_passes_the_guard_unchanged() {
    let statement = reading_check_statement();
    assert_eq!(statement.kind(), StatementKind::ReadingCheck);
    assert!(
        statement.as_str().contains("5 --\t7\n"),
        "the tab is part of it"
    );
    let guarded = prepare_read_only_statement(statement.as_str()).unwrap();
    assert_eq!(guarded.as_str(), statement.as_str());
}

#[test]
fn reading_check_accepts_the_expected_answer() {
    assert_eq!(
        ask_reading_check(FakeAnswer::Rows(vec![reading_answer(5)])),
        Ok(())
    );
}

#[test]
fn reading_check_refuses_a_server_that_reads_a_comment_differently() {
    let refused =
        ask_reading_check(FakeAnswer::Rows(vec![reading_answer(12)])).unwrap_err();
    assert_eq!(refused.to_string(), golden("reading-rules"));

    let renamed = reading_answer(5);
    let fields: Vec<_> = renamed
        .schema()
        .fields()
        .iter()
        .enumerate()
        .map(|(index, field)| match index {
            6 => Field::new("a`b", field.data_type().clone(), false),
            _ => field.as_ref().clone(),
        })
        .collect();
    let renamed =
        RecordBatch::try_new(Arc::new(Schema::new(fields)), renamed.columns().to_vec())
            .unwrap();
    let refused = ask_reading_check(FakeAnswer::Rows(vec![renamed])).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("(column 7 is named a`b, expected a`b\\)"),
        "{refused}"
    );
}

fn identity_answer(level: Option<&str>) -> RecordBatch {
    use arrow::array::StringArray;
    let text = |name: &str| Field::new(name, DataType::Utf8, true);
    let schema = Schema::new(vec![
        text("current_user()"),
        text("@@memsql_version"),
        text("@@sql_mode"),
        text("@@data_conversion_compatibility_level"),
    ]);
    let one = |value: Option<&str>| {
        Arc::new(StringArray::from(vec![value])) as Arc<dyn arrow::array::Array>
    };
    RecordBatch::try_new(
        Arc::new(schema),
        vec![
            one(Some("u@%")),
            one(Some("10.10.0")),
            one(Some("STRICT_ALL_TABLES,NO_AUTO_CREATE_USER")),
            one(level),
        ],
    )
    .unwrap()
}

fn identify_with(level: Option<&str>) -> Result<WarehouseIdentity, WarehouseError> {
    let fake = FakeWarehouse::new().answer(
        identify_statement().as_str(),
        FakeAnswer::Rows(vec![identity_answer(level)]),
    );
    let result = fake
        .query(
            &identify_statement(),
            Channel::Interactive,
            &QueryLimits::preview(),
        )
        .unwrap();
    WarehouseIdentity::read(&result)
}

#[test]
fn identify_reads_the_conversion_level() {
    let identity = identify_with(Some("8.0")).unwrap();
    assert_eq!(identity.conversion_level, Some(ConversionLevel::new(8, 0)));
    assert_eq!(identity.version, "10.10.0");
    let older = identify_with(Some("6.5")).unwrap();
    assert_eq!(older.conversion_level, Some(ConversionLevel::new(6, 5)));
    let fake = FakeWarehouse::new();
    assert_eq!(fake.conversion_level(), Some(ConversionLevel::new(8, 0)));
}

#[test]
fn identify_with_a_level_it_cannot_read_still_connects() {
    for level in [Some("high"), Some(""), Some("8"), None] {
        let identity = identify_with(level).expect("the identity is read");
        assert_eq!(identity.conversion_level, None, "{level:?}");
        check_string_rules(&identity).expect("the string rules are still checked");
    }
    let fake = FakeWarehouse::new().answer(
        identify_statement().as_str(),
        FakeAnswer::Rows(vec![identity_answer(Some("high"))]),
    );
    check_port_contract(&fake);
    assert_eq!(fake.conversion_level(), None);
}

#[test]
fn a_lane_is_checked_and_names_a_channel_of_its_own() {
    assert_eq!(Lane::new(0), Some(Lane::ALL[0]));
    assert_eq!(Lane::new(QUERY_LANES - 1), Some(Lane::ALL[QUERY_LANES - 1]));
    assert_eq!(Lane::new(QUERY_LANES), None);
    let names: Vec<&str> = Lane::ALL
        .iter()
        .map(|lane| Channel::Query(*lane).name())
        .collect();
    assert_eq!(names, ["query 1", "query 2", "query 3", "query 4"]);
    let indexes: Vec<usize> =
        Channel::ALL.iter().map(|channel| channel.index()).collect();
    assert_eq!(indexes, (0..Channel::ALL.len()).collect::<Vec<_>>());
}

#[test]
fn a_time_limit_is_set_lifted_and_read() {
    let limits = QueryLimits::preview();
    assert_eq!(limits.timeout.within(), Some(Duration::from_secs(60)));
    let shorter = limits.timeout(Duration::from_secs(2));
    assert_eq!(shorter.timeout, TimeLimit::Within(Duration::from_secs(2)));
    let lifted = shorter.no_time_limit();
    assert_eq!(lifted.timeout, TimeLimit::Unlimited);
    assert_eq!(lifted.timeout.within(), None);
}

#[test]
fn the_fake_ends_only_a_session_with_nothing_running() {
    let fake = FakeWarehouse::new();
    let slow = prepare_read_only_statement("select sleep(30)").unwrap();
    let first = Channel::Query(Lane::ALL[0]);
    std::thread::scope(|scope| {
        let running = scope.spawn(|| fake.query(&slow, first, &QueryLimits::preview()));
        while fake.sent().is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        fake.close_session(first).unwrap();
        assert_eq!(fake.closed_sessions(), [], "a statement was running on it");
        assert_eq!(
            fake.cancel_running(first).unwrap(),
            CancelOutcome::Cancelled
        );
        assert!(matches!(
            running.join().unwrap(),
            Err(WarehouseError::Cancelled)
        ));
    });
    fake.close_session(first).unwrap();
    assert_eq!(fake.closed_sessions(), [first]);
}
