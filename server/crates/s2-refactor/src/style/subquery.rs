//! `subquery-to-cte`: a subquery in `from` or `join` that reads nothing from outside
//! itself becomes a CTE named as its alias, written before the CTE or the select that
//! reads it.

use s2_sql::TextSpan;

use super::StyleRule;
use super::candidates::Rewrite;
use super::messages::plain_line;
use super::model_text::{Model, RenderRead, Slot, SlotKind, Spot};
use super::place::{Finding, Place, PlacedFix};
use super::shift::move_block;
use super::sql::At;
use super::tree::DerivedTable;
use super::undo::{AliasWord, Introduced};
use crate::names::is_plain_name;

/// A derived table found in the compiled SQL, in the template.
struct Found {
    /// From the `(` to the end of the alias.
    whole: TextSpan,
    alias_word: AliasWord,
    alias: TextSpan,
    called: String,
    inner: TextSpan,
    reader: Option<usize>,
}

enum Verdict {
    Move(Found),
    Left { at: usize, reason: String },
}

pub(crate) fn find_subquery_to_cte(model: &Model) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for render in &model.reads {
        let verdicts = judge_render(model, render);
        let movable: Vec<&Found> = verdicts
            .iter()
            .filter_map(|verdict| match verdict {
                Verdict::Move(found) => Some(found),
                Verdict::Left { .. } => None,
            })
            .collect();
        for verdict in &verdicts {
            let place = match verdict {
                Verdict::Left { at, reason } => Some(left_place(model, *at, reason)),
                Verdict::Move(found) if holds_a_movable(found, &movable) => None,
                Verdict::Move(found) => make_place(model, render, found),
            };
            if let Some(place) = place
                && !places.contains(&place)
            {
                places.push(place);
            }
        }
    }
    let mut unified = unify(model, places);
    unified.sort_by_key(|place| (place.line, place.shown_at.map(|at| at.start)));
    unified
}

/// A subquery that holds another that moves is written after it, in the next round.
fn holds_a_movable(found: &Found, movable: &[&Found]) -> bool {
    movable
        .iter()
        .any(|other| other.whole != found.whole && found.inner.contains(other.whole))
}

/// Two renders that disagree about a place leave it.
fn unify(model: &Model, places: Vec<Place>) -> Vec<Place> {
    let mut unified: Vec<Place> = Vec::new();
    for place in places {
        let clash = unified.iter().position(|known| {
            known.shown_at.is_some() && known.shown_at == place.shown_at
        });
        match clash {
            Some(position) => {
                let at = place.shown_at.map_or(0, |at| at.start);
                unified[position] = left_place(
                    model,
                    at,
                    "the renders of this model do not agree about where this subquery goes",
                );
            }
            None => unified.push(place),
        }
    }
    unified
}

fn left_place(model: &Model, offset: usize, reason: &str) -> Place {
    Place {
        finding: Finding::NoHint,
        rule: StyleRule::SubqueryToCte.into(),
        shown_at: None,
        line: model.line_of(offset),
        what: String::new(),
        fixes: Vec::new(),
        blocked: Some(reason.to_string()),
        change: None,
        needs_engine: None,
    }
}

/// What each derived table of a render is: movable, or left with the reason.
fn judge_render(model: &Model, render: &RenderRead) -> Vec<Verdict> {
    let mut claimed: Vec<String> = Vec::new();
    let mut verdicts = Vec::new();
    for derived in &render.tree.derived {
        let verdict = judge(model, render, derived, &claimed);
        if let Verdict::Move(found) = &verdict {
            claimed.push(found.called.to_lowercase());
        }
        verdicts.push(verdict);
    }
    verdicts
}

fn judge(
    model: &Model,
    render: &RenderRead,
    derived: &DerivedTable,
    claimed: &[String],
) -> Verdict {
    let sql = &render.compiled.sql;
    let start = derived.query.start;
    let at = model
        .offset_of(&model.locate(render, TextSpan::new(start, start)))
        .unwrap_or(0);
    let left = |reason: String| Verdict::Left { at, reason };
    let Some(alias_span) = derived.alias else {
        return left(
            "the subquery has no alias, so it has no name to give a CTE".to_string(),
        );
    };
    let name = derived.alias_called.clone();
    let shown = plain_line(&name);
    let what = format!("the subquery `{shown}`");
    if derived.lateral {
        return left(format!(
            "{what} is `lateral`: it reads from the inputs before it"
        ));
    }
    if derived.names_columns {
        return left(format!(
            "the alias `{shown}` also names the columns of the subquery: dbt S2 keeps it"
        ));
    }
    if let Some(outside) = derived.reads_outside.first() {
        return left(format!("{what} reads from outside itself (`{outside}`)"));
    }
    let Some((open, close, alias_at)) = find_parentheses(render, derived, alias_span)
    else {
        return left(format!("{what} is not written as dbt S2 reads it"));
    };
    let spots = [
        model.locate_token(render, open),
        model.locate_token(render, close),
        model.locate_token(render, alias_at),
    ];
    if let Some(reason) = spots
        .iter()
        .find_map(|spot| model.why_not_written(spot, &what))
    {
        let at = spots
            .iter()
            .find_map(|spot| model.offset_of(spot))
            .unwrap_or(at);
        return Verdict::Left { at, reason };
    }
    let (Spot::Written(open_at), Spot::Written(close_at), Spot::Written(alias_at_text)) =
        (&spots[0], &spots[1], &spots[2])
    else {
        return left("the subquery is not written in this file".to_string());
    };
    let whole = TextSpan::new(open_at.start, alias_at_text.end);
    if model.cuts_a_block(whole) {
        return Verdict::Left {
            at: open_at.start,
            reason: format!("{what} stands over the edge of a Jinja block"),
        };
    }
    if !is_plain_name(&name)
        || model.reads.iter().any(|read| read.tree.takes_name(&name))
    {
        return Verdict::Left {
            at: open_at.start,
            reason: format!(
                "the name `{shown}` is taken: dbt S2 does not write a CTE with it"
            ),
        };
    }
    if claimed.contains(&name.to_lowercase()) {
        return Verdict::Left {
            at: open_at.start,
            reason: format!(
                "the name `{shown}` is taken by another subquery that becomes a CTE"
            ),
        };
    }
    let reader = find_reader(render, open);
    let alias_word = match sql.is_word(alias_at - 1, "as") {
        true => AliasWord::As,
        false => AliasWord::Bare,
    };
    Verdict::Move(Found {
        whole,
        alias_word,
        alias: *alias_at_text,
        called: name,
        inner: TextSpan::new(open_at.end, close_at.start),
        reader,
    })
}

/// The `(` and `)` of the derived table and its alias, as tokens.
fn find_parentheses(
    render: &RenderRead,
    derived: &DerivedTable,
    alias: TextSpan,
) -> Option<(At, At, At)> {
    let sql = &render.compiled.sql;
    let alias_at = (0..sql.len()).find(|at| sql.span(*at).start == alias.start)?;
    let mut close = alias_at.checked_sub(1)?;
    if sql.is_word(close, "as") {
        close = close.checked_sub(1)?;
    }
    if !sql.is_token(close, &s2_sql::sqlparser::tokenizer::Token::RParen) {
        return None;
    }
    let mut depth = 0usize;
    let mut open = None;
    for at in (0..=close).rev() {
        match sql.token(at) {
            s2_sql::sqlparser::tokenizer::Token::RParen => depth += 1,
            s2_sql::sqlparser::tokenizer::Token::LParen => {
                depth -= 1;
                if depth == 0 {
                    open = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open?;
    (sql.span(open).end <= derived.query.start).then_some((open, close, alias_at))
}

/// The top-level CTE the token is in; `None` for the query after the CTEs.
fn find_reader(render: &RenderRead, at: At) -> Option<usize> {
    render
        .outline
        .ctes
        .iter()
        .position(|cte| cte.open < at && at < cte.close)
}

fn make_place(model: &Model, render: &RenderRead, found: &Found) -> Option<Place> {
    let slot = match find_slot(model, render, found.reader) {
        Ok(slot) => slot,
        Err(reason) => {
            return Some(left_place(
                model,
                found.whole.start,
                &format!(
                    "the subquery `{}` has no place before its reader: {reason}",
                    found.called
                ),
            ));
        }
    };
    let unit = &model.file.indent;
    let body_indent = format!("{}{unit}", slot.indent);
    let inner_text = model.text(found.inner);
    let trimmed = inner_text.trim();
    let lead = inner_text.len() - inner_text.trim_start().len();
    let inner_start = found.inner.start + lead;
    let on_its_own_line = inner_text[..lead].contains('\n');
    // A block that starts on the line of the `(` moves as far as its first token does.
    let base_width = match on_its_own_line {
        true => model.indent_at(inner_start).len(),
        false => inner_start - line_start_of(model.template, inner_start),
    };
    let written = move_block(
        trimmed,
        inner_start,
        &model.quoted,
        base_width,
        &body_indent,
    );
    let name = model.text(found.alias).to_string();
    let def = model.describe_cte(&name, &written, &slot.indent);
    let chain = model.chain_of(&slot, found.whole.start);
    let edits = vec![
        Rewrite::replace(found.whole, name.clone()),
        Rewrite::chained(TextSpan::new(slot.at, slot.at), def, chain),
    ];
    Some(Place {
        finding: Finding::Hint,
        rule: StyleRule::SubqueryToCte.into(),
        shown_at: Some(found.alias),
        line: model.line_of(found.alias.start),
        what: format!("the subquery `{}` is written as a CTE", found.called),
        fixes: vec![PlacedFix {
            title: format!("write the CTE `{}`", found.called),
            edits,
            introduced: vec![Introduced::SubqueryCte {
                name: found.called.clone(),
                alias: found.alias_word,
            }],
        }],
        blocked: None,
        change: Some((String::new(), found.called.clone())),
        needs_engine: None,
    })
}

/// Where the line the offset is on starts.
fn line_start_of(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |found| found + 1)
}

/// Where a CTE that the reader needs is written: before it.
pub(crate) fn find_slot(
    model: &Model,
    render: &RenderRead,
    reader: Option<usize>,
) -> Result<Slot, String> {
    let outline = &render.outline;
    let after_cte = |index: usize| -> Result<usize, String> {
        match model.locate_token(render, outline.ctes[index].close) {
            Spot::Written(at) => Ok(at.end),
            Spot::Macro(call) => Ok(call.end),
            _ => Err("the CTE before it is not written in this file".to_string()),
        }
    };
    let indent = cte_indent(model, render);
    match (reader, outline.ctes.len()) {
        (Some(0), _) => match model.locate_token(render, outline.ctes[0].name) {
            Spot::Written(at) => Ok(Slot {
                at: at.start,
                kind: SlotKind::Before,
                indent,
            }),
            _ => Err("the first CTE is not written in this file".to_string()),
        },
        (Some(index), _) => Ok(Slot {
            at: after_cte(index - 1)?,
            kind: SlotKind::After,
            indent,
        }),
        (None, 0) => match model.locate_token(render, outline.start) {
            Spot::Written(at) => Ok(Slot {
                at: at.start,
                kind: SlotKind::Alone,
                indent: model.indent_at(at.start),
            }),
            _ => Err("the query is not written in this file".to_string()),
        },
        (None, count) => Ok(Slot {
            at: after_cte(count - 1)?,
            kind: SlotKind::After,
            indent,
        }),
    }
}

/// The indent of the CTEs of the model: that of the first one when it starts a line.
pub(crate) fn cte_indent(model: &Model, render: &RenderRead) -> String {
    let Some(first) = render.outline.ctes.first() else {
        return String::new();
    };
    match model.locate_token(render, first.name) {
        Spot::Written(at) => {
            let before = model.template[..at.start].rsplit('\n').next().unwrap_or("");
            match before.trim().is_empty() {
                true => model.indent_at(at.start),
                false => String::new(),
            }
        }
        _ => String::new(),
    }
}
