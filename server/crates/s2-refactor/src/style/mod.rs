//! House style: rules that rewrite a model's SQL, each change proven before it is
//! offered, and rules that only find what the author decides.

mod messages;
mod project_file;
mod rules;

#[cfg(test)]
mod tests;

pub use project_file::{
    AvoidedFunction, DEFAULT_FINAL_CTE, ImportEntries, ImportSettings, ImportStyle,
    PROJECT_FILE_NAME, ProjectFile, ProjectFileProblem, StyleSettings, read_project_file,
};
pub use rules::{RuleKind, StyleRule};
