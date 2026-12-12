//! The style rules: ids, kinds, one-line summaries and the order they run in, and the
//! reference that names a built-in rule or a rule the project defines.

use std::fmt;

use s2_lint::Rule;

use super::project_file::StyleSettings;
use crate::project_rules::RuleState;

/// How a rule's rewrite is proven, or that it is not rewritten at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RuleKind {
    /// Two spellings of one thing: proven on the tree of the compiled SQL.
    Wording,
    /// The shape of the query changes: proven by rendering and tracing the model again.
    Structure,
    /// The other spelling may mean something else: found, never rewritten by
    /// *Refactor File*.
    Decide,
}

impl RuleKind {
    pub fn id(self) -> &'static str {
        match self {
            RuleKind::Wording => "wording",
            RuleKind::Structure => "structure",
            RuleKind::Decide => "decide",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StyleRule {
    NotEqual,
    AliasAs,
    JoinType,
    CastOperator,
    Coalesce,
    FunctionNames,
    TypeNames,
    CommentRemove,
    ImportsFirst,
    SubqueryToCte,
    FinalCte,
    QualifyColumns,
    CaseOverIf,
    CaseOverDecode,
    LengthBytes,
    PipesConcat,
    JoinUsing,
    CommaJoin,
    UnionDistinct,
    AvoidFunction,
    CastFunction,
    OuterJoin,
    RedundantElseNull,
    OrderDirection,
    CountStar,
    KeywordCase,
    IsNullOperator,
}

impl StyleRule {
    /// In the order of the rules table.
    pub const ALL: [StyleRule; 27] = [
        StyleRule::NotEqual,
        StyleRule::AliasAs,
        StyleRule::JoinType,
        StyleRule::CastOperator,
        StyleRule::Coalesce,
        StyleRule::FunctionNames,
        StyleRule::TypeNames,
        StyleRule::OuterJoin,
        StyleRule::RedundantElseNull,
        StyleRule::OrderDirection,
        StyleRule::CountStar,
        StyleRule::KeywordCase,
        StyleRule::CommentRemove,
        StyleRule::ImportsFirst,
        StyleRule::SubqueryToCte,
        StyleRule::FinalCte,
        StyleRule::QualifyColumns,
        StyleRule::CaseOverIf,
        StyleRule::CaseOverDecode,
        StyleRule::CastFunction,
        StyleRule::LengthBytes,
        StyleRule::PipesConcat,
        StyleRule::JoinUsing,
        StyleRule::CommaJoin,
        StyleRule::IsNullOperator,
        StyleRule::UnionDistinct,
        StyleRule::AvoidFunction,
    ];

    /// The order *Refactor File* applies them in: the structure rules, then the wording
    /// rules, then `comment-remove`.
    pub const PIPELINE: [StyleRule; 19] = [
        StyleRule::ImportsFirst,
        StyleRule::SubqueryToCte,
        StyleRule::FinalCte,
        StyleRule::QualifyColumns,
        StyleRule::CaseOverIf,
        StyleRule::CaseOverDecode,
        StyleRule::NotEqual,
        StyleRule::AliasAs,
        StyleRule::JoinType,
        StyleRule::CastOperator,
        StyleRule::Coalesce,
        StyleRule::FunctionNames,
        StyleRule::TypeNames,
        StyleRule::OuterJoin,
        StyleRule::RedundantElseNull,
        StyleRule::OrderDirection,
        StyleRule::CountStar,
        StyleRule::KeywordCase,
        StyleRule::CommentRemove,
    ];

    pub fn id(self) -> &'static str {
        match self {
            StyleRule::NotEqual => "not-equal",
            StyleRule::AliasAs => "alias-as",
            StyleRule::JoinType => "join-type",
            StyleRule::CastOperator => "cast-operator",
            StyleRule::Coalesce => "coalesce",
            StyleRule::FunctionNames => "function-names",
            StyleRule::TypeNames => "type-names",
            StyleRule::CommentRemove => "comment-remove",
            StyleRule::ImportsFirst => "imports-first",
            StyleRule::SubqueryToCte => "subquery-to-cte",
            StyleRule::FinalCte => "final-cte",
            StyleRule::QualifyColumns => "qualify-columns",
            StyleRule::CaseOverIf => "case-over-if",
            StyleRule::CaseOverDecode => "case-over-decode",
            StyleRule::LengthBytes => "length-bytes",
            StyleRule::PipesConcat => "pipes-concat",
            StyleRule::JoinUsing => "join-using",
            StyleRule::CommaJoin => "comma-join",
            StyleRule::UnionDistinct => "union-distinct",
            StyleRule::AvoidFunction => "avoid-function",
            StyleRule::CastFunction => "cast-function",
            StyleRule::OuterJoin => "outer-join",
            StyleRule::RedundantElseNull => "redundant-else-null",
            StyleRule::OrderDirection => "order-direction",
            StyleRule::CountStar => "count-star",
            StyleRule::KeywordCase => "keyword-case",
            StyleRule::IsNullOperator => "is-null-operator",
        }
    }

    /// By its name, without case.
    pub fn parse(name: &str) -> Option<StyleRule> {
        StyleRule::ALL
            .into_iter()
            .find(|rule| rule.id().eq_ignore_ascii_case(name.trim()))
    }

    pub fn kind(self) -> RuleKind {
        match self {
            StyleRule::NotEqual
            | StyleRule::AliasAs
            | StyleRule::JoinType
            | StyleRule::CastOperator
            | StyleRule::Coalesce
            | StyleRule::FunctionNames
            | StyleRule::TypeNames
            | StyleRule::OuterJoin
            | StyleRule::RedundantElseNull
            | StyleRule::OrderDirection
            | StyleRule::CountStar
            | StyleRule::KeywordCase
            | StyleRule::CommentRemove => RuleKind::Wording,
            StyleRule::ImportsFirst
            | StyleRule::SubqueryToCte
            | StyleRule::FinalCte
            | StyleRule::QualifyColumns
            | StyleRule::CaseOverIf
            | StyleRule::CaseOverDecode => RuleKind::Structure,
            StyleRule::CastFunction
            | StyleRule::LengthBytes
            | StyleRule::PipesConcat
            | StyleRule::JoinUsing
            | StyleRule::CommaJoin
            | StyleRule::UnionDistinct
            | StyleRule::IsNullOperator
            | StyleRule::AvoidFunction => RuleKind::Decide,
        }
    }

    /// The rules to decide that have one fix of their own, which a project may decide for
    /// its models (`fix` under `rules:`); see [`StyleRule::can_be_decided`] for all.
    pub const DECIDABLE: [StyleRule; 5] = [
        StyleRule::CastFunction,
        StyleRule::LengthBytes,
        StyleRule::PipesConcat,
        StyleRule::JoinUsing,
        StyleRule::CommaJoin,
    ];

    /// The state the rule has before any place names it: the rules that are opt-in
    /// start `off`.
    pub fn default_state(self) -> RuleState {
        match self {
            StyleRule::OrderDirection
            | StyleRule::CountStar
            | StyleRule::KeywordCase => RuleState::Off,
            _ => RuleState::On,
        }
    }

    /// Whether a project may write `fix` for the rule at all: the rules of
    /// [`StyleRule::DECIDABLE`], `is-null-operator`, and `union-distinct` (which needs
    /// the project to say which one it wants first).
    pub fn can_be_decided(self) -> bool {
        StyleRule::DECIDABLE.contains(&self)
            || matches!(self, StyleRule::IsNullOperator | StyleRule::UnionDistinct)
    }

    /// Whether `fix` may be the rule's state under these settings: a rule to decide with
    /// one fix, and `union-distinct` once the project says which one it wants.
    pub fn is_decidable(self, settings: &StyleSettings) -> bool {
        match self {
            StyleRule::UnionDistinct => settings.union_distinct.is_some(),
            StyleRule::IsNullOperator => true,
            rule => rule.can_be_decided(),
        }
    }

    /// What changes in meaning when a decided rule's fix is made, for the report.
    pub fn describe_decided_case(self) -> &'static str {
        match self {
            StyleRule::LengthBytes => "counts characters, not bytes",
            StyleRule::PipesConcat => {
                "joins text also where `sql_mode` lacks `PIPES_AS_CONCAT`"
            }
            StyleRule::JoinUsing => "`on` names the joined column of both sides",
            StyleRule::CommaJoin => {
                "the same rows: no right, full or natural join, and no `using`, \
                 follows the comma"
            }
            StyleRule::IsNullOperator => {
                "a comparison with null, which was never true, is now true for a null"
            }
            _ => "",
        }
    }

    /// Whether this version of dbt S2 finds and rewrites it.
    pub fn is_built(self) -> bool {
        true
    }

    /// The line of the rules table under the values in force: a rule that the project
    /// turns round (`not_equal: "<>"`, `cast_style: function`) says it the other way.
    pub fn summary_under(
        self,
        settings: &StyleSettings,
    ) -> std::borrow::Cow<'static, str> {
        use super::options::{CastPreference, NotEqualSpelling};
        match (self, settings.not_equal, settings.cast_style) {
            (StyleRule::NotEqual, NotEqualSpelling::AngleBrackets, _) => {
                "`!=` is written `<>`".into()
            }
            (StyleRule::CastOperator, _, CastPreference::Function) => {
                "`x :> t` is written `cast(x as t)`, for the casts that the operator \
                 and the call write alike (the types it refuses are left)"
                    .into()
            }
            _ => self.summary().into(),
        }
    }

    /// One line of the rules table.
    pub fn summary(self) -> &'static str {
        match self {
            StyleRule::NotEqual => "`<>` is written `!=`",
            StyleRule::AliasAs => "an alias is introduced with `as`",
            StyleRule::JoinType => "`join` is written `inner join`",
            StyleRule::CastOperator => {
                "`cast(x as t)` and `convert(x, t)` are written `x :> t` where `t` is \
                 `date`, `datetime` or `time`, from conversion level 7.0 (a `time`: \
                 8.0) and for a value whose type is known and is no decimal with a \
                 fraction, float, double or bit, and `x :> varchar(n)` where `t` is \
                 `char(n)` and `x` is known to be no float or double"
            }
            StyleRule::Coalesce => "`nvl` and `ifnull` are written `coalesce`",
            StyleRule::FunctionNames => {
                "`lcase`, `ucase`, `character_length`, `now()`, `curdate()` and \
                 `curtime()` are written `lower`, `upper`, `char_length`, \
                 `current_timestamp()`, `current_date()` and `current_time()`"
            }
            StyleRule::TypeNames => {
                "`dec` and `real` in a cast, and `fixed` and `numeric` after `:>`, are \
                 written `decimal` and `double`"
            }
            StyleRule::CommentRemove => {
                "comments that the project asks to remove are removed"
            }
            StyleRule::ImportsFirst => {
                "every `ref` and `source` is read in an import at the top"
            }
            StyleRule::SubqueryToCte => "a subquery in `from` or `join` becomes a CTE",
            StyleRule::FinalCte => "the model ends in `select * from final`",
            StyleRule::QualifyColumns => {
                "the columns of a select that reads several inputs carry the name of \
                 their input"
            }
            StyleRule::CaseOverIf => {
                "`if(c, a, b)` is written `case when c then a else b end`"
            }
            StyleRule::CaseOverDecode => {
                "`decode(x, s1, r1, …)` is written `case x when s1 then r1 … end`"
            }
            StyleRule::LengthBytes => {
                "`length(x)` counts bytes, where `char_length(x)` counts characters"
            }
            StyleRule::PipesConcat => {
                "`a || b` joins text only under `PIPES_AS_CONCAT`, and is OR otherwise"
            }
            StyleRule::JoinUsing => {
                "`using (…)` returns the joined columns once, where `on` keeps both"
            }
            StyleRule::CommaJoin => "tables separated by a comma",
            StyleRule::UnionDistinct => "`union` with neither `all` nor `distinct`",
            StyleRule::AvoidFunction => "a function that the project asks to avoid",
            StyleRule::CastFunction => {
                "`cast(x as t)` and `convert(x, t)` for which no type after `:>` returns \
                 the same"
            }
            StyleRule::OuterJoin => {
                "`left join` is written as the project spells outer joins: with or \
                 without `outer`"
            }
            StyleRule::RedundantElseNull => "`else null` of a `case` is left out",
            StyleRule::OrderDirection => {
                "`asc` in an `order by` is written as the project spells it: left out \
                 or written"
            }
            StyleRule::CountStar => {
                "`count(1)` and `count(*)` are written as the project spells them"
            }
            StyleRule::KeywordCase => {
                "SQL keywords are written in the case the project chooses"
            }
            StyleRule::IsNullOperator => {
                "`x = null` and `x != null` are never true: `is null` is meant"
            }
        }
    }

    /// The rules table: id, kind, summary.
    pub fn describe_table() -> String {
        StyleRule::ALL
            .iter()
            .map(|rule| {
                format!(
                    "{:<21}{:<11}{}",
                    rule.id(),
                    rule.kind().id(),
                    rule.summary()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The title of the editor's action that opens the rule's explanation.
    pub fn describe_explain_action(self) -> String {
        format!("Explain {}", self.id())
    }

    /// The title of the action that fixes the rule everywhere in the file.
    pub fn describe_fix_all_action(self) -> String {
        format!("Fix all {} in this file", self.id())
    }
}

/// The longest name a project may give its own rule.
pub const MOST_CUSTOM_ID_LENGTH: usize = 64;

/// Why a name is no id for a rule the project defines.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CustomRuleIdError {
    #[error("a rule needs a name")]
    Empty,
    #[error("the name `{name}` is longer than {limit} characters", limit = MOST_CUSTOM_ID_LENGTH)]
    TooLong { name: String },
    #[error(
        "the name `{name}` must be lowercase words joined by `-`, like `date-trunc-day`"
    )]
    NotKebabCase { name: String },
    #[error("the name `{name}` is the id of a rule that dbt S2 has built in")]
    TakenByBuiltIn { name: String },
}

/// The id of a rule that a project defines under `style.custom_rules`: lowercase words
/// joined by `-`, that no built-in style rule or check has.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CustomRuleId(String);

impl CustomRuleId {
    pub fn parse(name: &str) -> Result<CustomRuleId, CustomRuleIdError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CustomRuleIdError::Empty);
        }
        if name.chars().count() > MOST_CUSTOM_ID_LENGTH {
            return Err(CustomRuleIdError::TooLong {
                name: name.chars().take(MOST_CUSTOM_ID_LENGTH).collect(),
            });
        }
        if !is_kebab_case(name) {
            return Err(CustomRuleIdError::NotKebabCase {
                name: name.to_string(),
            });
        }
        if StyleRule::parse(name).is_some() || Rule::parse(name).is_some() {
            return Err(CustomRuleIdError::TakenByBuiltIn {
                name: name.to_string(),
            });
        }
        Ok(CustomRuleId(name.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CustomRuleId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Starts with a letter, then letters, digits and single `-`s, and ends in no `-`.
fn is_kebab_case(name: &str) -> bool {
    let starts_with_letter = name.starts_with(|first: char| first.is_ascii_lowercase());
    let only_allowed = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    starts_with_letter && only_allowed && !name.ends_with('-') && !name.contains("--")
}

/// A rule a finding, a report or a fix is about: one of the built-in rules, or one
/// that the project defines.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StyleRuleRef {
    BuiltIn(StyleRule),
    Custom(CustomRuleId),
}

impl StyleRuleRef {
    pub fn id(&self) -> &str {
        match self {
            StyleRuleRef::BuiltIn(rule) => rule.id(),
            StyleRuleRef::Custom(id) => id.as_str(),
        }
    }

    /// By its name, without case: a built-in rule, or a name that can be a project's
    /// own. Whether the project defines it is for the rules in force to say.
    pub fn parse(name: &str) -> Option<StyleRuleRef> {
        match StyleRule::parse(name) {
            Some(rule) => Some(StyleRuleRef::BuiltIn(rule)),
            None => CustomRuleId::parse(name).ok().map(StyleRuleRef::Custom),
        }
    }

    pub fn built_in(&self) -> Option<StyleRule> {
        match self {
            StyleRuleRef::BuiltIn(rule) => Some(*rule),
            StyleRuleRef::Custom(_) => None,
        }
    }

    /// What the rule does; a rule of the project rewrites like a wording rule.
    pub fn kind(&self) -> RuleKind {
        match self {
            StyleRuleRef::BuiltIn(rule) => rule.kind(),
            StyleRuleRef::Custom(_) => RuleKind::Wording,
        }
    }

    pub fn describe_explain_action(&self) -> String {
        format!("Explain {}", self.id())
    }

    /// For tests that run built-in rules only.
    #[cfg(test)]
    pub(crate) fn expect_built_in(&self) -> StyleRule {
        self.built_in().expect("a built-in rule")
    }
}

impl PartialEq<StyleRule> for StyleRuleRef {
    fn eq(&self, other: &StyleRule) -> bool {
        matches!(self, StyleRuleRef::BuiltIn(rule) if rule == other)
    }
}

impl From<StyleRule> for StyleRuleRef {
    fn from(rule: StyleRule) -> StyleRuleRef {
        StyleRuleRef::BuiltIn(rule)
    }
}

impl From<CustomRuleId> for StyleRuleRef {
    fn from(id: CustomRuleId) -> StyleRuleRef {
        StyleRuleRef::Custom(id)
    }
}

impl fmt::Display for StyleRuleRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::explain::explain_style_rule;
    use crate::style::options::UnionPreference;

    #[test]
    fn every_rule_has_a_unique_id_that_parses_back() {
        let ids: Vec<&str> = StyleRule::ALL.iter().map(|rule| rule.id()).collect();
        for rule in StyleRule::ALL {
            assert_eq!(StyleRule::parse(rule.id()), Some(rule));
            assert_eq!(ids.iter().filter(|id| **id == rule.id()).count(), 1);
        }
        assert_eq!(StyleRule::parse(" NOT-EQUAL "), Some(StyleRule::NotEqual));
        assert_eq!(StyleRule::parse("chunk-join"), None);
    }

    #[test]
    fn custom_rule_id_accepts_lowercase_kebab_case_names() {
        for name in [
            "date-trunc-day",
            "a",
            "no-current-user",
            "rule-2",
            " padded ",
        ] {
            let id = CustomRuleId::parse(name).expect(name);
            assert_eq!(id.as_str(), name.trim());
        }
        assert_eq!(
            StyleRuleRef::parse("date-trunc-day"),
            Some(StyleRuleRef::Custom(
                CustomRuleId::parse("date-trunc-day").unwrap()
            ))
        );
    }

    #[test]
    fn custom_rule_id_rejects_uppercase_spaces_and_overlong_names() {
        for name in [
            "Date-Trunc",
            "two words",
            "-leading",
            "trailing-",
            "double--dash",
            "snake_case",
            "9-lives",
            "naïve",
        ] {
            assert!(
                matches!(
                    CustomRuleId::parse(name),
                    Err(CustomRuleIdError::NotKebabCase { .. })
                ),
                "{name}"
            );
        }
        assert_eq!(CustomRuleId::parse("  "), Err(CustomRuleIdError::Empty));
        let long = "a".repeat(MOST_CUSTOM_ID_LENGTH + 1);
        assert!(matches!(
            CustomRuleId::parse(&long),
            Err(CustomRuleIdError::TooLong { .. })
        ));
        assert!(CustomRuleId::parse(&"a".repeat(MOST_CUSTOM_ID_LENGTH)).is_ok());
    }

    #[test]
    fn custom_rule_id_rejects_collision_with_builtin_style_or_lint_rule() {
        for rule in StyleRule::ALL {
            assert_eq!(
                CustomRuleId::parse(rule.id()),
                Err(CustomRuleIdError::TakenByBuiltIn {
                    name: rule.id().to_string()
                })
            );
        }
        for rule in Rule::ALL {
            assert!(
                matches!(
                    CustomRuleId::parse(rule.id()),
                    Err(CustomRuleIdError::TakenByBuiltIn { .. })
                ),
                "{}",
                rule.id()
            );
        }
    }

    #[test]
    fn every_new_builtin_rule_has_a_unique_id_summary_and_explanation() {
        let new = [
            StyleRule::OuterJoin,
            StyleRule::RedundantElseNull,
            StyleRule::OrderDirection,
            StyleRule::CountStar,
            StyleRule::KeywordCase,
            StyleRule::IsNullOperator,
        ];
        let mut summaries: Vec<&str> =
            StyleRule::ALL.iter().map(|rule| rule.summary()).collect();
        summaries.sort_unstable();
        summaries.dedup();
        assert_eq!(
            summaries.len(),
            StyleRule::ALL.len(),
            "summaries are unique"
        );
        for rule in new {
            let id = rule.id();
            assert_eq!(
                StyleRule::ALL
                    .iter()
                    .filter(|other| other.id() == id)
                    .count(),
                1
            );
            assert!(Rule::parse(id).is_none(), "{id} is no lint rule");
            assert!(!rule.summary().trim().is_empty(), "{id}");
            let explanation = explain_style_rule(rule);
            assert!(explanation.starts_with(id), "{id}");
            for part in ["Why it matters:", "What to do:", "How it is proven:"] {
                assert!(explanation.contains(part), "{id} lacks {part}");
            }
            assert!(rule.is_built(), "{id} is built");
        }
    }

    #[test]
    fn union_distinct_is_decidable_only_when_a_preference_is_configured() {
        let mut settings = StyleSettings::default();
        assert!(!StyleRule::UnionDistinct.is_decidable(&settings));
        settings.union_distinct = Some(UnionPreference::All);
        assert!(StyleRule::UnionDistinct.is_decidable(&settings));
        settings.union_distinct = Some(UnionPreference::Distinct);
        assert!(StyleRule::UnionDistinct.is_decidable(&settings));
        assert!(StyleRule::IsNullOperator.is_decidable(&StyleSettings::default()));
        assert!(!StyleRule::NotEqual.is_decidable(&settings));
    }

    #[test]
    fn the_pipeline_runs_structure_rules_then_wording_rules_then_comment_remove() {
        let kinds: Vec<RuleKind> =
            StyleRule::PIPELINE.iter().map(|rule| rule.kind()).collect();
        let first_wording = kinds.iter().position(|kind| *kind == RuleKind::Wording);
        assert!(
            kinds[..first_wording.unwrap()]
                .iter()
                .all(|kind| *kind == RuleKind::Structure)
        );
        assert_eq!(StyleRule::PIPELINE.last(), Some(&StyleRule::CommentRemove));
        for rule in StyleRule::ALL {
            let runs = StyleRule::PIPELINE.contains(&rule);
            assert_eq!(runs, rule.kind() != RuleKind::Decide, "{}", rule.id());
        }
    }
}
