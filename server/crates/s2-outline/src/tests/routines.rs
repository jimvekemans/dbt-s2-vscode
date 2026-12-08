use s2_sql::read_routine_file;

use super::*;

fn outline(text: &str) -> Vec<OutlineItem> {
    describe_routine_outline(text, &read_routine_file(text))
}

/// `name | grey text`, nested by two spaces.
fn lines(items: &[OutlineItem], depth: usize, found: &mut Vec<String>) {
    for item in items {
        let line = match &item.detail {
            Some(detail) => format!("{} | {detail}", item.name),
            None => item.name.clone(),
        };
        found.push(format!("{}{line}", "  ".repeat(depth)));
        lines(&item.children, depth + 1, found);
    }
}

fn described(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    lines(&outline(text), 0, &mut found);
    found
}

#[test]
fn every_kind_of_step_has_its_words() {
    let text = "create procedure p(a int) as
declare
    v int = 1;
begin
    <<outer>> while v < 3 loop
        v += 1;
        exit when v = 2;
        continue;
    end loop;
    loop
        update t set c = 1;
        delete from t;
    end loop;
    if v = 1 then call q(v); elsif v = 2 then select 1; else raise 'no'; end if;
    case v when 1 then commit; else rollback; end case;
    begin
        insert into t values (1);
    exception
        when ER_DUP_ENTRY then v = 0;
    end;
    echo q(v);
end";
    assert_eq!(
        described(text),
        [
            "p | procedure",
            "  a | parameter · int",
            "  v | variable · int",
            "  repeat while v < 3",
            "    set v | v += 1",
            "    leave the loop | exit when v = 2",
            "    go to the next round | continue",
            "  repeat",
            "    update t",
            "    delete from t",
            "  if v = 1",
            "    call q",
            "    else if v = 2",
            "    run a query | select 1",
            "    else",
            "    raise an error | raise 'no'",
            "  case v",
            "    when 1",
            "    commit",
            "    else",
            "    rollback",
            "  block",
            "    insert into t",
            "    on error ER_DUP_ENTRY",
            "      set v | v = 0",
            "  call q",
        ]
    );
}

#[test]
fn a_nested_block_shows_its_own_variables() {
    let text = "create procedure p() as begin declare x int; begin y = 1; end; end";
    let found = outline(text);
    let block = &found[0].children[0];
    assert_eq!(block.name, "block");
    assert_eq!(block.children[0].name, "x");
    assert_eq!(block.children[0].detail.as_deref(), Some("variable · int"));
    assert_eq!(block.children[1].name, "set y");
}

#[test]
fn long_words_of_the_file_are_cut_at_forty_characters() {
    let text = "create procedure p() as begin if aaaaaaaaaa = bbbbbbbbbb and cccccccccc = dddddddddd and eeeeeeeeee = 1 then y = aaaaaaaaaa + bbbbbbbbbb + cccccccccc + dddddddddd + eeeeeeeeee; end if; end";
    let found = described(text);
    assert_eq!(found[1], "  if aaaaaaaaaa = bbbbbbbbbb and ccccccccc…");
    assert_eq!(
        found[2],
        "    set y | y = aaaaaaaaaa + bbbbbbbbbb + cccccccccc…"
    );
}

#[test]
fn no_text_in_the_middle_of_being_typed_breaks_the_reader() {
    let files = [
        "procedures/load_orders.sql",
        "procedures/reload_orders.sql",
        "procedures/month_end.sql",
    ];
    for path in files {
        let Some(text) = golden_file(path) else {
            continue;
        };
        let ends: Vec<usize> = text
            .char_indices()
            .map(|(at, _)| at)
            .chain(std::iter::once(text.len()))
            .collect();
        for end in ends {
            let typed = &text[..end];
            let mut seen = Vec::new();
            collect_spans(&outline(typed), &mut seen);
            for (range, selection) in seen {
                assert!(range.start <= range.end && range.end <= typed.len());
                assert!(range.contains(selection), "{path} at {end}");
            }
        }
    }
}

fn collect_spans(items: &[OutlineItem], found: &mut Vec<(TextSpan, TextSpan)>) {
    for item in items {
        found.push((item.range, item.selection));
        collect_spans(&item.children, found);
    }
}

/// The SQL file `path` of the procedures golden, when it has one.
fn golden_file(path: &str) -> Option<String> {
    let golden = read_fixture("edit/goldens/procedures.md");
    let after = golden.split(&format!("### `{path}`\n")).nth(1)?;
    let block = after.split("```sql\n").nth(1)?;
    Some(block.split("\n```\n").next()?.to_string() + "\n")
}
