//! `qualify-columns`: in a select that reads more than one input, every column carries
//! the name or the alias of its input.

use s2_sql::TextSpan;

use super::StyleRule;
use super::candidates::Rewrite;
use super::place::{
    Finding, JinjaBlock, Place, PlacedFix, by_a_macro, find_jinja_blocks, in_a_block,
};
use super::undo::Introduced;
use s2_catalog::SchemaLookup;

use crate::qualify::{Reading, read_select};
use crate::view::ModelView;

pub(crate) fn find_qualify_columns(
    view: &ModelView,
    catalog: &dyn SchemaLookup,
) -> Vec<Place> {
    let blocks = find_jinja_blocks(view.template.as_str());
    let mut places: Vec<Place> = Vec::new();
    for render in &view.renders {
        for select in &render.syntax.selects {
            if select.inputs < 2 {
                continue;
            }
            let Some(readings) = read_select(view, render, catalog, select.span) else {
                continue;
            };
            for reading in readings {
                let place = describe_reading(view, &blocks, reading);
                if !places.contains(&place) {
                    places.push(place);
                }
            }
        }
    }
    places.sort_by_key(|place| (place.line, place.shown_at.map(|at| at.start)));
    places
}

fn describe_reading(
    view: &ModelView,
    blocks: &[JinjaBlock],
    reading: Reading,
) -> Place {
    let line_of = |at: TextSpan| view.template.line_column(at.start).line;
    let left = |at: TextSpan, reason: String| Place {
        finding: Finding::NoHint,
        rule: StyleRule::QualifyColumns,
        shown_at: None,
        line: line_of(at),
        what: String::new(),
        fixes: Vec::new(),
        blocked: Some(reason),
        change: None,
        needs_engine: None,
    };
    let block_of = |at: TextSpan| {
        blocks
            .iter()
            .filter(|block| block.body.contains(at))
            .min_by_key(|block| block.body.len())
    };
    match reading {
        Reading::ByJinja { call, name } => {
            left(call, by_a_macro(&name, view.template.as_str(), call))
        }
        Reading::Known { at, name, .. } if let Some(block) = block_of(at) => {
            left(at, in_a_block(&name, block))
        }
        Reading::Open { at, input, .. } => {
            left(at, format!("the columns of `{input}` are not all known"))
        }
        Reading::AliasToo { at, name } => left(
            at,
            format!("`{name}` is also a name this select gives a column"),
        ),
        Reading::Known { at, name, table } => Place {
            finding: Finding::Hint,
            rule: StyleRule::QualifyColumns,
            shown_at: Some(at),
            line: line_of(at),
            what: format!("`{name}` is read from `{table}`: write `{table}.{name}`"),
            fixes: vec![PlacedFix {
                title: format!("write `{table}.{name}`"),
                edits: vec![Rewrite::insert(at.start, format!("{table}."))],
                introduced: vec![Introduced::Qualifier {
                    at: at.start,
                    qualifier: table,
                }],
            }],
            blocked: None,
            change: None,
            needs_engine: None,
        },
        Reading::Unsure { at, name, holders } => {
            let reason = match holders.as_slice() {
                [] => format!("the input of `{name}` is not known for certain"),
                several => format!(
                    "`{name}` could come from {}",
                    several
                        .iter()
                        .map(|holder| format!("`{holder}`"))
                        .collect::<Vec<_>>()
                        .join(" or ")
                ),
            };
            left(at, reason)
        }
    }
}
