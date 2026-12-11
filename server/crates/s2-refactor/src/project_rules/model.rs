//! One set of rules in force: every rule's state and every value of the house style is
//! the one of the most specific place that names it, and knows that place.

use std::collections::{BTreeMap, BTreeSet};

use s2_lint::Rule;

use crate::style::{
    AvoidedFunction, ImportSettings, RuleKind, StyleRule, StyleSettings,
};

/// A check of `s2-lint` or a style rule: the rules a place can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProjectRule {
    Style(StyleRule),
    Check(Rule),
}

/// Which table of *Show Rules* a rule stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleGroup {
    /// The style rules that *Refactor File* writes.
    Written,
    /// The style rules to decide.
    ToDecide,
    Check,
}

impl RuleGroup {
    pub const ALL: [RuleGroup; 3] =
        [RuleGroup::Written, RuleGroup::ToDecide, RuleGroup::Check];

    pub fn id(self) -> &'static str {
        match self {
            RuleGroup::Written => "written",
            RuleGroup::ToDecide => "decide",
            RuleGroup::Check => "check",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            RuleGroup::Written => "Style rules that Refactor File writes",
            RuleGroup::ToDecide => "Style rules to decide",
            RuleGroup::Check => "Checks",
        }
    }
}

impl ProjectRule {
    /// In the registry's order: the style rules, then the checks.
    pub fn all() -> impl Iterator<Item = ProjectRule> {
        let style = StyleRule::ALL.into_iter().map(ProjectRule::Style);
        let checks = Rule::ALL.into_iter().map(ProjectRule::Check);
        style.chain(checks)
    }

    pub fn id(self) -> &'static str {
        match self {
            ProjectRule::Style(rule) => rule.id(),
            ProjectRule::Check(rule) => rule.id(),
        }
    }

    /// By its id, without case.
    pub fn parse(name: &str) -> Option<ProjectRule> {
        Rule::parse(name)
            .map(ProjectRule::Check)
            .or_else(|| StyleRule::parse(name).map(ProjectRule::Style))
    }

    pub fn summary(self) -> &'static str {
        match self {
            ProjectRule::Style(rule) => rule.summary(),
            ProjectRule::Check(rule) => rule.summary(),
        }
    }

    pub fn group(self) -> RuleGroup {
        match self {
            ProjectRule::Style(rule) if rule.kind() == RuleKind::Decide => {
                RuleGroup::ToDecide
            }
            ProjectRule::Style(_) => RuleGroup::Written,
            ProjectRule::Check(_) => RuleGroup::Check,
        }
    }

    /// Whether `fix` may be its state: a rule to decide with one fix.
    pub fn has_a_fix_to_decide(self) -> bool {
        matches!(self, ProjectRule::Style(rule) if StyleRule::DECIDABLE.contains(&rule))
    }

    /// Every id, for the nearest name of a misspelt one.
    pub fn ids() -> Vec<String> {
        ProjectRule::all().map(|rule| rule.id().to_string()).collect()
    }
}

/// What a rule does in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleState {
    /// The rule as it is built.
    On,
    /// The rule finds nothing, and *Refactor File* does not apply it.
    Off,
    /// A rule to decide whose fix *Refactor File* makes, under the project's decision.
    Fix,
}

impl RuleState {
    pub fn id(self) -> &'static str {
        match self {
            RuleState::On => "on",
            RuleState::Off => "off",
            RuleState::Fix => "fix",
        }
    }

    pub fn parse(word: &str) -> Option<RuleState> {
        match word.trim() {
            "on" => Some(RuleState::On),
            "off" => Some(RuleState::Off),
            "fix" => Some(RuleState::Fix),
            _ => None,
        }
    }
}

/// The names the project file may have, in the order they are looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectFileName {
    DbtS2Yml,
    DbtS2Yaml,
    DashedYml,
    DashedYaml,
}

impl ProjectFileName {
    pub const ALL: [ProjectFileName; 4] = [
        ProjectFileName::DbtS2Yml,
        ProjectFileName::DbtS2Yaml,
        ProjectFileName::DashedYml,
        ProjectFileName::DashedYaml,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ProjectFileName::DbtS2Yml => "dbt_s2.yml",
            ProjectFileName::DbtS2Yaml => "dbt_s2.yaml",
            ProjectFileName::DashedYml => "dbt-s2.yml",
            ProjectFileName::DashedYaml => "dbt-s2.yaml",
        }
    }
}

/// A kind of place, without the line: what was read, and the order of the places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaceKind {
    BuiltIn,
    UserSettings,
    ProjectFile(ProjectFileName),
    WorkspaceSettings,
    FolderSettings,
    CommandLine,
}

impl PlaceKind {
    /// The less specific, the lower.
    pub fn rank(self) -> u8 {
        match self {
            PlaceKind::BuiltIn => 0,
            PlaceKind::UserSettings => 1,
            PlaceKind::ProjectFile(_) => 2,
            PlaceKind::WorkspaceSettings => 3,
            PlaceKind::FolderSettings => 4,
            PlaceKind::CommandLine => 5,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            PlaceKind::BuiltIn => "built_in",
            PlaceKind::UserSettings => "user_settings",
            PlaceKind::ProjectFile(_) => "project_file",
            PlaceKind::WorkspaceSettings => "workspace_settings",
            PlaceKind::FolderSettings => "folder_settings",
            PlaceKind::CommandLine => "command_line",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            PlaceKind::BuiltIn => "built in",
            PlaceKind::UserSettings => "your user settings",
            PlaceKind::ProjectFile(name) => name.as_str(),
            PlaceKind::WorkspaceSettings => "the workspace's settings",
            PlaceKind::FolderSettings => "the folder's settings",
            PlaceKind::CommandLine => "the command line",
        }
    }

    /// The place as a subject that wins over another: "the project file".
    pub(crate) fn describe_as_winner(self) -> &'static str {
        match self {
            PlaceKind::ProjectFile(_) => "the project file",
            other => other.describe(),
        }
    }

    /// Whether texts say "say" of it rather than "says".
    pub(crate) fn is_plural(self) -> bool {
        matches!(
            self,
            PlaceKind::UserSettings
                | PlaceKind::WorkspaceSettings
                | PlaceKind::FolderSettings
        )
    }
}

/// Where a state or a value was named: for the project file, with the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    BuiltIn,
    UserSettings,
    ProjectFile { file: ProjectFileName, line: u32 },
    WorkspaceSettings,
    FolderSettings,
    CommandLine,
}

impl Place {
    pub fn kind(self) -> PlaceKind {
        match self {
            Place::BuiltIn => PlaceKind::BuiltIn,
            Place::UserSettings => PlaceKind::UserSettings,
            Place::ProjectFile { file, .. } => PlaceKind::ProjectFile(file),
            Place::WorkspaceSettings => PlaceKind::WorkspaceSettings,
            Place::FolderSettings => PlaceKind::FolderSettings,
            Place::CommandLine => PlaceKind::CommandLine,
        }
    }

    /// The place of a whole scope or of the command line; `None` for the project file,
    /// whose places have a line.
    pub fn of_kind(kind: PlaceKind) -> Option<Place> {
        match kind {
            PlaceKind::BuiltIn => Some(Place::BuiltIn),
            PlaceKind::UserSettings => Some(Place::UserSettings),
            PlaceKind::ProjectFile(_) => None,
            PlaceKind::WorkspaceSettings => Some(Place::WorkspaceSettings),
            PlaceKind::FolderSettings => Some(Place::FolderSettings),
            PlaceKind::CommandLine => Some(Place::CommandLine),
        }
    }

    pub fn line(self) -> Option<u32> {
        match self {
            Place::ProjectFile { line, .. } => Some(line),
            _ => None,
        }
    }

    /// `built in`, `dbt_s2.yml, line 3`, `the workspace's settings`.
    pub fn describe(self) -> String {
        match self {
            Place::ProjectFile { file, line } => format!("{}, line {line}", file.as_str()),
            other => other.kind().describe().to_string(),
        }
    }

    /// `dbt_s2.yml, line 4, says on.`, `Your user settings say off.`
    pub fn describe_saying(self, said: &str) -> String {
        let place = match self {
            Place::ProjectFile { .. } => format!("{},", self.describe()),
            other => capitalize(&other.describe()),
        };
        let verb = if self.kind().is_plural() {
            "say"
        } else {
            "says"
        };
        format!("{place} {verb} {said}.")
    }

    /// `dbt_s2.yml, line 7, names it`, `the workspace's settings name it`.
    pub fn describe_naming(self) -> String {
        let place = match self {
            Place::ProjectFile { .. } => format!("{},", self.describe()),
            other => other.describe(),
        };
        let verb = if self.kind().is_plural() {
            "name"
        } else {
            "names"
        };
        format!("{place} {verb} it")
    }
}

pub(crate) fn capitalize(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// A state or a value as one place names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said<T> {
    pub value: T,
    pub place: Place,
}

/// A state or a value in force: the built-in one, and what each place that names it
/// says, the least specific first; the last one is in force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InForce<T> {
    built_in: T,
    said: Vec<Said<T>>,
}

impl<T: Clone + PartialEq> InForce<T> {
    fn built_in(value: T) -> InForce<T> {
        InForce {
            built_in: value,
            said: Vec::new(),
        }
    }

    pub fn value(&self) -> &T {
        self.said
            .last()
            .map_or(&self.built_in, |said| &said.value)
    }

    pub fn place(&self) -> Place {
        self.said.last().map_or(Place::BuiltIn, |said| said.place)
    }

    /// The less specific places that said something else, the least specific first.
    pub fn overruled(&self) -> Vec<&Said<T>> {
        let in_force = self.value();
        let before_last = self.said.len().saturating_sub(1);
        self.said[..before_last]
            .iter()
            .filter(|said| &said.value != in_force)
            .collect()
    }

    /// What a kind of place says of it, when it names it.
    pub fn said_by(&self, kind: PlaceKind) -> Option<&Said<T>> {
        self.said.iter().find(|said| said.place.kind() == kind)
    }

    fn push(&mut self, said: Said<T>) {
        self.said.push(said);
    }
}

/// A problem of a place: for the project file on its line, for a scope of the settings
/// the scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesProblem {
    pub place: Place,
    pub message: String,
}

impl RulesProblem {
    /// `dbt_s2.yml, line 5: …`, `The workspace's settings: …`.
    pub fn describe(&self) -> String {
        let place = match self.place {
            Place::ProjectFile { .. } => self.place.describe(),
            other => capitalize(&other.describe()),
        };
        format!("{place}: {}", self.message)
    }
}

/// What one place names: rule states and values, each with its place, and the
/// problems found while reading it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceRules {
    pub kind: PlaceKind,
    pub states: BTreeMap<ProjectRule, Said<RuleState>>,
    pub final_cte: Option<Said<String>>,
    pub imports: Option<Said<ImportSettings>>,
    pub remove_comments_starting_with: Option<Said<Vec<String>>>,
    pub avoid_functions: Option<Said<Vec<AvoidedFunction>>>,
    pub problems: Vec<RulesProblem>,
}

impl PlaceRules {
    /// A place that names nothing yet.
    pub fn of(kind: PlaceKind) -> PlaceRules {
        PlaceRules {
            kind,
            states: BTreeMap::new(),
            final_cte: None,
            imports: None,
            remove_comments_starting_with: None,
            avoid_functions: None,
            problems: Vec::new(),
        }
    }

    /// The place names `rule` with `state`; for a scope or the command line.
    pub fn name(mut self, rule: ProjectRule, state: RuleState) -> PlaceRules {
        let place = Place::of_kind(self.kind).unwrap_or(Place::BuiltIn);
        self.states.insert(rule, Said { value: state, place });
        self
    }

    /// The place names every value as `values` has it; for a scope or the command line.
    pub fn name_values(mut self, values: StyleSettings) -> PlaceRules {
        let place = Place::of_kind(self.kind).unwrap_or(Place::BuiltIn);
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
            || self.final_cte.is_some()
            || self.imports.is_some()
            || self.remove_comments_starting_with.is_some()
            || self.avoid_functions.is_some()
    }
}

/// The values of the house style, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueName {
    FinalCte,
    Imports,
    RemoveCommentsStartingWith,
    AvoidFunctions,
}

impl ValueName {
    pub const ALL: [ValueName; 4] = [
        ValueName::FinalCte,
        ValueName::Imports,
        ValueName::RemoveCommentsStartingWith,
        ValueName::AvoidFunctions,
    ];

    /// Its key under `style:` in the project file.
    pub fn id(self) -> &'static str {
        match self {
            ValueName::FinalCte => "final_cte",
            ValueName::Imports => "imports",
            ValueName::RemoveCommentsStartingWith => "remove_comments_starting_with",
            ValueName::AvoidFunctions => "avoid_functions",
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
        }
    }
}

/// Where a value is in force, and the places that said something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValuePlaces {
    pub place: Place,
    pub overruled: Vec<Place>,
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
    settings: StyleSettings,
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
                .map(|rule| (rule, InForce::built_in(RuleState::On)))
                .collect(),
            final_cte: InForce::built_in(settings.final_cte.clone()),
            imports: InForce::built_in(settings.imports.clone()),
            remove_comments_starting_with: InForce::built_in(
                settings.remove_comments_starting_with.clone(),
            ),
            avoid_functions: InForce::built_in(settings.avoid_functions.clone()),
            settings,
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
        push_value(&mut self.final_cte, &place.final_cte);
        push_value(&mut self.imports, &place.imports);
        push_value(
            &mut self.remove_comments_starting_with,
            &place.remove_comments_starting_with,
        );
        push_value(&mut self.avoid_functions, &place.avoid_functions);
        self.problems.extend(place.problems.iter().cloned());
        self.read.push(place.kind);
        self.settings = self.compose_settings();
        self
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
        }
    }

    /// The places read, built in first.
    pub fn places_read(&self) -> &[PlaceKind] {
        &self.read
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
