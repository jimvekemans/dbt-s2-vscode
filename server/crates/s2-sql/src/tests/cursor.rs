use std::path::{Path, PathBuf};

use crate::keywords::gather_following_keywords_unreduced;
use crate::*;

/// `▮` marks the cursor.
fn parse_at(text: &str) -> MarkedParse {
    let cursor = text.find('▮').expect("a cursor");
    let sql = text.replacen('▮', "", 1);
    parse_with_cursor_marker(&sql, cursor)
}

fn marked_text(parse: &MarkedParse) -> String {
    match parse.statement() {
        Some(statement) => statement.parsed.text.as_str().to_string(),
        None => panic!("not parsed: {parse:?}"),
    }
}

fn place_of(text: &str) -> CursorPlace {
    parse_at(text).place().cloned().expect("a place")
}

#[test]
fn marker_after_a_dot_is_a_column_of_that_input() {
    let parse = parse_at("select links.▮ from links");
    assert!(matches!(parse, MarkedParse::Parsed(_)), "{parse:?}");
    assert_eq!(
        marked_text(&parse),
        format!("select links.{CURSOR_MARKER} from links")
    );
    let place = parse.place().unwrap();
    assert_eq!(place.qualifier, vec!["links".to_string()]);
    assert_eq!(place.clause, Clause::SelectList);
    assert_eq!(place.slot, Slot::Name);
}

#[test]
fn the_word_being_typed_is_replaced_by_the_marker() {
    let parse = parse_at("select cust▮omer_bk, b from t");
    assert_eq!(
        marked_text(&parse),
        format!("select {CURSOR_MARKER}, b from t")
    );
    assert_eq!(parse.place().unwrap().typed, TextSpan::new(7, 11));
}

#[test]
fn at_the_start_of_a_word_the_marker_goes_before_it() {
    let parse = parse_at("select a from t join u on ▮u.k = t.k");
    assert!(
        marked_text(&parse).contains(&format!("on {CURSOR_MARKER} and u.k = t.k")),
        "{}",
        marked_text(&parse)
    );
}

#[test]
fn the_place_names_the_cte_the_cursor_is_in() {
    let place = place_of("with a as (select 1), hub_x (k) as (select * from ▮");
    assert_eq!(place.cte.as_deref(), Some("hub_x"));
    let place = place_of("with a as (select 1) select cast(▮");
    assert_eq!(place.cte, None);
}

#[test]
fn inside_a_cte_the_text_after_it_is_left_out() {
    let parse =
        parse_at("with a as (select ▮ from t), b as (select 1 from a) select * from b");
    assert_eq!(
        marked_text(&parse),
        format!("with a as (select {CURSOR_MARKER} from t) select 1")
    );
}

#[test]
fn marker_in_an_unfinished_clause_parses_after_the_cut() {
    let parse = parse_at("select a from t where b = 1 and c between ▮");
    assert!(matches!(parse, MarkedParse::ParsedAfterCut(_)), "{parse:?}");
    assert_eq!(
        marked_text(&parse),
        format!("select a from t where b = 1 and {CURSOR_MARKER}")
    );
    let forward = parse_at("with x as (select a from t where ▮");
    assert!(matches!(forward, MarkedParse::Parsed(_)), "{forward:?}");
    assert!(marked_text(&forward).ends_with(") select 1"));
}

#[test]
fn a_new_item_before_an_existing_one_gets_its_comma() {
    let parse = parse_at("select a,\n    ▮\n    max(b) from t");
    assert!(matches!(parse, MarkedParse::ParsedAfterCut(_)), "{parse:?}");
    assert_eq!(
        marked_text(&parse),
        format!("select a,\n    {CURSOR_MARKER}, \n    max(b) from t")
    );
    let condition = parse_at("select a from t where ▮ b = 1");
    let words: Vec<String> = marked_text(&condition)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    assert!(
        words
            .join(" ")
            .contains(&format!("where {CURSOR_MARKER} and b = 1"))
    );
}

#[test]
fn only_the_statement_around_the_cursor_is_parsed() {
    let parse = parse_at("set x = 1; select ▮ from t; select 2");
    assert_eq!(
        marked_text(&parse),
        format!(" select {CURSOR_MARKER} from t")
    );
}

#[test]
fn broken_text_falls_back_to_the_tables_it_names() {
    let parse = parse_at(
        "select a from s.t as x join u on x.a = u.a where b in in (▮) garbage",
    );
    let MarkedParse::Unreadable(scanned) = parse else {
        panic!("expected a scan, got {parse:?}");
    };
    let names: Vec<(Vec<String>, Option<String>)> = scanned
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
fn marker_inside_a_string_or_comment_is_nothing() {
    let cases = [
        ("select 'ab▮c' from t", Inert::String),
        ("select 'abc▮", Inert::String),
        ("select a -- note▮\nfrom t", Inert::Comment),
        ("select a /* note ▮ */ from t", Inert::Comment),
        ("select a from t where b > 12▮", Inert::Number),
    ];
    for (text, inert) in cases {
        match parse_at(text) {
            MarkedParse::NothingHere(found) => assert_eq!(found, inert, "{text}"),
            other => panic!("{text}: {other:?}"),
        }
    }
    assert!(matches!(
        parse_at("select 'abc' ▮ from t"),
        MarkedParse::Parsed(_)
    ));
}

#[test]
fn the_clause_is_read_from_the_words_before_the_cursor() {
    let cases = [
        ("select ▮", Clause::SelectList),
        ("select a, max(b, ▮", Clause::SelectList),
        ("select a from ▮", Clause::From),
        ("select a from t left join ▮", Clause::From),
        ("select a from t join u on ▮", Clause::JoinCondition),
        ("select a from t where a = 1 and (b or ▮", Clause::Where),
        ("select a from t group by ▮", Clause::GroupBy),
        ("select a from t group by a having ▮", Clause::Having),
        ("select a from t order by ▮", Clause::OrderBy),
        ("select row_number() over (partition by ▮", Clause::Window),
        (
            "select row_number() over (partition by a order by ▮",
            Clause::Window,
        ),
        ("select a from t window w as (order by ▮", Clause::Window),
        ("with x as (select a from t order by ▮", Clause::OrderBy),
        ("select group_concat(a order by ▮", Clause::SelectList),
        ("select a from t limit ▮", Clause::Limit),
        ("with x as (▮", Clause::QueryStart),
        ("select a from (▮", Clause::From),
        ("select a from t union ▮", Clause::QueryStart),
    ];
    for (text, clause) in cases {
        assert_eq!(place_of(text).clause, clause, "{text}");
    }
}

#[test]
fn a_word_of_a_call_is_not_a_clause() {
    let cases = [
        (
            "select trim(both ' ' from ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        (
            "select substring(code from ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        (
            "select substring(code from 1 for ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        ("select position('-' in ▮", Clause::SelectList, Slot::Name),
        (
            "select convert(code using ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        ("select cast(code as ▮", Clause::SelectList, Slot::NewName),
        (
            "select group_concat(code order by ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        (
            "select group_concat(code separator ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        (
            "select percentile_cont(0.5) within group (order by ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        (
            "select rank() over (partition by a order by ▮",
            Clause::Window,
            Slot::Name,
        ),
        (
            "select a from t where extract(year from ▮",
            Clause::Where,
            Slot::Name,
        ),
        (
            "select a from t join u on extract(year from ▮",
            Clause::JoinCondition,
            Slot::Name,
        ),
        (
            "select md5(concat(trim(both ' ' from replace(coalesce(trim((▮",
            Clause::SelectList,
            Slot::Name,
        ),
        (
            "select a from t where a in (select trim(x from ▮",
            Clause::SelectList,
            Slot::Name,
        ),
        (
            "select a from t group by substring(a from ▮",
            Clause::GroupBy,
            Slot::Name,
        ),
        ("select a from (▮", Clause::From, Slot::Name),
    ];
    for (text, clause, slot) in cases {
        let place = place_of(text);
        assert_eq!((place.clause, place.slot), (clause, slot), "{text}");
    }
}

const GROUP_ONE: &str = "select o.id, c.name\nfrom (orders as o inner join customers as c on o.customer_id = c.id)";
const GROUP_NESTED: &str = "select o.id\nfrom (((orders as o left outer join customers as c on o.customer_id = c.id)\n    left join countries as k on c.country = k.code)\n    left join segments as s on c.segment = s.code)";
const GROUP_JOINED: &str = "select o.id\nfrom stores as st\njoin (orders as o left outer join customers as c on o.customer_id = c.id) on st.id = o.store_id";

/// The cursor put in place of the first `word` after `after` in `text`.
fn put_cursor(text: &str, after: &str, word: &str) -> String {
    let at = text.find(after).expect("the anchor") + after.len();
    let found = text[at..].find(word).expect("the word") + at;
    format!("{}▮{}", &text[..found], &text[found + word.len()..])
}

/// In place and forward (the text cut at the cursor).
fn both_ways(text: &str) -> [String; 2] {
    let cut = text.find('▮').unwrap() + '▮'.len_utf8();
    [text.to_string(), text[..cut].to_string()]
}

#[test]
fn a_join_group_in_brackets_reads_like_the_from_around_it() {
    let cases = [
        (put_cursor(GROUP_ONE, "from (", "orders"), Clause::From),
        (
            put_cursor(GROUP_ONE, "inner join ", "customers"),
            Clause::From,
        ),
        (
            put_cursor(GROUP_ONE, " on ", "o.customer_id"),
            Clause::JoinCondition,
        ),
        (put_cursor(GROUP_NESTED, "from (((", "orders"), Clause::From),
        (
            put_cursor(GROUP_NESTED, "left outer join ", "customers"),
            Clause::From,
        ),
        (
            put_cursor(GROUP_NESTED, "left join ", "countries"),
            Clause::From,
        ),
        (
            put_cursor(GROUP_NESTED, "c.country = ", "k.code"),
            Clause::JoinCondition,
        ),
        (
            put_cursor(GROUP_NESTED, "c.segment = s.", "code"),
            Clause::JoinCondition,
        ),
        (put_cursor(GROUP_JOINED, "join (", "orders"), Clause::From),
        (
            put_cursor(GROUP_JOINED, "outer join ", "customers"),
            Clause::From,
        ),
        (
            put_cursor(GROUP_JOINED, "c on ", "o.customer_id"),
            Clause::JoinCondition,
        ),
        (
            put_cursor(GROUP_JOINED, ") on ", "st.id"),
            Clause::JoinCondition,
        ),
        ("select a from t, (▮".to_string(), Clause::From),
        ("select a from t, (u join ▮".to_string(), Clause::From),
    ];
    for (text, clause) in &cases {
        for text in both_ways(text) {
            let place = place_of(&text);
            assert_eq!((place.clause, place.slot), (*clause, Slot::Name), "{text}");
        }
    }
    let opened = place_of("select a from (▮");
    assert_eq!(opened.open_parenthesis, OpenParenthesis::QueryOrTables);
    let with_table = place_of("select a from (▮ as o join b on 1 = 1)");
    assert_eq!(with_table.open_parenthesis, OpenParenthesis::Other);
    // A call in a group's condition stays a call.
    let call = place_of("select a from (t join u on trim(both ' ' from ▮");
    assert_eq!(call.clause, Clause::JoinCondition);
}

#[test]
fn the_slot_says_whether_a_name_can_be_written() {
    let cases = [
        ("select ▮", Slot::Name),
        ("select a, ▮", Slot::Name),
        ("select a ▮", Slot::Continuation),
        ("select * ▮", Slot::Continuation),
        ("select a * ▮", Slot::Name),
        ("select a from joined ▮", Slot::Continuation),
        ("select a from joined wh▮", Slot::Continuation),
        ("select a as ▮", Slot::NewName),
        ("with x as (select 1), ▮", Slot::NewName),
        ("select a from t where a = ▮", Slot::Name),
        ("select a from t where a is ▮", Slot::Continuation),
    ];
    for (text, slot) in cases {
        assert_eq!(place_of(text).slot, slot, "{text}");
    }
}

#[test]
fn the_open_call_counts_its_arguments() {
    let call = locate_open_call("select max(date_format(order_ts, ").unwrap();
    assert_eq!(
        call,
        OpenCall {
            name: "date_format".into(),
            argument: 1
        }
    );
    let call = locate_open_call("select coalesce(a, (b + c), ").unwrap();
    assert_eq!(call.argument, 2);
    assert_eq!(locate_open_call("select a from t where a in ("), None);
    assert_eq!(locate_open_call("select max(a) from t where "), None);
}

#[test]
fn distinct_is_offered_only_right_after_select() {
    assert!(gather_following_keywords("select ").contains(&"distinct"));
    for prefix in ["select a, ", "select a from t where ", "select a from t "] {
        let found = gather_following_keywords(prefix);
        assert!(!found.contains(&"distinct"), "{prefix}: {found:?}");
    }
}

#[test]
fn after_a_from_item_the_clauses_and_joins_follow() {
    let found = gather_following_keywords("select a from joined ");
    for keyword in ["where", "group", "order", "limit", "join", "left", "union"] {
        assert!(found.contains(&keyword), "{keyword} missing from {found:?}");
    }
    for keyword in ["select", "then", "case", "from"] {
        assert!(!found.contains(&keyword), "{keyword} in {found:?}");
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// Jinja replaced the simplest way: a `ref` by its model's name, a `source` by
/// `source.table`, `import_chunked` by its CTE, `this` by a name, any other tag by nothing.
fn fill_jinja(template: &str) -> String {
    let mut sql = String::new();
    let mut rest = template;
    while let Some(start) = rest.find(['{']) {
        let opening = &rest[start..];
        let closing = match opening.get(..2) {
            Some("{{") => "}}",
            Some("{%") => "%}",
            Some("{#") => "#}",
            _ => {
                sql.push_str(&rest[..start + 1]);
                rest = &rest[start + 1..];
                continue;
            }
        };
        sql.push_str(&rest[..start]);
        let end = opening.find(closing).map_or(opening.len(), |at| at + 2);
        let inner = &opening[..end];
        let quoted: Vec<&str> = inner.split('\'').skip(1).step_by(2).collect();
        if inner.contains("import_chunked(") {
            let model = quoted.first().copied().unwrap_or_default();
            sql.push_str(&format!("{model} as (select * from {model})"));
        } else if inner.contains("ref(") {
            sql.push_str(quoted.last().copied().unwrap_or_default());
        } else if inner.contains("source(") {
            sql.push_str(&quoted.join("."));
        } else if inner.contains("this") {
            sql.push_str("s2_jinja_value");
        }
        rest = &opening[end..];
    }
    sql.push_str(rest);
    sql
}

fn gather_sql_files(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            gather_sql_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "sql") {
            found.push(path);
        }
    }
}

/// The SQL of the lineage fixtures and of the `lint_vault` models.
fn fixture_sql() -> Vec<String> {
    let mut files = Vec::new();
    gather_sql_files(&fixtures().join("lineage"), &mut files);
    gather_sql_files(&fixtures().join("lint_vault/models"), &mut files);
    files.sort();
    files
        .iter()
        .map(|path| fill_jinja(&std::fs::read_to_string(path).unwrap()))
        .collect()
}

#[test]
fn every_prefix_of_every_fixture_gets_an_answer() {
    let mut parsed = 0;
    let mut positions = 0;
    for sql in fixture_sql() {
        let boundaries = (0..=sql.len()).filter(|&at| sql.is_char_boundary(at));
        for cursor in boundaries {
            let in_place = parse_with_cursor_marker(&sql, cursor);
            let forward = parse_with_cursor_marker(&sql[..cursor], cursor);
            positions += 1;
            parsed += usize::from(in_place.statement().is_some());
            if let Some(place) = forward.place() {
                let _ = locate_open_call(&place.before);
            }
        }
    }
    assert!(
        parsed * 10 > positions * 7,
        "{parsed} of {positions} parsed"
    );
}

#[test]
fn skeleton_keywords_equal_the_whole_prefix_keywords() {
    let mut compared = 0;
    for sql in fixture_sql() {
        let Some(tokens) = locate_tokens(&sql) else {
            continue;
        };
        for located in tokens {
            let prefix = &sql[..located.span.start];
            assert_eq!(
                gather_following_keywords(prefix),
                gather_following_keywords_unreduced(prefix),
                "after: {prefix}"
            );
            compared += 1;
        }
    }
    assert!(compared > 1000, "{compared}");
}

#[test]
fn a_condition_of_a_join_group_in_brackets_gets_the_keywords_of_the_whole_prefix() {
    for prefix in [
        "select a.id from ((orders as a left outer join items as b on a.id = b.id and a.k = ",
        "select a.id from (orders as a join items as b on a.id = ",
        "select a.id from orders as a join items as b on a.id = b.id and a.k = ",
        "select concat(upper(left(trim(a.code), 2), 'x'), ",
        "select a.id from (orders as a straight_join items as b on a.id = b.id or ",
    ] {
        assert_eq!(
            gather_following_keywords(prefix),
            gather_following_keywords_unreduced(prefix),
            "after: {prefix}"
        );
    }
}
