use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// `before.sql` and what sqlfmt 0.30.0 wrote for it.
fn golden_pair() -> (String, String) {
    let read = |name: &str| {
        std::fs::read_to_string(fixtures().join("edit/format").join(name)).unwrap()
    };
    (read("before.sql"), read("after.sql"))
}

/// The fenced blocks of one section of `fixtures/edit/goldens/format.md`, in order.
fn golden_blocks(section: &str) -> Vec<String> {
    let text =
        std::fs::read_to_string(fixtures().join("edit/goldens/format.md")).unwrap();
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

/// `text` with `old`, which must occur exactly once, replaced.
fn replace_once(text: &str, old: &str, new: &str) -> String {
    assert_eq!(text.matches(old).count(), 1, "`{old}` must occur once");
    text.replacen(old, new, 1)
}

fn refuse(before: &str, after: &str) -> NotFormatted {
    match check_same_tokens(before, after) {
        TokenCheck::Refused(reason) => reason,
        TokenCheck::LayoutOnly => panic!("layout only:\n{before}\n---\n{after}"),
    }
}

fn describe(before: &str, after: &str) -> String {
    describe_refusal(&refuse(before, after))
}

fn assert_layout_only(before: &str, after: &str) {
    assert_eq!(
        check_same_tokens(before, after),
        TokenCheck::LayoutOnly,
        "\n{before}\n---\n{after}"
    );
}

/// The golden pair with the `amount` of line 12 written `amont`.
fn golden_with_another_word() -> (String, String) {
    let (before, after) = golden_pair();
    (
        before,
        replace_once(&after, "sum(orders.amount)", "sum(orders.amont)"),
    )
}

fn golden_without_comment() -> (String, String) {
    let (before, after) = golden_pair();
    (before, replace_once(&after, "  /* how many */", ""))
}

fn golden_with_distinct() -> (String, String) {
    let (before, after) = golden_pair();
    (
        before,
        replace_once(&after, "select\n", "select distinct\n"),
    )
}

fn golden_with_other_chunks() -> (String, String) {
    let (before, after) = golden_pair();
    (before, replace_once(&after, "chunks=4,", "chunks=40,"))
}

const TABLE_BEFORE: &str = "select * from RawVault.Orders\n";
const TABLE_AFTER: &str = "select *\nfrom rawvault.orders\n";

const ALIAS_BEFORE: &str = r#"with orders as (
    select * from {{ ref('sat_order') }}
)
select
    T.hub_order_hkey,
    T.order_ts,
    {{ col('T.amount') }}
from orders as T
"#;

const ALIAS_AFTER: &str = r#"with orders as (select * from {{ ref("sat_order") }})
select t.hub_order_hkey, t.order_ts, {{ col("T.amount") }}
from orders as t
"#;

/// A stand-in for `sqlfmt`: the shell script `name.sh` in `folder`, run by `/bin/sh`
/// (not executed itself, so no "text file busy" while other tests start processes),
/// started in `folder`.
fn stand_in(folder: &Path, name: &str, script: &str) -> SqlfmtCommand {
    let path = folder.join(format!("{name}.sh"));
    std::fs::write(&path, script).unwrap();
    SqlfmtCommand::new("/bin/sh")
        .with_arguments([path.to_string_lossy().into_owned()])
        .in_folder(folder)
}

/// An empty folder for one test, removed when it goes out of scope, a failed
/// assertion included.
struct TestFolder(PathBuf);

impl std::ops::Deref for TestFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn prepare_folder(name: &str) -> TestFolder {
    let folder = std::env::temp_dir()
        .join(format!("s2-format-tests-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    TestFolder(folder)
}

#[test]
fn the_golden_pair_differs_in_layout_alone() {
    let (before, after) = golden_pair();
    assert_layout_only(&before, &after);
}

#[test]
fn a_file_checked_against_itself_is_unchanged() {
    let (before, after) = golden_pair();
    assert_layout_only(&before, &before);
    assert_layout_only(&after, &after);
    let folder = prepare_folder("itself");
    let echo = stand_in(&folder, "itself", "exec cat\n");
    assert_eq!(format_text(&before, &echo), FormatOutcome::Unchanged);
}

#[test]
fn a_layout_only_result_is_applied() {
    let (before, after) = golden_pair();
    let folder = prepare_folder("applied");
    std::fs::write(folder.join("after.sql"), &after).unwrap();
    let writes_after = stand_in(&folder, "applied", "cat > /dev/null\ncat after.sql\n");
    assert_eq!(
        format_text(&before, &writes_after),
        FormatOutcome::Formatted(after)
    );
}

#[test]
fn another_word_is_refused_with_its_line() {
    let (before, after) = golden_with_another_word();
    assert_eq!(
        refuse(&before, &after),
        NotFormatted::MoreThanLayout {
            line: 12,
            change: Change::Became {
                written: "amount".to_string(),
                sqlfmt_writes: "amont".to_string(),
            },
        }
    );
}

#[test]
fn a_missing_comment_is_refused() {
    let (before, after) = golden_without_comment();
    assert_eq!(
        refuse(&before, &after),
        NotFormatted::MoreThanLayout {
            line: 11,
            change: Change::IsGone("/* how many */".to_string()),
        }
    );
}

#[test]
fn a_new_word_is_refused() {
    let (before, after) = golden_with_distinct();
    assert_eq!(
        refuse(&before, &after),
        NotFormatted::MoreThanLayout {
            line: 10,
            change: Change::IsNew("distinct".to_string()),
        }
    );
    assert_eq!(
        describe("select 1\nfrom orders", "select 1\nfrom orders\nwhere true"),
        "Not formatted: sqlfmt's result would change more than the layout (line 2: `where` is new). The file is unchanged."
    );
}

#[test]
fn another_jinja_argument_is_refused_naming_the_argument() {
    let (before, after) = golden_with_other_chunks();
    assert_eq!(
        refuse(&before, &after),
        NotFormatted::MoreThanLayout {
            line: 2,
            change: Change::Became {
                written: "chunks=4".to_string(),
                sqlfmt_writes: "chunks=40".to_string(),
            },
        }
    );
    assert_eq!(
        refuse(
            "{{ config(shard_key=['a', 'b']) }}\nselect 1",
            "{{ config(shard_key=['a', 'c']) }}\nselect 1",
        ),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Became {
                written: "'b'".to_string(),
                sqlfmt_writes: "'c'".to_string(),
            },
        }
    );
}

#[test]
fn a_wrapped_comment_is_layout() {
    assert_layout_only(
        "-- one two three four\nselect 1",
        "-- one two\n-- three four\nselect 1",
    );
    assert_layout_only(
        "select 1 /* one two\n three */",
        "select 1  /* one two three */",
    );
    assert_eq!(
        refuse("-- one two three\nselect 1", "-- one three two\nselect 1"),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Became {
                written: "-- one two three".to_string(),
                sqlfmt_writes: "-- one three two".to_string(),
            },
        }
    );
    // A block comment can be an optimizer hint; it does not become a line comment.
    assert!(matches!(
        refuse("select /*+ hint */ 1", "select -- + hint\n 1"),
        NotFormatted::MoreThanLayout { line: 1, .. }
    ));
}

#[test]
fn quotes_and_a_trailing_comma_inside_a_jinja_tag_are_layout() {
    assert_layout_only(
        "{{ config(materialized='view', tags=['a']) }}\nselect {{x}}",
        "{{\n    config(\n        materialized=\"view\",\n        tags=[\"a\"],\n    )\n}}\nselect {{ x }}",
    );
    // `('a',)` is a tuple, `('a')` a string.
    assert!(matches!(
        refuse("select {{ f(x in ('a')) }}", "select {{ f(x in ('a',)) }}"),
        NotFormatted::MoreThanLayout { line: 1, .. }
    ));
    // White space still separates words.
    assert!(matches!(
        refuse(
            "{% if a is not none %}{% endif %}",
            "{% if a is notnone %}{% endif %}"
        ),
        NotFormatted::MoreThanLayout { line: 1, .. }
    ));
}

#[test]
fn a_string_with_other_spaces_is_refused() {
    assert_eq!(
        refuse("select 'a b' as x", "select 'a  b' as x"),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Became {
                written: "'a b'".to_string(),
                sqlfmt_writes: "'a  b'".to_string(),
            },
        }
    );
    assert!(matches!(
        refuse("select 'Paid'", "select 'paid'"),
        NotFormatted::MoreThanLayout { .. }
    ));
}

#[test]
fn a_long_text_is_cut_to_60_characters() {
    let long = "word ".repeat(20);
    let refused = refuse(
        &format!("-- {long}\nselect 1"),
        &format!("-- {long}more\nselect 1"),
    );
    let NotFormatted::MoreThanLayout {
        change: Change::Became { written, .. },
        ..
    } = refused
    else {
        panic!("{refused:?}");
    };
    assert_eq!(written.chars().count(), 60);
    assert!(written.ends_with('…'), "{written}");
}

#[test]
fn a_table_that_would_change_case_is_refused() {
    assert_eq!(
        refuse(TABLE_BEFORE, TABLE_AFTER),
        NotFormatted::TableCase {
            written: "RawVault.Orders".to_string(),
            sqlfmt_writes: "rawvault.orders".to_string(),
        }
    );
    let tables = [
        "select * from a join Orders on true",
        "select * from a, Orders where x = 1",
        "select * from a left join Orders as o on true",
        "insert into Orders select 1",
        "update Orders set x = 1",
        "truncate table Orders",
        "select * from (select * from Orders) as o",
        "select * from STG_{{ var('s') }}",
        "select * from {{ target.schema }}.Orders",
        "select * from (a join Orders on true)",
    ];
    for before in tables {
        let after = before.to_lowercase();
        assert!(
            matches!(refuse(before, &after), NotFormatted::TableCase { .. }),
            "{before}"
        );
    }
    assert_layout_only(
        "select * from {{ref('a')}} as A join {{ target.schema }}.orders as O on true",
        "select *\nfrom {{ ref(\"a\") }} as a\njoin {{ target.schema }}.orders as o on true",
    );
    // After `from` inside a function call, or after `distinct from`, is a column.
    assert_layout_only(
        "select extract(YEAR from Order_TS) from orders",
        "select extract(year from order_ts) from orders",
    );
    assert_layout_only(
        "select a is distinct from B from orders",
        "select a is distinct from b from orders",
    );
}

#[test]
fn a_cte_that_changes_case_with_all_its_uses_is_layout() {
    assert_layout_only(
        "with Abc as (select 1 as x) select Abc.x from Abc join Abc as Other on true",
        "with abc as (select 1 as x) select abc.x from abc join abc as other on true",
    );
    assert_layout_only(
        "WITH Recursive Tree (n) AS (select 1) SELECT * FROM Tree",
        "with recursive tree (n) as (select 1) select * from tree",
    );
}

#[test]
fn a_cte_that_would_take_a_tables_place_is_refused() {
    assert_eq!(
        refuse(
            "with Orders as (select 1) select * from orders",
            "with orders as (select 1) select * from orders",
        ),
        NotFormatted::CteTakesTable {
            cte: "Orders".to_string(),
            sqlfmt_writes: "orders".to_string(),
        }
    );
}

#[test]
fn an_alias_a_jinja_tag_still_spells_the_old_way_is_refused() {
    assert_eq!(
        refuse(ALIAS_BEFORE, ALIAS_AFTER),
        NotFormatted::JinjaSpellsOldName {
            written: "T".to_string(),
            sqlfmt_writes: "t".to_string(),
            tag_line: 7,
        }
    );
    let pairs = [
        // An alias after a Jinja tag, without `as`.
        (
            "select {{ col('O.x') }} from {{ ref('orders') }} O",
            "select {{ col('O.x') }} from {{ ref('orders') }} o",
        ),
        // An alias after a subquery.
        (
            "select {{ col('O.x') }} from (select 1 as x) as O",
            "select {{ col('O.x') }} from (select 1 as x) as o",
        ),
        // A CTE.
        (
            "with O as (select 1 as x) select * from O {{ where_of('O') }}",
            "with o as (select 1 as x) select * from o {{ where_of('O') }}",
        ),
        // A qualifier.
        (
            "select O.x, {{ col('O') }} from orders o",
            "select o.x, {{ col('O') }} from orders o",
        ),
    ];
    for (before, after) in pairs {
        assert!(
            matches!(
                refuse(before, after),
                NotFormatted::JinjaSpellsOldName { ref written, .. } if written == "O"
            ),
            "{before}"
        );
    }
    // Only a whole word counts.
    assert_layout_only(
        "select T.x from orders as T {{ col('Tx') }}",
        "select t.x from orders as t {{ col('Tx') }}",
    );
}

#[test]
fn a_column_that_changes_case_is_never_refused() {
    assert_layout_only(
        "select Amount, sum(Order_Total) as Total_Amount, {{ col('Amount') }}\nfrom orders\nwhere Status = 'paid' and {{ col('Total_Amount') }} > 0",
        "select amount, sum(order_total) as total_amount, {{ col(\"Amount\") }}\nfrom orders\nwhere status = 'paid' and {{ col(\"Total_Amount\") }} > 0",
    );
}

#[test]
fn a_name_in_backticks_is_never_touched() {
    assert_layout_only(
        "SELECT * FROM `RawVault`.`Orders` AS `T` {{ col('T') }}",
        "select * from `RawVault`.`Orders` as `T` {{ col('T') }}",
    );
    assert_eq!(
        refuse("select * from `Orders`", "select * from `orders`"),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Became {
                written: "`Orders`".to_string(),
                sqlfmt_writes: "`orders`".to_string(),
            },
        }
    );
}

#[test]
fn every_refusal_reads_as_the_golden_shows() {
    let empty_path = prepare_folder("empty-path");
    let not_found = locate_sqlfmt(None, Some(empty_path.as_os_str())).unwrap_err();
    let reasons = [
        {
            let (before, after) = golden_with_another_word();
            refuse(&before, &after)
        },
        {
            let (before, after) = golden_without_comment();
            refuse(&before, &after)
        },
        {
            let (before, after) = golden_with_distinct();
            refuse(&before, &after)
        },
        {
            let (before, after) = golden_with_other_chunks();
            refuse(&before, &after)
        },
        refuse(TABLE_BEFORE, TABLE_AFTER),
        refuse(ALIAS_BEFORE, ALIAS_AFTER),
        refuse(
            "with Orders as (select 1) select * from orders",
            "with orders as (select 1) select * from orders",
        ),
        NotFormatted::SqlfmtRefused {
            message: "{its message}".to_string(),
        },
        NotFormatted::SqlfmtRefused {
            message: "RecursionError: maximum recursion depth exceeded".to_string(),
        },
        NotFormatted::SqlfmtRefused {
            message: "Could not parse SQL at position 8: '\\g'".to_string(),
        },
        not_found,
        NotFormatted::NoAnswer {
            limit: Duration::from_secs(10),
        },
        NotFormatted::NoAnswer {
            limit: Duration::from_secs(3),
        },
        NotFormatted::CouldNotStart {
            program: "{program}".to_string(),
            reason: "{reason}".to_string(),
        },
        NotFormatted::Unreadable(Side::Text),
        NotFormatted::Unreadable(Side::Result),
    ];
    let described: Vec<String> = reasons.iter().map(describe_refusal).collect();
    assert_eq!(
        described,
        golden_blocks("Refused, with what the user reads")
    );
}

#[test]
fn a_short_limit_says_what_format_document_gives() {
    let cases = [
        (
            Duration::from_secs(3),
            "3 seconds. Format Document gives it 10.",
        ),
        (
            Duration::from_secs(1),
            "1 second. Format Document gives it 10.",
        ),
        (
            Duration::from_millis(750),
            "750 milliseconds. Format Document gives it 10.",
        ),
        (Duration::from_secs(10), "10 seconds."),
        (Duration::from_secs(30), "30 seconds."),
    ];
    for (limit, end) in cases {
        assert_eq!(
            describe_refusal(&NotFormatted::NoAnswer { limit }),
            format!("Not formatted: sqlfmt did not answer within {end}")
        );
    }
}

#[test]
fn the_jinja_message_reads_like_the_others() {
    let line = describe_refusal(&NotFormatted::JinjaIncomplete);
    assert_eq!(
        line,
        "Not formatted: the Jinja of this file is not complete. The file is unchanged."
    );
}

#[test]
fn sqlfmt_not_found_names_every_place_tried() {
    let empty_path = prepare_folder("not-found");
    let setting = empty_path.join("venv/bin/sqlfmt");
    let refused =
        locate_sqlfmt(Some(&setting), Some(empty_path.as_os_str())).unwrap_err();
    assert_eq!(
        refused,
        NotFormatted::SqlfmtNotFound {
            tried: vec![
                TriedPlace::Setting(setting.clone()),
                TriedPlace::PathVariable
            ],
        }
    );
    assert_eq!(
        describe_refusal(&refused),
        format!(
            "Not formatted: dbt S2 formats with sqlfmt and found none (tried: `{}` from dbtS2.format.sqlfmtPath, sqlfmt on your PATH). Install it, or correct dbtS2.format.sqlfmtPath.",
            setting.display()
        )
    );
    assert_eq!(
        locate_sqlfmt(None, None).unwrap_err(),
        NotFormatted::SqlfmtNotFound {
            tried: vec![TriedPlace::PathVariable],
        }
    );
}

#[cfg(unix)]
#[test]
fn sqlfmt_is_found_in_the_setting_first_then_on_the_path() {
    use std::os::unix::fs::PermissionsExt;
    let folder = prepare_folder("found");
    let (first, second, plain) = (folder.join("a"), folder.join("b"), folder.join("c"));
    for (bin, mode) in [(&first, 0o755), (&second, 0o755), (&plain, 0o644)] {
        std::fs::create_dir_all(bin).unwrap();
        let program = bin.join("sqlfmt");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(mode))
            .unwrap();
    }
    let path = std::env::join_paths([&plain, &first, &second]).unwrap();
    assert_eq!(locate_sqlfmt(None, Some(&path)), Ok(first.join("sqlfmt")));
    let setting = second.join("sqlfmt");
    assert_eq!(
        locate_sqlfmt(Some(&setting), Some(&path)),
        Ok(setting.clone())
    );
    let missing = folder.join("missing/sqlfmt");
    assert_eq!(
        locate_sqlfmt(Some(&missing), Some(&path)),
        Ok(first.join("sqlfmt"))
    );
}

#[test]
fn a_file_sqlfmt_refuses_keeps_its_first_line() {
    // What sqlfmt 0.30.0 writes to standard error for `select a)`, with exit code 2.
    let folder = prepare_folder("refuses");
    let refusing = stand_in(
        &folder,
        "refuses",
        r#"cat > /dev/null
echo '1 file had errors while formatting.' >&2
echo '0 files left unchanged.' >&2
echo '-' >&2
echo "    sqlfmt encountered an error: Closing bracket ')' found at 8 before bracket was opened." >&2
exit 2
"#,
    );
    let outcome = format_text("select a)\n", &refusing);
    let FormatOutcome::NotFormatted(reason) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        describe_refusal(&reason),
        "Not formatted: sqlfmt could not read this file: Closing bracket ')' found at 8 before bracket was opened."
    );
    let crashing = stand_in(
        &folder,
        "crashes",
        "cat > /dev/null\necho 'Traceback (most recent call last):' >&2\necho '  File x' >&2\necho 'ValueError: no' >&2\nexit 1\n",
    );
    assert_eq!(
        format_text("select 1\n", &crashing),
        FormatOutcome::NotFormatted(NotFormatted::SqlfmtRefused {
            message: "ValueError: no".to_string(),
        })
    );
    let silent = stand_in(&folder, "silent", "cat > /dev/null\nexit 3\n");
    assert_eq!(
        format_text("select 1\n", &silent),
        FormatOutcome::NotFormatted(NotFormatted::SqlfmtRefused {
            message: "it stopped with exit code 3.".to_string(),
        })
    );
}

#[test]
fn an_answer_that_is_not_utf8_does_not_panic() {
    let folder = prepare_folder("not-utf8");
    let bytes = stand_in(
        &folder,
        "not-utf8",
        "cat > /dev/null\nprintf 'select \\377\\n'\n",
    );
    assert_eq!(
        format_text("select 1\n", &bytes),
        FormatOutcome::NotFormatted(NotFormatted::Unreadable(Side::Result))
    );
    let error_bytes = stand_in(
        &folder,
        "not-utf8-error",
        "cat > /dev/null\nprintf 'bad \\377\\n' >&2\nexit 1\n",
    );
    assert!(matches!(
        format_text("select 1\n", &error_bytes),
        FormatOutcome::NotFormatted(NotFormatted::SqlfmtRefused { .. })
    ));
}

#[test]
fn an_answer_that_does_not_come_is_stopped_and_reaped() {
    let folder = prepare_folder("slow");
    let slow = stand_in(&folder, "slow", "echo $$ > pid\nexec sleep 30\n")
        .with_time_limit(Duration::from_millis(300));
    let started = Instant::now();
    let outcome = format_text("select 1\n", &slow);
    assert_eq!(
        outcome,
        FormatOutcome::NotFormatted(NotFormatted::NoAnswer {
            limit: Duration::from_millis(300),
        })
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    let pid = std::fs::read_to_string(folder.join("pid")).unwrap();
    // Reaped: not even a zombie is left.
    if cfg!(target_os = "linux") {
        let process = PathBuf::from(format!("/proc/{}", pid.trim()));
        assert!(!process.exists(), "process {} is still there", pid.trim());
    }
}

#[test]
fn a_run_that_is_stopped_kills_sqlfmt_and_says_nothing() {
    let folder = prepare_folder("stopped");
    let slow = stand_in(&folder, "stopped", "echo $$ > pid\nexec sleep 30\n");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopper = stop.clone();
    let started = Instant::now();
    let pid_file = folder.join("pid");
    let waiter = std::thread::spawn(move || {
        while !pid_file.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        stopper.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let outcome = format_text_unless_stopped("select 1\n", &slow, &stop);
    waiter.join().unwrap();
    assert_eq!(outcome, None);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let pid = std::fs::read_to_string(folder.join("pid")).unwrap();
    if cfg!(target_os = "linux") {
        let process = PathBuf::from(format!("/proc/{}", pid.trim()));
        assert!(!process.exists(), "process {} is still there", pid.trim());
    }
}

#[test]
fn a_large_file_does_not_deadlock() {
    let line = "select customers.hub_customer_hkey, orders.amount from customers\n";
    let text = line.repeat(2 * 1024 * 1024 / line.len() + 1);
    assert!(text.len() >= 2 * 1024 * 1024);
    let folder = prepare_folder("large");
    let echo = stand_in(&folder, "large", "exec cat\n")
        .with_time_limit(Duration::from_secs(60));
    assert_eq!(format_text(&text, &echo), FormatOutcome::Unchanged);
    let keywords = stand_in(&folder, "large-keywords", "exec sed 's/ from / FROM /'\n")
        .with_time_limit(Duration::from_secs(60));
    assert_eq!(
        format_text(&text, &keywords),
        FormatOutcome::Formatted(text.replace(" from ", " FROM "))
    );
}

#[test]
fn text_with_incomplete_jinja_is_not_sent() {
    let folder = prepare_folder("incomplete");
    let marking = stand_in(&folder, "incomplete", "touch sent\nexec cat\n");
    for text in ["select {{ ref('a') from b", "{% if x %}select 1"] {
        assert_eq!(
            format_text(text, &marking),
            FormatOutcome::NotFormatted(NotFormatted::JinjaIncomplete),
            "{text}"
        );
    }
    assert!(!folder.join("sent").exists());
}

#[test]
fn text_the_sql_tokenizer_cannot_read_is_not_sent() {
    let folder = prepare_folder("unreadable");
    let marking = stand_in(&folder, "unreadable", "touch sent\nexec cat\n");
    assert_eq!(
        format_text("select 'open\n", &marking),
        FormatOutcome::NotFormatted(NotFormatted::Unreadable(Side::Text))
    );
    assert!(!folder.join("sent").exists());
}

#[test]
fn a_program_that_cannot_start_says_so() {
    let missing = SqlfmtCommand::new("/nonexistent/sqlfmt");
    assert!(matches!(
        format_text("select 1\n", &missing),
        FormatOutcome::NotFormatted(NotFormatted::CouldNotStart { .. })
    ));
}

/// The real `sqlfmt`: the program `DBT_S2_SQLFMT` names, else the one in the docker
/// image `DBT_S2_SQLFMT_IMAGE` names. Either must be sqlfmt 0.30.0 with its Jinja
/// formatting, which wrote the goldens; `scripts/sqlfmt-image.sh` builds such an image.
fn real_sqlfmt() -> SqlfmtCommand {
    std::env::var_os("DBT_S2_SQLFMT")
        .filter(|program| !program.is_empty())
        .map(SqlfmtCommand::new)
        .unwrap_or_else(sqlfmt_in_docker)
}

fn sqlfmt_in_docker() -> SqlfmtCommand {
    let image = std::env::var("DBT_S2_SQLFMT_IMAGE").expect(
        "set DBT_S2_SQLFMT to a sqlfmt program, or DBT_S2_SQLFMT_IMAGE to a sqlfmt \
         image (scripts/sqlfmt-image.sh builds one)",
    );
    let id = |flag: &str| {
        let output = std::process::Command::new("id").arg(flag).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    };
    let user = format!("{}:{}", id("-u"), id("-g"));
    SqlfmtCommand::new("docker").with_arguments([
        "run",
        "--rm",
        "--network",
        "none",
        "-i",
        "-e",
        "HOME=/tmp",
        "--user",
        &user,
        &image,
        "sqlfmt",
    ])
}

#[test]
#[ignore = "needs DBT_S2_SQLFMT, or docker and DBT_S2_SQLFMT_IMAGE"]
fn the_real_sqlfmt_writes_the_golden_after() {
    let (before, after) = golden_pair();
    let started = Instant::now();
    let outcome = format_text(&before, &real_sqlfmt());
    eprintln!("one call to the real sqlfmt: {:?}", started.elapsed());
    assert_eq!(outcome, FormatOutcome::Formatted(after));
}

#[test]
#[ignore = "needs DBT_S2_SQLFMT, or docker and DBT_S2_SQLFMT_IMAGE"]
fn the_real_sqlfmt_leaves_the_golden_after_unchanged() {
    let (_, after) = golden_pair();
    assert_eq!(
        format_text(&after, &real_sqlfmt()),
        FormatOutcome::Unchanged
    );
}

#[test]
#[ignore = "needs DBT_S2_SQLFMT, or docker and DBT_S2_SQLFMT_IMAGE"]
fn the_real_sqlfmt_refusal_is_reported() {
    let outcome = format_text("select a)\n", &real_sqlfmt());
    let FormatOutcome::NotFormatted(reason) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        describe_refusal(&reason),
        "Not formatted: sqlfmt could not read this file: Closing bracket ')' found at 8 before bracket was opened."
    );
}

#[test]
#[ignore = "needs DBT_S2_SQLFMT, or docker and DBT_S2_SQLFMT_IMAGE"]
fn the_real_sqlfmt_raw_errors_get_a_reason_of_ours_first() {
    let deep = format!("select {}1{}\n", "(".repeat(3_000), ")".repeat(3_000));
    let FormatOutcome::NotFormatted(reason) = format_text(&deep, &real_sqlfmt()) else {
        panic!("too deep was formatted");
    };
    assert_eq!(
        describe_refusal(&reason),
        golden_blocks("Refused, with what the user reads")[8]
    );
    let unreadable = "select 1 \\g\n";
    let FormatOutcome::NotFormatted(reason) = format_text(unreadable, &real_sqlfmt())
    else {
        panic!("text sqlfmt cannot read was formatted");
    };
    assert_eq!(
        describe_refusal(&reason),
        golden_blocks("Refused, with what the user reads")[9]
    );
}

#[test]
fn a_raw_message_of_sqlfmt_keeps_only_its_first_line_as_detail() {
    let described = describe_refusal(&NotFormatted::SqlfmtRefused {
        message: "RecursionError: maximum recursion depth exceeded\nmore".to_string(),
    });
    assert!(
        described
            .ends_with("sqlfmt said: RecursionError: maximum recursion depth exceeded")
    );
    let plain = describe_refusal(&NotFormatted::SqlfmtRefused {
        message: "Closing bracket ')' found at 8 before bracket was opened."
            .to_string(),
    });
    assert_eq!(
        plain,
        "Not formatted: sqlfmt could not read this file: Closing bracket ')' found at 8 before bracket was opened."
    );
}

#[test]
fn white_space_on_the_dash_side_of_a_tag_is_layout() {
    // What sqlfmt 0.30.0 does to `fixtures/mini_vault/macros/generate_hub.sql`.
    assert_layout_only(
        "{%- if a -%}{%- set b = 1 -%}{%- endif -%}\nselect 1",
        "{%- if a -%}\n    {%- set b = 1 -%}\n{%- endif -%}\nselect 1",
    );
    // Added and taken away, on the left and on the right.
    assert_layout_only("select x{{- y }} z", "select x\n    {{- y }} z");
    assert_layout_only("select x {{ y -}}z", "select x {{ y -}}\n z");
    assert_layout_only("select x\n{{- y -}}\nz", "select x{{- y -}}z");
}

#[test]
fn white_space_on_the_side_without_a_dash_is_refused() {
    // Jinja keeps it: `{{ a }}{{ b }}` is one name, `{{ a }} {{ b }}` two.
    let refused = [
        ("select {{ a }}{{ b }}", "select {{ a }} {{ b }}"),
        ("select x{{- y }}z", "select x{{- y }} z"),
        ("select x{{ y -}}z", "select x {{ y -}}z"),
        ("select {{ a }} {{ b }}", "select {{ a }}{{ b }}"),
        (
            "{%- if d %}{{ d }}{%- endif %}{{ ',' }}",
            "{%- if d %}{{ d }}{%- endif %} {{ ',' }}",
        ),
    ];
    for (before, after) in refused {
        assert!(
            matches!(
                refuse(before, after),
                NotFormatted::MoreThanLayout { line: 1, .. }
            ),
            "{before}"
        );
    }
}

#[test]
fn a_double_dash_without_a_space_is_no_comment_on_singlestore() {
    // sqlfmt writes `-- @`, which turns SQL into a comment.
    let became = NotFormatted::MoreThanLayout {
        line: 2,
        change: Change::Became {
            written: "--@ note".to_string(),
            sqlfmt_writes: "-- @ note".to_string(),
        },
    };
    assert_eq!(
        refuse("select 1\n--@ note\n", "select 1\n-- @ note\n"),
        became
    );
    assert_eq!(
        refuse("-- a\n--@ note\nselect 1", "-- a\n-- @ note\nselect 1"),
        became
    );
}

#[test]
fn a_comment_may_move_past_sql_words() {
    // What sqlfmt 0.30.0 does in `fixtures/oracle_probe/models/unaliased/`.
    assert_layout_only("select /* keep */ 1", "select 1  /* keep */");
    assert_layout_only(
        "select\n    qty /* inline */ - 1,\n    qty * 4 -- trailing\n    ,\n    code\nfrom t",
        "select qty  /* inline */\n    - 1,\n    qty * 4,  -- trailing\n    code\nfrom t",
    );
}

#[test]
fn a_comment_never_crosses_a_jinja_tag() {
    assert_eq!(
        refuse(
            "select 1 -- one\n{{ more() }}\nfrom t",
            "select 1\n{{ more() }}  -- one\nfrom t",
        ),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Moved {
                moved: "-- one".to_string(),
                past: "{{ more() }}".to_string(),
            },
        }
    );
    assert_eq!(
        refuse(
            "select 1;\n-- two\nselect 2",
            "select 1  -- two\n;\nselect 2",
        ),
        NotFormatted::MoreThanLayout {
            line: 2,
            change: Change::Moved {
                moved: "-- two".to_string(),
                past: ";".to_string(),
            },
        }
    );
}

#[test]
fn an_executable_comment_stays_where_it_is() {
    assert_eq!(
        refuse("select 1 /*! + 1 */ from t", "select 1 from t  /*! + 1 */"),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Moved {
                moved: "/*! + 1 */".to_string(),
                past: "from t".to_string(),
            },
        }
    );
    assert_layout_only(
        "select 1 /*! + 1 */ from t",
        "select 1 /*!  +  1 */\nfrom t",
    );
}

#[test]
fn a_hint_comment_stays_where_it_is() {
    assert_eq!(
        describe(
            "select /*+ broadcast */ a from t",
            "select a  /*+ broadcast */\nfrom t"
        ),
        "Not formatted: sqlfmt's result would change more than the layout (line 1: `/*+ broadcast */` moved past `a`). The file is unchanged."
    );
}

#[test]
fn a_comment_holding_jinja_stays_where_it_is() {
    assert_eq!(
        refuse(
            "select a /* {{ note() }} */, b from t",
            "select a, b  /* {{ note() }} */\nfrom t",
        ),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Moved {
                moved: "/* {{ note() }} */".to_string(),
                past: ", b".to_string(),
            },
        }
    );
}

#[test]
fn comments_keep_their_order() {
    assert_eq!(
        refuse(
            "-- one\nselect a -- two\nfrom t",
            "-- two\nselect a -- one\nfrom t",
        ),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Moved {
                moved: "-- one".to_string(),
                past: "-- two".to_string(),
            },
        }
    );
}

#[test]
fn a_lost_comment_is_refused() {
    assert_eq!(
        describe("select a, -- why\n b\nfrom t", "select a, b\nfrom t"),
        "Not formatted: sqlfmt's result would change more than the layout (line 1: `-- why` is gone). The file is unchanged."
    );
    assert_eq!(
        refuse("select a, b\nfrom t", "select a,\nb -- why\nfrom t"),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::IsNew("-- why".to_string()),
        }
    );
    assert!(matches!(
        refuse("select a -- one two\nfrom t", "select a -- one\nfrom t"),
        NotFormatted::MoreThanLayout {
            line: 1,
            change: Change::Became { .. }
        }
    ));
}

#[test]
fn a_word_before_a_string_is_a_name_and_a_text() {
    assert_layout_only(
        "select n'x', date '2026-01-01' from t",
        "select\n    n 'x',\n    DATE '2026-01-01'\nfrom t",
    );
    assert_layout_only("select N'x' from t", "select n'x' from t");
    assert!(matches!(
        refuse("select n'x' from t", "select n'y' from t"),
        NotFormatted::MoreThanLayout {
            change: Change::Became { .. },
            ..
        }
    ));
}
