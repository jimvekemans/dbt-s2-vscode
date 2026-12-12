//! The words of the rules of a project: a rule and its state, the project file under
//! its names, the places a state or a value comes from, and a value in force with the
//! places that named it.

use s2_lint::Rule;

use super::presets::PresetName;
use crate::style::{RuleKind, StyleRule};

pub use super::place_rules::{PlaceRules, ValueName, ValuePlaces};
pub use super::rules_in_force::{ExtendedBy, RulesInForce};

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

    /// The state before any place names the rule.
    pub fn default_state(self) -> RuleState {
        match self {
            ProjectRule::Style(rule) => rule.default_state(),
            ProjectRule::Check(_) => RuleState::On,
        }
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

    /// The summary under the values in force: see [`StyleRule::summary_under`].
    pub fn summary_under(
        self,
        settings: &crate::style::StyleSettings,
    ) -> std::borrow::Cow<'static, str> {
        match self {
            ProjectRule::Style(rule) => rule.summary_under(settings),
            ProjectRule::Check(rule) => rule.summary().into(),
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

    /// Whether `fix` may be its state: a rule to decide with one fix. For
    /// `union-distinct` the fix is the project's choice (`style.union_distinct`), which
    /// is looked for once every place is read.
    pub fn has_a_fix_to_decide(self) -> bool {
        matches!(self, ProjectRule::Style(rule) if rule.can_be_decided())
    }

    /// Every id, for the nearest name of a misspelt one.
    pub fn ids() -> Vec<String> {
        ProjectRule::all()
            .map(|rule| rule.id().to_string())
            .collect()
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
    /// A preset that a place extends; never the kind of a whole scope.
    Preset(PresetName),
    /// A file that a place extends; never the kind of a whole scope.
    Extended,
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
            PlaceKind::Preset(_) | PlaceKind::Extended => 2,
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
            PlaceKind::Preset(_) => "preset",
            PlaceKind::Extended => "extended_file",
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
            PlaceKind::Preset(preset) => preset.describe_as_place(),
            PlaceKind::Extended => "an extended file",
        }
    }

    /// Whether texts say "say" of it rather than "says".
    pub fn is_plural(self) -> bool {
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
    ProjectFile {
        file: ProjectFileName,
        line: u32,
    },
    WorkspaceSettings,
    FolderSettings,
    CommandLine,
    /// A preset that a place extends.
    Preset(PresetName),
    /// A line of the `file`-th file that a place extends (from 1, in the order read).
    Extended {
        file: u8,
        line: u32,
    },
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
            Place::Preset(preset) => PlaceKind::Preset(preset),
            Place::Extended { .. } => PlaceKind::Extended,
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
            PlaceKind::Preset(preset) => Some(Place::Preset(preset)),
            PlaceKind::Extended => None,
        }
    }

    /// The line in the project file; an extended file's line is another file's.
    pub fn line(self) -> Option<u32> {
        match self {
            Place::ProjectFile { line, .. } => Some(line),
            _ => None,
        }
    }

    /// `built in`, `dbt_s2.yml, line 3`, `the workspace's settings`.
    pub fn describe(self) -> String {
        match self {
            Place::ProjectFile { file, line } => {
                format!("{}, line {line}", file.as_str())
            }
            Place::Extended { file, line } => {
                format!("extended file {file}, line {line}")
            }
            other => other.kind().describe().to_string(),
        }
    }

    /// `dbt_s2.yml, line 4, says on.`, `Your user settings say off.`
    pub fn describe_saying(self, said: &str) -> String {
        let place = match self {
            Place::ProjectFile { .. } | Place::Extended { .. } => {
                format!("{},", self.describe())
            }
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
            Place::ProjectFile { .. } | Place::Extended { .. } => {
                format!("{},", self.describe())
            }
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
    pub(super) fn built_in(value: T) -> InForce<T> {
        InForce {
            built_in: value,
            said: Vec::new(),
        }
    }

    pub fn value(&self) -> &T {
        self.said.last().map_or(&self.built_in, |said| &said.value)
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

    /// Every place that names it, the least specific first; the last one is in force.
    pub fn said(&self) -> &[Said<T>] {
        &self.said
    }

    /// What a kind of place says of it, when it names it.
    pub fn said_by(&self, kind: PlaceKind) -> Option<&Said<T>> {
        self.said.iter().find(|said| said.place.kind() == kind)
    }

    pub(super) fn push(&mut self, said: Said<T>) {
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
            Place::ProjectFile { .. } | Place::Extended { .. } => self.place.describe(),
            other => capitalize(&other.describe()),
        };
        format!("{place}: {}", self.message)
    }
}
