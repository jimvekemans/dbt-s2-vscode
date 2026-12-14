//! Compares the facts with the limits: what is over, and by how much.

use crate::facts::{AnalyzedFile, FunctionFacts};
use crate::model::{Check, ItemPath, Key, RelPath, Scope, Violation};
use crate::thresholds::limit_of;

/// Every value above its limit, in the order of the baseline.
pub fn gather_violations(files: &[AnalyzedFile]) -> Vec<Violation> {
    let mut found: Vec<Violation> = files.iter().flat_map(violations_of_file).collect();
    found.sort_by(|a, b| a.key.cmp(&b.key));
    found
}

/// One value, where it was measured, and the kind of code it was measured in.
struct Measure<'a> {
    file: &'a RelPath,
    check: Check,
    item: ItemPath,
    line: u32,
    value: u32,
    scope: Scope,
}

impl Measure<'_> {
    /// `None` when the value is within its limit or the check skips this kind of code.
    fn judge(self) -> Option<Violation> {
        let limit = limit_of(self.check, self.scope)?;
        let key = Key {
            check: self.check,
            file: self.file.clone(),
            item: self.item,
        };
        (self.value > limit).then_some(Violation {
            key,
            line: self.line,
            value: self.value,
            limit,
            scope: self.scope,
        })
    }
}

fn violations_of_file(file: &AnalyzedFile) -> Vec<Violation> {
    let mut measures = measures_of_file(file);
    for function in &file.facts.functions {
        measures.extend(measures_of_function(file, function));
    }
    for manager in &file.facts.managers {
        measures.push(Measure {
            file: &file.path,
            check: Check::ManagerType,
            item: manager.item.clone(),
            line: manager.line,
            value: 1,
            scope: manager.scope.within(file.scope),
        });
    }
    measures.into_iter().filter_map(Measure::judge).collect()
}

fn measures_of_file(file: &AnalyzedFile) -> Vec<Measure<'_>> {
    let whole_file = |check, value| Measure {
        file: &file.path,
        check,
        item: ItemPath::of_file(),
        line: 1,
        value,
        scope: file.scope,
    };
    vec![
        whole_file(Check::FileLength, file.facts.lines),
        whole_file(Check::ModuleHeader, u32::from(!file.facts.has_header)),
    ]
}

fn measures_of_function<'a>(
    file: &'a AnalyzedFile,
    function: &FunctionFacts,
) -> Vec<Measure<'a>> {
    let of_function = |check, value| Measure {
        file: &file.path,
        check,
        item: function.item.clone(),
        line: function.line,
        value,
        scope: function.scope.within(file.scope),
    };
    let owns_signature = function.signature == crate::facts::SignatureOrigin::Own;
    let signature = |value: u32| if owns_signature { value } else { 0 };
    vec![
        of_function(Check::FunctionLength, function.body_lines),
        of_function(Check::Complexity, function.complexity),
        of_function(Check::Nesting, function.nesting),
        of_function(Check::Parameters, signature(function.parameters)),
        of_function(Check::BoolParameter, signature(function.bool_parameters)),
        of_function(Check::StringError, signature(function.string_errors)),
        of_function(Check::UnwrapCall, function.unwraps),
    ]
}
