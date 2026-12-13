//! The ratchet: what the code has against what the baseline allows.

use std::collections::HashSet;

use crate::baseline::{Baseline, Entry};
use crate::model::{Key, Violation};

/// A violation, with the value the baseline had for it when it had one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub violation: Violation,
    pub was: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Verdict {
    /// Not in the baseline: fails.
    pub new: Vec<Finding>,
    /// In the baseline with a lower value: fails.
    pub worse: Vec<Finding>,
    /// Still violating, with a lower value than the baseline's: passes, and says so.
    pub improved: Vec<Finding>,
    /// In the baseline, and no longer violating (fixed, renamed, moved or removed).
    pub gone: Vec<Entry>,
    /// Known and unchanged.
    pub baselined: usize,
}

impl Verdict {
    pub fn passed(&self) -> bool {
        self.new.is_empty() && self.worse.is_empty()
    }
}

pub fn compare(baseline: &Baseline, current: &[Violation]) -> Verdict {
    let mut verdict = Verdict::default();
    for violation in current {
        let was = baseline.value_of(&violation.key);
        let finding = Finding {
            violation: violation.clone(),
            was,
        };
        match was {
            None => verdict.new.push(finding),
            Some(before) if violation.value > before => verdict.worse.push(finding),
            Some(before) if violation.value < before => verdict.improved.push(finding),
            Some(_) => verdict.baselined += 1,
        }
    }
    let still: HashSet<&Key> = current.iter().map(|violation| &violation.key).collect();
    verdict.gone = baseline
        .entries()
        .into_iter()
        .filter(|entry| !still.contains(&entry.key))
        .collect();
    verdict
}
