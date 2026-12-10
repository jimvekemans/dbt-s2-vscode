//! Every place of a rule in a model: found in the compiled SQL of each of its renders,
//! and placed in the template.

use s2_project::CompiledRender;

use super::StyleRule;
use super::candidates::{Find, find_candidates};
use super::comments::find_comment_places;
use super::file_style::WordCase;
use super::place::{Place, Placement, find_jinja_blocks};
use super::project_file::StyleSettings;
use super::sql::Compiled;

/// A model as a rule reads it: the template, and what it renders to.
pub(crate) struct Text<'a> {
    pub template: &'a str,
    pub renders: &'a [CompiledRender],
}

pub(crate) struct Reading<'a> {
    pub settings: &'a StyleSettings,
    pub words: WordCase,
}

/// The places of the rule, in the order of the file, each once however many renders
/// show it. A render whose SQL does not parse shows nothing.
pub(crate) fn find_places(rule: StyleRule, text: &Text, reading: &Reading) -> Vec<Place> {
    let blocks = find_jinja_blocks(text.template);
    if rule == StyleRule::CommentRemove {
        return find_comment_places(text.template, text.renders, reading.settings, &blocks);
    }
    let mut places: Vec<Place> = Vec::new();
    for render in text.renders {
        let Some(compiled) = Compiled::read(&render.sql) else {
            continue;
        };
        let find = Find {
            compiled: &compiled,
            words: reading.words,
            settings: reading.settings,
        };
        let placement = Placement {
            template: text.template,
            render,
            blocks: &blocks,
        };
        for candidate in find_candidates(rule, &find) {
            let place = placement.place(&candidate, &render.sql);
            if !places.contains(&place) {
                places.push(place);
            }
        }
    }
    places.sort_by_key(|place| (place.line, place.shown_at.map(|at| at.start)));
    places
}

/// Whether the SQL of every render reads: tokenizes and parses.
pub(crate) fn is_readable(renders: &[CompiledRender]) -> bool {
    renders
        .iter()
        .all(|render| Compiled::read(&render.sql).is_some())
}
