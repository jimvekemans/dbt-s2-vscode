//! `qualify-columns`: in a select that reads more than one input, every column carries
//! the name or the alias of its input.

use s2_sql::TextSpan;

use super::StyleRule;
use super::candidates::Rewrite;
use super::place::{Finding, Place, PlacedFix};
use crate::qualify::{Reading, read_select};
use crate::view::ModelView;

pub(crate) fn find_qualify_columns(view: &ModelView) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for render in &view.renders {
        for select in &render.syntax.selects {
            if select.inputs < 2 {
                continue;
            }
            let Some(readings) = read_select(view, render, select.span) else {
                continue;
            };
            for reading in readings {
                let place = describe_reading(view, reading);
                if !places.contains(&place) {
                    places.push(place);
                }
            }
        }
    }
    places.sort_by_key(|place| (place.line, place.shown_at.map(|at| at.start)));
    places
}

fn describe_reading(view: &ModelView, reading: Reading) -> Place {
    let line_of = |at: TextSpan| view.template.line_column(at.start).line;
    match reading {
        Reading::Known { at, name, table } => Place {
            finding: Finding::Hint,
            rule: StyleRule::QualifyColumns,
            shown_at: Some(at),
            line: line_of(at),
            what: format!("`{name}` is read from `{table}`: write `{table}.{name}`"),
            fixes: vec![PlacedFix {
                title: format!("write `{table}.{name}`"),
                edits: vec![Rewrite::insert(at.start, format!("{table}."))],
            }],
            blocked: None,
            change: None,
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
            Place {
                finding: Finding::NoHint,
                rule: StyleRule::QualifyColumns,
                shown_at: None,
                line: line_of(at),
                what: String::new(),
                fixes: Vec::new(),
                blocked: Some(reason),
                change: None,
            }
        }
    }
}
