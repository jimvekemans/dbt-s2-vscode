//! One fix, or every fix of a rule in a file, proven as *Refactor File* is: the light
//! bulb offers what the model can take.

use std::path::Path;

use super::StyleRule;
use super::candidates::Rewrite;
use super::pipeline::{
    DropReason, NotUsable, Run, StyleOptions, apply_places, gather_introduced,
    open_model,
};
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
    let introduced = match scope {
        FixScope::EveryPlace => gather_introduced(&places),
        FixScope::At { fix, .. } => places
            .iter()
            .filter_map(|place| place.fixes.get(fix))
            .flat_map(|chosen| chosen.introduced.iter().cloned())
            .collect(),
    };
    run.prove_step(rule, &introduced, &text)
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
            let places: Vec<Place> = found
                .into_iter()
                .filter(|place| place.is_rewritten() && place.needs_engine.is_none())
                .collect();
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
            // A fix is proven without SingleStore: a type only it can check stays.
            if let Some(reason) = place.blocked.as_ref().or(place.needs_engine.as_ref())
            {
                return Err(FixRefusal::NotHere(reason.clone()));
            }
            let title = place
                .fixes
                .get(fix)
                .ok_or(FixRefusal::NoFixHere)?
                .title
                .clone();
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

/// A fix the light bulb shows: its title, and the proven change or why it cannot be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixOffer {
    pub title: String,
    pub plan: Result<StyleFix, FixRefusal>,
}

/// Every fix of the finding of `rule` at `offset`, proven; and, for a rule that
/// rewrites, the fix of every place of the rule.
pub fn offer_style_fixes(
    world: &World,
    file: &Path,
    rule: StyleRule,
    offset: usize,
    options: &StyleOptions,
) -> Vec<FixOffer> {
    let Ok((view, renders)) = open_model(world, file) else {
        return Vec::new();
    };
    let run = Run::start(world, &view, options, renders);
    let place = run
        .find(rule, &run.state)
        .into_iter()
        .find(|place| place.shown_at.is_some_and(|at| at.start == offset));
    let Some(place) = place else {
        return Vec::new();
    };
    let rewrites = rule.kind() != super::RuleKind::Decide;
    let mut offers: Vec<FixOffer> = place
        .fixes
        .iter()
        .enumerate()
        .map(|(fix, placed)| {
            let title = match rewrites {
                true => format!("Fix: {}", placed.title),
                false => placed.title.clone(),
            };
            let scope = FixScope::At { offset, fix };
            let plan =
                plan_style_fix(world, file, rule, scope, options).map(|mut planned| {
                    planned.changes.title = title.clone();
                    planned
                });
            FixOffer { title, plan }
        })
        .collect();
    if rewrites && !offers.is_empty() {
        let title = rule.describe_fix_all_action();
        let plan = plan_style_fix(world, file, rule, FixScope::EveryPlace, options);
        offers.push(FixOffer { title, plan });
    }
    offers
}
