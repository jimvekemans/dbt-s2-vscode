//! The options a project sets on the house style under `style:`: how a rule spells its
//! result, where it looks, and the rules the project defines itself. Each default is
//! what dbt S2 did before the option existed.

use super::file_style::WordCase;
use super::rules::CustomRuleId;

/// `<>` or `!=` (`style.not_equal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NotEqualSpelling {
    /// `!=`
    #[default]
    Bang,
    /// `<>`
    AngleBrackets,
}

/// How an alias is introduced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AliasStyle {
    /// `x as y`
    #[default]
    Explicit,
    /// `x y`
    Implicit,
    /// The rule leaves what the file has.
    Keep,
}

/// `style.alias_as`: the alias of a column and of a table, each on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AliasAsSettings {
    pub columns: AliasStyle,
    pub tables: AliasStyle,
}

/// `style.join_type`: the inner join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum JoinKeywordStyle {
    /// `inner join`
    #[default]
    Explicit,
    /// `join`
    Implicit,
}

/// `style.outer_join`: `left join` or `left outer join`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OuterJoinStyle {
    /// `left join`
    #[default]
    Implicit,
    /// `left outer join`
    Explicit,
}

/// `style.cast_style`: the operator `:>` or the function `cast(x as t)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CastPreference {
    #[default]
    Operator,
    Function,
}

/// `style.coalesce`: the function that takes the first value that is not null.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NullDefaultFunction {
    #[default]
    Coalesce,
    Ifnull,
    Nvl,
}

/// `style.union_distinct`: what a `union` with neither word becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnionPreference {
    All,
    Distinct,
}

/// `style.order_direction`: `asc` left out or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OrderDirectionStyle {
    #[default]
    Implicit,
    Explicit,
}

/// `style.count_star`: `count(*)` or `count(1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CountStarStyle {
    #[default]
    Star,
    One,
}

/// `style.else_null`: `else null` left out or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ElseNullStyle {
    #[default]
    Implicit,
    Explicit,
}

/// Which selects `qualify-columns` looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum QualifyScope {
    /// Only a select that reads more than one input.
    #[default]
    MultiInput,
    Always,
}

/// Whether `qualify-columns` goes into `order by`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum QualifyOrderBy {
    #[default]
    Ignore,
    Qualify,
}

/// `style.qualify_columns`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct QualifySettings {
    pub scope: QualifyScope,
    pub order_by: QualifyOrderBy,
}

/// `style.final_cte_when`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FinalCteWhen {
    #[default]
    Always,
    /// Only a model that has a CTE already.
    WithCtes,
}

/// `style.imports.order`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ImportOrder {
    #[default]
    FirstUse,
    Alphabetical,
    SourcesFirst,
}

/// `style.imports.cte_names`: the names of the import CTEs; `{model}`, `{table}` and
/// `{source}` stand where the input's own names go.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImportCteNames {
    pub reference: String,
    pub source: String,
}

impl Default for ImportCteNames {
    fn default() -> ImportCteNames {
        ImportCteNames {
            reference: "{model}".to_string(),
            source: "{table}".to_string(),
        }
    }
}

/// `style.imports.materialize_off`: `select with (materialize = off) * from …`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MaterializeHint {
    #[default]
    Plain,
    Off,
}

/// The case a kind of SQL word is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CasePreference {
    /// As the file writes its words.
    #[default]
    FollowFile,
    Lower,
    Upper,
}

impl CasePreference {
    /// The case to write in: the configured one, or the one the file has.
    pub fn apply_to(self, file: WordCase) -> WordCase {
        match self {
            CasePreference::FollowFile => file,
            CasePreference::Lower => WordCase::Lower,
            CasePreference::Upper => WordCase::Upper,
        }
    }
}

/// `style.sql_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SqlCaseSettings {
    pub keywords: CasePreference,
    pub functions: CasePreference,
    pub types: CasePreference,
}

/// `style.layout.indent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IndentPreference {
    #[default]
    FollowFile,
    Spaces(u8),
    Tab,
}

/// `style.layout.commas`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CommaPreference {
    #[default]
    FollowFile,
    Trailing,
    Leading,
}

/// `style.layout`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct LayoutSettings {
    pub indent: IndentPreference,
    pub commas: CommaPreference,
}

/// Whether a rule the project defines rewrites, or only finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CustomRuleMode {
    /// *Refactor File* makes the rewrite, proven.
    #[default]
    Fix,
    /// The finding offers the rewrite; the author decides.
    Decide,
}

/// What a `$variable` of a pattern may capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureGuard {
    Literal,
    NonNullLiteral,
    Identifier,
    NotLiteral,
}

impl CaptureGuard {
    /// The word of `where:` that names it.
    pub fn id(self) -> &'static str {
        match self {
            CaptureGuard::Literal => "literal",
            CaptureGuard::NonNullLiteral => "non_null_literal",
            CaptureGuard::Identifier => "identifier",
            CaptureGuard::NotLiteral => "not_literal",
        }
    }
}

/// The SQL of a custom rule's `match:`, as the project wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PatternSource(String);

impl PatternSource {
    pub fn new(text: &str) -> PatternSource {
        PatternSource(text.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The text of a custom rule's `replace:`, as the project wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReplacementTemplate(String);

impl ReplacementTemplate {
    pub fn new(text: &str) -> ReplacementTemplate {
        ReplacementTemplate(text.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `style.function_renames`: one function is called by another name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionRename {
    pub from: String,
    pub to: String,
    /// Only a call with this many arguments; any call when `None`.
    pub arity: Option<usize>,
    pub because: Option<String>,
    pub mode: CustomRuleMode,
}

/// `style.type_renames`: one type is written as another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRename {
    pub from: String,
    pub to: String,
}

/// One entry of `style.custom_rules`, as the project wrote it; compiled by
/// `CompiledCustomRule::compile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomRuleSpec {
    pub id: CustomRuleId,
    pub summary: String,
    pub pattern: PatternSource,
    /// `None`: the rule only finds.
    pub replacement: Option<ReplacementTemplate>,
    pub because: Option<String>,
    pub mode: CustomRuleMode,
    /// `where:`, by the name of the variable.
    pub guards: Vec<(String, CaptureGuard)>,
}
