//! SingleStore's built-in functions as measured on the engine: which names exist, how
//! many arguments each was seen to accept, and the words people wrote for them.

mod docs;
mod probes;
mod reserved;

#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

pub use docs::{DocsLink, find_docs_link};
pub use probes::{
    BareVerdict, COUNTS_TRIED, EngineAnswer, Filler, MeasuredFunction, Place, Probe,
    ProbeForm, ProbeOutcome, Verdict, plan_probes, read_probe_outcomes, write_probe,
};
pub use reserved::{ReservedWord, ReservedWordsFile, WordUse, check_word};

/// The argument count that stands for "any number": accepted means no limit is known.
const ANY_NUMBER: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// Lower case, as people write it.
    pub name: String,
    pub kind: FunctionKind,
    pub availability: Availability,
    /// Argument counts accepted in a plain call.
    pub counts: Vec<usize>,
    /// Argument counts accepted with `over (…)`.
    pub window_counts: Vec<usize>,
    pub window_order: WindowOrder,
    /// Tried counts refused for their number with every kind of argument, in every place.
    pub refused_counts: Vec<usize>,
    pub parentheses: Parentheses,
    /// Hand-written; empty when nobody named them yet.
    pub parameters: Vec<String>,
    /// Hand-written; what it gives back.
    pub sentence: Option<String>,
    /// Hand-written, for a special form: how it is written, parameters in braces:
    /// `timestampdiff({unit}, {start}, {end})`.
    pub written: Option<String>,
    /// SingleStore's pages about it; none when its function list has no page.
    pub docs: Vec<DocsLink>,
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
pub enum Availability {
    Anywhere,
    /// Refused in every form it was asked in (`cume_dist`).
    NotSupported,
    /// Only inside a stored procedure (`collect`).
    ProceduresOnly,
}

/// Whether `over (…)` may hold an `order by`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowOrder {
    Allowed,
    /// `median(x) over (partition by …)` only.
    Refused,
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
    TooFew {
        least: usize,
    },
    TooMany {
        most: usize,
    },
    /// Fewer and more are accepted, this count is refused (`json_build_object` with 3).
    NotThisCount,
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
    #[serde(default)]
    pub written: Option<String>,
    /// Measured by hand where the probes could not ask: `percentile_cont` works only
    /// with `within group (order by …)`.
    #[serde(default)]
    pub kind: Option<WordsKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WordsKind {
    Aggregate,
}

struct Catalogue {
    engine: String,
    functions: Vec<Function>,
    offered: Vec<Function>,
}

fn catalogue() -> &'static Catalogue {
    static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
    CATALOGUE.get_or_init(|| {
        let measured = read_measured_file();
        let words = read_words_file();
        let mut functions: Vec<Function> = measured
            .functions
            .iter()
            .map(|function| {
                let words = words.iter().find(|words| words.name == function.name);
                prepare_function(function, words)
            })
            .collect();
        functions.sort_by(|a, b| a.name.cmp(&b.name));
        let offered = functions
            .iter()
            .filter(|function| function.availability == Availability::Anywhere)
            .cloned()
            .collect();
        Catalogue {
            engine: measured.engine,
            functions,
            offered,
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

fn list_accepted(measured: &MeasuredFunction, places: &[Place]) -> Vec<usize> {
    let mut counts: Vec<usize> = places
        .iter()
        .flat_map(|place| measured.verdicts(*place))
        .filter(|(_, verdict)| **verdict == Verdict::Ok)
        .map(|(count, _)| *count)
        .collect();
    counts.sort_unstable();
    counts.dedup();
    counts
}

/// Refused for its number in some place, and in no place for another reason.
fn is_count_refused(measured: &MeasuredFunction, count: usize) -> bool {
    let verdicts: Vec<Verdict> = Place::ALL
        .iter()
        .filter_map(|place| measured.verdicts(*place).get(&count).copied())
        .collect();
    verdicts.contains(&Verdict::Count)
        && verdicts
            .iter()
            .all(|verdict| matches!(verdict, Verdict::Count | Verdict::Form))
}

fn prepare_function(
    measured: &MeasuredFunction,
    words: Option<&FunctionWords>,
) -> Function {
    let counts = list_accepted(measured, &[Place::Plain]);
    let window_counts =
        list_accepted(measured, &[Place::OverOrdered, Place::OverPartitioned]);
    let ordered = list_accepted(measured, &[Place::OverOrdered]);
    let callable = !counts.is_empty()
        || !window_counts.is_empty()
        || measured.bare == BareVerdict::Ok;
    let refusals = &measured.not_supported;
    let availability = if callable {
        Availability::Anywhere
    } else if refusals
        .iter()
        .any(|refusal| refusal.contains("inside of executed SQL"))
    {
        Availability::ProceduresOnly
    } else if !refusals.is_empty() {
        Availability::NotSupported
    } else {
        Availability::Anywhere
    };
    let refused_only_over_a_window =
        refusals.iter().all(|refusal| refusal.starts_with("over_"));
    let aggregate = measured.aggregate
        || words.and_then(|words| words.kind) == Some(WordsKind::Aggregate);
    let kind = match (callable, availability) {
        (false, Availability::Anywhere) => FunctionKind::SpecialForm,
        (false, _) if refused_only_over_a_window => FunctionKind::Window,
        (false, _) => FunctionKind::Function,
        _ if aggregate && window_counts.is_empty() => FunctionKind::Aggregate,
        _ if aggregate => FunctionKind::AggregateOrWindow,
        _ if counts.is_empty() && !window_counts.is_empty() => FunctionKind::Window,
        _ => FunctionKind::Function,
    };
    let window_order = match (window_counts.is_empty(), ordered.is_empty()) {
        (false, true) => WindowOrder::Refused,
        _ => WindowOrder::Allowed,
    };
    let refused_counts = COUNTS_TRIED
        .into_iter()
        .filter(|count| is_count_refused(measured, *count))
        .collect();
    Function {
        name: measured.name.clone(),
        kind,
        availability,
        counts,
        window_counts,
        window_order,
        refused_counts,
        parentheses: match measured.bare {
            BareVerdict::Ok => Parentheses::Optional,
            BareVerdict::Refused => Parentheses::Needed,
        },
        parameters: words
            .map(|words| words.parameters.clone())
            .unwrap_or_default(),
        sentence: words.and_then(|words| words.sentence.clone()),
        written: words.and_then(|words| words.written.clone()),
        docs: docs::gather_docs_links(&measured.name),
    }
}

/// The engine the counts were measured on, without the build note: `SingleStore 10.10`.
pub fn measured_on() -> &'static str {
    let engine = catalogue().engine.as_str();
    engine.split(" (").next().unwrap_or(engine)
}

/// Any letter case; also a function the engine refuses, so a diagnostic can say why.
pub fn find_function(name: &str) -> Option<&'static Function> {
    let functions = &catalogue().functions;
    let name = name.to_lowercase();
    functions
        .binary_search_by(|function| function.name.as_str().cmp(&name))
        .ok()
        .map(|index| &functions[index])
}

/// Every function measured, by name.
pub fn list_functions() -> &'static [Function] {
    &catalogue().functions
}

/// What completion offers: every function usable in a query, by name.
pub fn list_offered_functions() -> &'static [Function] {
    &catalogue().offered
}

/// Why a function cannot be used in a query; `None` when it can.
pub fn describe_refusal(function: &Function) -> Option<String> {
    let name = &function.name;
    match function.availability {
        Availability::Anywhere => None,
        Availability::ProceduresOnly => Some(format!(
            "`{name}` only works inside a stored procedure on SingleStore."
        )),
        Availability::NotSupported => {
            let what = match function.kind {
                FunctionKind::Window => "window function",
                FunctionKind::Aggregate | FunctionKind::AggregateOrWindow => {
                    "aggregate function"
                }
                _ => "function",
            };
            Some(format!("SingleStore does not support the {what} `{name}`."))
        }
    }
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

    fn is_refused(&self, count: usize) -> bool {
        self.refused_counts.contains(&count)
    }
}

/// A count is called wrong only when the engine refused it for its number with every kind
/// of argument; a count that was not tried is wrong only when every tried count on its
/// side was.
pub fn check_call(function: &Function, argument_count: usize) -> CallCheck {
    let mut accepted: Vec<usize> = function
        .counts
        .iter()
        .chain(&function.window_counts)
        .copied()
        .collect();
    accepted.sort_unstable();
    let (Some(least), Some(most)) = (accepted.first(), accepted.last()) else {
        return CallCheck::Fits;
    };
    let refused_below = COUNTS_TRIED
        .iter()
        .filter(|count| *count < least)
        .all(|count| function.is_refused(*count));
    let refused_above = *most < ANY_NUMBER
        && COUNTS_TRIED
            .iter()
            .filter(|count| *count > most)
            .all(|count| function.is_refused(*count));
    if argument_count < *least && refused_below {
        CallCheck::TooFew { least: *least }
    } else if argument_count > *most && refused_above {
        CallCheck::TooMany { most: *most }
    } else if function.is_refused(argument_count) {
        CallCheck::NotThisCount
    } else {
        CallCheck::Fits
    }
}

/// The first line of signature help: `date_format(date, format)`, `coalesce(value, …)`,
/// `row_number() over (…)`, `timestampdiff(unit, start, end)`.
pub fn describe_signature(function: &Function) -> String {
    if let Some(written) = &function.written {
        return written.replace(['{', '}'], "");
    }
    if function.kind == FunctionKind::SpecialForm
        || (function.parentheses == Parentheses::Optional && function.most_count() == 0)
    {
        return function.name.clone();
    }
    let parameters = describe_parameters(function);
    match (function.kind, function.window_order) {
        (FunctionKind::Window, WindowOrder::Allowed) => {
            format!("{}({parameters}) over (…)", function.name)
        }
        (FunctionKind::Window, WindowOrder::Refused) => {
            format!("{}({parameters}) over (partition by …)", function.name)
        }
        _ => format!("{}({parameters})", function.name),
    }
}

/// Named parameters past the least count are optional; counts past the names show `…`.
fn describe_parameters(function: &Function) -> String {
    let least = function.least_count();
    let names = name_parameters(function);
    if function.takes_any_number() {
        return format!("{}, …", names.join(", "));
    }
    let least = least.min(names.len());
    let mut text = names[..least].join(", ");
    let mut optional: Vec<&str> = names[least..].iter().map(String::as_str).collect();
    if names.len() < function.most_count() {
        optional.push("…");
    }
    for name in optional {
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

/// What completion inserts: `count($1)`, `rank() over ($1)`, `date_format($1, $2)`,
/// `timestampdiff($1, $2, $3)`.
pub fn prepare_snippet(function: &Function) -> String {
    if let Some(written) = &function.written {
        return number_written_places(written);
    }
    if function.kind == FunctionKind::Window {
        return prepare_window_snippet(function)
            .unwrap_or_else(|| function.name.clone());
    }
    if function.kind == FunctionKind::SpecialForm
        || function.parentheses == Parentheses::Optional
    {
        return function.name.clone();
    }
    write_call_snippet(function, &function.counts).0
}

/// The call over a window, for a function that has one: `sum($1) over ($2)`,
/// `median($1) over (partition by $2)`.
pub fn prepare_window_snippet(function: &Function) -> Option<String> {
    if function.written.is_some()
        || !matches!(
            function.kind,
            FunctionKind::Window | FunctionKind::AggregateOrWindow
        )
    {
        return None;
    }
    let (call, places) = write_call_snippet(function, &function.window_counts);
    let next = places + 1;
    Some(match function.window_order {
        WindowOrder::Allowed => format!("{call} over (${next})"),
        WindowOrder::Refused => format!("{call} over (partition by ${next})"),
    })
}

/// The call with a place for each argument the least count needs, at least one when any
/// argument is accepted.
fn write_call_snippet(function: &Function, counts: &[usize]) -> (String, usize) {
    let least = counts.first().copied().unwrap_or(0);
    let most = counts.last().copied().unwrap_or(0);
    let places = match (least, most) {
        (0, 0) => 0,
        (0, _) => 1,
        (least, _) => least,
    };
    let arguments: Vec<String> =
        (1..=places).map(|place| format!("${place}")).collect();
    (
        format!("{}({})", function.name, arguments.join(", ")),
        places,
    )
}

/// `date_add({date}, interval {amount} {unit})` becomes `date_add($1, interval $2 $3)`.
fn number_written_places(written: &str) -> String {
    let mut snippet = String::new();
    let mut place = 0;
    let mut rest = written;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        place += 1;
        snippet.push_str(&rest[..open]);
        snippet.push_str(&format!("${place}"));
        rest = &rest[open + close + 1..];
    }
    snippet.push_str(rest);
    snippet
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
    match describe_how_many(function).as_str() {
        "" => String::new(),
        how_many => format!("Takes {how_many} (measured on {}).", measured_on()),
    }
}

/// How many arguments the usual form takes, as a phrase: `2 arguments`, `2 or 3
/// arguments`, `1 or more arguments`, `an even number of arguments`, `no arguments`;
/// empty when no count was measured.
pub fn describe_how_many(function: &Function) -> String {
    let counts = function.usual_counts();
    let only_even = counts.iter().all(|count| count % 2 == 0)
        && COUNTS_TRIED
            .into_iter()
            .filter(|count| count % 2 == 1 && *count < function.most_count())
            .all(|count| function.is_refused(count));
    match counts {
        [] => String::new(),
        [0] => "no arguments".to_string(),
        [1] => "1 argument".to_string(),
        [only] => format!("{only} arguments"),
        _ if only_even => "an even number of arguments".to_string(),
        [0, ..] if function.takes_any_number() => "any number of arguments".to_string(),
        _ if function.takes_any_number() => format!("{} or more arguments", counts[0]),
        _ => {
            let (last, others) = counts.split_last().expect("two or more counts");
            let others: Vec<String> = others.iter().map(usize::to_string).collect();
            format!("{} or {last} arguments", others.join(", "))
        }
    }
}
