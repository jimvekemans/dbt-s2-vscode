//! The pure half of the catalogue generator: which statements to send for one name, and
//! what the engine's answers say about it. A caller sends the statements (each an
//! `explain`, nothing is executed) and hands the answers back.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The argument counts tried; between 12 and 40 nothing is known.
pub const COUNTS_TRIED: [usize; 10] = [0, 1, 2, 3, 4, 5, 6, 8, 12, 40];

/// Two rows with a number and a time, for the plan that shows grouping.
const TWO_ROWS: &str = "(select 1 as x, '2024-01-01 00:00:00' :> datetime as ts \
                        union all select 2, '2024-01-02 00:00:00' :> datetime) t";
/// The smallest accepted counts whose plan is read.
const PLANS_READ: usize = 3;

/// What the engine said about one name. Mirrors one line of `data/measured.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasuredFunction {
    /// Lower case.
    pub name: String,
    pub plain: BTreeMap<usize, Verdict>,
    pub over_ordered: BTreeMap<usize, Verdict>,
    pub over_partitioned: BTreeMap<usize, Verdict>,
    pub bare: BareVerdict,
    /// The plan of a call over two rows groups them.
    #[serde(default)]
    pub aggregate: bool,
    /// The engine's own sentences, each after the place it was asked in: `plain: Feature …`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_supported: Vec<String>,
}

/// One argument count in one place, settled over every kind of argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Accepted with at least one kind of argument.
    Ok,
    /// Refused for the number of arguments with every kind: wrong for sure.
    Count,
    /// Refused at an argument itself: the count may fit another kind of argument.
    Kind,
    /// Read, but not in this place (a window function without `over`).
    Form,
    Unsupported,
    Undefined,
    /// Refused at the name.
    Syntax,
    Unclear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BareVerdict {
    Ok,
    Refused,
}

/// Where a call was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Plain,
    OverOrdered,
    OverPartitioned,
}

impl Place {
    pub const ALL: [Place; 3] =
        [Place::Plain, Place::OverOrdered, Place::OverPartitioned];

    /// As `not_supported` names it.
    pub fn key(self) -> &'static str {
        match self {
            Place::Plain => "plain",
            Place::OverOrdered => "over_ordered",
            Place::OverPartitioned => "over_partitioned",
        }
    }

    fn write_statement(self, call: &str) -> String {
        match self {
            Place::Plain => format!("explain select ({call}) is null"),
            Place::OverOrdered => format!(
                "explain select ({call} over (order by x)) is null from (select 1 as x) t"
            ),
            Place::OverPartitioned => format!(
                "explain select ({call} over (partition by x)) is null \
                 from (select 1 as x) t"
            ),
        }
    }
}

impl MeasuredFunction {
    pub fn verdicts(&self, place: Place) -> &BTreeMap<usize, Verdict> {
        match place {
            Place::Plain => &self.plain,
            Place::OverOrdered => &self.over_ordered,
            Place::OverPartitioned => &self.over_partitioned,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filler {
    Null,
    One,
    Six,
    Half,
    Text,
    /// The time column of the two rows.
    Time,
}

impl Filler {
    /// What every count is asked with; a count of 0 only once.
    pub const CALLS: [Filler; 4] =
        [Filler::Null, Filler::One, Filler::Six, Filler::Text];
    pub const PLANS: [Filler; 5] = [
        Filler::Null,
        Filler::One,
        Filler::Half,
        Filler::Text,
        Filler::Time,
    ];

    fn sql(self) -> &'static str {
        match self {
            Filler::Null => "null",
            Filler::One => "1",
            Filler::Six => "6",
            Filler::Half => "0.5",
            Filler::Text => "'a'",
            Filler::Time => "ts",
        }
    }

    pub fn for_count(count: usize) -> &'static [Filler] {
        match count {
            0 => &Filler::CALLS[..1],
            _ => &Filler::CALLS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProbeForm {
    Call {
        place: Place,
        count: usize,
        filler: Filler,
    },
    Bare,
    /// The plan of a call over the two rows: the first argument `x`, the others filled.
    Plan {
        count: usize,
        filler: Filler,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub form: ProbeForm,
    pub statement: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineAnswer {
    /// The lines of the plan the `explain` printed.
    Accepted {
        plan: Vec<String>,
    },
    Refused {
        code: u32,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub form: ProbeForm,
    pub answer: EngineAnswer,
}

fn write_call(name: &str, count: usize, filler: Filler) -> String {
    format!("{name}({})", vec![filler.sql(); count].join(", "))
}

pub fn write_probe(name: &str, form: ProbeForm) -> Probe {
    let statement = match form {
        ProbeForm::Call {
            place,
            count,
            filler,
        } => place.write_statement(&write_call(name, count, filler)),
        ProbeForm::Bare => format!("explain select ({name}) is null"),
        ProbeForm::Plan { count, filler } => {
            let mut arguments = vec!["x"];
            arguments.extend(vec![filler.sql(); count.saturating_sub(1)]);
            format!(
                "explain select {name}({}) from {TWO_ROWS}",
                arguments.join(", ")
            )
        }
    };
    Probe { form, statement }
}

/// Every statement for one name. Plans are asked for every count; only those of the
/// smallest accepted counts are read.
pub fn plan_probes(name: &str) -> Vec<Probe> {
    let mut forms = Vec::new();
    for place in Place::ALL {
        for count in COUNTS_TRIED {
            for filler in Filler::for_count(count) {
                forms.push(ProbeForm::Call {
                    place,
                    count,
                    filler: *filler,
                });
            }
        }
    }
    forms.push(ProbeForm::Bare);
    for count in COUNTS_TRIED.into_iter().filter(|count| *count > 0) {
        for filler in Filler::PLANS {
            forms.push(ProbeForm::Plan { count, filler });
        }
    }
    forms
        .into_iter()
        .map(|form| write_probe(name, form))
        .collect()
}

/// A count asked with no outcome at all is `unclear`.
pub fn read_probe_outcomes(name: &str, outcomes: &[ProbeOutcome]) -> MeasuredFunction {
    let find_answer = |form: ProbeForm| {
        outcomes
            .iter()
            .find(|outcome| outcome.form == form)
            .map(|outcome| &outcome.answer)
    };
    let mut not_supported = Vec::new();
    let mut settle_place = |place: Place| -> BTreeMap<usize, Verdict> {
        let mut settled = BTreeMap::new();
        for count in COUNTS_TRIED {
            let mut verdicts = Vec::new();
            for filler in Filler::for_count(count) {
                let form = ProbeForm::Call {
                    place,
                    count,
                    filler: *filler,
                };
                let Some(answer) = find_answer(form) else {
                    continue;
                };
                let call = write_call(name, count, *filler);
                let verdict =
                    classify_answer(answer, &place.write_statement(&call), &call);
                if let (
                    RawVerdict::Unsupported,
                    EngineAnswer::Refused { message, .. },
                ) = (verdict, answer)
                {
                    not_supported.push(format!("{}: {message}", place.key()));
                }
                verdicts.push(verdict);
            }
            settled.insert(count, settle_verdicts(&verdicts));
        }
        settled
    };
    let plain = settle_place(Place::Plain);
    let over_ordered = settle_place(Place::OverOrdered);
    let over_partitioned = settle_place(Place::OverPartitioned);
    not_supported.sort();
    not_supported.dedup();
    let bare = match find_answer(ProbeForm::Bare) {
        Some(EngineAnswer::Accepted { .. }) => BareVerdict::Ok,
        _ => BareVerdict::Refused,
    };
    let planned: Vec<usize> = plain
        .iter()
        .filter(|(count, verdict)| **count > 0 && **verdict == Verdict::Ok)
        .map(|(count, _)| *count)
        .take(PLANS_READ)
        .collect();
    let aggregate = outcomes.iter().any(|outcome| match outcome.form {
        ProbeForm::Plan { count, .. } => {
            planned.contains(&count) && shows_grouping(&outcome.answer)
        }
        _ => false,
    });
    MeasuredFunction {
        name: name.to_lowercase(),
        plain,
        over_ordered,
        over_partitioned,
        bare,
        aggregate,
        not_supported,
    }
}

/// One answer, before the kinds of argument are settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawVerdict {
    Ok,
    /// The call was understood; the engine objects to an argument's type or value.
    Typed,
    Count,
    Kind,
    Form,
    Unsupported,
    Undefined,
    Syntax,
}

fn classify_answer(answer: &EngineAnswer, statement: &str, call: &str) -> RawVerdict {
    let (code, message) = match answer {
        EngineAnswer::Accepted { .. } => return RawVerdict::Ok,
        EngineAnswer::Refused { code, message } => (*code, message.as_str()),
    };
    let lowered = message.to_lowercase();
    let speaks_of_count = ["number of parameters", "parameter count", "even number"]
        .iter()
        .any(|words| lowered.contains(words));
    match code {
        1582 | 1149 => return RawVerdict::Count,
        _ if speaks_of_count => return RawVerdict::Count,
        1706 if lowered.contains("group by list") => return RawVerdict::Typed,
        1706 => return RawVerdict::Unsupported,
        1716 if message.starts_with("Operation") => return RawVerdict::Unsupported,
        1128 | 1305 | 1054 => return RawVerdict::Undefined,
        1064 => {}
        _ => return RawVerdict::Typed,
    }
    let Some(near) = find_near_text(message) else {
        return RawVerdict::Syntax;
    };
    let Some(start) = statement.find(call) else {
        return RawVerdict::Syntax;
    };
    let end = start + call.len();
    let at = match statement.ends_with(near) {
        true => Some(statement.len() - near.len()),
        false => statement[start..].find(near).map(|offset| start + offset),
    };
    let Some(at) = at else {
        return RawVerdict::Syntax;
    };
    let open = start + call.find('(').unwrap_or(0);
    if at >= end {
        RawVerdict::Form
    } else if at <= open {
        RawVerdict::Syntax
    } else if statement[at..].starts_with([',', ')']) {
        RawVerdict::Count
    } else {
        RawVerdict::Kind
    }
}

/// The text after `near '` up to the closing `' at line N` at the end of the message.
fn find_near_text(message: &str) -> Option<&str> {
    let begin = message.find("near '")? + "near '".len();
    let close = message.rfind("' at line ")?;
    let line = &message[close + "' at line ".len()..];
    let is_line = !line.is_empty() && line.chars().all(|c| c.is_ascii_digit());
    (is_line && close >= begin).then(|| &message[begin..close])
}

fn settle_verdicts(verdicts: &[RawVerdict]) -> Verdict {
    if verdicts.is_empty() {
        return Verdict::Unclear;
    }
    let has = |wanted: RawVerdict| verdicts.contains(&wanted);
    let only = |wanted: RawVerdict| verdicts.iter().all(|verdict| *verdict == wanted);
    if has(RawVerdict::Ok) || has(RawVerdict::Typed) {
        return Verdict::Ok;
    }
    let single = [
        (RawVerdict::Count, Verdict::Count),
        (RawVerdict::Unsupported, Verdict::Unsupported),
        (RawVerdict::Form, Verdict::Form),
        (RawVerdict::Undefined, Verdict::Undefined),
        (RawVerdict::Syntax, Verdict::Syntax),
        (RawVerdict::Kind, Verdict::Kind),
    ];
    if let Some((_, verdict)) = single.iter().find(|(raw, _)| only(*raw)) {
        return *verdict;
    }
    if verdicts
        .iter()
        .all(|verdict| matches!(verdict, RawVerdict::Count | RawVerdict::Kind))
    {
        Verdict::Kind
    } else if has(RawVerdict::Unsupported) {
        Verdict::Unsupported
    } else {
        Verdict::Unclear
    }
}

fn shows_grouping(answer: &EngineAnswer) -> bool {
    const GROUPING: [&str; 4] = [
        "Aggregate",
        "HashGroupBy",
        "StreamingGroupBy",
        "ShuffleGroupBy",
    ];
    let EngineAnswer::Accepted { plan } = answer else {
        return false;
    };
    plan.iter().any(|line| {
        let line = line.trim_start();
        GROUPING.iter().any(|word| {
            line.strip_prefix(word).is_some_and(|rest| {
                !rest.starts_with(|next: char| next.is_alphanumeric() || next == '_')
            })
        })
    })
}
