//! Names whose case SingleStore tells apart (tables, CTEs, table aliases), recognised
//! only where they certainly are one; a column is never one of them.

use s2_draft::{TagKind, scan_jinja};

use crate::NotFormatted;
use crate::compare::{Unit, count_line};
use crate::tokens::{Piece, TokenKind, split_jinja_pieces};

/// Positions in the units of the text on screen.
#[derive(Debug, Default)]
struct Names {
    /// A dotted name is one name; a Jinja tag may be one of its parts.
    tables: Vec<Vec<usize>>,
    ctes: Vec<usize>,
    aliases: Vec<usize>,
    qualifiers: Vec<usize>,
}

/// The two case rules, then a CTE that would take a table's spelling. `before` and
/// `after` have the same units up to layout.
pub(crate) fn check_name_case(
    text: &str,
    before: &[Unit],
    after: &[Unit],
) -> Option<NotFormatted> {
    let names = gather_names(before);
    let outside_tables = gather_outside_tables(&names, before);
    find_table_case(&outside_tables, before, after)
        .or_else(|| find_cte_taking_table(&names, &outside_tables, before, after))
        .or_else(|| find_old_spelling_in_jinja(text, &names, before, after))
}

/// Tables the file does not define: dotted, or no CTE of the file has the name.
fn gather_outside_tables<'n>(names: &'n Names, before: &[Unit]) -> Vec<&'n [usize]> {
    let ctes: Vec<&str> = names
        .ctes
        .iter()
        .map(|&index| before[index].text.as_str())
        .collect();
    names
        .tables
        .iter()
        .map(Vec::as_slice)
        .filter(|parts| match parts {
            [only] => !ctes.contains(&before[*only].text.as_str()),
            _ => true,
        })
        .collect()
}

/// Whether sqlfmt writes the letters of this name otherwise; a Jinja tag in it never
/// counts, its layout may differ.
fn changes_case(index: usize, before: &[Unit], after: &[Unit]) -> bool {
    let letters = |unit: &Unit| match unit.kind {
        TokenKind::Keyword | TokenKind::Name => Some(unit.text.clone()),
        TokenKind::Glued => split_jinja_pieces(&unit.text).ok().map(|pieces| {
            pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Sql(range) => Some(&unit.text[range.start..range.end]),
                    Piece::Jinja(_) => None,
                })
                .collect()
        }),
        _ => None,
    };
    letters(&before[index]) != letters(&after[index])
}

fn spell(parts: &[usize], units: &[Unit]) -> String {
    parts
        .iter()
        .map(|&index| units[index].text.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

/// Rule 1.
fn find_table_case(
    outside_tables: &[&[usize]],
    before: &[Unit],
    after: &[Unit],
) -> Option<NotFormatted> {
    let parts = outside_tables.iter().find(|parts| {
        parts
            .iter()
            .any(|&index| changes_case(index, before, after))
    })?;
    Some(NotFormatted::TableCase {
        written: spell(parts, before),
        sqlfmt_writes: spell(parts, after),
    })
}

/// `with Orders as (…) select * from orders`: the table becomes the CTE.
fn find_cte_taking_table(
    names: &Names,
    outside_tables: &[&[usize]],
    before: &[Unit],
    after: &[Unit],
) -> Option<NotFormatted> {
    let cte = names.ctes.iter().copied().find(|&cte| {
        changes_case(cte, before, after)
            && outside_tables.iter().any(
                |parts| matches!(parts, [only] if after[*only].text == after[cte].text),
            )
    })?;
    Some(NotFormatted::CteTakesTable {
        cte: before[cte].text.clone(),
        sqlfmt_writes: after[cte].text.clone(),
    })
}

/// Rule 2: the first name in text order that changes case while a Jinja tag (not a
/// Jinja comment) holds its old spelling as a whole word.
fn find_old_spelling_in_jinja(
    text: &str,
    names: &Names,
    before: &[Unit],
    after: &[Unit],
) -> Option<NotFormatted> {
    let mut changed: Vec<usize> = names
        .tables
        .iter()
        .flatten()
        .chain(&names.ctes)
        .chain(&names.aliases)
        .chain(&names.qualifiers)
        .copied()
        .filter(|&index| {
            matches!(before[index].kind, TokenKind::Keyword | TokenKind::Name)
        })
        .filter(|&index| changes_case(index, before, after))
        .collect();
    changed.sort_unstable();
    changed.dedup();
    let tags: Vec<(usize, &str)> = scan_jinja(text)
        .tags
        .iter()
        .filter(|tag| tag.kind != TagKind::Comment)
        .map(|tag| (tag.span.start, &text[tag.span.start..tag.span.end]))
        .collect();
    changed.into_iter().find_map(|index| {
        let written = &before[index].text;
        let offset = tags.iter().find_map(|(start, tag)| {
            find_whole_word(tag, written).map(|offset| start + offset)
        })?;
        Some(NotFormatted::JinjaSpellsOldName {
            written: written.clone(),
            sqlfmt_writes: after[index].text.clone(),
            tag_line: count_line(text, offset),
        })
    })
}

fn find_whole_word(text: &str, word: &str) -> Option<usize> {
    let is_name_character =
        |character: char| character.is_alphanumeric() || character == '_';
    text.match_indices(word).map(|(at, _)| at).find(|&at| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_name_character) && !after.is_some_and(is_name_character)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LevelKind {
    /// The top, or a parenthesis that holds a query.
    Query,
    /// A function's arguments, a list, an expression.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clause {
    /// After `from` or `join`, up to the next clause.
    From,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Nothing,
    Table,
    /// An alias may follow: after a table, a subquery or a tag in a table's place.
    Alias,
    /// After `as` there.
    AliasAfterAs,
    CteName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WithList {
    Inside,
    Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opened {
    SubqueryInFrom,
    Other,
}

#[derive(Debug, Clone, Copy)]
struct Level {
    kind: LevelKind,
    clause: Clause,
    expect: Expect,
    with_list: WithList,
    opened: Opened,
}

impl Level {
    fn new(kind: LevelKind, opened: Opened) -> Level {
        Level {
            kind,
            clause: Clause::Other,
            expect: Expect::Nothing,
            with_list: WithList::Outside,
            opened,
        }
    }
}

/// Words that may stand between `from`/`join`/`table`… and the name.
const BEFORE_TABLE_NAME: &[&str] = &[
    "lateral",
    "only",
    "low_priority",
    "ignore",
    "if",
    "not",
    "exists",
];

/// After `into`: a place to write to, not a table.
const NOT_A_TABLE_AFTER_INTO: &[&str] = &[
    "outfile", "dumpfile", "s3", "gcs", "azure", "fs", "hdfs", "kafka", "link",
];

/// Keywords that end a `from` clause.
const AFTER_FROM: &[&str] = &[
    "where",
    "group",
    "having",
    "order",
    "limit",
    "union",
    "except",
    "intersect",
    "minus",
    "window",
    "qualify",
    "set",
    "values",
    "returning",
    "select",
    "into",
    "options",
    "option",
];

fn gather_names(units: &[Unit]) -> Names {
    let sql: Vec<usize> = (0..units.len())
        .filter(|&index| units[index].kind != TokenKind::Comment)
        .collect();
    let word = |position: usize| -> Option<String> {
        let unit = &units[*sql.get(position)?];
        matches!(unit.kind, TokenKind::Keyword | TokenKind::Name)
            .then(|| unit.text.to_lowercase())
    };
    let is_symbol = |position: usize, symbol: &str| {
        sql.get(position).is_some_and(|&index| {
            units[index].kind == TokenKind::Symbol && units[index].text == symbol
        })
    };
    let is_name_part = |position: usize| {
        sql.get(position).is_some_and(|&index| {
            matches!(
                units[index].kind,
                TokenKind::Keyword
                    | TokenKind::Name
                    | TokenKind::QuotedName
                    | TokenKind::Glued
                    | TokenKind::Jinja
            )
        })
    };
    let read_dotted_name = |position: &mut usize| {
        let mut parts = vec![sql[*position]];
        while is_symbol(*position + 1, ".") && is_name_part(*position + 2) {
            *position += 2;
            parts.push(sql[*position]);
        }
        parts
    };

    let mut names = Names::default();
    let mut levels = vec![Level::new(LevelKind::Query, Opened::Other)];
    let mut position = 0;
    while position < sql.len() {
        let unit = &units[sql[position]];
        let level = levels.last_mut().expect("the top level stays");
        let lower = word(position);
        match (unit.kind, unit.text.as_str()) {
            (TokenKind::Symbol, "(") => {
                let opens_query =
                    matches!(word(position + 1).as_deref(), Some("select" | "with"))
                        || is_symbol(position + 1, "(");
                let opened = match level.expect {
                    Expect::Table => Opened::SubqueryInFrom,
                    _ => Opened::Other,
                };
                level.expect = Expect::Nothing;
                let kind = match opens_query || opened == Opened::SubqueryInFrom {
                    true => LevelKind::Query,
                    false => LevelKind::Other,
                };
                let mut inner = Level::new(kind, opened);
                if opened == Opened::SubqueryInFrom && !opens_query {
                    inner.clause = Clause::From;
                    inner.expect = Expect::Table;
                }
                levels.push(inner);
            }
            (TokenKind::Symbol, ")") => {
                if levels.len() > 1 {
                    let closed = levels.pop().expect("more than one level");
                    if closed.opened == Opened::SubqueryInFrom {
                        levels.last_mut().expect("the top level stays").expect =
                            Expect::Alias;
                    }
                }
            }
            (TokenKind::Symbol, ",") if level.kind == LevelKind::Query => {
                level.expect = match (level.with_list, level.clause) {
                    (WithList::Inside, _) => Expect::CteName,
                    (WithList::Outside, Clause::From) => Expect::Table,
                    (WithList::Outside, Clause::Other) => Expect::Nothing,
                };
            }
            (TokenKind::Symbol, ";") => {
                *level = Level::new(LevelKind::Query, Opened::Other)
            }
            (TokenKind::Jinja | TokenKind::Glued, _)
                if level.expect == Expect::Table =>
            {
                names.tables.push(read_dotted_name(&mut position));
                level.expect = Expect::Alias;
            }
            (TokenKind::Keyword | TokenKind::Name | TokenKind::QuotedName, _)
                if level.kind == LevelKind::Query =>
            {
                let lower = lower.unwrap_or_default();
                match level.expect {
                    Expect::Table if BEFORE_TABLE_NAME.contains(&lower.as_str()) => {}
                    Expect::Table
                        if NOT_A_TABLE_AFTER_INTO.contains(&lower.as_str())
                            || lower == "select"
                            || lower == "with" =>
                    {
                        level.expect = Expect::Nothing;
                        continue;
                    }
                    Expect::Table => {
                        names.tables.push(read_dotted_name(&mut position));
                        level.expect = Expect::Alias;
                    }
                    Expect::CteName if lower == "recursive" => {}
                    Expect::CteName => {
                        names.ctes.push(sql[position]);
                        level.expect = Expect::Nothing;
                    }
                    Expect::Alias if lower == "as" => {
                        level.expect = Expect::AliasAfterAs
                    }
                    Expect::Alias if unit.kind != TokenKind::Keyword => {
                        names.aliases.push(sql[position]);
                        level.expect = Expect::Nothing;
                    }
                    Expect::AliasAfterAs => {
                        names.aliases.push(sql[position]);
                        level.expect = Expect::Nothing;
                    }
                    Expect::Alias | Expect::Nothing => {
                        level.expect = Expect::Nothing;
                        let previous = position.checked_sub(1).and_then(word);
                        read_keyword(
                            level,
                            &lower,
                            previous.as_deref(),
                            is_symbol(position + 1, "("),
                        );
                    }
                }
            }
            _ => level.expect = Expect::Nothing,
        }
        position += 1;
    }

    let mut in_table = vec![false; units.len()];
    for &index in names.tables.iter().flatten() {
        in_table[index] = true;
    }
    for position in 0..sql.len() {
        let is_word = matches!(
            units[sql[position]].kind,
            TokenKind::Keyword | TokenKind::Name
        );
        let in_table = in_table[sql[position]];
        let qualifies = is_name_part(position + 2) || is_symbol(position + 2, "*");
        if is_word && !in_table && is_symbol(position + 1, ".") && qualifies {
            names.qualifiers.push(sql[position]);
        }
    }
    names
}

/// What a keyword at the level of a query starts.
fn read_keyword(
    level: &mut Level,
    keyword: &str,
    previous: Option<&str>,
    next_is_parenthesis: bool,
) {
    match keyword {
        "from" if previous == Some("distinct") => {}
        "from" | "join" | "straight_join" => {
            level.clause = Clause::From;
            level.expect = Expect::Table;
        }
        "update" if previous == Some("key") => {}
        "update" | "into" => level.expect = Expect::Table,
        "table" if !next_is_parenthesis => level.expect = Expect::Table,
        "with" => {
            level.with_list = WithList::Inside;
            level.expect = Expect::CteName;
        }
        "select" | "insert" | "delete" => {
            level.with_list = WithList::Outside;
            level.clause = Clause::Other;
        }
        _ if AFTER_FROM.contains(&keyword) => level.clause = Clause::Other,
        _ => {}
    }
}
