//! One fix, or every fix of a rule in a file, proven as *Refactor File* is: the light
//! bulb offers what the model can take.

use std::path::Path;

use super::StyleRuleRef;
use super::candidates::Rewrite;
use super::pipeline::{
    DropReason, NotUsable, Run, Step, StyleOptions, apply_places, apply_places_noting,
    gather_introduced, open_model, separate_places,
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

/// What the fix of one rule in one file is made from.
#[derive(Clone)]
pub struct FixPlanRequest<'a> {
    pub world: &'a World<'a>,
    /// The model, relative to the project.
    pub file: &'a Path,
    pub rule: StyleRuleRef,
    pub scope: FixScope,
    pub options: StyleOptions<'a>,
}

/// The fix of `scope` for `rule` in `file`, with the proof.
pub fn plan_style_fix(request: &FixPlanRequest) -> Result<StyleFix, FixRefusal> {
    let FixPlanRequest {
        world,
        file,
        scope,
        options,
        ..
    } = request;
    let (world, file, scope) = (*world, *file, *scope);
    let (view, renders) = open_model(world, file).map_err(|reason| match reason {
        NotUsable::NotAModel => FixRefusal::NotAModel,
        NotUsable::NotCompiling => FixRefusal::NotCompiling,
    })?;
    let run = Run::start(world, &view, options, renders);
    let step = find_step(options, &request.rule).ok_or(FixRefusal::NoFixHere)?;
    let (places, title) = select_places(&run, step, scope, options)?;
    // Of places that stand in each other, the outer ones are made; the others are not
    // changed, nor counted.
    let (text, places) = match scope {
        FixScope::EveryPlace => {
            let (text, made, _) = apply_places_noting(&run.state.text, &places);
            (run.fit_line_ends(text), made)
        }
        FixScope::At { .. } => (
            run.fit_line_ends(apply_chosen(&run.state.text, &places, scope)),
            places,
        ),
    };
    let introduced = match scope {
        FixScope::EveryPlace => gather_introduced(&places),
        FixScope::At { fix, .. } => places
            .iter()
            .filter_map(|place| place.fixes.get(fix))
            .flat_map(|chosen| chosen.introduced.iter().cloned())
            .collect(),
    };
    run.prove_step_of(step, &introduced, &text)
        .map_err(|reason: DropReason| FixRefusal::NotProven(reason.describe()))?;
    let mut changes = run.make_change_set(&text);
    changes.title = title;
    Ok(StyleFix {
        changes,
        places: places.len(),
    })
}

/// The step of a rule: a built-in rule, or a rule the project defines and the rules in
/// force have.
fn find_step<'o>(options: &'o StyleOptions, rule: &StyleRuleRef) -> Option<Step<'o>> {
    match rule {
        StyleRuleRef::BuiltIn(rule) => Some(Step::BuiltIn(*rule)),
        StyleRuleRef::Custom(id) => options
            .rules
            .custom_rules()
            .iter()
            .find(|custom| custom.id() == id)
            .map(Step::Custom),
    }
}

/// The places to change and the title of the change.
fn select_places(
    run: &Run,
    step: Step,
    scope: FixScope,
    options: &StyleOptions,
) -> Result<(Vec<Place>, String), FixRefusal> {
    let (found, fix_all) = match step {
        Step::BuiltIn(rule) => {
            (run.find(rule, &run.state), rule.describe_fix_all_action())
        }
        Step::Custom(rule) => (
            run.find_custom(rule, &run.state),
            format!("Fix all {} in this file", rule.id()),
        ),
    };
    match scope {
        FixScope::EveryPlace => {
            // A rule that is for each place to decide is not made for all of them at
            // once, unless the project decided it.
            let decides_each_place = match step {
                Step::BuiltIn(rule) => {
                    rule.kind() == super::RuleKind::Decide && !options.is_decided(rule)
                }
                Step::Custom(rule) => !options.makes_custom(rule),
            };
            if decides_each_place {
                return Err(FixRefusal::NotHere(
                    "This rule is for each place to decide: choose the fix at the place."
                        .to_string(),
                ));
            }
            let places: Vec<Place> = found
                .into_iter()
                .filter(|place| place.is_rewritten() && place.needs_engine.is_none())
                .collect();
            let places = match step {
                Step::BuiltIn(_) => places,
                Step::Custom(_) => separate_places(places),
            };
            match places.is_empty() {
                true => Err(FixRefusal::NoFixHere),
                false => Ok((places, fix_all)),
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

/// What the fixes offered for one finding are made from.
#[derive(Clone)]
pub struct FixOfferRequest<'a> {
    pub world: &'a World<'a>,
    /// The model, relative to the project.
    pub file: &'a Path,
    pub rule: StyleRuleRef,
    /// Where the finding starts, in the file as it is on screen.
    pub offset: usize,
    pub options: StyleOptions<'a>,
}

/// Every fix of the finding of `rule` at `offset`, proven; and, for a rule that
/// rewrites, the fix of every place of the rule.
pub fn offer_style_fixes(request: &FixOfferRequest) -> Vec<FixOffer> {
    let FixOfferRequest {
        world,
        file,
        offset,
        options,
        ..
    } = request;
    let (world, file, offset) = (*world, *file, *offset);
    let Ok((view, renders)) = open_model(world, file) else {
        return Vec::new();
    };
    let run = Run::start(world, &view, options, renders);
    let Some(step) = find_step(options, &request.rule) else {
        return Vec::new();
    };
    let found = match step {
        Step::BuiltIn(rule) => run.find(rule, &run.state),
        Step::Custom(rule) => run.find_custom(rule, &run.state),
    };
    let place = found
        .into_iter()
        .find(|place| place.shown_at.is_some_and(|at| at.start == offset));
    let Some(place) = place else {
        return Vec::new();
    };
    let rewrites = match step {
        Step::BuiltIn(rule) => rule.kind() != super::RuleKind::Decide,
        Step::Custom(rule) => options.makes_custom(rule),
    };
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
            let plan = plan_style_fix(&FixPlanRequest {
                world,
                file,
                rule: request.rule.clone(),
                scope,
                options: *options,
            })
            .map(|mut planned| {
                planned.changes.title = title.clone();
                planned
            });
            FixOffer { title, plan }
        })
        .collect();
    if rewrites && !offers.is_empty() {
        let title = match step {
            Step::BuiltIn(rule) => rule.describe_fix_all_action(),
            Step::Custom(rule) => format!("Fix all {} in this file", rule.id()),
        };
        let plan = plan_style_fix(&FixPlanRequest {
            world,
            file,
            rule: request.rule.clone(),
            scope: FixScope::EveryPlace,
            options: *options,
        });
        offers.push(FixOffer { title, plan });
    }
    offers
}
