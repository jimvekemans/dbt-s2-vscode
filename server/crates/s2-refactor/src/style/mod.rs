//! House style: rules that rewrite a model's SQL, each change proven before it is
//! offered, and rules that only find what the author decides.

mod candidates;
mod comments;
mod decide;
mod diff;
mod explain;
mod file_style;
mod finder;
mod findings;
mod fix;
mod house;
mod messages;
mod pipeline;
mod place;
mod project_file;
mod report;
mod rules;
mod sql;
mod structure;
mod wording;

#[cfg(test)]
mod tests;

pub use project_file::{
    AvoidedFunction, DEFAULT_FINAL_CTE, ImportEntries, ImportSettings, ImportStyle,
    PROJECT_FILE_NAME, ProjectFile, ProjectFileProblem, StyleSettings,
    read_project_file,
};
pub use rules::{RuleKind, StyleRule};

pub use explain::explain_style_rule;
pub use findings::{StyleFinding, StyleFindings, find_style_findings};
pub use fix::{
    FixOffer, FixRefusal, FixScope, StyleFix, offer_style_fixes, plan_style_fix,
};
pub use messages::{describe_count, describe_style_lens};
pub use pipeline::{FileOutcome, FileRefactoring, StyleOptions, refactor_file};
pub use report::{Connectivity, DecidePlace, LeftPlace};
