//! The baseline: the violations the code is known to have, one line each, sorted.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::errors::{BaselineProblem, GateError};
use crate::model::{Check, ItemPath, Key, RelPath, Violation};

const HEADER: &str = "\
# The Rust quality gate's baseline: the violations the code is known to have.
# One line each: check | file | item | value. Sorted; written by `quality-gate --update-baseline`.
# A line may go away or get smaller. One that appears or grows needs a reason in the change that adds it.
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: Key,
    pub value: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Baseline {
    entries: BTreeMap<Key, u32>,
}

impl Baseline {
    pub fn of_violations(violations: &[Violation]) -> Baseline {
        let entries = violations
            .iter()
            .map(|v| (v.key.clone(), v.value))
            .collect();
        Baseline { entries }
    }

    /// `path` only names the file in messages.
    pub fn parse(text: &str, path: &Path) -> Result<Baseline, GateError> {
        let mut entries = BTreeMap::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = |problem: BaselineProblem| GateError::BadBaseline {
                path: path.to_path_buf(),
                line: index + 1,
                problem,
            };
            let entry = parse_line(line).map_err(bad)?;
            if entries.insert(entry.key, entry.value).is_some() {
                return Err(bad(BaselineProblem::Duplicate));
            }
        }
        Ok(Baseline { entries })
    }

    pub fn render(&self) -> String {
        let mut text = String::from(HEADER);
        for (key, value) in &self.entries {
            text.push_str(&format!(
                "{} | {} | {} | {value}\n",
                key.check, key.file, key.item
            ));
        }
        text
    }

    pub fn read(path: &Path) -> Result<Baseline, GateError> {
        match fs::read_to_string(path) {
            Ok(text) => Baseline::parse(&text, path),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Err(GateError::NoBaseline {
                    path: path.to_path_buf(),
                })
            }
            Err(source) => Err(GateError::Unreadable {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// Written to a temporary file and renamed, so that a crash leaves the old one.
    pub fn write(&self, path: &Path) -> Result<(), GateError> {
        let unwritable = |source| GateError::Unwritable {
            path: path.to_path_buf(),
            source,
        };
        let mut temporary: PathBuf = path.to_path_buf();
        temporary.set_extension("txt.tmp");
        fs::write(&temporary, self.render()).map_err(unwritable)?;
        fs::rename(&temporary, path).map_err(unwritable)
    }

    pub fn value_of(&self, key: &Key) -> Option<u32> {
        self.entries.get(key).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> Vec<Entry> {
        let entry = |(key, value): (&Key, &u32)| Entry {
            key: key.clone(),
            value: *value,
        };
        self.entries.iter().map(entry).collect()
    }
}

fn parse_line(line: &str) -> Result<Entry, BaselineProblem> {
    let columns: Vec<&str> = line.split(" | ").collect();
    let [check, file, item, value] = columns[..] else {
        return Err(BaselineProblem::WrongColumnCount {
            found: columns.len(),
        });
    };
    let unknown = || BaselineProblem::UnknownCheck {
        given: check.to_string(),
    };
    let check = Check::parse(check.trim()).ok_or_else(unknown)?;
    let not_a_number = || BaselineProblem::NotANumber {
        given: value.to_string(),
    };
    let value = value.trim().parse::<u32>().map_err(|_| not_a_number())?;
    let key = Key {
        check,
        file: RelPath::new(file.trim()),
        item: ItemPath::new(item.trim()),
    };
    Ok(Entry { key, value })
}
