//! A scratch statement run on another target than the editor's. The project is resolved
//! under that target in a child process, which says where each model lives and where to
//! connect; the statement goes over a read-only connection of the target's own. Going
//! offline closes those connections with the live one.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use s2_engine::ConnectionStatus;
use s2_warehouse::{ConnectionDetails, StatementLog};

use crate::analysis::Analysis;
use crate::errors::{LiveError, SharedBuildError};
use crate::preview::{CancelToken, ConnectionSlot, LiveConnection, ScratchJob};
use crate::protocol::AcceptedTarget;
use crate::scratch::prepare_target_names;
use crate::scratch_run::{ScratchStatement, find_named_statement};
use crate::{ConnectRequest, ResolvedTarget, SharedBuildRequest, WarehouseConnector};

const STATEMENT_LOG: &str = "live/statements.sql";

/// The connections to other targets, by target. The metadata worker empties it when the
/// live connection closes.
pub type TargetConnections = Arc<Mutex<BTreeMap<String, Arc<LiveConnection>>>>;

/// What a run on another target needs besides the statement the editor's names give.
pub struct OtherTarget {
    pub accepted: AcceptedTarget,
    /// The file's text, to fill in `ref` again with the target's names.
    pub text: String,
    pub analysis: Analysis,
    pub driver_path: Option<PathBuf>,
    /// How often the project was read whole: a target is resolved again after.
    pub full_reads: u64,
}

/// A target's resolution, kept until the project is read whole again.
struct KeptTarget {
    full_reads: u64,
    answer: Result<ResolvedTarget, SharedBuildError>,
}

/// How the live worker reaches other targets.
pub struct RunTargets {
    connector: Arc<dyn WarehouseConnector>,
    /// `target` is filled in per request.
    ask: SharedBuildRequest,
    kept: Mutex<BTreeMap<String, KeptTarget>>,
    live: ConnectionSlot,
    connections: TargetConnections,
}

impl RunTargets {
    pub fn new(
        connector: Arc<dyn WarehouseConnector>,
        ask: SharedBuildRequest,
        live: ConnectionSlot,
        connections: TargetConnections,
    ) -> Self {
        RunTargets {
            connector,
            ask,
            kept: Mutex::new(BTreeMap::new()),
            live,
            connections,
        }
    }

    /// Asked once per target and full read of the project, a failure included; a
    /// cancelled look-up is not kept.
    pub fn resolve(
        &self,
        target: &str,
        full_reads: u64,
        token: &CancelToken,
    ) -> Result<ResolvedTarget, SharedBuildError> {
        if let Some(kept) = lock(&self.kept).get(target)
            && kept.full_reads == full_reads
        {
            return kept.answer.clone();
        }
        let cancelled = || token.is_cancelled();
        if cancelled() {
            return Err(SharedBuildError::Cancelled);
        }
        let ask = SharedBuildRequest {
            target: target.to_string(),
            ..self.ask.clone()
        };
        let answer = self.connector.resolve_target(&ask, &cancelled);
        if answer.is_err() && cancelled() {
            return Err(SharedBuildError::Cancelled);
        }
        let kept = KeptTarget {
            full_reads,
            answer: answer.clone(),
        };
        lock(&self.kept).insert(target.to_string(), kept);
        answer
    }

    /// The statement with `ref` filled in for the job's target, and the connection
    /// to send it on, opened when there is none yet for these details.
    pub fn prepare(
        &self,
        job: &ScratchJob,
        other: &OtherTarget,
    ) -> Result<(Arc<LiveConnection>, ScratchStatement), LiveError> {
        let target = &job.target;
        let resolved = self
            .resolve(target, other.full_reads, &job.token)
            .map_err(LiveError::TargetNotResolved)?;
        let details = match &resolved.connection {
            ConnectionStatus::Ready(details) => details,
            refused => {
                return Err(LiveError::RunRefused(describe_target_refusal(
                    target, refused,
                )));
            }
        };
        let accepted = &other.accepted;
        let same = accepted.host == details.host()
            && accepted.port == details.port()
            && accepted.user == details.user();
        if !same {
            return Err(LiveError::TargetChanged {
                target: target.clone(),
                address: details.address(),
                user: details.user(),
            });
        }
        let names = prepare_target_names(&other.analysis, &resolved.build);
        let (line, character) = (job.statement.line, job.statement.character);
        let statement = find_named_statement(&other.text, line, character, &names)
            .map_err(|none| LiveError::RunRefused(none.describe().to_string()))?;
        let connection = self.connect(target, details, other.driver_path.clone())?;
        Ok((connection, statement))
    }

    fn connect(
        &self,
        target: &str,
        details: &ConnectionDetails,
        driver_path: Option<PathBuf>,
    ) -> Result<Arc<LiveConnection>, LiveError> {
        if let Some(open) = lock(&self.connections).get(target)
            && open.details == *details
        {
            return Ok(open.clone());
        }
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
        let connection = Arc::new(LiveConnection {
            warehouse,
            details: details.clone(),
        });
        // Held while the live connection is looked at: going offline in the meantime
        // either is seen here or empties the map after this insert.
        let mut connections = lock(&self.connections);
        if lock(&self.live).is_none() {
            drop(connections);
            let _ = connection.warehouse.close();
            return Err(LiveError::Offline);
        }
        if let Some(replaced) =
            connections.insert(target.to_string(), connection.clone())
        {
            let _ = replaced.warehouse.close();
        }
        Ok(connection)
    }
}

/// Closes every connection to another target.
pub fn close_target_connections(connections: &TargetConnections) {
    let closed = std::mem::take(&mut *lock(connections));
    for connection in closed.into_values() {
        let _ = connection.warehouse.close();
    }
}

/// Why a statement cannot run on the target, as going live there would say it.
fn describe_target_refusal(target: &str, status: &ConnectionStatus) -> String {
    let refusal = status.describe_refusal().unwrap_or_default();
    match refusal.strip_prefix("Cannot go live: ") {
        Some(reason) => format!("Cannot run on target {target}: {reason}"),
        None => refusal,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_names_the_target_it_was_for() {
        let needs = ConnectionStatus::NeedsVariables(vec!["PROD_PASSWORD".to_string()]);
        let text = describe_target_refusal("prod", &needs);
        assert!(
            text.starts_with(
                "Cannot run on target prod: the dbt profile needs PROD_PASSWORD"
            ),
            "{text}"
        );
        let other = ConnectionStatus::NotSingleStore {
            profile: "shop".to_string(),
            target: "prod".to_string(),
            adapter_type: "postgres".to_string(),
        };
        assert_eq!(
            describe_target_refusal("prod", &other),
            "Cannot run on target prod: target prod of profile shop is of type \
             postgres. dbt S2 connects to SingleStore only."
        );
    }
}
