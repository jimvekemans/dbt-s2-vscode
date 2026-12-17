//! `AdbcWarehouse`: one lazily opened session per channel (interactive, metadata and
//! one per query lane), one statement at a time on each.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use arrow::datatypes::SchemaRef;
use dbt_adbc::{Connection, Database, Statement};

use s2_warehouse::{
    CancelOutcome, Channel, Collected, ConnectionDetails, ConversionLevel, QueryLimits,
    QueryResult, ReadOnlySql, ResultCollector, ResultShape, SessionSetup, StoppedBy,
    TimeLimit, Warehouse, WarehouseError, WarehouseIdentity, check_reading_answer,
    check_string_rules, identify_statement, reading_check_statement,
};

use crate::driver::{DriverLocation, load_driver};
use crate::errors::{
    Failure, classify_connect_failure, classify_statement_failure, scrub_secrets,
};
use crate::uri::{ConnectionPlan, prepare_connection};

/// Describe and session setup have no limits of their own.
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
const SETUP_LIMIT: TimeLimit = TimeLimit::Within(SETUP_TIMEOUT);
pub(crate) type SharedConnection = Arc<Mutex<Box<dyn Connection>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectTimings {
    pub driver_load: Duration,
    /// Building the database handle: the driver connects and pings here.
    pub connect: Duration,
}

pub struct AdbcWarehouse {
    database: Box<dyn Database>,
    details: ConnectionDetails,
    setup: SessionSetup,
    /// One per channel, in the order of `Channel::ALL`.
    sessions: [SessionSlot; Channel::ALL.len()],
    timings: ConnectTimings,
}

struct SessionSlot {
    channel: Channel,
    /// Held for the whole statement: a second statement on a session silently ends
    /// the first one's result.
    session: Mutex<Option<Session>>,
    running: Mutex<Option<Arc<RunControl>>>,
}

struct Session {
    connection: SharedConnection,
    identity: WarehouseIdentity,
    last_used: Instant,
}

/// What runs a statement under its watchdog. `watch` and `finish` are private here, so
/// `run_watched` is the only way to run one: it ends the watchdog however the statement
/// ends.
mod run {
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use s2_warehouse::TimeLimit;

    use super::{SharedConnection, lock, wait, wait_for_change};

    /// While a stop is pending, the cancel is sent again this often: a cancel that
    /// reaches the server before the statement does finds nothing to kill.
    const CANCEL_REPEAT: Duration = Duration::from_millis(200);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum StopRequest {
        Cancel,
        Timeout(Duration),
        /// A cap was reached: the rest of the result is not wanted.
        EarlyEnd,
    }

    #[derive(Default)]
    struct RunState {
        stop: Option<StopRequest>,
        done: bool,
    }

    /// Shared between the statement's thread, its watchdog and `cancel_running`.
    pub(crate) struct RunControl {
        connection: SharedConnection,
        state: Mutex<RunState>,
        wake: Condvar,
    }

    impl RunControl {
        pub(crate) fn new(connection: SharedConnection) -> RunControl {
            RunControl {
                connection,
                state: Mutex::new(RunState::default()),
                wake: Condvar::new(),
            }
        }

        /// Asks for a stop (the first request wins) and cancels on the server at once.
        pub(crate) fn stop(&self, request: StopRequest) {
            {
                let mut state = lock(&self.state);
                state.stop.get_or_insert(request);
            }
            self.wake.notify_all();
            let _ = lock(&self.connection).cancel();
        }

        fn finish(&self) {
            lock(&self.state).done = true;
            self.wake.notify_all();
        }

        pub(crate) fn stop_requested(&self) -> Option<StopRequest> {
            lock(&self.state).stop
        }

        /// Runs on its own thread: stops the statement at its timeout, and repeats the
        /// cancel while a stop is pending and the statement has not ended. With no
        /// time limit it waits for the end or a stop.
        fn watch(&self, timeout: TimeLimit) {
            let started = Instant::now();
            let mut state = lock(&self.state);
            while !state.done && state.stop.is_none() {
                state = match timeout.within() {
                    None => wait_for_change(&self.wake, state),
                    Some(timeout) => {
                        let left = timeout.saturating_sub(started.elapsed());
                        if left.is_zero() {
                            state.stop = Some(StopRequest::Timeout(started.elapsed()));
                            break;
                        }
                        wait(&self.wake, state, left)
                    }
                };
            }
            while !state.done {
                drop(state);
                let _ = lock(&self.connection).cancel();
                state = lock(&self.state);
                if !state.done {
                    state = wait(&self.wake, state, CANCEL_REPEAT);
                }
            }
        }
    }

    /// Runs `work` under a watchdog that enforces the timeout, with the run reachable
    /// through `running` for a cancel. However `work` ends, a panic included, the watchdog
    /// is told and the run is no longer reachable.
    pub(crate) fn run_watched<T>(
        running: &Mutex<Option<Arc<RunControl>>>,
        control: &Arc<RunControl>,
        timeout: TimeLimit,
        work: impl FnOnce() -> T,
    ) -> T {
        struct Finish<'a> {
            running: &'a Mutex<Option<Arc<RunControl>>>,
            control: &'a RunControl,
        }
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.control.finish();
                *lock(self.running) = None;
            }
        }
        *lock(running) = Some(control.clone());
        thread::scope(|scope| {
            let watchdog = scope.spawn(|| control.watch(timeout));
            let outcome = {
                let _finish = Finish { running, control };
                work()
            };
            let _ = watchdog.join();
            outcome
        })
    }
}

pub(crate) use run::{RunControl, StopRequest, run_watched};

impl AdbcWarehouse {
    /// Loads the driver (once per process), checks the connection string and
    /// connects; sessions open on first use. With a statement log in `setup`, each
    /// statement is appended just before it is sent, after what opening its session
    /// sent, so the log keeps the order of sending.
    pub fn connect(
        details: &ConnectionDetails,
        driver: &DriverLocation,
        setup: &SessionSetup,
    ) -> Result<AdbcWarehouse, WarehouseError> {
        let plan = prepare_connection(details)
            .map_err(|error| scrub_secrets(error, details))?;
        AdbcWarehouse::connect_planned(plan, details, driver, setup)
    }

    pub(crate) fn connect_planned(
        plan: ConnectionPlan,
        details: &ConnectionDetails,
        driver: &DriverLocation,
        setup: &SessionSetup,
    ) -> Result<AdbcWarehouse, WarehouseError> {
        let started = Instant::now();
        let mut loaded = load_driver(driver)?;
        let driver_load = started.elapsed();
        let started = Instant::now();
        let database = plan.builder.build(&mut loaded).map_err(|error| {
            scrub_secrets(
                classify_connect_failure(&Failure::Adbc(error), details),
                details,
            )
        })?;
        let timings = ConnectTimings {
            driver_load,
            connect: started.elapsed(),
        };
        Ok(AdbcWarehouse {
            database,
            details: details.clone(),
            setup: setup.clone(),
            sessions: Channel::ALL.map(SessionSlot::new),
            timings,
        })
    }

    /// The interactive session's identity, as it reported itself when it opened.
    pub fn identify(&self) -> Result<WarehouseIdentity, WarehouseError> {
        self.identify_on(Channel::Interactive)
    }

    fn identify_on(
        &self,
        channel: Channel,
    ) -> Result<WarehouseIdentity, WarehouseError> {
        let slot = self.slot(channel);
        let mut session = lock(&slot.session);
        let session = self.ensure_session(slot, &mut session)?;
        Ok(session.identity.clone())
    }

    pub fn timings(&self) -> ConnectTimings {
        self.timings
    }

    /// Closes sessions unused for at least `idle_for`; busy ones are left alone.
    pub fn close_idle_sessions(&self, idle_for: Duration) -> usize {
        let mut closed = 0;
        for slot in &self.sessions {
            let Some(mut session) = try_lock(&slot.session) else {
                continue;
            };
            if session
                .as_ref()
                .is_some_and(|open| open.last_used.elapsed() >= idle_for)
            {
                *session = None;
                closed += 1;
            }
        }
        closed
    }

    fn slot(&self, channel: Channel) -> &SessionSlot {
        &self.sessions[channel.index()]
    }

    fn ensure_session<'a>(
        &self,
        slot: &SessionSlot,
        session: &'a mut Option<Session>,
    ) -> Result<&'a mut Session, WarehouseError> {
        let open = match session.take() {
            Some(open) => open,
            None => self.open_session(slot)?,
        };
        let open = session.insert(open);
        open.last_used = Instant::now();
        Ok(open)
    }

    /// A new session identifies itself; with string rules the guard cannot match,
    /// it is closed again.
    fn open_session(&self, slot: &SessionSlot) -> Result<Session, WarehouseError> {
        let connection = self.database.new_connection().map_err(|error| {
            scrub_secrets(
                classify_connect_failure(&Failure::Adbc(error), &self.details),
                &self.details,
            )
        })?;
        let connection: SharedConnection = Arc::new(Mutex::new(connection));
        let identify = identify_statement();
        self.log(slot.channel, "identify (new session)", identify.as_str());
        let limits = QueryLimits::preview().timeout(SETUP_TIMEOUT);
        let result = self.run_statement(
            slot,
            &connection,
            identify.as_str(),
            SETUP_LIMIT,
            |statement, control| read_result(statement, control, &limits),
        )?;
        let identity = WarehouseIdentity::read(&result)?;
        check_string_rules(&identity)?;
        self.check_reading(slot, &connection)?;
        for setup in self.setup.session_statements() {
            self.log(slot.channel, "session setup", setup.as_str());
            self.run_statement(
                slot,
                &connection,
                setup.as_str(),
                SETUP_LIMIT,
                |statement, _| {
                    statement
                        .execute_update()
                        .map(|_| ())
                        .map_err(Failure::from)
                },
            )?;
        }
        Ok(Session {
            connection,
            identity,
            last_used: Instant::now(),
        })
    }

    /// The server must read comments and strings as the guard's reader does; an
    /// error on the check refuses too.
    fn check_reading(
        &self,
        slot: &SessionSlot,
        connection: &SharedConnection,
    ) -> Result<(), WarehouseError> {
        let check = reading_check_statement();
        self.log(slot.channel, "reading check (new session)", check.as_str());
        let limits = QueryLimits::preview().timeout(SETUP_TIMEOUT);
        let address = self.details.address();
        let result = self
            .run_statement(
                slot,
                connection,
                check.as_str(),
                SETUP_LIMIT,
                |statement, control| read_result(statement, control, &limits),
            )
            .map_err(|error| match error {
                WarehouseError::Rejected { .. } => WarehouseError::ReadingRules {
                    address: address.clone(),
                    difference: format!("it refused the check: {error}"),
                },
                other => other,
            })?;
        check_reading_answer(&result, &address)
    }

    fn log(&self, channel: Channel, kind: &str, sql: &str) {
        if let Some(log) = self.setup.log() {
            log.append(channel, kind, sql);
        }
    }

    /// One statement on the slot's session, opening it first when needed. A session
    /// whose connection was lost is dropped, so the next statement reconnects.
    fn run_on_session<T>(
        &self,
        channel: Channel,
        (kind, sql): (&str, &str),
        timeout: TimeLimit,
        work: impl FnOnce(&mut dyn Statement, &RunControl) -> Result<T, Failure>,
    ) -> Result<T, WarehouseError> {
        let slot = self.slot(channel);
        let mut session = lock(&slot.session);
        let connection = self.ensure_session(slot, &mut session)?.connection.clone();
        self.log(channel, kind, sql);
        let result = self.run_statement(slot, &connection, sql, timeout, work);
        if matches!(result, Err(WarehouseError::Lost { .. })) {
            *session = None;
        }
        result
    }

    /// The statement runs on this thread; a watchdog thread enforces the timeout, and
    /// `cancel_running` reaches it through the slot.
    fn run_statement<T>(
        &self,
        slot: &SessionSlot,
        connection: &SharedConnection,
        sql: &str,
        timeout: TimeLimit,
        work: impl FnOnce(&mut dyn Statement, &RunControl) -> Result<T, Failure>,
    ) -> Result<T, WarehouseError> {
        let mut statement = lock(connection)
            .new_statement()
            .map_err(|error| self.read_failure(&Failure::Adbc(error)))?;
        statement
            .set_sql_query(sql)
            .map_err(|error| self.read_failure(&Failure::Adbc(error)))?;
        let control = Arc::new(RunControl::new(connection.clone()));
        let outcome = run_watched(&slot.running, &control, timeout, || {
            work(statement.as_mut(), &control)
        });
        drop(statement);
        match (outcome, control.stop_requested()) {
            (Ok(value), _) => Ok(value),
            (Err(_), Some(StopRequest::Cancel)) => Err(WarehouseError::Cancelled),
            (Err(_), Some(StopRequest::Timeout(after))) => {
                Err(WarehouseError::TimedOut { after })
            }
            (Err(failure), _) => Err(self.read_failure(&failure)),
        }
    }

    fn read_failure(&self, failure: &Failure) -> WarehouseError {
        scrub_secrets(classify_statement_failure(failure), &self.details)
    }

    #[cfg(test)]
    pub(crate) fn query_unguarded(
        &self,
        sql: &str,
        channel: Channel,
    ) -> Result<QueryResult, WarehouseError> {
        let limits = QueryLimits::preview();
        let labelled = ("unguarded (test)", sql);
        self.run_on_session(channel, labelled, limits.timeout, |statement, control| {
            read_result(statement, control, &limits)
        })
    }
}

impl SessionSlot {
    fn new(channel: Channel) -> SessionSlot {
        SessionSlot {
            channel,
            session: Mutex::new(None),
            running: Mutex::new(None),
        }
    }
}

impl Warehouse for AdbcWarehouse {
    fn query(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
        limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError> {
        let labelled = (statement.kind().name(), statement.as_str());
        self.run_on_session(channel, labelled, limits.timeout, |statement, control| {
            read_result(statement, control, limits)
        })
    }

    fn describe(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
    ) -> Result<ResultShape, WarehouseError> {
        let kind = format!("{} (columns only)", statement.kind().name());
        self.run_on_session(
            channel,
            (&kind, statement.as_str()),
            SETUP_LIMIT,
            |statement, _| {
                let schema = statement.execute_schema()?;
                Ok(ResultShape {
                    schema: Arc::new(schema),
                })
            },
        )
    }

    fn cancel_running(
        &self,
        channel: Channel,
    ) -> Result<CancelOutcome, WarehouseError> {
        let running = lock(&self.slot(channel).running).clone();
        match running {
            Some(control) => {
                control.stop(StopRequest::Cancel);
                Ok(CancelOutcome::Cancelled)
            }
            None => Ok(CancelOutcome::NothingRunning),
        }
    }

    fn close(&self) -> Result<(), WarehouseError> {
        for slot in &self.sessions {
            self.cancel_running(slot.channel)?;
            *lock(&slot.session) = None;
        }
        Ok(())
    }

    fn close_session(&self, channel: Channel) -> Result<(), WarehouseError> {
        if let Some(mut session) = try_lock(&self.slot(channel).session) {
            *session = None;
        }
        Ok(())
    }

    fn conversion_level(&self) -> Option<ConversionLevel> {
        self.identify_on(Channel::Metadata)
            .ok()
            .and_then(|identity| identity.conversion_level)
    }
}

/// Reads batches up to the caps. At a cap the statement is cancelled before the
/// reader is dropped: dropping first would read the whole rest of the result.
fn read_result(
    statement: &mut dyn Statement,
    control: &RunControl,
    limits: &QueryLimits,
) -> Result<QueryResult, Failure> {
    let started = Instant::now();
    let reader = statement.execute()?;
    let schema: SchemaRef = reader.schema();
    let mut collector = ResultCollector::new(limits, started);
    let mut stopped_by = StoppedBy::EndOfResult;
    for batch in reader {
        let batch = batch.map_err(|error| Failure::Stream(error.to_string()))?;
        if let Collected::Stop(reason) = collector.take(batch) {
            control.stop(StopRequest::EarlyEnd);
            stopped_by = reason;
            break;
        }
    }
    Ok(collector.finish(schema, stopped_by))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The lock when nobody holds it: a session with a statement running is not free.
fn try_lock<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

fn wait<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
) -> MutexGuard<'a, T> {
    condvar
        .wait_timeout(guard, timeout)
        .map(|(guard, _)| guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner().0)
}

/// Waits until the condvar is notified, with no time limit.
fn wait_for_change<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
) -> MutexGuard<'a, T> {
    condvar
        .wait(guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
