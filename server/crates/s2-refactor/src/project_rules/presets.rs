//! The style packs that dbt S2 brings: a preset is a set of rule states and values that
//! a project names under `extends:` and then overrides, key by key. Each is written as
//! the YAML of a project file, and read by the reader that reads a project file, so
//! that a preset cannot say what a project file could not.

use super::model::PlaceRules;
use crate::style::{RuleKind, StyleRule, read_preset_text};

/// The presets, by the name `extends:` gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresetName {
    SingleStore,
    DbtLabs,
    AnsiSql,
    Minimal,
}

/// The values of `singlestore`: what dbt S2 does when nothing says otherwise.
const SINGLESTORE_STYLE: &str = "\
style:
  final_cte: final
  final_cte_when: always
  not_equal: \"!=\"
  alias_as: explicit
  join_type: explicit
  outer_join: implicit
  cast_style: operator
  coalesce: coalesce
  order_direction: implicit
  count_star: star
  else_null: implicit
  qualify_columns:
    scope: multi_input
    order_by: ignore
  sql_case:
    keywords: follow-file
    functions: follow-file
    types: follow-file
  layout:
    indent: follow-file
    commas: follow-file
  imports:
    style: cte
    order: first_use
    cte_names:
      ref: \"{model}\"
      source: \"{table}\"
    materialize_off: false
  remove_comments_starting_with: []
  avoid_functions: []
";

/// `dbt-labs`: the style guide of dbt Labs, as far as a rule can write it.
const DBT_LABS: &str = "\
rules:
  not-equal: on
  alias-as: on
  join-type: on
  outer-join: on
  coalesce: on
  redundant-else-null: on
  keyword-case: on
  imports-first: on
  final-cte: on
  union-distinct: on
style:
  final_cte: final
  final_cte_when: always
  alias_as: explicit
  join_type: explicit
  outer_join: implicit
  union_distinct: all
  sql_case:
    keywords: lower
    functions: lower
    types: lower
  layout:
    commas: trailing
  imports:
    style: cte
    order: first_use
";

/// `ansi-sql`: the spellings that every database reads.
const ANSI_SQL: &str = "\
rules:
  not-equal: on
  cast-operator: on
  coalesce: on
  join-type: on
  outer-join: on
  function-names: on
  is-null-operator: on
style:
  not_equal: \"<>\"
  cast_style: function
  coalesce: coalesce
  join_type: explicit
  outer_join: explicit
";

impl PresetName {
    pub const ALL: [PresetName; 4] = [
        PresetName::SingleStore,
        PresetName::DbtLabs,
        PresetName::AnsiSql,
        PresetName::Minimal,
    ];

    pub fn id(self) -> &'static str {
        match self {
            PresetName::SingleStore => "singlestore",
            PresetName::DbtLabs => "dbt-labs",
            PresetName::AnsiSql => "ansi-sql",
            PresetName::Minimal => "minimal",
        }
    }

    /// By its name, without case.
    pub fn parse(name: &str) -> Option<PresetName> {
        PresetName::ALL
            .into_iter()
            .find(|preset| preset.id().eq_ignore_ascii_case(name.trim()))
    }

    /// One line for *Show Rules* and `dbt-s2 rules`.
    pub fn summary(self) -> &'static str {
        match self {
            PresetName::SingleStore => "the House style as SingleStore reads best",
            PresetName::DbtLabs => "the style guide of dbt Labs",
            PresetName::AnsiSql => "spellings that every database reads",
            PresetName::Minimal => "only the rules that cannot change a result",
        }
    }

    /// How a place that a preset names is called: `the singlestore preset`.
    pub fn describe_as_place(self) -> &'static str {
        match self {
            PresetName::SingleStore => "the singlestore preset",
            PresetName::DbtLabs => "the dbt-labs preset",
            PresetName::AnsiSql => "the ansi-sql preset",
            PresetName::Minimal => "the minimal preset",
        }
    }

    /// The preset as the YAML of a project file.
    pub fn text(self) -> String {
        match self {
            PresetName::SingleStore => {
                let states: String = StyleRule::ALL
                    .iter()
                    .map(|rule| {
                        format!("  {}: {}\n", rule.id(), rule.default_state().id())
                    })
                    .collect();
                format!("rules:\n{states}{SINGLESTORE_STYLE}")
            }
            PresetName::DbtLabs => DBT_LABS.to_string(),
            PresetName::AnsiSql => ANSI_SQL.to_string(),
            PresetName::Minimal => {
                let states: String = StyleRule::ALL
                    .iter()
                    .filter(|rule| rule.kind() == RuleKind::Wording)
                    .map(|rule| format!("  {}: off\n", rule.id()))
                    .collect();
                format!("rules:\n{states}")
            }
        }
    }

    /// The rule states and values the preset names.
    pub fn rules(self) -> PlaceRules {
        read_preset_text(self, &self.text())
    }
}
