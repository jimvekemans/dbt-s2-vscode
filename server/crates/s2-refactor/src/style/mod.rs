//! House style: rules that rewrite a model's SQL, each change proven before it is
//! offered, and rules that only find what the author decides.

mod candidates;
mod casts;
mod comments;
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
mod outline;
mod pipeline;
mod place;
mod project_file;
mod qualify_rule;
mod report;
mod rules;
mod shift;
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

pub use project_file::{
    AvoidedFunction, DEFAULT_FINAL_CTE, ImportEntries, ImportSettings, ImportStyle,
    PROJECT_FILE_NAME, ProjectFile, ProjectFileProblem, StyleSettings,
    read_project_file, read_project_file_named,
};
pub(crate) use project_file::{SettingName, read_settings_value};
pub use rules::{RuleKind, StyleRule};

pub use explain::explain_style_rule;
pub use findings::{ShownAs, StyleFinding, StyleFindings, find_style_findings};
pub use fix::{
    FixOffer, FixRefusal, FixScope, StyleFix, offer_style_fixes, plan_style_fix,
};
pub(crate) use messages::plain_line;
pub use messages::{describe_count, describe_style_lens};
pub use pipeline::{
    FileOutcome, FileRefactoring, StyleOptions, refactor_file,
    refactor_file_on_warehouse,
};
pub use report::{Connectivity, DecidePlace, LeftClass, LeftPlace, RulePlaces};
pub use warehouse_types::{ResultColumn, ResultTypes, TypesNotChecked};
