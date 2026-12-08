//! The cursor of the text on screen: a Jinja tag read from the template alone, SQL from
//! the compiled SQL of the last analysis with what was typed since put in its place,
//! or from the template with its tags filled in or blanked when that is not exact.

use std::borrow::Cow;

use s2_complete::{
    Cursor, World, locate_jinja_cursor, locate_pipeline_cursor, locate_routine_cursor,
    locate_sql_cursor,
};
use s2_draft::{
    Closing, ProjectNames, ScratchText, TagKind, prepare_scratch_text, scan_jinja,
};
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
    if model.is_none()
        && let Some(cursor) = locate_in_a_created_thing(text, offset, world)
    {
        return LocatedCursor {
            cursor,
            sql_from: None,
            sql_at: offset,
            screen_at: offset,
        };
    }
    let found = model
        .and_then(|view| {
            let render = view.render()?;
            find_in_analysis(text, offset, view, render, names)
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

/// The cursor in the body of a procedure or function, or in a pipeline, that the text
/// creates.
fn locate_in_a_created_thing(
    text: &str,
    offset: usize,
    world: &World,
) -> Option<Cursor> {
    let lower = text.to_ascii_lowercase();
    if !(lower.contains("procedure")
        || lower.contains("function")
        || lower.contains("pipeline"))
    {
        return None;
    }
    let blank = s2_outline::blank_jinja(text);
    locate_routine_cursor(&blank, offset, world)
        .map(|cursor| Cursor::Routine(Box::new(cursor)))
        .or_else(|| {
            locate_pipeline_cursor(&blank, offset)
                .map(|cursor| Cursor::Pipeline(Box::new(cursor)))
        })
}

struct SqlAt {
    sql: String,
    at: usize,
    from: SqlFrom,
}

/// The text with `ref` and `source` filled in. The chunk macros write a clause: a value
/// in their place would read as an alias, so they are blanked, keeping every offset.
fn fill_scratch(text: &str, names: &ProjectNames) -> ScratchText {
    let mut blanked = String::with_capacity(text.len());
    let mut kept = 0;
    for tag in scan_jinja(text).tags {
        let word = text[tag.inner.start..tag.inner.end]
            .trim_start()
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default();
        if tag.kind == TagKind::Expression
            && tag.closing == Closing::Closed
            && matches!(word, "chunk_where" | "chunk_and")
        {
            blanked.push_str(&text[kept..tag.span.start]);
            blanked.extend(text[tag.span.start..tag.span.end].chars().flat_map(|c| {
                let blank = if c == '\n' { c } else { ' ' };
                std::iter::repeat_n(blank, if c == '\n' { 1 } else { c.len_utf8() })
            }));
            kept = tag.span.end;
        }
    }
    blanked.push_str(&text[kept..]);
    prepare_scratch_text(&blanked, names)
}

fn fill_in(text: &str, offset: usize, names: &ProjectNames) -> SqlAt {
    let scratch = fill_scratch(text, names);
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
    names: &ProjectNames,
) -> Option<SqlAt> {
    let analysed = view.file.template.as_str();
    let compiled = PlainCompiled::read(analysed, render);
    let Some(region) = view.change.region() else {
        return Some(SqlAt {
            at: compiled.find_place(render, offset)?,
            sql: compiled.sql.into_owned(),
            from: SqlFrom::Analysed,
        });
    };
    if has_tag_across(text, region.after) {
        return None;
    }
    let typed = text.get(region.after.start..region.after.end)?;
    let start = compiled.find_boundary(analysed, render, region.before.start)?;
    let end = compiled.find_boundary(analysed, render, region.before.end)?;
    if end < start {
        return None;
    }
    let filled = fill_scratch(typed, names);
    let removed = end - start;
    let at = match offset {
        offset if (region.after.start..=region.after.end).contains(&offset) => {
            let inside = offset - region.after.start;
            start
                + filled
                    .map
                    .locate_in_sql(TextSpan::new(inside, inside))
                    .start
        }
        offset if offset < region.after.start => compiled.find_place(render, offset)?,
        offset => {
            let analysed_offset = offset - region.after.end + region.before.end;
            compiled.find_place(render, analysed_offset)? + filled.sql.len() - removed
        }
    };
    let sql = format!(
        "{}{}{}",
        &compiled.sql[..start],
        filled.sql,
        &compiled.sql[end..]
    );
    (at <= sql.len() && sql.is_char_boundary(at)).then_some(SqlAt {
        sql,
        at,
        from: SqlFrom::Spliced,
    })
}

/// The compiled SQL of the last analysis, with the blanks that end the template put
/// back where dbt cut them off, so that the end of the text is a place of it.
struct PlainCompiled<'a> {
    sql: Cow<'a, str>,
    /// Where the blanks that end the template start, and where they start in `sql`.
    tail: Option<(usize, usize)>,
}

impl<'a> PlainCompiled<'a> {
    fn read(analysed: &str, render: &'a RenderIndex) -> Self {
        let compiled = render.compiled.as_str();
        let plain = PlainCompiled {
            sql: Cow::Borrowed(compiled),
            tail: None,
        };
        let kept = analysed.trim_end();
        let Some(last) = kept.chars().next_back() else {
            return plain;
        };
        let Some(at) = find_compiled_offset(render, kept.len() - last.len_utf8())
        else {
            return plain;
        };
        let core = at + last.len_utf8();
        match compiled.get(core..) {
            Some(rest) if rest.trim().is_empty() => PlainCompiled {
                sql: Cow::Owned(format!(
                    "{}{}",
                    &compiled[..core],
                    &analysed[kept.len()..]
                )),
                tail: Some((kept.len(), core)),
            },
            _ => plain,
        }
    }

    /// The one place of the SQL a template offset renders to; `None` where it renders
    /// to none, to several, or to the output of a macro.
    fn find_place(&self, render: &RenderIndex, offset: usize) -> Option<usize> {
        match self.tail {
            Some((from, core)) if offset >= from => Some(core + offset - from),
            _ => find_compiled_offset(render, offset),
        }
    }

    /// A template offset that is a boundary of the SQL: the character before and the one
    /// after were copied side by side.
    fn find_boundary(
        &self,
        analysed: &str,
        render: &RenderIndex,
        offset: usize,
    ) -> Option<usize> {
        let here = self.find_place(render, offset)?;
        let Some(before) = analysed[..offset].chars().next_back() else {
            return (here == 0).then_some(here);
        };
        let previous = self.find_place(render, offset - before.len_utf8())?;
        (here == previous + before.len_utf8()).then_some(here)
    }
}

/// A tag, or half of one, that starts inside what was typed and ends outside it, or
/// the other way round; or one that is not closed.
fn has_tag_across(text: &str, typed: TextSpan) -> bool {
    scan_jinja(text).tags.iter().any(|tag| {
        let inside = |at: usize| typed.start < at && at < typed.end;
        let holds = |at: usize| tag.span.start < at && at < tag.span.end;
        tag.closing == Closing::Unclosed
            || holds(typed.start)
            || holds(typed.end)
            || (inside(tag.span.start) != inside(tag.span.end)
                && tag.span.start != typed.start)
    })
}
