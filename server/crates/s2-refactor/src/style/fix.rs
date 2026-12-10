//! One fix, or every fix of a rule in a file, proven as *Refactor File* is: the light
//! bulb offers what the model can take.

use std::path::Path;

use super::StyleRule;
use super::candidates::Rewrite;
use super::pipeline::{DropReason, NotUsable, Run, StyleOptions, apply_places, open_model};
use super::place::Place;
use crate::World;
use crate::changes::ChangeSet;

/// Which places of the rule a fix is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixScope {
    /// The finding that starts at this byte of the file as it is, and one of its fixes.
    At { offset: usize, fix: usize },
    /// Every place of the rule that can be changed.
    EveryPlace,
}

/// Why a fix is not offered, as the greyed-out title says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixRefusal {
    NotAModel,
    NotCompiling,
    /// No finding of the rule starts there, or it has no such fix.
    NoFixHere,
    /// The place is not written by this file, or stands in a Jinja block.
    NotHere(String),
    /// The change was not proven.
    NotProven(String),
}

impl FixRefusal {
    pub fn describe(&self) -> String {
        match self {
            FixRefusal::NotAModel => super::messages::NOT_A_MODEL_MESSAGE.to_string(),
            FixRefusal::NotCompiling => {
                "The model does not compile: fix that first.".to_string()
            }
            FixRefusal::NoFixHere => "There is nothing to change here.".to_string(),
            FixRefusal::NotHere(reason) => reason.clone(),
            FixRefusal::NotProven(reason) => reason.clone(),
        }
    }
}

/// The edits of a fix and how many places they change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleFix {
    pub changes: ChangeSet,
    pub places: usize,
}

/// The fix of `scope` for `rule` in `file`, with the proof.
pub fn plan_style_fix(
    world: &World,
    file: &Path,
    rule: StyleRule,
    scope: FixScope,
    options: &StyleOptions,
) -> Result<StyleFix, FixRefusal> {
    let (view, renders) = open_model(world, file).map_err(|reason| match reason {
        NotUsable::NotAModel => FixRefusal::NotAModel,
        NotUsable::NotCompiling => FixRefusal::NotCompiling,
    })?;
    let run = Run::start(world, &view, options, renders);
    let (places, title) = select_places(&run, rule, scope)?;
    let text = apply_chosen(&run.state.text, &places, scope);
    run.prove_step(rule, &text)
        .map_err(|reason: DropReason| FixRefusal::NotProven(reason.describe()))?;
    let mut changes = run.make_change_set(&text);
    changes.title = title;
    Ok(StyleFix {
        changes,
        places: places.len(),
    })
}

/// The places to change and the title of the change.
fn select_places(
    run: &Run,
    rule: StyleRule,
    scope: FixScope,
) -> Result<(Vec<Place>, String), FixRefusal> {
    let found = run.find(rule, &run.state);
    match scope {
        FixScope::EveryPlace => {
            let places: Vec<Place> = found.into_iter().filter(Place::is_rewritten).collect();
            match places.is_empty() {
                true => Err(FixRefusal::NoFixHere),
                false => Ok((places, rule.describe_fix_all_action())),
            }
        }
        FixScope::At { offset, fix } => {
            let place = found
                .into_iter()
                .find(|place| place.shown_at.is_some_and(|at| at.start == offset))
                .ok_or(FixRefusal::NoFixHere)?;
            if let Some(reason) = &place.blocked {
                return Err(FixRefusal::NotHere(reason.clone()));
            }
            let title = place.fixes.get(fix).ok_or(FixRefusal::NoFixHere)?.title.clone();
            Ok((vec![place], title))
        }
    }
}

/// The text with the edits of the places made; a place that has several fixes is
/// changed by the one the scope names.
fn apply_chosen(text: &str, places: &[Place], scope: FixScope) -> String {
    match scope {
        FixScope::EveryPlace => apply_places(text, places),
        FixScope::At { fix, .. } => {
            let edits: Vec<Rewrite> = places
                .iter()
                .filter_map(|place| place.fixes.get(fix))
                .flat_map(|fix| fix.edits.iter().cloned())
                .collect();
            super::candidates::apply_rewrites(text, &edits)
        }
    }
}
