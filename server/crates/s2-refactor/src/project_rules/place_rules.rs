//! What one place names, as it is read: rule states and values with their places, and the
//! names of the values of the house style.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::model::{Place, PlaceKind, ProjectRule, RuleState, RulesProblem, Said};
use super::values::StyleValue;
use crate::style::{AvoidedFunction, CustomRuleId, ImportSettings, StyleSettings};

/// What one place names: rule states and values, each with its place, and the
/// problems found while reading it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceRules {
    pub kind: PlaceKind,
    pub states: BTreeMap<ProjectRule, Said<RuleState>>,
    /// The states of the rules that a project defines, as this place says them.
    pub custom_states: BTreeMap<CustomRuleId, Said<RuleState>>,
    pub final_cte: Option<Said<String>>,
    pub imports: Option<Said<ImportSettings>>,
    pub remove_comments_starting_with: Option<Said<Vec<String>>>,
    pub avoid_functions: Option<Said<Vec<AvoidedFunction>>>,
    /// The other values of the house style, and `extends`, by name.
    pub options: BTreeMap<ValueName, Said<StyleValue>>,
    /// What `extends:` of this place brought in, as it is called: a preset's name or the
    /// path as written.
    pub extended: Vec<String>,
    /// Every file `extends:` of this place read or looked for: a change reloads the rules.
    pub watched_files: Vec<PathBuf>,
    pub problems: Vec<RulesProblem>,
}

impl PlaceRules {
    /// A place that names nothing yet.
    pub fn of(kind: PlaceKind) -> PlaceRules {
        PlaceRules {
            kind,
            states: BTreeMap::new(),
            custom_states: BTreeMap::new(),
            final_cte: None,
            imports: None,
            remove_comments_starting_with: None,
            avoid_functions: None,
            options: BTreeMap::new(),
            extended: Vec::new(),
            watched_files: Vec::new(),
            problems: Vec::new(),
        }
    }

    /// The place names `rule` with `state`; for a scope or the command line.
    pub fn name(mut self, rule: ProjectRule, state: RuleState) -> PlaceRules {
        let place = Place::of_kind(self.kind).unwrap_or(Place::BuiltIn);
        self.states.insert(
            rule,
            Said {
                value: state,
                place,
            },
        );
        self
    }

    /// The place names the custom rule `id` with `state`; for a scope or the command
    /// line.
    pub fn name_custom(mut self, id: &CustomRuleId, state: RuleState) -> PlaceRules {
        let place = Place::of_kind(self.kind).unwrap_or(Place::BuiltIn);
        self.custom_states.insert(
            id.clone(),
            Said {
                value: state,
                place,
            },
        );
        self
    }

    /// The place names every value as `values` has it; for a scope or the command line.
    pub fn name_values(mut self, values: StyleSettings) -> PlaceRules {
        let place = Place::of_kind(self.kind).unwrap_or(Place::BuiltIn);
        for name in ValueName::ALL {
            if let Some(value) = StyleValue::of(name, &values) {
                self.options.insert(name, Said { value, place });
            }
        }
        self.final_cte = Some(Said {
            value: values.final_cte,
            place,
        });
        self.imports = Some(Said {
            value: values.imports,
            place,
        });
        self.remove_comments_starting_with = Some(Said {
            value: values.remove_comments_starting_with,
            place,
        });
        self.avoid_functions = Some(Said {
            value: values.avoid_functions,
            place,
        });
        self
    }

    pub fn names_anything(&self) -> bool {
        !self.states.is_empty()
            || !self.custom_states.is_empty()
            || self.final_cte.is_some()
            || self.imports.is_some()
            || self.remove_comments_starting_with.is_some()
            || self.avoid_functions.is_some()
            || !self.options.is_empty()
    }

    /// What this place names, over what `earlier` names: the layers of an `extends:`
    /// chain, the first layer's first. A state or a value of this place wins; the
    /// custom rules of the two are merged by id, this place's rule replacing the earlier
    /// one of its id where one is there.
    pub fn over(mut self, earlier: PlaceRules) -> PlaceRules {
        let mut merged = earlier;
        merged.kind = self.kind;
        merged.states.append(&mut self.states);
        merged.custom_states.append(&mut self.custom_states);
        merged.final_cte = self.final_cte.or(merged.final_cte);
        merged.imports = self.imports.or(merged.imports);
        merged.remove_comments_starting_with = self
            .remove_comments_starting_with
            .or(merged.remove_comments_starting_with);
        merged.avoid_functions = self.avoid_functions.or(merged.avoid_functions);
        for (name, said) in std::mem::take(&mut self.options) {
            let said = match (merged.options.remove(&name), said) {
                (
                    Some(Said {
                        value: StyleValue::CustomRules(base),
                        ..
                    }),
                    Said {
                        value: StyleValue::CustomRules(own),
                        place,
                    },
                ) => Said {
                    value: StyleValue::CustomRules(merge_custom_rules(base, own)),
                    place,
                },
                (_, said) => said,
            };
            merged.options.insert(name, said);
        }
        merged.extended.append(&mut self.extended);
        merged.watched_files.append(&mut self.watched_files);
        merged.problems.append(&mut self.problems);
        merged
    }
}

/// `own` after `base`, where a rule of `own` takes the place of the rule of `base` with
/// its id.
fn merge_custom_rules(
    mut base: Vec<crate::style::CustomRuleSpec>,
    own: Vec<crate::style::CustomRuleSpec>,
) -> Vec<crate::style::CustomRuleSpec> {
    for rule in own {
        match base.iter().position(|kept| kept.id == rule.id) {
            Some(at) => base[at] = rule,
            None => base.push(rule),
        }
    }
    base
}

/// The values of the house style, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValueName {
    FinalCte,
    Imports,
    RemoveCommentsStartingWith,
    AvoidFunctions,
    NotEqual,
    AliasAs,
    JoinType,
    OuterJoin,
    CastStyle,
    Coalesce,
    UnionDistinct,
    OrderDirection,
    CountStar,
    ElseNull,
    QualifyColumns,
    FinalCteWhen,
    SqlCase,
    Layout,
    FunctionRenames,
    TypeRenames,
    CustomRules,
    /// `extends:`, which is no key of `style:`.
    Extends,
}

impl ValueName {
    pub const ALL: [ValueName; 22] = [
        ValueName::FinalCte,
        ValueName::Imports,
        ValueName::RemoveCommentsStartingWith,
        ValueName::AvoidFunctions,
        ValueName::NotEqual,
        ValueName::AliasAs,
        ValueName::JoinType,
        ValueName::OuterJoin,
        ValueName::CastStyle,
        ValueName::Coalesce,
        ValueName::UnionDistinct,
        ValueName::OrderDirection,
        ValueName::CountStar,
        ValueName::ElseNull,
        ValueName::QualifyColumns,
        ValueName::FinalCteWhen,
        ValueName::SqlCase,
        ValueName::Layout,
        ValueName::FunctionRenames,
        ValueName::TypeRenames,
        ValueName::CustomRules,
        ValueName::Extends,
    ];

    /// The keys of `style:`, in the order the file documents them.
    pub const STYLE_KEYS: [&'static str; 21] = [
        "final_cte",
        "imports",
        "remove_comments_starting_with",
        "avoid_functions",
        "not_equal",
        "alias_as",
        "join_type",
        "outer_join",
        "cast_style",
        "coalesce",
        "union_distinct",
        "order_direction",
        "count_star",
        "else_null",
        "qualify_columns",
        "final_cte_when",
        "sql_case",
        "layout",
        "function_renames",
        "type_renames",
        "custom_rules",
    ];

    /// Its key under `style:` in the project file; `extends` stands at the top.
    pub fn id(self) -> &'static str {
        match self {
            ValueName::FinalCte => "final_cte",
            ValueName::Imports => "imports",
            ValueName::RemoveCommentsStartingWith => "remove_comments_starting_with",
            ValueName::AvoidFunctions => "avoid_functions",
            ValueName::NotEqual => "not_equal",
            ValueName::AliasAs => "alias_as",
            ValueName::JoinType => "join_type",
            ValueName::OuterJoin => "outer_join",
            ValueName::CastStyle => "cast_style",
            ValueName::Coalesce => "coalesce",
            ValueName::UnionDistinct => "union_distinct",
            ValueName::OrderDirection => "order_direction",
            ValueName::CountStar => "count_star",
            ValueName::ElseNull => "else_null",
            ValueName::QualifyColumns => "qualify_columns",
            ValueName::FinalCteWhen => "final_cte_when",
            ValueName::SqlCase => "sql_case",
            ValueName::Layout => "layout",
            ValueName::FunctionRenames => "function_renames",
            ValueName::TypeRenames => "type_renames",
            ValueName::CustomRules => "custom_rules",
            ValueName::Extends => "extends",
        }
    }

    pub fn setting(self) -> &'static str {
        match self {
            ValueName::FinalCte => "dbtS2.style.finalCte",
            ValueName::Imports => "dbtS2.style.imports",
            ValueName::RemoveCommentsStartingWith => {
                "dbtS2.style.removeCommentsStartingWith"
            }
            ValueName::AvoidFunctions => "dbtS2.style.avoidFunctions",
            ValueName::NotEqual => "dbtS2.style.notEqual",
            ValueName::AliasAs => "dbtS2.style.aliasAs",
            ValueName::JoinType => "dbtS2.style.joinType",
            ValueName::OuterJoin => "dbtS2.style.outerJoin",
            ValueName::CastStyle => "dbtS2.style.castStyle",
            ValueName::Coalesce => "dbtS2.style.coalesce",
            ValueName::UnionDistinct => "dbtS2.style.unionDistinct",
            ValueName::OrderDirection => "dbtS2.style.orderDirection",
            ValueName::CountStar => "dbtS2.style.countStar",
            ValueName::ElseNull => "dbtS2.style.elseNull",
            ValueName::QualifyColumns => "dbtS2.style.qualifyColumns",
            ValueName::FinalCteWhen => "dbtS2.style.finalCteWhen",
            ValueName::SqlCase => "dbtS2.style.sqlCase",
            ValueName::Layout => "dbtS2.style.layout",
            ValueName::FunctionRenames => "dbtS2.style.functionRenames",
            ValueName::TypeRenames => "dbtS2.style.typeRenames",
            ValueName::CustomRules => "dbtS2.style.customRules",
            ValueName::Extends => "dbtS2.style.extends",
        }
    }

    /// Whether the value is one of the four that have a field of their own.
    pub fn is_original(self) -> bool {
        matches!(
            self,
            ValueName::FinalCte
                | ValueName::Imports
                | ValueName::RemoveCommentsStartingWith
                | ValueName::AvoidFunctions
        )
    }
}

/// Where a value is in force, and the places that said something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValuePlaces {
    pub place: Place,
    pub overruled: Vec<Place>,
}
