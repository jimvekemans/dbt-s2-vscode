//! The token a query is cancelled with, and the clock it runs under. The main thread
//! cancels it, lifts its time limit or sets the limit again; a watcher thread that runs
//! beside each statement stops the statement on the warehouse when the token is
//! cancelled or the limit is reached. The token owns the limit of an interactive query:
//! one clock, in one place, so that a limit changed while the statement runs has no
//! race with the statement reaching the server.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use s2_warehouse::{Channel, TimeLimit, Warehouse};

use crate::locks::lock;

/// When a cancel is sent again while the statement has not ended: a cancel that
/// arrives before the statement reaches the server finds nothing to stop. After the
/// last step, every second.
const CANCEL_BACKOFF: [Duration; 4] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
];
const CANCEL_REPEAT: Duration = Duration::from_secs(1);

/// The wait before the cancel after the `sent`-th one.
fn wait_before_resending(sent: usize) -> Duration {
    CANCEL_BACKOFF
        .get(sent.saturating_sub(1))
        .copied()
        .unwrap_or(CANCEL_REPEAT)
}

/// Whether a query is stopped at its time limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAlive {
    /// Stopped at the limit.
    Off,
    /// No time limit: it ends, or is cancelled, or dbt S2 goes offline.
    On,
}

impl From<bool> for KeepAlive {
    fn from(on: bool) -> KeepAlive {
        match on {
            true => KeepAlive::On,
            false => KeepAlive::Off,
        }
    }
}

/// A time limit as the settings give it: 1 to 600 seconds.
pub fn limit_of_seconds(seconds: u32) -> Duration {
    Duration::from_secs(u64::from(seconds.clamp(1, 600)))
}

/// What a keep alive switch asks of a query's limit: none while on, `seconds` from now
/// when it goes off.
pub fn limit_of_keep_alive(keep_alive: KeepAlive, seconds: u32) -> TimeLimit {
    match keep_alive {
        KeepAlive::On => TimeLimit::Unlimited,
        KeepAlive::Off => TimeLimit::Within(limit_of_seconds(seconds)),
    }
}

/// Set by the main thread; watched while the statement runs.
pub struct CancelToken {
    state: Mutex<TokenState>,
    wake: Condvar,
}

struct TokenState {
    cancelled: bool,
    /// Cancelled because the client closed the query: its rows go too.
    closed: bool,
    finished: bool,
    /// What stops a statement: it is cancelled on the server when it has run this long.
    /// A token that is no query's keeps no limit; what runs under it has its own.
    limit: TimeLimit,
    /// Where the limit counts from: the start of the statement, or the moment the
    /// limit was last set.
    since: Instant,
    /// The limit that stopped the statement.
    timed_out: Option<Duration>,
}

impl TokenState {
    fn new(limit: TimeLimit) -> TokenState {
        TokenState {
            cancelled: false,
            closed: false,
            finished: false,
            limit,
            since: Instant::now(),
            timed_out: None,
        }
    }

    fn is_stopping(&self) -> bool {
        self.cancelled || self.timed_out.is_some()
    }

    /// Until the limit is reached; `None` with no limit.
    fn time_left(&self) -> Option<Duration> {
        let limit = self.limit.within()?;
        Some(limit.saturating_sub(self.since.elapsed()))
    }
}

impl Default for CancelToken {
    /// No time limit of its own.
    fn default() -> CancelToken {
        CancelToken::with_limit(TimeLimit::Unlimited)
    }
}

impl CancelToken {
    /// The token of a query: the statement under it is stopped at `limit`.
    pub fn with_limit(limit: TimeLimit) -> CancelToken {
        CancelToken {
            state: Mutex::new(TokenState::new(limit)),
            wake: Condvar::new(),
        }
    }

    pub fn cancel(&self) {
        lock(&self.state).cancelled = true;
        self.wake.notify_all();
    }

    /// Cancels it for good: the client closed the query.
    pub fn close(&self) {
        let mut state = lock(&self.state);
        state.cancelled = true;
        state.closed = true;
        drop(state);
        self.wake.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        lock(&self.state).cancelled
    }

    pub fn is_closed(&self) -> bool {
        lock(&self.state).closed
    }

    /// The limit that stopped the statement, when it was the limit that did.
    pub fn timed_out(&self) -> Option<Duration> {
        lock(&self.state).timed_out
    }

    /// Lifts the limit, or sets it again so that it counts from now, while the
    /// statement runs.
    pub fn set_limit(&self, limit: TimeLimit) {
        let mut state = lock(&self.state);
        state.limit = limit;
        state.since = Instant::now();
        drop(state);
        self.wake.notify_all();
    }

    pub(crate) fn finish(&self) {
        lock(&self.state).finished = true;
        self.wake.notify_all();
    }

    /// A statement of a check, an explain or a profile: on the interactive channel, with
    /// the time limit of its own that the warehouse enforces.
    pub(crate) fn run_watched<T>(
        &self,
        warehouse: &dyn Warehouse,
        work: impl FnOnce() -> T,
    ) -> T {
        self.run_watched_on(warehouse, Channel::Interactive, work)
    }

    /// Runs `work`, one statement on `channel`, while a second thread cancels it on the
    /// server once the token is cancelled or the statement has run past the limit; the
    /// watch ends however `work` ends, a panic included.
    pub(crate) fn run_watched_on<T>(
        &self,
        warehouse: &dyn Warehouse,
        channel: Channel,
        work: impl FnOnce() -> T,
    ) -> T {
        struct Finish<'a>(&'a CancelToken);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.finish();
            }
        }
        self.start_statement();
        std::thread::scope(|scope| {
            let watcher = scope.spawn(|| self.watch(warehouse, channel));
            let outcome = {
                let _finish = Finish(self);
                work()
            };
            let _ = watcher.join();
            outcome
        })
    }

    /// A run watches one statement after another with the same token, and each has a
    /// limit of its own.
    fn start_statement(&self) {
        let mut state = lock(&self.state);
        state.finished = false;
        state.timed_out = None;
        state.since = Instant::now();
    }

    /// Until the statement ends: once cancelled, or past the limit, cancels it on the
    /// server, again and again.
    fn watch(&self, warehouse: &dyn Warehouse, channel: Channel) {
        let mut state = lock(&self.state);
        let mut sent = 0;
        while !state.finished {
            if state.is_stopping() {
                drop(state);
                let _ = warehouse.cancel_running(channel);
                sent += 1;
                state = lock(&self.state);
                if state.finished {
                    break;
                }
                state = wait(&self.wake, state, wait_before_resending(sent));
                continue;
            }
            state = match state.time_left() {
                Some(left) if left.is_zero() => {
                    state.timed_out = state.limit.within();
                    state
                }
                Some(left) => wait(&self.wake, state, left),
                None => self
                    .wake
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            };
        }
    }
}

fn wait<'a, T>(
    wake: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
) -> MutexGuard<'a, T> {
    wake.wait_timeout(guard, timeout)
        .map(|(guard, _)| guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner().0)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use s2_warehouse::{
        CancelOutcome, Lane, QueryLimits, QueryResult, ReadOnlySql, ResultShape,
        WarehouseError,
    };

    use super::*;

    /// Counts the cancels it is asked to send, and on which channel.
    #[derive(Default)]
    struct CancelCounter {
        cancels: AtomicUsize,
        channels: Mutex<Vec<Channel>>,
    }

    impl CancelCounter {
        fn cancels(&self) -> usize {
            self.cancels.load(Ordering::SeqCst)
        }
    }

    impl Warehouse for CancelCounter {
        fn query(
            &self,
            _statement: &ReadOnlySql,
            _channel: Channel,
            _limits: &QueryLimits,
        ) -> Result<QueryResult, WarehouseError> {
            Err(WarehouseError::Cancelled)
        }

        fn describe(
            &self,
            _statement: &ReadOnlySql,
            _channel: Channel,
        ) -> Result<ResultShape, WarehouseError> {
            Err(WarehouseError::Cancelled)
        }

        fn cancel_running(
            &self,
            channel: Channel,
        ) -> Result<CancelOutcome, WarehouseError> {
            self.cancels.fetch_add(1, Ordering::SeqCst);
            lock(&self.channels).push(channel);
            Ok(CancelOutcome::Cancelled)
        }

        fn close(&self) -> Result<(), WarehouseError> {
            Ok(())
        }

        fn close_session(&self, _channel: Channel) -> Result<(), WarehouseError> {
            Ok(())
        }
    }

    /// Waits for what `work` waits for, at most five seconds.
    fn wait_until(what: impl Fn() -> bool) {
        let started = Instant::now();
        while !what() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    const INTERACTIVE: Channel = Channel::Interactive;

    #[test]
    fn a_token_watches_every_statement_of_a_run() {
        let warehouse = CancelCounter::default();
        let token = CancelToken::default();
        token.run_watched(&warehouse, || ());
        let cancelled_by = std::thread::scope(|scope| {
            let cancel = scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                token.cancel();
            });
            token.run_watched(&warehouse, || wait_until(|| warehouse.cancels() > 0));
            cancel.join().unwrap();
            warehouse.cancels()
        });
        assert!(cancelled_by >= 1, "the second statement was not watched");
    }

    #[test]
    fn cancels_are_sent_again_ever_more_slowly() {
        let waits: Vec<u128> = (1..=6)
            .map(|sent| wait_before_resending(sent).as_millis())
            .collect();
        assert_eq!(waits, [50, 100, 200, 400, 1_000, 1_000]);
    }

    #[test]
    fn the_token_cancels_on_the_channel_of_its_lane() {
        let warehouse = CancelCounter::default();
        let token = CancelToken::default();
        let channel = Channel::Query(Lane::ALL[2]);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                token.cancel();
            });
            token.run_watched_on(&warehouse, channel, || {
                wait_until(|| warehouse.cancels() > 0)
            });
        });
        assert_eq!(*lock(&warehouse.channels).first().unwrap(), channel);
    }

    #[test]
    fn the_token_of_a_check_cancels_on_the_interactive_channel() {
        let warehouse = CancelCounter::default();
        let token = CancelToken::default();
        token.cancel();
        token.run_watched(&warehouse, || wait_until(|| warehouse.cancels() > 0));
        assert_eq!(*lock(&warehouse.channels).first().unwrap(), INTERACTIVE);
    }

    #[test]
    fn the_token_stops_a_statement_at_its_limit() {
        let warehouse = CancelCounter::default();
        let limit = Duration::from_millis(150);
        let token = CancelToken::with_limit(TimeLimit::Within(limit));
        let started = Instant::now();
        token.run_watched(&warehouse, || wait_until(|| warehouse.cancels() > 0));
        assert_eq!(token.timed_out(), Some(limit));
        assert!(started.elapsed() >= limit, "{:?}", started.elapsed());
        assert!(warehouse.cancels() >= 1);
        assert!(!token.is_cancelled(), "a time limit is no cancel");
    }

    #[test]
    fn a_token_kept_alive_passes_the_limit_and_a_cancel_still_ends_it() {
        let warehouse = CancelCounter::default();
        let token = CancelToken::with_limit(TimeLimit::Unlimited);
        token.run_watched(&warehouse, || {
            std::thread::sleep(Duration::from_millis(400))
        });
        assert_eq!(token.timed_out(), None);
        assert_eq!(warehouse.cancels(), 0, "nothing was cancelled");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                token.cancel();
            });
            token.run_watched(&warehouse, || wait_until(|| warehouse.cancels() > 0));
        });
        assert!(warehouse.cancels() >= 1);
        assert_eq!(token.timed_out(), None, "it was cancelled, not timed out");
    }

    #[test]
    fn a_limit_set_again_counts_from_then() {
        let warehouse = CancelCounter::default();
        let token = CancelToken::with_limit(TimeLimit::Unlimited);
        let limit = Duration::from_millis(400);
        let mut set_at = None;
        token.run_watched(&warehouse, || {
            std::thread::sleep(Duration::from_millis(500));
            token.set_limit(TimeLimit::Within(limit));
            set_at = Some(Instant::now());
            std::thread::sleep(Duration::from_millis(250));
            assert_eq!(token.timed_out(), None, "the limit counts from the switch");
            wait_until(|| warehouse.cancels() > 0);
        });
        let set_at = set_at.unwrap();
        assert_eq!(token.timed_out(), Some(limit));
        assert!(set_at.elapsed() >= limit, "{:?}", set_at.elapsed());
    }

    #[test]
    fn a_limit_lifted_while_the_statement_runs_is_not_reached() {
        let warehouse = CancelCounter::default();
        let token =
            CancelToken::with_limit(TimeLimit::Within(Duration::from_millis(200)));
        token.run_watched(&warehouse, || {
            std::thread::sleep(Duration::from_millis(100));
            token.set_limit(TimeLimit::Unlimited);
            std::thread::sleep(Duration::from_millis(400));
        });
        assert_eq!(token.timed_out(), None);
        assert_eq!(warehouse.cancels(), 0);
    }

    #[test]
    fn each_statement_of_a_run_starts_its_own_limit() {
        let warehouse = CancelCounter::default();
        let limit = Duration::from_millis(500);
        let token = CancelToken::with_limit(TimeLimit::Within(limit));
        for _ in 0..3 {
            token.run_watched(&warehouse, || {
                std::thread::sleep(Duration::from_millis(250))
            });
            assert_eq!(token.timed_out(), None, "750 ms in all, 250 ms each");
        }
        assert_eq!(warehouse.cancels(), 0);
        token.run_watched(&warehouse, || wait_until(|| warehouse.cancels() > 0));
        assert_eq!(token.timed_out(), Some(limit));
        token.run_watched(&warehouse, || ());
        assert_eq!(
            token.timed_out(),
            None,
            "the next statement is not timed out"
        );
    }

    #[test]
    fn a_closed_token_is_cancelled_and_says_it_was_closed() {
        let token = CancelToken::default();
        assert!(!token.is_closed());
        token.close();
        assert!(token.is_cancelled() && token.is_closed());
        let token = CancelToken::default();
        token.cancel();
        assert!(token.is_cancelled() && !token.is_closed());
    }
}
