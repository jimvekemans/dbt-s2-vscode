//! `rules:` and `dbtS2.rules`: a rule's state, and the rules that are named but not
//! built in (which a project may define).

use std::collections::BTreeMap;

use dbt_yaml::Value;
use s2_sql::find_nearest;

use super::{MAX_PROBLEMS, NamedCustom, Reader, describe};
use crate::project_rules::{PlaceRules, ProjectRule, RuleState, Said};
use crate::style::CustomRuleId;
use crate::style::messages;

impl Reader<'_> {
    /// A map from a rule's id to `on`, `off` or `fix` (`true` and `false` are `on` and
    /// `off`).
    pub(super) fn read_rules(
        &mut self,
        value: &Value,
    ) -> BTreeMap<ProjectRule, Said<RuleState>> {
        let mut named = BTreeMap::new();
        let Some(mapping) = self.mapping_or_empty(value, self.rules_path()) else {
            return named;
        };
        for (key, state) in mapping {
            let Some(name) = self.key_text(key) else {
                continue;
            };
            let place = self.place_of(key.span());
            match ProjectRule::parse(&name) {
                Some(rule) => {
                    let Some(state) = self.read_state(rule, &name, state) else {
                        continue;
                    };
                    named.entry(rule).or_insert(Said {
                        value: state,
                        place,
                    });
                }
                None => self.read_unknown_rule(key, &name, state),
            }
        }
        named
    }

    /// A name that no rule has: a rule that the project defines when it is written like
    /// one, which is known once all of the file is read; else a problem.
    fn read_unknown_rule(&mut self, key: &Value, name: &str, state: &Value) {
        let Ok(id) = CustomRuleId::parse(name) else {
            let message = no_rule_named_like(self, name);
            self.problem(key.span(), message);
            return;
        };
        let Some(word) = self.read_state_word(name, state) else {
            return;
        };
        if self.custom_named.iter().any(|named| named.id == id) {
            return;
        }
        let span = self.span_of(key.span());
        let place = self.place_of(key.span());
        self.custom_named.push(NamedCustom {
            id,
            name: name.to_string(),
            span,
            said: Said { value: word, place },
        });
    }

    fn read_state(
        &mut self,
        rule: ProjectRule,
        name: &str,
        value: &Value,
    ) -> Option<RuleState> {
        let state = self.read_state_word(name, value)?;
        if state == RuleState::Fix && !rule.has_a_fix_to_decide() {
            self.problem(value.span(), messages::no_fix_to_decide(rule));
            return None;
        }
        Some(state)
    }

    /// `on`, `off`, `fix`, `true` or `false`.
    pub(super) fn read_state_word(
        &mut self,
        name: &str,
        value: &Value,
    ) -> Option<RuleState> {
        let state = match value {
            Value::Bool(true, _) => Some(RuleState::On),
            Value::Bool(false, _) => Some(RuleState::Off),
            Value::String(word, _) => RuleState::parse(word),
            _ => None,
        };
        if state.is_none() {
            let found = match value {
                Value::String(word, _) => format!("`{}`", messages::plain_line(word)),
                other => describe(other),
            };
            let path = format!("{}.{}", self.rules_path(), messages::plain_line(name));
            let message = messages::wrong_kind(&path, "`on`, `off` or `fix`", &found);
            self.problem(value.span(), message);
        }
        state
    }

    /// The deprecated list: off at this scope, unless `dbtS2.rules` names the rule.
    pub(super) fn read_disabled_rules(
        &mut self,
        value: &Value,
        rules: &mut PlaceRules,
    ) {
        let path = "dbtS2.lint.disabledRules";
        let wanted = "a list of rule names";
        let Some(items) = self.list_of(value, path, wanted) else {
            return;
        };
        let place = self.place_of(value.span());
        for item in items {
            let Value::String(name, _) = item else {
                let message = messages::wrong_kind(path, wanted, &describe(item));
                self.problem(item.span(), message);
                continue;
            };
            match ProjectRule::parse(name) {
                Some(rule) => {
                    rules.states.entry(rule).or_insert(Said {
                        value: RuleState::Off,
                        place,
                    });
                }
                None => match CustomRuleId::parse(name) {
                    Ok(id) => {
                        rules.custom_states.entry(id).or_insert(Said {
                            value: RuleState::Off,
                            place,
                        });
                    }
                    Err(_) => {
                        let message = no_rule_named_like(self, name);
                        self.problem(item.span(), message);
                    }
                },
            }
        }
    }

    /// `style.off` and `style.decided` are not read: the problem says how the first rule
    /// they name is written under `rules:`.
    pub(super) fn say_the_new_form(
        &mut self,
        key: &Value,
        value: &Value,
        state: RuleState,
    ) {
        let first = match value {
            Value::Sequence(items, _) => items.iter().find_map(|item| match item {
                Value::String(name, _) => ProjectRule::parse(name),
                _ => None,
            }),
            _ => None,
        };
        let (word, example) = match state {
            RuleState::Fix => ("decided", "length-bytes"),
            _ => ("off", "join-type"),
        };
        let example = first.map_or(example, ProjectRule::id);
        let message = messages::written_under_rules(word, example, state.id());
        self.problem(key.span(), message);
    }

    /// Once the whole file is read: each rule named under `rules:` that is not built in
    /// is a rule the project defines in this file or in what it extends, or a problem
    /// with the closest name.
    pub(super) fn settle_custom_states(&mut self, rules: &mut PlaceRules) {
        if self.custom_named.is_empty() {
            return;
        }
        let compiled = defined_rules(rules);
        let known: Vec<String> = ProjectRule::ids()
            .into_iter()
            .chain(compiled.iter().map(|rule| rule.id().to_string()))
            .collect();
        for named in std::mem::take(&mut self.custom_named) {
            let rule = compiled.iter().find(|rule| *rule.id() == named.id);
            let message = match rule {
                None => {
                    // No id is longer than this, and a longer name is nobody's near
                    // miss. Past the problems that are listed, the message is not shown:
                    // not worked out.
                    let listed = self.problems.len() < MAX_PROBLEMS;
                    let nearest = (listed && named.name.chars().count() <= 40)
                        .then(|| find_nearest(&named.name, &known))
                        .flatten();
                    Some(messages::no_rule_named(&named.name, nearest))
                }
                Some(rule)
                    if named.said.value == RuleState::Fix
                        && !rule.makes_changes(RuleState::Fix) =>
                {
                    Some(messages::custom_fix_needs_a_replacement(named.id.as_str()))
                }
                Some(_) => None,
            };
            match message {
                Some(message) => self.problems.push(super::Found {
                    span: named.span,
                    message,
                }),
                None => {
                    rules.custom_states.entry(named.id).or_insert(named.said);
                }
            }
        }
    }

    /// The states that a scope of settings or a file that is extended names are kept as
    /// they are: the rules that define the rule may be in another place.
    pub(super) fn keep_custom_states(&mut self, rules: &mut PlaceRules) {
        for named in std::mem::take(&mut self.custom_named) {
            rules.custom_states.entry(named.id).or_insert(named.said);
        }
    }
}

/// The message for a name that is no rule and not written like one.
fn no_rule_named_like(reader: &Reader, name: &str) -> String {
    let known = ProjectRule::ids();
    let listed = reader.problems.len() < MAX_PROBLEMS;
    let nearest = (listed && name.chars().count() <= 40)
        .then(|| find_nearest(name, &known))
        .flatten();
    messages::no_rule_named(name, nearest)
}

/// The rules that the values `rules` names define: the shorthands and the custom rules.
fn defined_rules(rules: &PlaceRules) -> Vec<crate::style::CompiledCustomRule> {
    let mut settings = crate::style::StyleSettings::default();
    for said in rules.options.values() {
        said.value.apply(&mut settings);
    }
    crate::style::compile_custom_rules(&settings).rules
}
