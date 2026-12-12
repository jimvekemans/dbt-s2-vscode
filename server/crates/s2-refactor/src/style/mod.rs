//! House style: rules that rewrite a model's SQL, each change proven before it is
//! offered, and rules that only find what the author decides.

mod candidates;
mod casts;
mod comments;
mod custom;
mod dbt_call;
mod decide;
mod diff;
mod explain;
mod file_style;
mod final_cte;
mod finder;
mod findings;
mod fix;
mod hand_imports;
mod house;
mod house_expressions;
mod import_call;
mod imports;
mod messages;
mod model_text;
mod options;
mod outline;
mod pattern;
mod pipeline;
mod place;
mod project_file;
mod qualify_rule;
mod report;
mod rules;
mod shift;
mod spellings;
mod sql;
mod structure;
mod subquery;
mod tree;
mod types;
mod undo;
mod warehouse_types;
mod wording;

#[cfg(test)]
mod tests;

pub use custom::{
    CompiledCustomRule, CompiledRules, CustomRuleProblem, MOST_RULES,
    compile_custom_rules,
};
pub use file_style::WordCase;
pub use house::Likeness;
pub use options::{
    AliasAsSettings, AliasStyle, CaptureGuard, CasePreference, CastPreference,
    CommaPreference, CountStarStyle, CustomRuleMode, CustomRuleSpec, ElseNullStyle,
    FinalCteWhen, FunctionRename, ImportCteNames, ImportOrder, IndentPreference,
    JoinKeywordStyle, LayoutSettings, MaterializeHint, NotEqualSpelling,
    NullDefaultFunction, OrderDirectionStyle, OuterJoinStyle, PatternSource,
    QualifyOrderBy, QualifyScope, QualifySettings, ReplacementTemplate,
    SqlCaseSettings, TypeRename, UnionPreference,
};
pub use pattern::{
    CompiledPattern, PatternBuilder, PatternCompiler, PatternError, PatternField,
    PatternMatch, ReplacementKind,
};
pub use project_file::{
    AvoidedFunction, DEFAULT_FINAL_CTE, ImportEntries, ImportSettings, ImportStyle,
    PROJECT_FILE_NAME, ProjectFile, ProjectFileProblem, StyleSettings,
    read_project_file, read_project_file_extending, read_project_file_named,
};
pub(crate) use project_file::{
    MAX_FILE_BYTES, MAX_PROBLEMS, SettingName, extends_named_by, is_too_big_or_deep,
    read_extended_text, read_preset_text, read_settings_value,
};
pub use rules::{CustomRuleId, CustomRuleIdError, RuleKind, StyleRule, StyleRuleRef};

pub use explain::explain_style_rule;
pub use findings::{
    ShownAs, StyleFinding, StyleFindings, StyleFindingsRequest, find_style_findings,
};
pub use fix::{
    FixOffer, FixOfferRequest, FixPlanRequest, FixRefusal, FixScope, StyleFix,
    offer_style_fixes, plan_style_fix,
};
pub(crate) use messages::{
    custom_fix_needs_a_replacement, extends_problem_text, more_problems, no_rule_named,
    plain_line, too_big, too_many_rules,
};
pub use messages::{describe_count, describe_style_lens};
pub use pipeline::{
    FileOutcome, FileRefactoring, StyleOptions, refactor_file,
    refactor_file_on_warehouse,
};
pub use report::{Connectivity, DecidePlace, LeftClass, LeftPlace, RulePlaces};
pub use warehouse_types::{ResultColumn, ResultTypes, TypesNotChecked};
