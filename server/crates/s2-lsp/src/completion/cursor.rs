//! The cursor of the text on screen: a Jinja tag read from the template alone, SQL from
//! the compiled SQL of the last analysis with what was typed since put in its place,
//! or from the template with its tags filled in or blanked when that is not exact.

use s2_complete::{Cursor, World, locate_jinja_cursor, locate_sql_cursor};
use s2_draft::{ProjectNames, prepare_scratch_text};
use s2_sourcemap::TextSpan;

use crate::analysis::{CompiledHit, RenderIndex};
use crate::reading::ModelView;

/// Where the SQL the cursor was read in comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlFrom {
    /// The compiled SQL of an analysis of this very text.
    Analysed,
    /// The compiled SQL of the last analysis, with the change put in its place.
    Spliced,
    /// The template, `ref` and `source` filled in, its other tags blanked.
    Filled,
}

/// The cursor, and how a span of the SQL it was read in is a span of the text on
/// screen.
pub struct LocatedCursor {
    pub cursor: Cursor,
    pub sql_from: Option<SqlFrom>,
    /// Where the cursor is in the SQL, and in the text on screen.
    sql_at: usize,
    screen_at: usize,
}

impl LocatedCursor {
    /// A span next to the cursor in the SQL, in the text on screen.
    pub fn place_on_screen(&self, span: TextSpan) -> TextSpan {
        match self.sql_from {
            None => span,
            Some(_) => {
                let shift =
                    |at: usize| (self.screen_at + at).saturating_sub(self.sql_at);
                TextSpan::new(shift(span.start), shift(span.end))
            }
        }
    }
}

pub fn locate_cursor(
    text: &str,
    offset: usize,
    model: Option<&ModelView>,
    names: &ProjectNames,
    world: &World,
) -> LocatedCursor {
    if let Some(cursor) = locate_jinja_cursor(text, offset) {
        return LocatedCursor {
            cursor: Cursor::Jinja(cursor),
            sql_from: None,
            sql_at: offset,
            screen_at: offset,
        };
    }
    let found = model
        .and_then(|view| {
            let render = view.render()?;
            find_in_analysis(text, offset, view, render)
        })
        .unwrap_or_else(|| fill_in(text, offset, names));
    let cursor = locate_sql_cursor(&found.sql, found.at, world);
    LocatedCursor {
        cursor: Cursor::Sql(Box::new(cursor)),
        sql_from: Some(found.from),
        sql_at: found.at,
        screen_at: offset,
    }
}

struct SqlAt {
    sql: String,
    at: usize,
    from: SqlFrom,
}

fn fill_in(text: &str, offset: usize, names: &ProjectNames) -> SqlAt {
    let scratch = prepare_scratch_text(text, names);
    let at = scratch
        .map
        .locate_in_sql(TextSpan::new(offset, offset))
        .start;
    SqlAt {
        sql: scratch.sql,
        at,
        from: SqlFrom::Filled,
    }
}

/// The one place of the compiled SQL a template offset renders to; `None` where it
/// renders to none, to several, or to the output of a macro.
fn find_compiled_offset(render: &RenderIndex, offset: usize) -> Option<usize> {
    match render.compiled_hits(offset).as_slice() {
        [CompiledHit::Exact(compiled)] => Some(*compiled),
        _ => None,
    }
}

fn find_in_analysis(
    text: &str,
    offset: usize,
    view: &ModelView,
    render: &RenderIndex,
) -> Option<SqlAt> {
    let compiled = render.compiled.as_str();
    let Some(region) = view.change.region() else {
        return Some(SqlAt {
            sql: compiled.to_string(),
            at: find_compiled_offset(render, offset)?,
            from: SqlFrom::Analysed,
        });
    };
    let analysed = view.file.template.as_str();
    let typed = text.get(region.after.start..region.after.end)?;
    if has_jinja_near(text, region.after) {
        return None;
    }
    let start = find_plain_boundary(analysed, render, region.before.start)?;
    let end = find_plain_boundary(analysed, render, region.before.end)?;
    let removed = compiled.get(start..end)?;
    if removed != analysed.get(region.before.start..region.before.end)? {
        return None;
    }
    let at = match offset {
        offset if (region.after.start..=region.after.end).contains(&offset) => {
            start + (offset - region.after.start)
        }
        offset if offset < region.after.start => find_compiled_offset(render, offset)?,
        offset => {
            let analysed_offset = offset - region.after.end + region.before.end;
            let moved = find_compiled_offset(render, analysed_offset)?;
            moved + typed.len() - removed.len()
        }
    };
    let sql = format!("{}{typed}{}", &compiled[..start], &compiled[end..]);
    (at <= sql.len() && sql.is_char_boundary(at)).then_some(SqlAt {
        sql,
        at,
        from: SqlFrom::Spliced,
    })
}

/// A template offset that is a place of the compiled SQL: the character before and the
/// one after were copied side by side.
fn find_plain_boundary(
    analysed: &str,
    render: &RenderIndex,
    offset: usize,
) -> Option<usize> {
    let here = find_compiled_offset(render, offset);
    let Some(before) = analysed[..offset].chars().next_back() else {
        return here.filter(|compiled| *compiled == 0);
    };
    let previous = find_compiled_offset(render, offset - before.len_utf8())?;
    match here {
        Some(here) if here == previous + before.len_utf8() => Some(here),
        None if offset == analysed.len() => {
            let end = previous + before.len_utf8();
            (end == render.compiled.as_str().len()).then_some(end)
        }
        _ => None,
    }
}

/// A tag, or half of one, in or next to what was typed.
fn has_jinja_near(text: &str, typed: TextSpan) -> bool {
    let from = text[..typed.start]
        .char_indices()
        .rev()
        .nth(1)
        .map_or(0, |(at, _)| at);
    let to = text[typed.end..]
        .char_indices()
        .nth(2)
        .map_or(text.len(), |(at, _)| typed.end + at);
    let window = &text[from..to];
    ["{{", "{%", "{#", "}}", "%}", "#}"]
        .iter()
        .any(|mark| window.contains(mark))
}
