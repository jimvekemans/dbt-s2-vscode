//! The rules of a project as they are in force: built in, then each place that was read,
//! the least specific first.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use s2_lint::Rule;
use s2_sql::find_nearest;

use super::model::{
    InForce, Place, PlaceKind, ProjectFileName, ProjectRule, RuleState, RulesProblem,
    Said,
};
use super::place_rules::{PlaceRules, ValueName, ValuePlaces};
use super::values::StyleValue;
use crate::style::{
    AvoidedFunction, CasePreference, CompiledCustomRule, CustomRuleId, ImportSettings,
    MAX_PROBLEMS, MOST_RULES, StyleRule, StyleRuleRef, StyleSettings,
    compile_custom_rules, custom_fix_needs_a_replacement, more_problems, no_rule_named,
    too_many_rules,
};

/// A place that `extends:` reads from, and what it brought in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendedBy {
    /// The scope whose `extends:` it is.
    pub scope: PlaceKind,
    /// A preset's name or a path, as written.
    pub entry: String,
}

/// The rules of a project: built in, then each place that was read, the least specific
/// first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesInForce {
    states: BTreeMap<ProjectRule, InForce<RuleState>>,
    final_cte: InForce<String>,
    imports: InForce<ImportSettings>,
    remove_comments_starting_with: InForce<Vec<String>>,
    avoid_functions: InForce<Vec<AvoidedFunction>>,
    /// The other values, as the plain line *Show Rules* writes them.
    options: BTreeMap<ValueName, InForce<String>>,
    settings: StyleSettings,
    custom_rules: Vec<CompiledCustomRule>,
    /// The state of each rule that a place names and the project defines.
    custom_states: BTreeMap<CustomRuleId, InForce<RuleState>>,
    extended: Vec<ExtendedBy>,
    watched_files: Vec<PathBuf>,
    read: Vec<PlaceKind>,
    problems: Vec<RulesProblem>,
}

impl Default for RulesInForce {
    fn default() -> RulesInForce {
        RulesInForce::built_in()
    }
}

impl RulesInForce {
    /// Every rule on, the values of `StyleSettings::default()`.
    pub fn built_in() -> RulesInForce {
        let settings = StyleSettings::default();
        RulesInForce {
            states: ProjectRule::all()
                .map(|rule| (rule, InForce::built_in(rule.default_state())))
                .collect(),
            final_cte: InForce::built_in(settings.final_cte.clone()),
            imports: InForce::built_in(settings.imports.clone()),
            remove_comments_starting_with: InForce::built_in(
                settings.remove_comments_starting_with.clone(),
            ),
            avoid_functions: InForce::built_in(settings.avoid_functions.clone()),
            options: ValueName::ALL
                .into_iter()
                .filter(|name| !name.is_original())
                .map(|name| (name, InForce::built_in(StyleValue::describe_unset(name))))
                .collect(),
            settings,
            custom_rules: Vec::new(),
            custom_states: BTreeMap::new(),
            extended: Vec::new(),
            watched_files: Vec::new(),
            read: vec![PlaceKind::BuiltIn],
            problems: Vec::new(),
        }
    }

    /// `place`, which is more specific than every place before it, names what it
    /// names.
    pub fn then(mut self, place: &PlaceRules) -> RulesInForce {
        debug_assert!(
            self.read
                .last()
                .is_none_or(|last| last.rank() <= place.kind.rank()),
            "places come least specific first"
        );
        for (rule, said) in &place.states {
            if let Some(in_force) = self.states.get_mut(rule) {
                in_force.push(said.clone());
            }
        }
        for (id, said) in &place.custom_states {
            self.custom_states
                .entry(id.clone())
                .or_insert_with(|| InForce::built_in(RuleState::On))
                .push(said.clone());
        }
        push_value(&mut self.final_cte, &place.final_cte);
        push_value(&mut self.imports, &place.imports);
        push_value(
            &mut self.remove_comments_starting_with,
            &place.remove_comments_starting_with,
        );
        push_value(&mut self.avoid_functions, &place.avoid_functions);
        self.settings = self.compose_settings();
        for (name, said) in &place.options {
            said.value.apply(&mut self.settings);
            if let Some(in_force) = self.options.get_mut(name) {
                in_force.push(Said {
                    value: said.value.describe(),
                    place: said.place,
                });
            }
        }
        self.extended
            .extend(place.extended.iter().map(|entry| ExtendedBy {
                scope: place.kind,
                entry: entry.clone(),
            }));
        self.watched_files
            .extend(place.watched_files.iter().cloned());
        self.problems.extend(place.problems.iter().cloned());
        self.read.push(place.kind);
        self
    }

    /// Ends the chain of `then`: the custom rules are compiled from the values in force,
    /// and what the places said of a rule that is not there, or of a fix that has
    /// nothing to write, is a problem on the line that said it.
    pub fn finalize(mut self) -> RulesInForce {
        let compiled = compile_custom_rules(&self.settings);
        self.custom_rules = compiled.rules;
        let mut found = Vec::new();
        if compiled.left_out > 0 {
            let place = [ValueName::CustomRules, ValueName::FunctionRenames]
                .iter()
                .filter_map(|name| self.options.get(name))
                .map(InForce::place)
                .next_back()
                .unwrap_or(Place::BuiltIn);
            found.push(RulesProblem {
                place,
                message: too_many_rules(MOST_RULES, compiled.left_out),
            });
        }
        let mut unknown: Vec<(CustomRuleId, Vec<Place>)> = Vec::new();
        self.custom_states.retain(|id, in_force| {
            let rule = self.custom_rules.iter().find(|rule| rule.id() == id);
            let Some(rule) = rule else {
                let places = in_force.said().iter().map(|said| said.place).collect();
                unknown.push((id.clone(), places));
                return false;
            };
            for said in in_force.said() {
                if said.value == RuleState::Fix && !rule.makes_changes(RuleState::Fix) {
                    found.push(RulesProblem {
                        place: said.place,
                        message: custom_fix_needs_a_replacement(id.as_str()),
                    });
                }
            }
            true
        });
        // A name that no place defines is a typo, listed with the closest name; a great
        // many of them are cut as the problems of a file are.
        let known: Vec<String> = ProjectRule::ids()
            .into_iter()
            .chain(self.custom_rules.iter().map(|rule| rule.id().to_string()))
            .collect();
        let hidden = unknown.len().saturating_sub(MAX_PROBLEMS);
        for (id, places) in unknown.iter().take(MAX_PROBLEMS) {
            let nearest = find_nearest(id.as_str(), &known);
            let message = no_rule_named(id.as_str(), nearest);
            found.extend(places.iter().map(|place| RulesProblem {
                place: *place,
                message: message.clone(),
            }));
        }
        if let Some((_, places)) = unknown.get(MAX_PROBLEMS).filter(|_| hidden > 0) {
            found.push(RulesProblem {
                place: places.first().copied().unwrap_or(Place::BuiltIn),
                message: more_problems(hidden),
            });
        }
        self.switch_keyword_case_on();
        let union_distinct = ProjectRule::Style(StyleRule::UnionDistinct);
        let wants_fix = self.states[&union_distinct]
            .said()
            .iter()
            .filter(|said| said.value == RuleState::Fix);
        if self.settings.union_distinct.is_none() {
            found.extend(wants_fix.map(|said| RulesProblem {
                place: said.place,
                message: "`union-distinct: fix` needs `style.union_distinct` (`all` or `distinct`) to say which one Refactor File writes.".to_string(),
            }));
        }
        for problem in found {
            if !self.problems.contains(&problem) {
                self.problems.push(problem);
            }
        }
        self
    }

    /// `style.sql_case.keywords` set to `lower` or `upper` is a wish for that case:
    /// `keyword-case` is on unless a place names the rule.
    fn switch_keyword_case_on(&mut self) {
        let sets_a_case = self.settings.sql_case.keywords != CasePreference::FollowFile;
        let place = self.options.get(&ValueName::SqlCase).map(InForce::place);
        let rule = ProjectRule::Style(StyleRule::KeywordCase);
        if let (true, Some(place), Some(in_force)) =
            (sets_a_case, place, self.states.get_mut(&rule))
            && in_force.said().is_empty()
        {
            in_force.push(Said {
                value: RuleState::On,
                place,
            });
        }
    }

    /// The custom rules the project defines, in the order it wrote them: the shorthand
    /// renames, then the rules. Compiled by [`RulesInForce::finalize`].
    pub fn custom_rules(&self) -> &[CompiledCustomRule] {
        &self.custom_rules
    }

    /// One custom rule by its id.
    pub fn custom_rule(&self, id: &CustomRuleId) -> Option<&CompiledCustomRule> {
        self.custom_rules.iter().find(|rule| rule.id() == id)
    }

    /// The state of a custom rule and the places that named it; a rule that no place
    /// names is `on`, in its own mode.
    pub fn custom_state(&self, id: &CustomRuleId) -> InForce<RuleState> {
        self.custom_states
            .get(id)
            .cloned()
            .unwrap_or_else(|| InForce::built_in(RuleState::On))
    }

    /// The state of a built-in or a custom rule.
    pub fn style_ref_state(&self, rule: &StyleRuleRef) -> RuleState {
        match rule {
            StyleRuleRef::BuiltIn(rule) => self.style_state(*rule),
            StyleRuleRef::Custom(id) => *self.custom_state(id).value(),
        }
    }

    /// The values of the house style as `settings` has them, for the tests of the rules'
    /// options.
    #[cfg(test)]
    pub(crate) fn with_settings(mut self, settings: StyleSettings) -> RulesInForce {
        self.final_cte = InForce::built_in(settings.final_cte.clone());
        self.imports = InForce::built_in(settings.imports.clone());
        self.settings = settings;
        self.finalize()
    }

    fn compose_settings(&self) -> StyleSettings {
        StyleSettings {
            final_cte: self.final_cte.value().clone(),
            imports: self.imports.value().clone(),
            remove_comments_starting_with: self
                .remove_comments_starting_with
                .value()
                .clone(),
            avoid_functions: self.avoid_functions.value().clone(),
            ..self.settings.clone()
        }
    }

    pub fn rule(&self, rule: ProjectRule) -> &InForce<RuleState> {
        self.states
            .get(&rule)
            .expect("every rule has a state from the start")
    }

    pub fn state_of(&self, rule: ProjectRule) -> RuleState {
        *self.rule(rule).value()
    }

    pub fn style_state(&self, rule: StyleRule) -> RuleState {
        self.state_of(ProjectRule::Style(rule))
    }

    /// The checks the lint leaves out.
    pub fn checks_off(&self) -> BTreeSet<Rule> {
        Rule::ALL
            .into_iter()
            .filter(|rule| self.state_of(ProjectRule::Check(*rule)) == RuleState::Off)
            .collect()
    }

    /// The values of the house style in force.
    pub fn settings(&self) -> &StyleSettings {
        &self.settings
    }

    pub fn final_cte(&self) -> &InForce<String> {
        &self.final_cte
    }

    pub fn imports(&self) -> &InForce<ImportSettings> {
        &self.imports
    }

    pub fn remove_comments_starting_with(&self) -> &InForce<Vec<String>> {
        &self.remove_comments_starting_with
    }

    pub fn avoid_functions(&self) -> &InForce<Vec<AvoidedFunction>> {
        &self.avoid_functions
    }

    /// Any value but the four that have a field of their own, and `extends`, as the
    /// plain line that says it, with the places that named it.
    pub fn option(&self, name: ValueName) -> Option<&InForce<String>> {
        self.options.get(&name)
    }

    /// Where a value is in force, and which less specific places said something else.
    pub fn value_places(&self, name: ValueName) -> ValuePlaces {
        fn places_of<T: Clone + PartialEq>(value: &InForce<T>) -> ValuePlaces {
            ValuePlaces {
                place: value.place(),
                overruled: value.overruled().iter().map(|said| said.place).collect(),
            }
        }
        match name {
            ValueName::FinalCte => places_of(&self.final_cte),
            ValueName::Imports => places_of(&self.imports),
            ValueName::RemoveCommentsStartingWith => {
                places_of(&self.remove_comments_starting_with)
            }
            ValueName::AvoidFunctions => places_of(&self.avoid_functions),
            other => self.options.get(&other).map_or(
                ValuePlaces {
                    place: Place::BuiltIn,
                    overruled: Vec::new(),
                },
                places_of,
            ),
        }
    }

    /// The places read, built in first.
    pub fn places_read(&self) -> &[PlaceKind] {
        &self.read
    }

    /// What `extends:` brought in, in the order it was read.
    pub fn extended(&self) -> &[ExtendedBy] {
        &self.extended
    }

    /// Every file that `extends:` read or looked for: a change to one reloads the rules.
    pub fn watched_files(&self) -> &[PathBuf] {
        &self.watched_files
    }

    /// The problems of the places, in the order the places were read.
    pub fn problems(&self) -> &[RulesProblem] {
        &self.problems
    }

    /// The project file read, if any place was one.
    pub fn project_file_name(&self) -> Option<ProjectFileName> {
        self.read.iter().find_map(|kind| match kind {
            PlaceKind::ProjectFile(name) => Some(*name),
            _ => None,
        })
    }
}

fn push_value<T: Clone + PartialEq>(in_force: &mut InForce<T>, said: &Option<Said<T>>) {
    if let Some(said) = said {
        in_force.push(said.clone());
    }
}
