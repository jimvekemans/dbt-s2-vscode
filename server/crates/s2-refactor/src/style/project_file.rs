//! The project file (`dbt_s2.yml`, next to `dbt_project.yml`): `extends:`, the states of
//! the rules under `rules:` and the values of the house style under `style:`. A key it
//! does not know, a rule it does not know or a value of the wrong kind is a problem on
//! its line, and the rest of the file applies. The same checks read a value from VS
//! Code's settings (`read_settings_value`), whose problems name the scope instead of a
//! line, and the files that `extends:` names, which are read as the project file is.
//!
//! The reading is split by what is read: [`rules`] the states, [`options`] the values
//! that are words, [`imports`] and [`lists`] the values that hold texts, [`custom`] the
//! rules a project defines, [`layers`] what `extends:` adds.

mod anchors;
mod custom;
mod imports;
mod layers;
mod lists;
mod options;
mod reader;
mod rules;

use dbt_yaml::Value;
use dbt_yaml::mapping::DuplicateKey;
use s2_sql::TextSpan;

use super::messages;
use super::options::{
    AliasAsSettings, CastPreference, CountStarStyle, CustomRuleSpec, ElseNullStyle,
    FinalCteWhen, FunctionRename, ImportCteNames, ImportOrder, JoinKeywordStyle,
    LayoutSettings, MaterializeHint, NotEqualSpelling, NullDefaultFunction,
    OrderDirectionStyle, OuterJoinStyle, QualifySettings, SqlCaseSettings, TypeRename,
    UnionPreference,
};
use crate::project_rules::{
    ExtendsRoot, Place, PlaceKind, PlaceRules, PresetName, ProjectFileName,
    RulesProblem, ValueName,
};

pub(crate) use layers::extends_named_by;
use reader::{ExtendsEntry, Found, Layer, NamedCustom, Origin, Reader, describe};

pub const PROJECT_FILE_NAME: &str = "dbt_s2.yml";

/// A project file is a few dozen lines; a bigger one is not read.
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// How deep lists and mappings may nest in flow style (`[[[…]]]`); the parser's time
/// grows with the square of the depth.
const MAX_FLOW_DEPTH: usize = 64;
/// More problems than this are not listed one by one.
pub(crate) const MAX_PROBLEMS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStyle {
    /// One CTE per input, `select * from {{ ref('…') }}`.
    Cte,
    /// One call of the project's macro.
    Macro,
}

/// How one input is written in the list the project's import macro takes; each text has
/// the places `{model}`, `{table}` and `{source}` where its kind has them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportEntries {
    pub reference: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSettings {
    pub style: ImportStyle,
    pub macro_name: Option<String>,
    /// The layout of a call that does not exist yet: a text with one line `{entries}`.
    pub call: Option<String>,
    pub entries: ImportEntries,
    pub order: ImportOrder,
    pub cte_names: ImportCteNames,
    pub materialize: MaterializeHint,
}

impl Default for ImportSettings {
    fn default() -> ImportSettings {
        ImportSettings {
            style: ImportStyle::Cte,
            macro_name: None,
            call: None,
            entries: ImportEntries::default(),
            order: ImportOrder::default(),
            cte_names: ImportCteNames::default(),
            materialize: MaterializeHint::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvoidedFunction {
    pub name: String,
    pub replacement: Option<String>,
    pub reason: Option<String>,
}

/// The values of the house style in force (`RulesInForce::settings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleSettings {
    /// The name of the last CTE.
    pub final_cte: String,
    pub imports: ImportSettings,
    pub remove_comments_starting_with: Vec<String>,
    pub avoid_functions: Vec<AvoidedFunction>,
    pub not_equal: NotEqualSpelling,
    pub alias_as: AliasAsSettings,
    pub join_type: JoinKeywordStyle,
    pub outer_join: OuterJoinStyle,
    pub cast_style: CastPreference,
    pub coalesce: NullDefaultFunction,
    /// `None`: `union-distinct` only finds.
    pub union_distinct: Option<UnionPreference>,
    pub order_direction: OrderDirectionStyle,
    pub count_star: CountStarStyle,
    pub else_null: ElseNullStyle,
    pub qualify_columns: QualifySettings,
    pub final_cte_when: FinalCteWhen,
    pub sql_case: SqlCaseSettings,
    pub layout: LayoutSettings,
    pub function_renames: Vec<FunctionRename>,
    pub type_renames: Vec<TypeRename>,
    pub custom_rules: Vec<CustomRuleSpec>,
}

pub const DEFAULT_FINAL_CTE: &str = "final";

impl Default for StyleSettings {
    fn default() -> StyleSettings {
        StyleSettings {
            final_cte: DEFAULT_FINAL_CTE.to_string(),
            imports: ImportSettings::default(),
            remove_comments_starting_with: Vec::new(),
            avoid_functions: Vec::new(),
            not_equal: NotEqualSpelling::default(),
            alias_as: AliasAsSettings::default(),
            join_type: JoinKeywordStyle::default(),
            outer_join: OuterJoinStyle::default(),
            cast_style: CastPreference::default(),
            coalesce: NullDefaultFunction::default(),
            union_distinct: None,
            order_direction: OrderDirectionStyle::default(),
            count_star: CountStarStyle::default(),
            else_null: ElseNullStyle::default(),
            qualify_columns: QualifySettings::default(),
            final_cte_when: FinalCteWhen::default(),
            sql_case: SqlCaseSettings::default(),
            layout: LayoutSettings::default(),
            function_renames: Vec::new(),
            type_renames: Vec::new(),
            custom_rules: Vec::new(),
        }
    }
}

/// A problem on its place in the project file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileProblem {
    pub span: TextSpan,
    pub message: String,
}

/// What the project file names, each on its line, and its problems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    pub rules: PlaceRules,
    pub problems: Vec<ProjectFileProblem>,
}

impl Default for ProjectFile {
    fn default() -> ProjectFile {
        read_project_file("")
    }
}

/// The line of a call text that the entries go on.
pub const ENTRIES_PLACE: &str = "{entries}";

const TOP_KEYS: [&str; 3] = ["extends", "rules", "style"];

/// `dbt_s2.yml`'s text, as far as it can be read; its `extends:` reads presets only.
pub fn read_project_file(text: &str) -> ProjectFile {
    read_project_file_named(ProjectFileName::DbtS2Yml, text)
}

/// The text of the project file of this name; its `extends:` reads presets only.
pub fn read_project_file_named(file: ProjectFileName, text: &str) -> ProjectFile {
    read_text(file, text, Layer::Project, None)
}

/// The text of the project file of this name, with the files its `extends:` names read
/// from `root`.
pub fn read_project_file_extending(
    file: ProjectFileName,
    text: &str,
    root: &ExtendsRoot,
) -> ProjectFile {
    read_text(file, text, Layer::Project, Some(root))
}

/// The text of a file that `extends:` brought in, which is the `number`-th of its scope.
pub(crate) fn read_extended_text(text: &str, number: u8, label: &str) -> PlaceRules {
    let layer = Layer::Extended { number, label };
    read_text(ProjectFileName::DbtS2Yml, text, layer, None).rules
}

/// The text of a preset: the same as a project file, that must have no problem.
pub(crate) fn read_preset_text(preset: PresetName, text: &str) -> PlaceRules {
    let layer = Layer::Preset(preset);
    read_text(ProjectFileName::DbtS2Yml, text, layer, None).rules
}

fn read_text(
    file: ProjectFileName,
    text: &str,
    layer: Layer,
    root: Option<&ExtendsRoot>,
) -> ProjectFile {
    let bom = text
        .strip_prefix('\u{feff}')
        .map_or(0, |_| '\u{feff}'.len_utf8());
    let mut reader = Reader {
        origin: Origin::File {
            text,
            shift: bom,
            file,
            layer,
        },
        problems: Vec::new(),
        custom_named: Vec::new(),
        extends: Vec::new(),
    };
    let kind = match layer {
        Layer::Project => PlaceKind::ProjectFile(file),
        Layer::Extended { .. } => PlaceKind::Extended,
        Layer::Preset(preset) => PlaceKind::Preset(preset),
    };
    let mut rules = PlaceRules::of(kind);
    if let Some(unreadable) = find_what_is_not_read(reader.file_label(), text) {
        reader.problems.push(unreadable);
        return reader.finish_file(rules);
    }
    let mut repeated = Vec::new();
    let parsed = Value::from_str(&text[bom..], |_, again: &Value, first: &Value| {
        repeated.push((again.clone(), first.span().start.index));
        DuplicateKey::Ignore
    });
    match parsed {
        Err(error) => reader.fail_to_read(&error),
        Ok(Value::Null(..)) => {}
        Ok(Value::Mapping(top, _)) => reader.read_top(&top, &mut rules),
        Ok(other) => {
            let label = reader.file_label().to_string();
            let message = messages::wrong_kind(&label, "a mapping", &describe(&other));
            reader.problem(other.span(), message);
        }
    }
    for (again, first_at) in repeated {
        reader.name_repetition(&again, first_at);
    }
    rules = reader.add_layers_and_settle(rules, root);
    reader.problems.sort_by_key(|problem| problem.span);
    reader.finish_file(rules)
}

/// A reason to read none of the text, on the line it is found on: the file is too big,
/// nests so deep that reading it would take long, or has an anchor or an alias.
fn find_what_is_not_read(label: &str, text: &str) -> Option<Found> {
    let first_line = TextSpan::new(0, text.find('\n').unwrap_or(text.len()));
    if text.len() > MAX_FILE_BYTES {
        let message = messages::too_big(label, text.len(), MAX_FILE_BYTES);
        return Some(Found {
            span: Some(first_line),
            message,
        });
    }
    let (stop, at) = anchors::find_what_stops_the_reading(text, MAX_FLOW_DEPTH)?;
    let line_start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let line_end = text[at..].find('\n').map_or(text.len(), |end| at + end);
    let message = match stop {
        anchors::Stop::Alias => messages::has_anchors(label),
        anchors::Stop::TooDeep => messages::too_deep(label, MAX_FLOW_DEPTH),
    };
    Some(Found {
        span: Some(TextSpan::new(line_start, line_end)),
        message,
    })
}

/// Whether a text is more than a project file may be, nests deeper, or has an anchor or
/// an alias: it is not read.
pub(crate) fn is_too_big_or_deep(file: ProjectFileName, text: &str) -> bool {
    find_what_is_not_read(file.as_str(), text).is_some()
}

/// The settings that name rules and values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingName {
    Rules,
    Value(ValueName),
    /// `dbtS2.lint.disabledRules`, deprecated: each rule in it is off at its scope
    /// unless `dbtS2.rules` of the same scope names it.
    DisabledRules,
}

/// A value of one of the settings, read with the checks of the same value in the
/// project file; `place` is the scope it came from.
pub(crate) fn read_settings_value(
    name: SettingName,
    value: &Value,
    place: Place,
    rules: &mut PlaceRules,
) {
    let mut reader = Reader {
        origin: Origin::Settings { place },
        problems: Vec::new(),
        custom_named: Vec::new(),
        extends: Vec::new(),
    };
    match name {
        SettingName::Rules => {
            for (rule, said) in reader.read_rules(value) {
                rules.states.insert(rule, said);
            }
            for named in std::mem::take(&mut reader.custom_named) {
                rules.custom_states.insert(named.id, named.said);
            }
        }
        SettingName::Value(value_name) => {
            reader.read_value(value_name, value.span(), value, rules)
        }
        SettingName::DisabledRules => reader.read_disabled_rules(value, rules),
    }
    let problems = reader.problems.into_iter().map(|found| RulesProblem {
        place,
        message: found.message,
    });
    rules.problems.extend(problems);
}
