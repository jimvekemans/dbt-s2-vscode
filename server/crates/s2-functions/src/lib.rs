//! SingleStore's built-in functions as measured on the engine: which names exist, how
//! many arguments each was seen to accept, and the words people wrote for them.

mod probes;
mod reserved;

#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

pub use probes::{
    COUNTS_TRIED, EngineAnswer, Filler, MeasuredFunction, MeasuredKind, Probe,
    ProbeForm, ProbeOutcome, plan_probes, read_probe_outcomes,
};
pub use reserved::{ReservedWord, ReservedWordsFile, WordUse, check_word};

/// The argument count that stands for "any number": accepted means no limit is known.
const ANY_NUMBER: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// Lower case, as people write it.
    pub name: String,
    pub kind: FunctionKind,
    /// Argument counts accepted in a plain call (literal-only counts included).
    pub counts: Vec<usize>,
    /// Argument counts accepted with `over (…)`.
    pub window_counts: Vec<usize>,
    pub parentheses: Parentheses,
    /// Hand-written; empty when nobody named them yet.
    pub parameters: Vec<String>,
    /// Hand-written; what it gives back.
    pub sentence: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    Function,
    Aggregate,
    /// Only with `over (…)`.
    Window,
    AggregateOrWindow,
    /// The engine knows the word, but how many arguments it takes could not be measured
    /// (`cast`, `date_add`, `between`).
    SpecialForm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parentheses {
    Needed,
    /// Also callable as a bare word (`current_date`).
    Optional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallCheck {
    Fits,
    TooFew { least: usize },
    TooMany { most: usize },
}

/// `data/measured.json`, written by the generator.
#[derive(Debug, Serialize, Deserialize)]
pub struct MeasuredFile {
    pub engine: String,
    pub counts_tried: Vec<usize>,
    pub functions: Vec<MeasuredFunction>,
}

/// One entry of `data/words.json`, written by people.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionWords {
    pub name: String,
    #[serde(default)]
    pub parameters: Vec<String>,
    #[serde(default)]
    pub sentence: Option<String>,
}

struct Catalogue {
    engine: String,
    functions: Vec<Function>,
}

fn catalogue() -> &'static Catalogue {
    static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
    CATALOGUE.get_or_init(|| {
        let measured = read_measured_file();
        let words: Vec<FunctionWords> =
            serde_json::from_str(include_str!("../data/words.json"))
                .expect("data/words.json is valid");
        let mut functions: Vec<Function> = measured
            .functions
            .iter()
            .filter(|function| function.kind != MeasuredKind::Unknown)
            .map(|function| {
                let words = words.iter().find(|words| words.name == function.name);
                prepare_function(function, words)
            })
            .collect();
        functions.sort_by(|a, b| a.name.cmp(&b.name));
        Catalogue {
            engine: measured.engine,
            functions,
        }
    })
}

pub fn read_measured_file() -> MeasuredFile {
    serde_json::from_str(include_str!("../data/measured.json"))
        .expect("data/measured.json is valid")
}

pub fn read_words_file() -> Vec<FunctionWords> {
    serde_json::from_str(include_str!("../data/words.json"))
        .expect("data/words.json is valid")
}

fn prepare_function(
    measured: &MeasuredFunction,
    words: Option<&FunctionWords>,
) -> Function {
    let kind = match (measured.kind, measured.aggregate) {
        (MeasuredKind::Special, _) => FunctionKind::SpecialForm,
        (_, true) if measured.over.is_empty() => FunctionKind::Aggregate,
        (_, true) => FunctionKind::AggregateOrWindow,
        (_, false) if measured.plain.is_empty() && !measured.over.is_empty() => {
            FunctionKind::Window
        }
        (_, false) => FunctionKind::Function,
    };
    let mut counts = measured.plain.clone();
    counts.extend(&measured.also_accepted);
    counts.sort_unstable();
    counts.dedup();
    Function {
        name: measured.name.clone(),
        kind,
        counts,
        window_counts: measured.over.clone(),
        parentheses: match measured.bare {
            true => Parentheses::Optional,
            false => Parentheses::Needed,
        },
        parameters: words
            .map(|words| words.parameters.clone())
            .unwrap_or_default(),
        sentence: words.and_then(|words| words.sentence.clone()),
    }
}

/// The engine the counts were measured on, without the build note: `SingleStore 10.10`.
pub fn measured_on() -> &'static str {
    let engine = catalogue().engine.as_str();
    engine.split(" (").next().unwrap_or(engine)
}

/// Any letter case.
pub fn find_function(name: &str) -> Option<&'static Function> {
    let functions = &catalogue().functions;
    let name = name.to_lowercase();
    functions
        .binary_search_by(|function| function.name.as_str().cmp(&name))
        .ok()
        .map(|index| &functions[index])
}

/// By name.
pub fn list_functions() -> &'static [Function] {
    &catalogue().functions
}

impl Function {
    /// The counts its usual form takes: plain, or with `over (…)` for a window function.
    pub fn usual_counts(&self) -> &[usize] {
        match self.kind {
            FunctionKind::Window => &self.window_counts,
            _ => &self.counts,
        }
    }

    fn takes_any_number(&self) -> bool {
        self.usual_counts().contains(&ANY_NUMBER)
    }

    fn least_count(&self) -> usize {
        self.usual_counts().first().copied().unwrap_or(0)
    }

    fn most_count(&self) -> usize {
        self.usual_counts().last().copied().unwrap_or(0)
    }
}

/// Only counts that were tried and refused are called wrong; a special form never is.
pub fn check_call(function: &Function, argument_count: usize) -> CallCheck {
    let accepted: Vec<usize> = function
        .counts
        .iter()
        .chain(&function.window_counts)
        .copied()
        .collect();
    let (Some(least), Some(most)) = (accepted.iter().min(), accepted.iter().max())
    else {
        return CallCheck::Fits;
    };
    let tried = COUNTS_TRIED.contains(&argument_count);
    let above_all_tried = argument_count > ANY_NUMBER;
    if argument_count < *least && tried {
        CallCheck::TooFew { least: *least }
    } else if argument_count > *most
        && !accepted.contains(&ANY_NUMBER)
        && (tried || above_all_tried)
    {
        CallCheck::TooMany { most: *most }
    } else {
        CallCheck::Fits
    }
}

/// The first line of signature help: `date_format(date, format)`, `coalesce(value, …)`,
/// `row_number() over (…)`.
pub fn describe_signature(function: &Function) -> String {
    if function.kind == FunctionKind::SpecialForm
        || (function.parentheses == Parentheses::Optional && function.most_count() == 0)
    {
        return function.name.clone();
    }
    let parameters = describe_parameters(function);
    match function.kind {
        FunctionKind::Window => format!("{}({parameters}) over (…)", function.name),
        _ => format!("{}({parameters})", function.name),
    }
}

fn describe_parameters(function: &Function) -> String {
    let least = function.least_count();
    let names = name_parameters(function);
    if function.takes_any_number() {
        return format!("{}, …", names.join(", "));
    }
    let least = least.min(names.len());
    let mut text = names[..least].join(", ");
    for name in &names[least..] {
        match text.is_empty() {
            true => text.push_str(&format!("[{name}]")),
            false => text.push_str(&format!("[, {name}]")),
        }
    }
    text
}

/// The hand-written names, or `value`, `value 1`, `value 2` when there are none.
fn name_parameters(function: &Function) -> Vec<String> {
    if !function.parameters.is_empty() {
        return function.parameters.clone();
    }
    let shown = match function.takes_any_number() {
        true => function.least_count().max(1),
        false => function.most_count(),
    };
    match shown {
        1 => vec!["value".to_string()],
        _ => (1..=shown)
            .map(|number| format!("value {number}"))
            .collect(),
    }
}

/// What completion inserts: `count($1)`, `rank() over ($1)`, `date_format($1, $2)`.
pub fn prepare_snippet(function: &Function) -> String {
    if function.kind == FunctionKind::SpecialForm
        || function.parentheses == Parentheses::Optional
    {
        return function.name.clone();
    }
    let places = match (function.least_count(), function.most_count()) {
        (0, 0) => 0,
        (0, _) => 1,
        (least, _) => least,
    };
    let arguments: Vec<String> =
        (1..=places).map(|place| format!("${place}")).collect();
    let call = format!("{}({})", function.name, arguments.join(", "));
    match function.kind {
        FunctionKind::Window => format!("{call} over (${})", places + 1),
        _ => call,
    }
}

/// The grey text of a list item.
pub fn describe_kind(function: &Function) -> &'static str {
    match function.kind {
        FunctionKind::Aggregate | FunctionKind::AggregateOrWindow => {
            "aggregate function"
        }
        FunctionKind::Window => "window function",
        FunctionKind::Function | FunctionKind::SpecialForm => "function",
    }
}

/// What a card claims when nobody wrote words: `Takes 2 arguments (measured on
/// SingleStore 10.10).`
pub fn describe_counts(function: &Function) -> String {
    let counts = function.usual_counts();
    let how_many = match counts {
        [] => return String::new(),
        [0] => "no arguments".to_string(),
        [1] => "1 argument".to_string(),
        [only] => format!("{only} arguments"),
        [0, ..] if function.takes_any_number() => "any number of arguments".to_string(),
        _ if function.takes_any_number() => format!("{} or more arguments", counts[0]),
        _ => {
            let (last, others) = counts.split_last().expect("two or more counts");
            let others: Vec<String> = others.iter().map(usize::to_string).collect();
            format!("{} or {last} arguments", others.join(", "))
        }
    };
    format!("Takes {how_many} (measured on {}).", measured_on())
}
