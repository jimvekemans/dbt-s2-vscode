//! `imports-first` in the macro style: an import CTE written by hand
//! (`orders as (select * from {{ ref('stg_orders') }})`) becomes an entry of the
//! project's import call. Found here, with what keeps one from moving.

use s2_sql::TextSpan;
use s2_sql::sqlparser::tokenizer::Token;

use super::dbt_call::{DbtCall, DbtTag, Input, read_dbt_tag};
use super::messages::plain_line;
use super::model_text::{Model, RenderRead, Spot};
use super::outline::{Cte, Relation, describe_relation, find_import_relation, name_of};
use super::sql::Sql;
use super::tree::AliasOfRead;

/// A CTE whose whole body is `select * from` one `ref` or `source` call.
#[derive(Debug, Clone)]
pub(crate) struct HandImport {
    /// As the file writes it.
    pub name: String,
    pub name_at: TextSpan,
    /// From its name to its `)`.
    pub def: TextSpan,
    pub input: Input,
    pub tag_text: String,
    /// The relation as the compiled SQL names it, in lower case.
    pub relation: String,
    pub reads: Vec<NameRead>,
    pub verdict: HandVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HandVerdict {
    Moves,
    /// Its `select` has an option the call cannot write: its `ref` stays too.
    HasOption(String),
    Left(String),
}

/// A read of the CTE's name in a `from` or a `join`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NameRead {
    pub at: TextSpan,
    pub alias: AliasOfRead,
}

/// The hand-written import CTEs of the model, in the order they stand; an error when
/// the renders do not agree about them.
pub(crate) fn find_hand_imports(
    model: &Model,
    macro_name: &str,
) -> Result<Vec<HandImport>, String> {
    let mut found: Option<Vec<HandImport>> = None;
    for render in &model.reads {
        let here = find_in_render(model, render, macro_name);
        match &found {
            None => found = Some(here),
            Some(known) => {
                let same = known.len() == here.len()
                    && known
                        .iter()
                        .zip(&here)
                        .all(|(a, b)| a.def == b.def && a.relation == b.relation);
                if !same {
                    return Err(
                        "the renders of this model do not agree about its import CTEs"
                            .to_string(),
                    );
                }
            }
        }
    }
    let mut imports = found.unwrap_or_default();
    for import in &mut imports {
        gather_reads(model, import);
    }
    Ok(imports)
}

fn find_in_render(
    model: &Model,
    render: &RenderRead,
    macro_name: &str,
) -> Vec<HandImport> {
    let sql = &render.compiled.sql;
    let mut imports = Vec::new();
    for cte in &render.outline.ctes {
        let Spot::Written(name_at) = model.locate_token(render, cte.name) else {
            continue;
        };
        let has_columns = sql.is_token(cte.name + 1, &Token::LParen);
        let materialized = cte.open > 0 && sql.is_word(cte.open - 1, "materialized");
        if has_columns || materialized {
            continue;
        }
        let (relation, head) = match find_import_relation(sql, cte) {
            Some(relation) => (relation, SelectHead::Plain),
            None => match find_relation_after_option(sql, cte) {
                Some(relation) => (relation, SelectHead::WithOption),
                None => continue,
            },
        };
        let relation_span =
            TextSpan::new(sql.span(relation.first).start, sql.span(relation.last).end);
        let Spot::Macro(tag) = model.locate(render, relation_span) else {
            continue;
        };
        let tag_text = model.text(tag).to_string();
        let Some(DbtTag {
            call: DbtCall::Plain(input),
            trims,
        }) = read_dbt_tag(&tag_text)
        else {
            continue;
        };
        let name = model.text(name_at).to_string();
        let close = model.locate_token(render, cte.close);
        let def_end = match &close {
            Spot::Written(at) => at.end,
            _ => name_at.end,
        };
        let def = TextSpan::new(name_at.start, def_end);
        let seen = Seen {
            name: &name,
            input: &input,
            tag,
            def,
            close: &close,
            head,
        };
        let mut verdict = match trims {
            true => HandVerdict::Left(format!(
                "the call of `{}` trims the text around it: dbt S2 leaves the CTE `{}`",
                input.function(),
                plain_line(&name)
            )),
            false => judge(model, &seen, macro_name),
        };
        if verdict == HandVerdict::Moves && is_defined_twice(model, &name) {
            let shown = plain_line(&name);
            verdict = HandVerdict::Left(format!(
                "the name `{shown}` is defined a second time inside this model: dbt S2 leaves the CTE `{shown}`"
            ));
        }
        imports.push(HandImport {
            name,
            name_at,
            def,
            input,
            tag_text,
            relation: describe_relation(sql, relation),
            reads: Vec::new(),
            verdict,
        });
    }
    imports
}

/// Whether a CTE of the name is defined more than once in the model, at any depth: a read
/// of the name can then be a read of the other.
pub(crate) fn is_defined_twice(model: &Model, name: &str) -> bool {
    let name = name.to_lowercase();
    model.reads.iter().any(|render| {
        render
            .tree
            .cte_names
            .iter()
            .filter(|defined| **defined == name)
            .count()
            > 1
    })
}

/// Whether a `select` has an option between `select` and `*`: any but `with (materialize
/// = off)` alone, which `find_import_relation` reads past.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectHead {
    Plain,
    WithOption,
}

/// An import CTE as the file writes it.
struct Seen<'a> {
    name: &'a str,
    input: &'a Input,
    /// Its `ref` or `source` call.
    tag: TextSpan,
    def: TextSpan,
    close: &'a Spot,
    head: SelectHead,
}

/// Whether the CTE can become an entry, before the names of the model are looked at.
fn judge(model: &Model, seen: &Seen, macro_name: &str) -> HandVerdict {
    let Seen {
        name,
        input,
        tag,
        def,
        close,
        head,
    } = seen;
    let (tag, def) = (*tag, *def);
    let shown = plain_line(name);
    if *head == SelectHead::WithOption {
        return HandVerdict::HasOption(format!(
            "the CTE `{shown}` reads `{}` with an option of its `select`, which a call of {macro_name} cannot write: dbt S2 leaves it",
            input.describe()
        ));
    }
    let jinja_inside = model
        .tags
        .iter()
        .any(|other| *other != tag && def.contains(*other));
    if jinja_inside || !matches!(close, Spot::Written(_)) {
        return HandVerdict::Left(format!(
            "Jinja writes part of the CTE `{shown}`: dbt S2 does not make it an entry of {macro_name}"
        ));
    }
    if holds_a_comment(model, def, tag) {
        return HandVerdict::Left(format!(
            "the CTE `{shown}` holds a comment, which would be lost if it became an entry of {macro_name}: dbt S2 leaves it"
        ));
    }
    if !crate::names::is_plain_name(input.name()) {
        return HandVerdict::Left(format!(
            "`{}` has no plain name that a CTE can have: dbt S2 leaves the CTE `{shown}`",
            input.describe()
        ));
    }
    HandVerdict::Moves
}

/// A comment in the CTE's text, outside its `ref` or `source` call.
fn holds_a_comment(model: &Model, def: TextSpan, tag: TextSpan) -> bool {
    [
        TextSpan::new(def.start, tag.start),
        TextSpan::new(tag.end, def.end),
    ]
    .iter()
    .any(|part| has_a_comment(model.text(*part)))
}

/// Whether the text has a comment outside quotes: `--`, `#`, `/* */` or `{# #}`.
fn has_a_comment(text: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match (quote, character) {
            (Some(open), found) if found == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(character),
            (None, '#') => return true,
            (None, '-') if characters.peek() == Some(&'-') => return true,
            (None, '/') if characters.peek() == Some(&'*') => return true,
            _ => {}
        }
    }
    false
}

/// `select with (…) * from name` as the whole body of the CTE: the relation.
fn find_relation_after_option(sql: &Sql, cte: &Cte) -> Option<Relation> {
    let select = cte.open + 1;
    if !(sql.is_word(select, "select")
        && sql.is_word(select + 1, "with")
        && sql.is_token(select + 2, &Token::LParen))
    {
        return None;
    }
    let after = sql.find_close(select + 2)? + 1;
    if !(sql.is_token(after, &Token::Mul) && sql.is_word(after + 1, "from")) {
        return None;
    }
    let first = after + 2;
    let mut at = first;
    name_of(sql, at)?;
    while sql.is_token(at + 1, &Token::Period) {
        at += 2;
        name_of(sql, at)?;
    }
    (at + 1 == cte.close).then_some(Relation { first, last: at })
}

/// Every read of the CTE's name in a `from` or a `join`, in every render; a read that
/// the file does not write itself leaves the CTE.
fn gather_reads(model: &Model, import: &mut HandImport) {
    for render in &model.reads {
        for table in &render.tree.tables {
            let named = matches!(table.parts.as_slice(), [only] if only.eq_ignore_ascii_case(&import.name));
            if !named {
                continue;
            }
            match model.locate(render, table.name) {
                Spot::Written(at) => {
                    let read = NameRead {
                        at,
                        alias: table.alias,
                    };
                    if !import.reads.contains(&read) {
                        import.reads.push(read);
                    }
                }
                spot => {
                    if import.verdict == HandVerdict::Moves {
                        let what = format!("a read of `{}`", plain_line(&import.name));
                        let reason =
                            model.why_not_written(&spot, &what).unwrap_or_default();
                        import.verdict = HandVerdict::Left(format!(
                            "{reason}: dbt S2 leaves the CTE `{}`",
                            plain_line(&import.name)
                        ));
                    }
                }
            }
        }
    }
}

/// A CTE of the model that the file writes, from its name to its `)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WrittenCte {
    pub start: usize,
    pub end: usize,
}

/// How the model's own CTEs begin, for the text a removal takes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CtesBegin {
    /// After a `with` that the new call replaces.
    AfterWith,
    /// After the `,` that follows the call already there.
    AfterCallComma(usize),
}

/// The CTEs of the model that the file writes, in order; `None` when one of them is
/// not written in this file.
pub(crate) fn find_written_ctes(
    model: &Model,
    render: &RenderRead,
) -> Option<Vec<WrittenCte>> {
    let mut written = Vec::new();
    for cte in &render.outline.ctes {
        match (
            model.locate_token(render, cte.name),
            model.locate_token(render, cte.close),
        ) {
            (Spot::Written(name), Spot::Written(close)) => written.push(WrittenCte {
                start: name.start,
                end: close.end,
            }),
            (Spot::Macro(_), Spot::Macro(_)) => {}
            _ => return None,
        }
    }
    Some(written)
}

/// What stands in the file between two CTEs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GapHolds {
    /// White space and the comma that joins them.
    Nothing,
    /// A comment, which describes the CTE after it.
    Comment,
    Jinja,
}

fn read_gap(model: &Model, gap: TextSpan) -> GapHolds {
    let jinja = model
        .tags
        .iter()
        .any(|tag| tag.start < gap.end && gap.start < tag.end);
    if jinja {
        return GapHolds::Jinja;
    }
    // SQL allows nothing but white space, a comma and comments between two CTEs.
    match model
        .text(gap)
        .chars()
        .all(|character| character.is_whitespace() || character == ',')
    {
        true => GapHolds::Nothing,
        false => GapHolds::Comment,
    }
}

/// The gaps before each CTE: from the end of the one before it, or from `first_gap_at`
/// (after the `with` or the comma that follows the call) for the first.
fn find_gaps(
    ctes: &[WrittenCte],
    first_gap_at: Option<usize>,
) -> Vec<Option<TextSpan>> {
    let mut gaps = vec![first_gap_at.map(|at| TextSpan::new(at, ctes[0].start))];
    gaps.extend(
        ctes.windows(2)
            .map(|pair| Some(TextSpan::new(pair[0].end, pair[1].start))),
    );
    gaps
}

/// Leaves an import CTE with a comment above it, which a removal would take with the text
/// that joins it, and one beside which Jinja writes.
pub(crate) fn settle_gaps(
    model: &Model,
    hand: &mut [HandImport],
    ctes: &[WrittenCte],
    first_gap_at: Option<usize>,
    macro_name: &str,
) {
    if ctes.is_empty() {
        return;
    }
    let gaps = find_gaps(ctes, first_gap_at);
    let read = |at: usize| {
        gaps.get(at)
            .copied()
            .flatten()
            .map(|gap| read_gap(model, gap))
    };
    for import in hand.iter_mut() {
        if import.verdict != HandVerdict::Moves {
            continue;
        }
        let Some(at) = ctes.iter().position(|cte| cte.start == import.def.start) else {
            continue;
        };
        let shown = plain_line(&import.name);
        let reason = match (read(at), read(at + 1)) {
            (Some(GapHolds::Comment), _) => Some(format!(
                "a comment stands above the CTE `{shown}`, which would be lost if it became an entry of {macro_name}: dbt S2 leaves it"
            )),
            (Some(GapHolds::Jinja), _) | (_, Some(GapHolds::Jinja)) => Some(format!(
                "Jinja writes between the CTEs: dbt S2 leaves the CTE `{shown}`"
            )),
            _ => None,
        };
        if let Some(reason) = reason {
            import.verdict = HandVerdict::Left(reason);
        }
    }
}

/// What a removal of the CTEs before a gap leaves of it.
struct Joint {
    /// Where what stays with the CTE after the gap begins: its first comment, else the
    /// CTE.
    kept_from: usize,
    /// The comma, when a comment stands before it.
    comma_after_comment: Option<TextSpan>,
}

fn find_joint(template: &str, gap: TextSpan) -> Joint {
    let text = &template[gap.start..gap.end];
    let joined = text
        .find(|character: char| !character.is_whitespace() && character != ',')
        .unwrap_or(text.len());
    let comma_after_comment = match text[..joined].contains(',') {
        true => None,
        false => find_comma_after_comments(text, joined)
            .map(|at| TextSpan::new(gap.start + at, gap.start + at + 1)),
    };
    Joint {
        kept_from: gap.start + joined,
        comma_after_comment,
    }
}

/// The comma that follows `text[from..]`'s comments and white space, as an offset.
fn find_comma_after_comments(text: &str, from: usize) -> Option<usize> {
    let mut rest = &text[from..];
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("--").or_else(|| rest.strip_prefix('#'))
        {
            rest = after.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, tail)| tail);
        } else if let Some(after) = rest.strip_prefix("{#") {
            rest = after.split_once("#}").map_or("", |(_, tail)| tail);
        } else {
            break;
        }
    }
    rest.starts_with(',').then(|| text.len() - rest.len())
}

/// The spans to delete so that the CTEs at `moved` (indexes into `ctes`) are gone with
/// the commas and blank lines that joined them to the others. What stands after a CTE
/// that goes, before the next that stays, stays with that one.
pub(crate) fn plan_removals(
    template: &str,
    ctes: &[WrittenCte],
    moved: &[usize],
    begin: CtesBegin,
) -> Vec<TextSpan> {
    let Some(last) = ctes.last() else {
        return Vec::new();
    };
    if moved.len() == ctes.len() {
        let start = match begin {
            CtesBegin::AfterWith => ctes[0].start,
            CtesBegin::AfterCallComma(comma) => comma,
        };
        return vec![TextSpan::new(start, last.end)];
    }
    let mut removals = Vec::new();
    let mut at = 0;
    while at < ctes.len() {
        if !moved.contains(&at) {
            at += 1;
            continue;
        }
        let first = at;
        while at + 1 < ctes.len() && moved.contains(&(at + 1)) {
            at += 1;
        }
        match first {
            // A run at the start takes the joint after it; any other, the one before.
            0 => {
                let after = TextSpan::new(ctes[at].end, ctes[at + 1].start);
                let joint = find_joint(template, after);
                removals.push(TextSpan::new(ctes[0].start, joint.kept_from));
                removals.extend(joint.comma_after_comment);
            }
            _ => removals.push(TextSpan::new(ctes[first - 1].end, ctes[at].end)),
        }
        at += 1;
    }
    removals
}
