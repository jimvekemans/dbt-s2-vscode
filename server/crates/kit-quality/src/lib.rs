//! The Rust quality gate: reads the sources with syn, measures files and functions against
//! limits, and fails when the code is worse than its baseline.

pub mod analyze;
pub mod attrs;
pub mod baseline;
pub mod cli;
pub mod compare;
pub mod complexity;
pub mod discover;
pub mod errors;
pub mod facts;
pub mod help;
pub mod json;
pub mod judge;
pub mod lines;
pub mod model;
pub mod names;
pub mod report;
pub mod run;
pub mod signature;
pub mod testfiles;
pub mod thresholds;
pub mod walk;

pub use run::{Exit, run};

#[cfg(test)]
mod tests;
