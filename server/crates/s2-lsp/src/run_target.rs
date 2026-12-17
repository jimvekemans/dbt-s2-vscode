//! A scratch statement run on another target than the editor's. The project is resolved
//! under that target in a child process, which says where each model lives and where to
//! connect; the statement goes over a read-only connection of the target's own. Going
//! offline closes those connections with the live one.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use s2_draft::ProjectNames;
use s2_engine::ConnectionStatus;
use s2_warehouse::{Channel, ConnectionDetails, Lane, StatementLog};

use crate::analysis::Analysis;
use crate::cancel_token::CancelToken;
use crate::errors::{LiveError, SharedBuildError};
use crate::locks::lock;
use crate::preview::{ConnectionSlot, LiveConnection, ScratchJob};
use crate::protocol::AcceptedTarget;
use crate::scratch::prepare_target_names;
use crate::scratch_run::{ScratchStatement, find_named_statement};
use crate::{ConnectRequest, ResolvedTarget, SharedBuildRequest, WarehouseConnector};

const STATEMENT_LOG: &str = "live/statements.sql";

/// The editor's live connection and the connections to other targets, which exist only
/// while it does. The live connection is written only here.
pub struct TargetPool {
    live: ConnectionSlot,
    open: Mutex<BTreeMap<String, Arc<LiveConnection>>>,
}

impl TargetPool {
    /// `live` is the slot the live worker reads the editor's connection from.
    pub fn new(live: ConnectionSlot) -> Self {
        TargetPool {
            live,
            open: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn go_live(&self, connection: Arc<LiveConnection>) {
        *lock(&self.live) = Some(connection);
    }

    /// Takes the live connection away, then closes the others (not the live one itself).
    pub fn go_offline(&self) {
        *lock(&self.live) = None;
        let closed = std::mem::take(&mut *lock(&self.open));
        for connection in closed.into_values() {
            let _ = connection.warehouse.close();
        }
    }

    /// Ends the session of a query lane on the editor's connection and on every other
    /// target's, so that it does not stay on the warehouse. A session with a statement
    /// running is left alone.
    pub fn close_lane(&self, lane: Lane) {
        let live = lock(&self.live).clone();
        let others: Vec<Arc<LiveConnection>> =
            lock(&self.open).values().cloned().collect();
        for connection in live.into_iter().chain(others) {
            let _ = connection.warehouse.close_session(Channel::Query(lane));
        }
    }

    /// The connection open for the target with these details, else the one `connect`
    /// opens, which runs with no lock held.
    pub fn get_or_connect(
        &self,
        target: &str,
        details: &ConnectionDetails,
        connect: impl FnOnce() -> Result<Arc<LiveConnection>, LiveError>,
    ) -> Result<Arc<LiveConnection>, LiveError> {
        if let Some(open) = self.find_open(target, details) {
            return Ok(open);
        }
        self.keep(target, connect()?)
    }

    fn find_open(
        &self,
        target: &str,
        details: &ConnectionDetails,
    ) -> Option<Arc<LiveConnection>> {
        let open = lock(&self.open);
        open.get(target)
            .filter(|connection| connection.details == *details)
            .cloned()
    }

    /// Going offline meanwhile either is seen here, since `go_offline` clears the live
    /// connection before it takes `open`, or empties `open` after this insert.
    fn keep(
        &self,
        target: &str,
        connection: Arc<LiveConnection>,
    ) -> Result<Arc<LiveConnection>, LiveError> {
        let mut open = lock(&self.open);
        if lock(&self.live).is_none() {
            drop(open);
            let _ = connection.warehouse.close();
            return Err(LiveError::Offline);
        }
        let replaced = open.insert(target.to_string(), connection.clone());
        drop(open);
        if let Some(replaced) = replaced {
            let _ = replaced.warehouse.close();
        }
        Ok(connection)
    }
}

/// How often the project was read whole: what is kept about a target is asked again
/// after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadCount(pub u64);

/// What a run on another target needs besides the statement the editor's names give.
pub struct OtherTarget {
    pub target: String,
    pub accepted: AcceptedTarget,
    pub analysis: Analysis,
    pub driver_path: Option<PathBuf>,
    pub full_reads: ReadCount,
}

/// A target's resolution, kept until the project is read whole again.
struct KeptTarget {
    full_reads: ReadCount,
    resolved: ResolvedTarget,
}

/// How the live worker reaches other targets.
pub struct RunTargets {
    connector: Arc<dyn WarehouseConnector>,
    /// `target` is filled in per request.
    ask: SharedBuildRequest,
    kept: Mutex<BTreeMap<String, KeptTarget>>,
    pool: Arc<TargetPool>,
}

impl RunTargets {
    pub fn new(
        connector: Arc<dyn WarehouseConnector>,
        ask: SharedBuildRequest,
        pool: Arc<TargetPool>,
    ) -> Self {
        RunTargets {
            connector,
            ask,
            kept: Mutex::new(BTreeMap::new()),
            pool,
        }
    }

    /// Ends the session of a query lane on every connection a run can use.
    pub fn close_lane(&self, lane: Lane) {
        self.pool.close_lane(lane);
    }

    /// Asked once per target and full read of the project. Only an answer is kept: a
    /// failure, a time-out or a cancelled look-up is asked again by the next request.
    pub fn resolve(
        &self,
        target: &str,
        full_reads: ReadCount,
        token: &CancelToken,
    ) -> Result<ResolvedTarget, SharedBuildError> {
        if let Some(kept) = lock(&self.kept).get(target)
            && kept.full_reads == full_reads
        {
            return Ok(kept.resolved.clone());
        }
        let cancelled = || token.is_cancelled();
        if cancelled() {
            return Err(SharedBuildError::Cancelled);
        }
        let ask = SharedBuildRequest {
            target: target.to_string(),
            ..self.ask.clone()
        };
        let resolved =
            self.connector
                .resolve_target(&ask, &cancelled)
                .map_err(|error| match cancelled() {
                    true => SharedBuildError::Cancelled,
                    false => error,
                })?;
        let kept = KeptTarget {
            full_reads,
            resolved: resolved.clone(),
        };
        lock(&self.kept).insert(target.to_string(), kept);
        Ok(resolved)
    }

    /// The statement with `ref` filled in for the other target, and the connection
    /// to send it on, opened when there is none yet for these details.
    pub fn prepare(
        &self,
        job: &ScratchJob,
        other: &OtherTarget,
    ) -> Result<(Arc<LiveConnection>, ScratchStatement), LiveError> {
        let (connection, names) = self.prepare_connection(&job.token, other)?;
        let statement = find_named_statement(&job.text, job.statement.position, &names)
            .map_err(LiveError::NoStatement)?;
        Ok((connection, statement))
    }

    /// The connection to send on, opened when there is none yet for the details the
    /// person said yes to, and the names `ref` and `source` are filled in with.
    pub fn prepare_connection(
        &self,
        token: &CancelToken,
        other: &OtherTarget,
    ) -> Result<(Arc<LiveConnection>, ProjectNames), LiveError> {
        let resolved = self
            .resolve(&other.target, other.full_reads, token)
            .map_err(LiveError::TargetNotResolved)?;
        let details = find_accepted_details(
            &other.target,
            &other.accepted,
            &resolved.connection,
        )?;
        let names = prepare_target_names(&other.analysis, &resolved.build);
        let connection = self.pool.get_or_connect(&other.target, details, || {
            self.open_connection(details, other.driver_path.clone())
        })?;
        Ok((connection, names))
    }

    fn open_connection(
        &self,
        details: &ConnectionDetails,
        driver_path: Option<PathBuf>,
    ) -> Result<Arc<LiveConnection>, LiveError> {
        let path = self.ask.cache_dir.join(STATEMENT_LOG);
        let statement_log = match StatementLog::open(&path) {
            Ok(statement_log) => statement_log,
            Err(reason) => return Err(LiveError::StatementLog { path, reason }),
        };
        let request = ConnectRequest {
            details: details.clone(),
            driver_path,
            statement_log: Arc::new(statement_log),
        };
        let warehouse = self.connector.connect(&request)?;
        Ok(Arc::new(LiveConnection {
            warehouse,
            details: details.clone(),
        }))
    }
}

/// Where the target connects, when it is where the person said yes to.
fn find_accepted_details<'a>(
    target: &str,
    accepted: &AcceptedTarget,
    status: &'a ConnectionStatus,
) -> Result<&'a ConnectionDetails, LiveError> {
    let ConnectionStatus::Ready(details) = status else {
        return Err(LiveError::TargetRefused {
            target: target.to_string(),
            reason: status.describe_refusal_reason().unwrap_or_default(),
        });
    };
    let same = accepted.host == details.host()
        && accepted.port == details.port()
        && accepted.user == details.user();
    match same {
        true => Ok(details),
        false => Err(LiveError::TargetChanged {
            target: target.to_string(),
            address: details.address(),
            user: details.user(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use s2_live::SharedBuild;
    use s2_warehouse::{
        CancelOutcome, Channel, FakeWarehouse, QueryLimits, QueryResult, ReadOnlySql,
        ResultShape, SettingValue, Warehouse, WarehouseError,
    };

    use super::*;

    /// Counts how often it is closed.
    #[derive(Default)]
    struct CountedWarehouse {
        answers: FakeWarehouse,
        closed: AtomicUsize,
    }

    impl CountedWarehouse {
        fn closes(&self) -> usize {
            self.closed.load(Ordering::SeqCst)
        }
    }

    impl Warehouse for CountedWarehouse {
        fn query(
            &self,
            statement: &ReadOnlySql,
            channel: Channel,
            limits: &QueryLimits,
        ) -> Result<QueryResult, WarehouseError> {
            self.answers.query(statement, channel, limits)
        }

        fn describe(
            &self,
            statement: &ReadOnlySql,
            channel: Channel,
        ) -> Result<ResultShape, WarehouseError> {
            self.answers.describe(statement, channel)
        }

        fn cancel_running(
            &self,
            channel: Channel,
        ) -> Result<CancelOutcome, WarehouseError> {
            self.answers.cancel_running(channel)
        }

        fn close(&self) -> Result<(), WarehouseError> {
            self.closed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn close_session(&self, channel: Channel) -> Result<(), WarehouseError> {
            self.answers.close_session(channel)
        }
    }

    fn details_of(target: &str, host: &str) -> ConnectionDetails {
        ConnectionDetails::for_target("shop", target)
            .with_setting("host", SettingValue::Text(host.to_string()))
    }

    fn connect_to(
        details: &ConnectionDetails,
    ) -> (Arc<LiveConnection>, Arc<CountedWarehouse>) {
        let warehouse = Arc::new(CountedWarehouse::default());
        let connection = Arc::new(LiveConnection {
            warehouse: warehouse.clone(),
            details: details.clone(),
        });
        (connection, warehouse)
    }

    /// With the editor live, on a connection of its own.
    fn live_pool() -> (TargetPool, Arc<CountedWarehouse>) {
        let pool = TargetPool::new(Arc::new(Mutex::new(None)));
        let (editor, warehouse) = connect_to(&details_of("default", "editor"));
        pool.go_live(editor);
        (pool, warehouse)
    }

    fn open_targets(pool: &TargetPool) -> Vec<String> {
        lock(&pool.open).keys().cloned().collect()
    }

    #[test]
    fn a_connection_is_opened_once_for_the_same_details() {
        let (pool, _) = live_pool();
        let details = details_of("nightly", "nightly-host");
        let opened = AtomicUsize::new(0);
        let connect = || {
            opened.fetch_add(1, Ordering::SeqCst);
            Ok(connect_to(&details).0)
        };
        let first = pool.get_or_connect("nightly", &details, connect).unwrap();
        let again = pool.get_or_connect("nightly", &details, connect).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(opened.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_connection_for_other_details_replaces_and_closes_the_old_one() {
        let (pool, _) = live_pool();
        let before = details_of("nightly", "old-host");
        let (old, old_warehouse) = connect_to(&before);
        pool.get_or_connect("nightly", &before, || Ok(old)).unwrap();
        let after = details_of("nightly", "new-host");
        let (new, new_warehouse) = connect_to(&after);
        let kept = pool
            .get_or_connect("nightly", &after, || Ok(new.clone()))
            .unwrap();
        assert!(Arc::ptr_eq(&kept, &new));
        assert_eq!((old_warehouse.closes(), new_warehouse.closes()), (1, 0));
        assert_eq!(open_targets(&pool), ["nightly"]);
    }

    #[test]
    fn a_failed_opening_keeps_nothing() {
        let (pool, _) = live_pool();
        let details = details_of("nightly", "nightly-host");
        let failed =
            pool.get_or_connect("nightly", &details, || Err(LiveError::Crashed));
        assert!(matches!(failed, Err(LiveError::Crashed)));
        assert!(open_targets(&pool).is_empty());
    }

    #[test]
    fn going_offline_closes_every_connection_to_another_target() {
        let (pool, editor) = live_pool();
        let mut warehouses = Vec::new();
        for target in ["nightly", "prod"] {
            let details = details_of(target, "host");
            let (connection, warehouse) = connect_to(&details);
            pool.get_or_connect(target, &details, || Ok(connection))
                .unwrap();
            warehouses.push(warehouse);
        }
        pool.go_offline();
        assert!(open_targets(&pool).is_empty());
        assert!(lock(&pool.live).is_none());
        let closes: Vec<usize> = warehouses.iter().map(|w| w.closes()).collect();
        assert_eq!(closes, [1, 1]);
        assert_eq!(
            editor.closes(),
            0,
            "the live one is closed by whoever opened it"
        );
    }

    #[test]
    fn a_connection_opened_while_the_editor_is_offline_is_closed_and_refused() {
        let pool = TargetPool::new(Arc::new(Mutex::new(None)));
        let details = details_of("nightly", "nightly-host");
        let (connection, warehouse) = connect_to(&details);
        let refused = pool.get_or_connect("nightly", &details, || Ok(connection));
        assert!(matches!(refused, Err(LiveError::Offline)));
        assert_eq!(warehouse.closes(), 1);
        assert!(open_targets(&pool).is_empty());
    }

    #[test]
    fn a_connection_still_opening_when_the_editor_goes_offline_is_closed_not_kept() {
        let (pool, _) = live_pool();
        let details = details_of("nightly", "nightly-host");
        let (connection, warehouse) = connect_to(&details);
        let opened = pool.get_or_connect("nightly", &details, || {
            pool.go_offline();
            Ok(connection)
        });
        assert!(matches!(opened, Err(LiveError::Offline)));
        assert_eq!(warehouse.closes(), 1);
        assert!(open_targets(&pool).is_empty());
    }

    fn accepted(host: &str) -> AcceptedTarget {
        AcceptedTarget {
            host: host.to_string(),
            port: "3306".to_string(),
            user: "dbt_s2_dev".to_string(),
        }
    }

    fn ready_at(host: &str) -> ConnectionStatus {
        let text = |value: &str| SettingValue::Text(value.to_string());
        ConnectionStatus::Ready(
            ConnectionDetails::for_target("shop", "prod")
                .with_setting("host", text(host))
                .with_setting("port", SettingValue::Number("3306".to_string()))
                .with_setting("user", text("dbt_s2_dev")),
        )
    }

    fn needs_variables() -> ConnectionStatus {
        ConnectionStatus::NeedsVariables(vec!["PROD_PASSWORD".to_string()])
    }

    #[test]
    fn a_refusal_names_the_target_it_was_for() {
        let needs = needs_variables();
        let refused = find_accepted_details("prod", &accepted("h"), &needs);
        assert!(refused.unwrap_err().to_string().starts_with(
            "Cannot run on target prod: the dbt profile needs PROD_PASSWORD"
        ),);
        let other = ConnectionStatus::NotSingleStore {
            profile: "shop".to_string(),
            target: "prod".to_string(),
            adapter_type: "postgres".to_string(),
        };
        assert_eq!(
            find_accepted_details("prod", &accepted("h"), &other)
                .unwrap_err()
                .to_string(),
            "Cannot run on target prod: target prod of profile shop is of type \
             postgres. dbt S2 connects to SingleStore only."
        );
    }

    #[test]
    fn a_refusal_to_run_gives_the_reason_going_live_gives() {
        let status = needs_variables();
        let to_run = find_accepted_details("prod", &accepted("h"), &status)
            .unwrap_err()
            .to_string();
        let to_go_live = status.describe_refusal().unwrap();
        let reason = to_go_live.strip_prefix("Cannot go live: ").unwrap();
        assert_eq!(to_run, format!("Cannot run on target prod: {reason}"));
    }

    #[test]
    fn a_target_that_connects_elsewhere_than_accepted_is_refused_with_where() {
        let status = ready_at("new-host");
        let refused = find_accepted_details("prod", &accepted("old-host"), &status);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "Not run: target prod now connects to new-host:3306 as dbt_s2_dev, not \
             where you said yes to. Run the statement again to be asked."
        );
    }

    #[test]
    fn a_target_that_connects_where_the_person_said_yes_gives_its_details() {
        let status = ready_at("accepted-host");
        let details =
            find_accepted_details("prod", &accepted("accepted-host"), &status);
        assert_eq!(details.unwrap().host(), "accepted-host");
    }

    /// Answers each look-up with the next one scripted; may cancel the request it is
    /// asked for.
    #[derive(Default)]
    struct ScriptedConnector {
        answers: Mutex<VecDeque<Result<ResolvedTarget, SharedBuildError>>>,
        asked: Mutex<Vec<String>>,
        cancels: Mutex<Option<Arc<CancelToken>>>,
    }

    impl WarehouseConnector for ScriptedConnector {
        fn connect(
            &self,
            request: &ConnectRequest,
        ) -> Result<Arc<dyn Warehouse>, WarehouseError> {
            Err(WarehouseError::Unreachable {
                address: request.details.address(),
                reason: "no warehouse in this test".to_string(),
            })
        }

        fn resolve_target(
            &self,
            request: &SharedBuildRequest,
            _cancelled: &dyn Fn() -> bool,
        ) -> Result<ResolvedTarget, SharedBuildError> {
            lock(&self.asked).push(request.target.clone());
            if let Some(token) = lock(&self.cancels).take() {
                token.cancel();
            }
            lock(&self.answers).pop_front().unwrap_or_else(|| {
                Err(SharedBuildError::Unsupported {
                    target: request.target.clone(),
                })
            })
        }
    }

    impl ScriptedConnector {
        fn answering(
            answers: Vec<Result<ResolvedTarget, SharedBuildError>>,
        ) -> Arc<Self> {
            Arc::new(ScriptedConnector {
                answers: Mutex::new(answers.into()),
                ..ScriptedConnector::default()
            })
        }

        fn asked(&self) -> Vec<String> {
            lock(&self.asked).clone()
        }
    }

    fn resolved(target: &str) -> ResolvedTarget {
        ResolvedTarget {
            build: SharedBuild {
                target: target.to_string(),
                relations: BTreeMap::new(),
            },
            connection: ready_at("host"),
        }
    }

    fn failed(target: &str) -> SharedBuildError {
        SharedBuildError::Failed {
            target: target.to_string(),
            said: "dbt-s2 relations failed".to_string(),
        }
    }

    fn run_targets(connector: &Arc<ScriptedConnector>) -> RunTargets {
        let ask = SharedBuildRequest {
            project_dir: PathBuf::from("project"),
            profiles_dir: None,
            vars: None,
            target: String::new(),
            cache_dir: PathBuf::from("cache"),
        };
        let pool = TargetPool::new(Arc::new(Mutex::new(None)));
        RunTargets::new(connector.clone(), ask, Arc::new(pool))
    }

    #[test]
    fn a_target_is_asked_once_until_the_project_is_read_again() {
        let connector =
            ScriptedConnector::answering(vec![Ok(resolved("a")), Ok(resolved("a"))]);
        let targets = run_targets(&connector);
        let token = CancelToken::default();
        for _ in 0..3 {
            targets.resolve("a", ReadCount(1), &token).unwrap();
        }
        assert_eq!(connector.asked(), ["a"]);
        targets.resolve("a", ReadCount(2), &token).unwrap();
        assert_eq!(connector.asked(), ["a", "a"]);
    }

    #[test]
    fn each_target_is_kept_under_its_own_name() {
        let connector =
            ScriptedConnector::answering(vec![Ok(resolved("a")), Ok(resolved("b"))]);
        let targets = run_targets(&connector);
        let token = CancelToken::default();
        let first = targets.resolve("a", ReadCount(1), &token).unwrap();
        let second = targets.resolve("b", ReadCount(1), &token).unwrap();
        let again = targets.resolve("a", ReadCount(1), &token).unwrap();
        assert_eq!(first.build.target, "a");
        assert_eq!(second.build.target, "b");
        assert_eq!(again.build.target, "a");
        assert_eq!(connector.asked(), ["a", "b"]);
    }

    #[test]
    fn a_failed_lookup_is_asked_again() {
        let connector =
            ScriptedConnector::answering(vec![Err(failed("a")), Ok(resolved("a"))]);
        let targets = run_targets(&connector);
        let token = CancelToken::default();
        let first = targets.resolve("a", ReadCount(1), &token);
        assert_eq!(first.unwrap_err(), failed("a"));
        targets.resolve("a", ReadCount(1), &token).unwrap();
        targets.resolve("a", ReadCount(1), &token).unwrap();
        assert_eq!(
            connector.asked(),
            ["a", "a"],
            "the answer is kept, the failure was not"
        );
    }

    #[test]
    fn a_cancelled_lookup_is_not_kept() {
        let connector =
            ScriptedConnector::answering(vec![Err(failed("a")), Ok(resolved("a"))]);
        let targets = run_targets(&connector);
        let token = Arc::new(CancelToken::default());
        *lock(&connector.cancels) = Some(token.clone());
        let cancelled = targets.resolve("a", ReadCount(1), &token);
        assert_eq!(cancelled.unwrap_err(), SharedBuildError::Cancelled);
        let fresh = CancelToken::default();
        targets.resolve("a", ReadCount(1), &fresh).unwrap();
        assert_eq!(connector.asked(), ["a", "a"]);
    }

    #[test]
    fn a_lookup_cancelled_before_it_starts_asks_nobody() {
        let connector = ScriptedConnector::answering(vec![Ok(resolved("a"))]);
        let targets = run_targets(&connector);
        let token = CancelToken::default();
        token.cancel();
        let cancelled = targets.resolve("a", ReadCount(1), &token);
        assert_eq!(cancelled.unwrap_err(), SharedBuildError::Cancelled);
        assert!(connector.asked().is_empty());
    }
}
