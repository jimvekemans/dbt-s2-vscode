//! The pure half of the catalogue generator: which statements to send for one name, and
//! what the engine's answers say about it. A caller sends the statements (each an
//! `explain`, nothing is executed) and hands the answers back.

use serde::{Deserialize, Serialize};

/// The argument counts tried; between 12 and 40 nothing is known.
pub const COUNTS_TRIED: [usize; 10] = [0, 1, 2, 3, 4, 5, 6, 8, 12, 40];

/// What the engine said about one name. Mirrors one line of `data/measured.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasuredFunction {
    /// Lower case.
    pub name: String,
    pub kind: MeasuredKind,
    /// Argument counts accepted in a plain call.
    pub plain: Vec<usize>,
    /// Argument counts accepted with `over (…)`.
    pub over: Vec<usize>,
    /// The plan of a call over a column groups rows.
    pub aggregate: bool,
    /// Accepted without parentheses.
    pub bare: bool,
    /// Counts refused with NULL arguments that other probes saw accepted with literal
    /// arguments, such as `now(6)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_accepted: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MeasuredKind {
    Function,
    /// The engine knows the word, but no call with NULL arguments parses.
    Special,
    /// Not a function of the engine.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProbeForm {
    Plain(usize),
    Over(usize),
    Bare,
    /// The plan of a call over a column, the other arguments filled with one constant.
    Plan {
        count: usize,
        filler: Filler,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filler {
    Null,
    One,
    Half,
    Text,
}

impl Filler {
    pub const ALL: [Filler; 4] =
        [Filler::Null, Filler::One, Filler::Half, Filler::Text];

    fn sql(self) -> &'static str {
        match self {
            Filler::Null => "null",
            Filler::One => "1",
            Filler::Half => "0.5",
            Filler::Text => "'a'",
        }
    }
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

/// Every statement for one name. The plan probes are planned for every count; only
/// those of the smallest accepted count above 0 are read.
pub fn plan_probes(name: &str) -> Vec<Probe> {
    let mut probes = Vec::new();
    for count in COUNTS_TRIED {
        let arguments = repeat_argument("null", count);
        probes.push(Probe {
            form: ProbeForm::Plain(count),
            statement: format!("explain select ({name}({arguments})) is null"),
        });
        probes.push(Probe {
            form: ProbeForm::Over(count),
            statement: format!(
                "explain select ({name}({arguments}) over (order by x)) is null \
                 from (select 1 as x) t"
            ),
        });
    }
    probes.push(Probe {
        form: ProbeForm::Bare,
        statement: format!("explain select ({name}) is null"),
    });
    for count in COUNTS_TRIED.into_iter().filter(|count| *count > 0) {
        for filler in Filler::ALL {
            let others = repeat_argument(filler.sql(), count - 1);
            let arguments = match others.is_empty() {
                true => "x".to_string(),
                false => format!("x, {others}"),
            };
            probes.push(Probe {
                form: ProbeForm::Plan { count, filler },
                statement: format!(
                    "explain select {name}({arguments}) \
                     from (select 1 as x union all select 2) t"
                ),
            });
        }
    }
    probes
}

fn repeat_argument(argument: &str, count: usize) -> String {
    vec![argument; count].join(", ")
}

/// A form without an outcome counts as refused.
pub fn read_probe_outcomes(name: &str, outcomes: &[ProbeOutcome]) -> MeasuredFunction {
    let verdict_of = |form: ProbeForm| {
        outcomes
            .iter()
            .find(|outcome| outcome.form == form)
            .map_or(Verdict::Missing, |outcome| judge_answer(&outcome.answer))
    };
    let accepted_counts = |form: fn(usize) -> ProbeForm| -> Vec<usize> {
        COUNTS_TRIED
            .into_iter()
            .filter(|count| verdict_of(form(*count)).is_accepted())
            .collect()
    };
    let plain = accepted_counts(ProbeForm::Plain);
    let over = accepted_counts(ProbeForm::Over);
    let bare = verdict_of(ProbeForm::Bare) == Verdict::Ok;
    let undefined = COUNTS_TRIED
        .into_iter()
        .all(|count| verdict_of(ProbeForm::Plain(count)) == Verdict::Undefined);
    let kind = if undefined && over.is_empty() && !bare {
        MeasuredKind::Unknown
    } else if !plain.is_empty() || !over.is_empty() || bare {
        MeasuredKind::Function
    } else {
        MeasuredKind::Special
    };
    let aggregate = match (kind, plain.iter().find(|count| **count > 0)) {
        (MeasuredKind::Function, Some(count)) => {
            Filler::ALL.into_iter().any(|filler| {
                let form = ProbeForm::Plan {
                    count: *count,
                    filler,
                };
                outcomes
                    .iter()
                    .filter(|outcome| outcome.form == form)
                    .any(|outcome| shows_grouping(&outcome.answer))
            })
        }
        _ => false,
    };
    MeasuredFunction {
        name: name.to_lowercase(),
        kind,
        plain,
        over,
        aggregate,
        bare,
        also_accepted: Vec::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Ok,
    Syntax,
    Undefined,
    WrongCount,
    NotAllowed,
    /// Any other error: the name and the count were accepted, something else was not.
    Other,
    Missing,
}

impl Verdict {
    fn is_accepted(self) -> bool {
        matches!(self, Verdict::Ok | Verdict::Other)
    }
}

fn judge_answer(answer: &EngineAnswer) -> Verdict {
    match answer {
        EngineAnswer::Accepted { .. } => Verdict::Ok,
        EngineAnswer::Refused { code: 1064, .. } => Verdict::Syntax,
        EngineAnswer::Refused { code: 1128, .. } => Verdict::Undefined,
        EngineAnswer::Refused { code: 1582, .. } => Verdict::WrongCount,
        EngineAnswer::Refused {
            code: 1716,
            message,
        } if message.starts_with("Operation") => Verdict::NotAllowed,
        EngineAnswer::Refused { .. } => Verdict::Other,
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
