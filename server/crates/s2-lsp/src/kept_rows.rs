//! The rows of the queries that ran, kept per query so that a shortened cell can be read
//! whole. A newer run of a query replaces its own rows only; all rows together stay
//! under a size, and past it the rows of the query that finished longest ago go first.

use std::sync::{Arc, Mutex};

use s2_warehouse::QueryResult;

use crate::query_lanes::QueryToken;

/// All rows kept together, over every query.
pub const KEPT_ROWS_BYTES: usize = 128 * 1024 * 1024;

/// The rows of a statement, and the query that sent it.
pub struct KeptResult {
    pub query: QueryToken,
    pub result_id: u32,
    pub result: QueryResult,
}

/// The rows of the last run of each query: one preview, or every statement of a run.
#[derive(Default)]
pub struct KeptResults {
    results: Vec<KeptResult>,
    /// The queries that ended, and kept rows, the one that ended first at the front.
    finished: Vec<QueryToken>,
}

impl KeptResults {
    /// Only this one stays of its query: a newer run replaces what that query kept.
    pub fn keep_alone(&mut self, kept: KeptResult) {
        self.forget_query(&kept.query);
        self.keep_with_run(kept);
    }

    /// Stays beside the others of its query's run.
    pub fn keep_with_run(&mut self, kept: KeptResult) {
        self.finished.retain(|query| *query != kept.query);
        self.results.push(kept);
        self.trim();
    }

    /// The query ended: its rows may go when later rows need the room.
    pub fn finish_query(&mut self, query: &QueryToken) {
        let kept_rows = self.results.iter().any(|kept| kept.query == *query);
        if kept_rows && !self.finished.contains(query) {
            self.finished.push(query.clone());
        }
    }

    pub fn forget_query(&mut self, query: &QueryToken) {
        self.results.retain(|kept| kept.query != *query);
        self.finished.retain(|finished| finished != query);
    }

    pub fn find(&self, result_id: u32) -> Option<&KeptResult> {
        self.results.iter().find(|kept| kept.result_id == result_id)
    }

    /// What one query holds: a run keeps its own rows under its own size.
    pub fn held_bytes(&self, query: &QueryToken) -> usize {
        self.results
            .iter()
            .filter(|kept| kept.query == *query)
            .map(|kept| kept.result.bytes)
            .sum()
    }

    fn total_bytes(&self) -> usize {
        self.results.iter().map(|kept| kept.result.bytes).sum()
    }

    /// Past the size, the finished queries go, the oldest first, until the rows fit. A
    /// query that still runs keeps what it has.
    fn trim(&mut self) {
        while self.total_bytes() > KEPT_ROWS_BYTES && !self.finished.is_empty() {
            let oldest = self.finished.remove(0);
            self.results.retain(|kept| kept.query != oldest);
        }
    }
}

pub type KeptSlot = Arc<Mutex<KeptResults>>;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use arrow::datatypes::Schema;
    use s2_warehouse::StoppedBy;

    use super::*;

    fn kept(query: &str, result_id: u32, mebibytes: usize) -> KeptResult {
        KeptResult {
            query: QueryToken::new(query),
            result_id,
            result: QueryResult {
                schema: Arc::new(Schema::empty()),
                batches: Vec::new(),
                rows: 0,
                bytes: mebibytes * 1024 * 1024,
                stopped_by: StoppedBy::EndOfResult,
                elapsed: Duration::ZERO,
            },
        }
    }

    fn ids(rows: &KeptResults) -> Vec<u32> {
        (1..=9)
            .filter(|id| rows.find(*id).is_some())
            .collect::<Vec<_>>()
    }

    #[test]
    fn a_newer_run_replaces_only_its_own_queries_rows() {
        let mut rows = KeptResults::default();
        rows.keep_alone(kept("a", 1, 1));
        rows.keep_alone(kept("b", 2, 1));
        rows.keep_alone(kept("a", 3, 1));
        assert_eq!(ids(&rows), [2, 3], "the rows of b stay");
    }

    #[test]
    fn a_run_holds_its_statements_beside_each_other_and_counts_them() {
        let mut rows = KeptResults::default();
        rows.keep_with_run(kept("a", 1, 3));
        rows.keep_with_run(kept("a", 2, 4));
        rows.keep_with_run(kept("b", 3, 20));
        assert_eq!(ids(&rows), [1, 2, 3]);
        assert_eq!(rows.held_bytes(&QueryToken::new("a")), 7 * 1024 * 1024);
    }

    #[test]
    fn a_query_forgets_its_rows_when_asked() {
        let mut rows = KeptResults::default();
        rows.keep_with_run(kept("a", 1, 1));
        rows.keep_with_run(kept("a", 2, 1));
        rows.keep_with_run(kept("b", 3, 1));
        rows.forget_query(&QueryToken::new("a"));
        assert_eq!(ids(&rows), [3]);
    }

    #[test]
    fn past_the_size_the_query_that_finished_first_goes_first() {
        let mut rows = KeptResults::default();
        for (query, id, mebibytes) in [("a", 1, 50), ("b", 2, 50), ("c", 3, 20)] {
            rows.keep_alone(kept(query, id, mebibytes));
        }
        rows.finish_query(&QueryToken::new("b"));
        rows.finish_query(&QueryToken::new("a"));
        assert_eq!(ids(&rows), [1, 2, 3], "120 MiB: all fit");
        rows.keep_alone(kept("d", 4, 20));
        assert_eq!(
            ids(&rows),
            [1, 3, 4],
            "b finished first and goes; c still runs"
        );
        rows.keep_alone(kept("d", 5, 20));
        assert_eq!(ids(&rows), [1, 3, 5], "d's newer rows replace its own");
    }

    #[test]
    fn a_query_that_still_runs_is_never_dropped_for_size() {
        let mut rows = KeptResults::default();
        for id in 1..=3 {
            rows.keep_with_run(kept("a", id, 60));
        }
        assert_eq!(ids(&rows), [1, 2, 3], "180 MiB of one query that runs");
        rows.finish_query(&QueryToken::new("a"));
        assert_eq!(ids(&rows), [1, 2, 3], "nothing needs the room yet");
        rows.keep_alone(kept("b", 4, 1));
        assert_eq!(ids(&rows), [4], "a is the oldest finished, and goes");
    }

    #[test]
    fn a_query_that_kept_nothing_is_not_remembered_as_finished() {
        let mut rows = KeptResults::default();
        rows.finish_query(&QueryToken::new("a"));
        rows.keep_alone(kept("a", 1, 1));
        assert!(rows.finished.is_empty(), "it runs again");
    }
}
