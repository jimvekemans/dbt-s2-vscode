//! What a sweep counts per kind of request, and the percentiles of how long they took.

use std::collections::BTreeMap;
use std::time::Duration;

use lsp_server::{ErrorCode, ResponseError};
use serde_json::Value;

/// Every request the server advertises, in the order of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Hover,
    Completion,
    CompletionResolve,
    SignatureHelp,
    Definition,
    References,
    Highlights,
    DocumentSymbols,
    WorkspaceSymbols,
    CodeLens,
    CodeActions,
    InlayHints,
    DocumentLinks,
    SemanticTokens,
    FoldingRanges,
    SelectionRanges,
    PrepareRename,
    CallHierarchy,
    IncomingCalls,
    OutgoingCalls,
    Diagnostics,
}

impl Kind {
    pub const ALL: [Kind; 21] = [
        Kind::Hover,
        Kind::Completion,
        Kind::CompletionResolve,
        Kind::SignatureHelp,
        Kind::Definition,
        Kind::References,
        Kind::Highlights,
        Kind::DocumentSymbols,
        Kind::WorkspaceSymbols,
        Kind::CodeLens,
        Kind::CodeActions,
        Kind::InlayHints,
        Kind::DocumentLinks,
        Kind::SemanticTokens,
        Kind::FoldingRanges,
        Kind::SelectionRanges,
        Kind::PrepareRename,
        Kind::CallHierarchy,
        Kind::IncomingCalls,
        Kind::OutgoingCalls,
        Kind::Diagnostics,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Hover => "hover",
            Kind::Completion => "completion",
            Kind::CompletionResolve => "completion resolve",
            Kind::SignatureHelp => "signature help",
            Kind::Definition => "definition",
            Kind::References => "references",
            Kind::Highlights => "document highlights",
            Kind::DocumentSymbols => "document symbols",
            Kind::WorkspaceSymbols => "workspace symbols",
            Kind::CodeLens => "code lens",
            Kind::CodeActions => "code actions",
            Kind::InlayHints => "inlay hints",
            Kind::DocumentLinks => "document links",
            Kind::SemanticTokens => "semantic tokens",
            Kind::FoldingRanges => "folding ranges",
            Kind::SelectionRanges => "selection ranges",
            Kind::PrepareRename => "prepare rename",
            Kind::CallHierarchy => "call hierarchy",
            Kind::IncomingCalls => "incoming calls",
            Kind::OutgoingCalls => "outgoing calls",
            Kind::Diagnostics => "diagnostics",
        }
    }
}

/// What came of one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// An answer with something in it.
    Answered,
    /// An answer with nothing in it: null, an empty list, an empty card.
    Empty,
    /// The server's plain no: a refusal with a sentence for the user, as for a place
    /// with no name to rename.
    Refused,
    Error,
    /// A panic was caught while it ran, or the server called it an unexpected failure.
    Panic,
    /// No answer in time.
    Timeout,
}

/// One row of the table. Every request sent ends in exactly one of the six counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub sent: u64,
    pub answered: u64,
    pub empty: u64,
    pub refused: u64,
    pub errors: u64,
    pub panics: u64,
    pub timeouts: u64,
    /// Of every request that was answered, errors and panics included.
    pub times: Vec<Duration>,
}

impl Tally {
    pub fn record(&mut self, outcome: Outcome, took: Duration) {
        self.sent += 1;
        match outcome {
            Outcome::Answered => self.answered += 1,
            Outcome::Empty => self.empty += 1,
            Outcome::Refused => self.refused += 1,
            Outcome::Error => self.errors += 1,
            Outcome::Panic => self.panics += 1,
            Outcome::Timeout => {
                self.timeouts += 1;
                return;
            }
        }
        self.times.push(took);
    }

    pub fn add(&mut self, other: &Tally) {
        self.sent += other.sent;
        self.answered += other.answered;
        self.empty += other.empty;
        self.refused += other.refused;
        self.errors += other.errors;
        self.panics += other.panics;
        self.timeouts += other.timeouts;
        self.times.extend_from_slice(&other.times);
    }

    pub fn find_median(&self) -> Duration {
        find_percentile(&self.times, 50)
    }

    pub fn find_p95(&self) -> Duration {
        find_percentile(&self.times, 95)
    }

    pub fn find_slowest(&self) -> Duration {
        self.times.iter().copied().max().unwrap_or_default()
    }
}

/// A row per kind, those never sent included.
#[derive(Debug, Clone, Default)]
pub struct Tallies {
    by_kind: BTreeMap<Kind, Tally>,
}

impl Tallies {
    pub fn record(&mut self, kind: Kind, outcome: Outcome, took: Duration) {
        self.by_kind.entry(kind).or_default().record(outcome, took);
    }

    pub fn find(&self, kind: Kind) -> Tally {
        self.by_kind.get(&kind).cloned().unwrap_or_default()
    }

    pub fn find_total(&self) -> Tally {
        let mut total = Tally::default();
        for tally in self.by_kind.values() {
            total.add(tally);
        }
        total
    }
}

/// The nearest rank: the smallest value that at least `percent` of the values do not
/// exceed. Zero for no values.
pub fn find_percentile(times: &[Duration], percent: usize) -> Duration {
    if times.is_empty() {
        return Duration::ZERO;
    }
    let mut sorted = times.to_vec();
    sorted.sort();
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

/// `panics` is how many panics were caught while the request ran.
pub fn classify(reply: &Result<Value, ResponseError>, panics: u64) -> Outcome {
    match reply {
        _ if panics > 0 => Outcome::Panic,
        Err(error) if error.code == ErrorCode::InternalError as i32 => Outcome::Panic,
        Err(error) if error.code == ErrorCode::RequestFailed as i32 => Outcome::Refused,
        Err(_) => Outcome::Error,
        Ok(value) if is_empty(value) => Outcome::Empty,
        Ok(_) => Outcome::Answered,
    }
}

/// Nothing to show: null, empty text, a list or an object of such. A number is a
/// place, a count or an id: something. A flag alone says nothing.
pub fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) => true,
        Value::Number(_) => false,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.iter().all(is_empty),
        Value::Object(fields) => fields.values().all(is_empty),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn milliseconds(values: impl IntoIterator<Item = u64>) -> Vec<Duration> {
        values.into_iter().map(Duration::from_millis).collect()
    }

    fn refused(code: ErrorCode) -> Result<Value, ResponseError> {
        refused_with(code as i32)
    }

    fn refused_with(code: i32) -> Result<Value, ResponseError> {
        Err(ResponseError {
            code,
            message: "no".to_string(),
            data: None,
        })
    }

    #[test]
    fn percentiles_are_nearest_rank_of_the_sorted_times() {
        let mut times = milliseconds(1..=100);
        times.reverse();
        assert_eq!(find_percentile(&times, 50), Duration::from_millis(50));
        assert_eq!(find_percentile(&times, 95), Duration::from_millis(95));
        assert_eq!(find_percentile(&times, 100), Duration::from_millis(100));
        let few = milliseconds([30, 10, 20]);
        assert_eq!(find_percentile(&few, 50), Duration::from_millis(20));
        assert_eq!(find_percentile(&few, 95), Duration::from_millis(30));
        let one = milliseconds([7]);
        assert_eq!(find_percentile(&one, 50), Duration::from_millis(7));
        assert_eq!(find_percentile(&one, 95), Duration::from_millis(7));
    }

    #[test]
    fn percentiles_of_no_times_are_zero() {
        assert_eq!(find_percentile(&[], 50), Duration::ZERO);
        assert_eq!(Tally::default().find_slowest(), Duration::ZERO);
    }

    #[test]
    fn every_request_ends_in_one_count_and_timeouts_have_no_time() {
        let mut tally = Tally::default();
        let took = Duration::from_millis(4);
        for outcome in [
            Outcome::Answered,
            Outcome::Answered,
            Outcome::Empty,
            Outcome::Refused,
            Outcome::Error,
            Outcome::Panic,
            Outcome::Timeout,
        ] {
            tally.record(outcome, took);
        }
        assert_eq!(tally.sent, 7);
        assert_eq!(
            (
                tally.answered,
                tally.empty,
                tally.refused,
                tally.errors,
                tally.panics,
                tally.timeouts
            ),
            (2, 1, 1, 1, 1, 1)
        );
        assert_eq!(
            tally.sent,
            tally.answered
                + tally.empty
                + tally.refused
                + tally.errors
                + tally.panics
                + tally.timeouts
        );
        assert_eq!(tally.times.len(), 6);
    }

    #[test]
    fn the_total_adds_every_row_and_pools_the_times() {
        let mut tallies = Tallies::default();
        tallies.record(Kind::Hover, Outcome::Answered, Duration::from_millis(10));
        tallies.record(Kind::Hover, Outcome::Empty, Duration::from_millis(30));
        tallies.record(Kind::References, Outcome::Error, Duration::from_millis(20));
        let refusal = Duration::from_millis(20);
        tallies.record(Kind::PrepareRename, Outcome::Refused, refusal);
        assert_eq!(tallies.find(Kind::Hover).sent, 2);
        assert_eq!(tallies.find(Kind::Definition), Tally::default());
        let total = tallies.find_total();
        assert_eq!(
            (
                total.sent,
                total.answered,
                total.empty,
                total.refused,
                total.errors
            ),
            (4, 1, 1, 1, 1)
        );
        assert_eq!(total.find_median(), Duration::from_millis(20));
        assert_eq!(total.find_slowest(), Duration::from_millis(30));
        assert_eq!(tallies.find(Kind::PrepareRename).refused, 1);
    }

    #[test]
    fn a_reply_is_sorted_by_what_it_holds() {
        let card = json!({"contents": {"kind": "markdown", "value": "text"}});
        assert_eq!(classify(&Ok(card), 0), Outcome::Answered);
        let range = json!({"range": {"start": {"line": 0, "character": 0}}});
        assert_eq!(classify(&Ok(range), 0), Outcome::Answered);
        for nothing in [
            json!(null),
            json!([]),
            json!({"isIncomplete": false, "items": []}),
            json!({"resultId": null, "data": []}),
            json!({"contents": "", "range": null}),
        ] {
            assert_eq!(
                classify(&Ok(nothing.clone()), 0),
                Outcome::Empty,
                "{nothing}"
            );
        }
        for code in [
            ErrorCode::InvalidParams,
            ErrorCode::MethodNotFound,
            ErrorCode::ContentModified,
        ] {
            assert_eq!(classify(&refused(code), 0), Outcome::Error, "{code:?}");
        }
    }

    #[test]
    fn a_refusal_with_a_sentence_is_the_servers_plain_no_not_an_error() {
        assert_eq!(
            classify(&refused(ErrorCode::RequestFailed), 0),
            Outcome::Refused
        );
        // The server's code for a file without lineage is this very code.
        let no_lineage = refused_with(s2_lsp::protocol::method::NO_LINEAGE_ERROR);
        assert_eq!(classify(&no_lineage, 0), Outcome::Refused);
        assert_eq!(
            classify(&refused(ErrorCode::RequestFailed), 1),
            Outcome::Panic
        );
    }

    #[test]
    fn an_unexpected_failure_or_a_caught_panic_is_a_panic() {
        assert_eq!(
            classify(&refused(ErrorCode::InternalError), 0),
            Outcome::Panic
        );
        assert_eq!(classify(&Ok(json!([1])), 1), Outcome::Panic);
        assert_eq!(classify(&Ok(json!(null)), 2), Outcome::Panic);
    }

    #[test]
    fn every_kind_has_its_own_name_and_the_list_has_each_kind_once() {
        let mut names: Vec<&str> = Kind::ALL.iter().map(|kind| kind.name()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Kind::ALL.len());
        let mut sorted = Kind::ALL;
        sorted.sort();
        assert_eq!(sorted, Kind::ALL);
    }
}
