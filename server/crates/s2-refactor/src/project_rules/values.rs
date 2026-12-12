//! The values of the house style beyond the four that have a field of their own: what a
//! place says under `style:` for each of them (and under `extends:`), the words the
//! project file and the settings spell them with, and how one is put in force.

use super::model::ValueName;
use crate::style::{
    AliasAsSettings, AliasStyle, CaptureGuard, CasePreference, CastPreference,
    CommaPreference, CountStarStyle, CustomRuleId, CustomRuleMode, CustomRuleSpec,
    ElseNullStyle, FinalCteWhen, FunctionRename, ImportOrder, IndentPreference,
    JoinKeywordStyle, LayoutSettings, NotEqualSpelling, NullDefaultFunction,
    OrderDirectionStyle, OuterJoinStyle, QualifyOrderBy, QualifyScope, QualifySettings,
    SqlCaseSettings, StyleSettings, TypeRename, UnionPreference, plain_line,
};

/// A value as one place names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleValue {
    /// The presets and files a place starts from, as it wrote them.
    Extends(Vec<String>),
    NotEqual(NotEqualSpelling),
    AliasAs(AliasAsSettings),
    JoinType(JoinKeywordStyle),
    OuterJoin(OuterJoinStyle),
    CastStyle(CastPreference),
    Coalesce(NullDefaultFunction),
    UnionDistinct(UnionPreference),
    OrderDirection(OrderDirectionStyle),
    CountStar(CountStarStyle),
    ElseNull(ElseNullStyle),
    QualifyColumns(QualifySettings),
    FinalCteWhen(FinalCteWhen),
    SqlCase(SqlCaseSettings),
    Layout(LayoutSettings),
    FunctionRenames(Vec<FunctionRename>),
    TypeRenames(Vec<TypeRename>),
    CustomRules(Vec<CustomRuleSpec>),
}

// ---- the words ---------------------------------------------------------------------

pub(crate) const NOT_EQUAL_WORDS: [(&str, NotEqualSpelling); 2] = [
    ("!=", NotEqualSpelling::Bang),
    ("<>", NotEqualSpelling::AngleBrackets),
];
pub(crate) const ALIAS_WORDS: [(&str, AliasStyle); 3] = [
    ("explicit", AliasStyle::Explicit),
    ("implicit", AliasStyle::Implicit),
    ("keep", AliasStyle::Keep),
];
pub(crate) const JOIN_WORDS: [(&str, JoinKeywordStyle); 2] = [
    ("explicit", JoinKeywordStyle::Explicit),
    ("implicit", JoinKeywordStyle::Implicit),
];
pub(crate) const OUTER_JOIN_WORDS: [(&str, OuterJoinStyle); 2] = [
    ("implicit", OuterJoinStyle::Implicit),
    ("explicit", OuterJoinStyle::Explicit),
];
pub(crate) const CAST_WORDS: [(&str, CastPreference); 2] = [
    ("operator", CastPreference::Operator),
    ("function", CastPreference::Function),
];
pub(crate) const COALESCE_WORDS: [(&str, NullDefaultFunction); 3] = [
    ("coalesce", NullDefaultFunction::Coalesce),
    ("ifnull", NullDefaultFunction::Ifnull),
    ("nvl", NullDefaultFunction::Nvl),
];
pub(crate) const UNION_WORDS: [(&str, UnionPreference); 2] = [
    ("all", UnionPreference::All),
    ("distinct", UnionPreference::Distinct),
];
pub(crate) const ORDER_WORDS: [(&str, OrderDirectionStyle); 2] = [
    ("implicit", OrderDirectionStyle::Implicit),
    ("explicit", OrderDirectionStyle::Explicit),
];
pub(crate) const COUNT_WORDS: [(&str, CountStarStyle); 2] =
    [("star", CountStarStyle::Star), ("one", CountStarStyle::One)];
pub(crate) const ELSE_NULL_WORDS: [(&str, ElseNullStyle); 2] = [
    ("implicit", ElseNullStyle::Implicit),
    ("explicit", ElseNullStyle::Explicit),
];
pub(crate) const QUALIFY_SCOPE_WORDS: [(&str, QualifyScope); 2] = [
    ("multi_input", QualifyScope::MultiInput),
    ("always", QualifyScope::Always),
];
pub(crate) const QUALIFY_ORDER_WORDS: [(&str, QualifyOrderBy); 2] = [
    ("ignore", QualifyOrderBy::Ignore),
    ("qualify", QualifyOrderBy::Qualify),
];
pub(crate) const FINAL_CTE_WHEN_WORDS: [(&str, FinalCteWhen); 2] = [
    ("always", FinalCteWhen::Always),
    ("with_ctes", FinalCteWhen::WithCtes),
];
pub(crate) const CASE_WORDS: [(&str, CasePreference); 3] = [
    ("follow-file", CasePreference::FollowFile),
    ("lower", CasePreference::Lower),
    ("upper", CasePreference::Upper),
];
pub(crate) const COMMA_WORDS: [(&str, CommaPreference); 3] = [
    ("follow-file", CommaPreference::FollowFile),
    ("trailing", CommaPreference::Trailing),
    ("leading", CommaPreference::Leading),
];
pub(crate) const IMPORT_ORDER_WORDS: [(&str, ImportOrder); 3] = [
    ("first_use", ImportOrder::FirstUse),
    ("alphabetical", ImportOrder::Alphabetical),
    ("sources_first", ImportOrder::SourcesFirst),
];
pub(crate) const GUARD_WORDS: [(&str, CaptureGuard); 4] = [
    ("literal", CaptureGuard::Literal),
    ("non_null_literal", CaptureGuard::NonNullLiteral),
    ("identifier", CaptureGuard::Identifier),
    ("not_literal", CaptureGuard::NotLiteral),
];
pub(crate) const MODE_WORDS: [(&str, CustomRuleMode); 2] = [
    ("fix", CustomRuleMode::Fix),
    ("decide", CustomRuleMode::Decide),
];

/// The word a value is written with, or `""` when the table lacks it.
pub(crate) fn word_of<T: Copy + PartialEq>(
    table: &[(&'static str, T)],
    value: T,
) -> &'static str {
    table
        .iter()
        .find(|(_, candidate)| *candidate == value)
        .map_or("", |(word, _)| *word)
}

/// The words of a table, for a problem that names what may be written.
pub(crate) fn describe_words<T>(table: &[(&str, T)]) -> String {
    let words: Vec<String> =
        table.iter().map(|(word, _)| format!("`{word}`")).collect();
    match words.split_last() {
        Some((last, first)) if !first.is_empty() => {
            format!("{} or {last}", first.join(", "))
        }
        _ => words.join(""),
    }
}

/// `indent` as the project file writes it.
pub(crate) fn describe_indent(indent: IndentPreference) -> String {
    match indent {
        IndentPreference::FollowFile => "follow-file".to_string(),
        IndentPreference::Spaces(count) => count.to_string(),
        IndentPreference::Tab => "tab".to_string(),
    }
}

// ---- the value ---------------------------------------------------------------------

impl StyleValue {
    pub fn name(&self) -> ValueName {
        match self {
            StyleValue::Extends(_) => ValueName::Extends,
            StyleValue::NotEqual(_) => ValueName::NotEqual,
            StyleValue::AliasAs(_) => ValueName::AliasAs,
            StyleValue::JoinType(_) => ValueName::JoinType,
            StyleValue::OuterJoin(_) => ValueName::OuterJoin,
            StyleValue::CastStyle(_) => ValueName::CastStyle,
            StyleValue::Coalesce(_) => ValueName::Coalesce,
            StyleValue::UnionDistinct(_) => ValueName::UnionDistinct,
            StyleValue::OrderDirection(_) => ValueName::OrderDirection,
            StyleValue::CountStar(_) => ValueName::CountStar,
            StyleValue::ElseNull(_) => ValueName::ElseNull,
            StyleValue::QualifyColumns(_) => ValueName::QualifyColumns,
            StyleValue::FinalCteWhen(_) => ValueName::FinalCteWhen,
            StyleValue::SqlCase(_) => ValueName::SqlCase,
            StyleValue::Layout(_) => ValueName::Layout,
            StyleValue::FunctionRenames(_) => ValueName::FunctionRenames,
            StyleValue::TypeRenames(_) => ValueName::TypeRenames,
            StyleValue::CustomRules(_) => ValueName::CustomRules,
        }
    }

    /// Puts the value in `settings`; `extends` is no value of the house style.
    pub(crate) fn apply(&self, settings: &mut StyleSettings) {
        match self {
            StyleValue::Extends(_) => {}
            StyleValue::NotEqual(value) => settings.not_equal = *value,
            StyleValue::AliasAs(value) => settings.alias_as = *value,
            StyleValue::JoinType(value) => settings.join_type = *value,
            StyleValue::OuterJoin(value) => settings.outer_join = *value,
            StyleValue::CastStyle(value) => settings.cast_style = *value,
            StyleValue::Coalesce(value) => settings.coalesce = *value,
            StyleValue::UnionDistinct(value) => settings.union_distinct = Some(*value),
            StyleValue::OrderDirection(value) => settings.order_direction = *value,
            StyleValue::CountStar(value) => settings.count_star = *value,
            StyleValue::ElseNull(value) => settings.else_null = *value,
            StyleValue::QualifyColumns(value) => settings.qualify_columns = *value,
            StyleValue::FinalCteWhen(value) => settings.final_cte_when = *value,
            StyleValue::SqlCase(value) => settings.sql_case = *value,
            StyleValue::Layout(value) => settings.layout = *value,
            StyleValue::FunctionRenames(value) => {
                settings.function_renames = value.clone()
            }
            StyleValue::TypeRenames(value) => settings.type_renames = value.clone(),
            StyleValue::CustomRules(value) => settings.custom_rules = value.clone(),
        }
    }

    /// The value `settings` has under this name; `None` for the four values that have
    /// a field of their own, for `extends`, and for `union_distinct` when none is set.
    pub(crate) fn of(name: ValueName, settings: &StyleSettings) -> Option<StyleValue> {
        Some(match name {
            ValueName::NotEqual => StyleValue::NotEqual(settings.not_equal),
            ValueName::AliasAs => StyleValue::AliasAs(settings.alias_as),
            ValueName::JoinType => StyleValue::JoinType(settings.join_type),
            ValueName::OuterJoin => StyleValue::OuterJoin(settings.outer_join),
            ValueName::CastStyle => StyleValue::CastStyle(settings.cast_style),
            ValueName::Coalesce => StyleValue::Coalesce(settings.coalesce),
            ValueName::UnionDistinct => {
                StyleValue::UnionDistinct(settings.union_distinct?)
            }
            ValueName::OrderDirection => {
                StyleValue::OrderDirection(settings.order_direction)
            }
            ValueName::CountStar => StyleValue::CountStar(settings.count_star),
            ValueName::ElseNull => StyleValue::ElseNull(settings.else_null),
            ValueName::QualifyColumns => {
                StyleValue::QualifyColumns(settings.qualify_columns)
            }
            ValueName::FinalCteWhen => {
                StyleValue::FinalCteWhen(settings.final_cte_when)
            }
            ValueName::SqlCase => StyleValue::SqlCase(settings.sql_case),
            ValueName::Layout => StyleValue::Layout(settings.layout),
            ValueName::FunctionRenames => {
                StyleValue::FunctionRenames(settings.function_renames.clone())
            }
            ValueName::TypeRenames => {
                StyleValue::TypeRenames(settings.type_renames.clone())
            }
            ValueName::CustomRules => {
                StyleValue::CustomRules(settings.custom_rules.clone())
            }
            ValueName::FinalCte
            | ValueName::Imports
            | ValueName::RemoveCommentsStartingWith
            | ValueName::AvoidFunctions
            | ValueName::Extends => return None,
        })
    }

    /// The value as one plain line for *Show Rules*: the words it is written with, and
    /// a text of the project in a code span.
    pub fn describe(&self) -> String {
        match self {
            StyleValue::Extends(entries) => {
                list(entries.iter().map(|entry| plain_line(entry)))
            }
            StyleValue::NotEqual(value) => {
                format!("`{}`", word_of(&NOT_EQUAL_WORDS, *value))
            }
            StyleValue::AliasAs(value) => format!(
                "columns {}, tables {}",
                word_of(&ALIAS_WORDS, value.columns),
                word_of(&ALIAS_WORDS, value.tables)
            ),
            StyleValue::JoinType(value) => word_of(&JOIN_WORDS, *value).to_string(),
            StyleValue::OuterJoin(value) => {
                word_of(&OUTER_JOIN_WORDS, *value).to_string()
            }
            StyleValue::CastStyle(value) => word_of(&CAST_WORDS, *value).to_string(),
            StyleValue::Coalesce(value) => word_of(&COALESCE_WORDS, *value).to_string(),
            StyleValue::UnionDistinct(value) => {
                word_of(&UNION_WORDS, *value).to_string()
            }
            StyleValue::OrderDirection(value) => {
                word_of(&ORDER_WORDS, *value).to_string()
            }
            StyleValue::CountStar(value) => word_of(&COUNT_WORDS, *value).to_string(),
            StyleValue::ElseNull(value) => {
                word_of(&ELSE_NULL_WORDS, *value).to_string()
            }
            StyleValue::QualifyColumns(value) => format!(
                "scope {}, order_by {}",
                word_of(&QUALIFY_SCOPE_WORDS, value.scope),
                word_of(&QUALIFY_ORDER_WORDS, value.order_by)
            ),
            StyleValue::FinalCteWhen(value) => {
                word_of(&FINAL_CTE_WHEN_WORDS, *value).to_string()
            }
            StyleValue::SqlCase(value) => format!(
                "keywords {}, functions {}, types {}",
                word_of(&CASE_WORDS, value.keywords),
                word_of(&CASE_WORDS, value.functions),
                word_of(&CASE_WORDS, value.types)
            ),
            StyleValue::Layout(value) => format!(
                "indent {}, commas {}",
                describe_indent(value.indent),
                word_of(&COMMA_WORDS, value.commas)
            ),
            StyleValue::FunctionRenames(renames) => list(
                renames
                    .iter()
                    .map(|rename| format!("{} to {}", rename.from, rename.to)),
            ),
            StyleValue::TypeRenames(renames) => list(
                renames
                    .iter()
                    .map(|rename| format!("{} to {}", rename.from, rename.to)),
            ),
            StyleValue::CustomRules(rules) => {
                list(rules.iter().map(|rule| rule.id.to_string()))
            }
        }
    }

    /// What the value is when no place names it.
    pub(crate) fn describe_unset(name: ValueName) -> String {
        match StyleValue::of(name, &StyleSettings::default()) {
            Some(value) => value.describe(),
            None => "none".to_string(),
        }
    }

    /// The custom rules of a value of that kind; the ids it defines.
    pub fn custom_rule_ids(&self) -> Vec<&CustomRuleId> {
        match self {
            StyleValue::CustomRules(rules) => {
                rules.iter().map(|rule| &rule.id).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// Texts of the project, each in a code span after being made one plain line; `none`
/// for no text.
fn list(items: impl Iterator<Item = String>) -> String {
    let quoted: Vec<String> = items
        .map(|item| format!("`{}`", plain_line(&item)))
        .collect();
    match quoted.is_empty() {
        true => "none".to_string(),
        false => quoted.join(", "),
    }
}
