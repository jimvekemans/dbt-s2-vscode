//! The metadata worker: connects when the client asks to go live, reads column lists,
//! and hands what it read to the index worker. Requests come with their id and are
//! answered when the work is done, so the main thread never waits on the warehouse.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use crossbeam_channel::{Receiver, Sender};
use lsp_server::{ErrorCode, RequestId, Response};
use lsp_types::MessageType;
use s2_catalog::RelationKey;
use s2_engine::ConnectionStatus;
use s2_live::{
    RelationToSync, WarehouseAddress, prepare_snapshot_path, read_warehouse_snapshot,
    sync_catalog, write_warehouse_snapshot,
};
use s2_warehouse::{ConnectionDetails, StatementLog, Warehouse, WarehouseError};
use serde::Serialize;

use crate::errors::LiveError;
use crate::preview::{ConnectionSlot, LiveConnection};
use crate::protocol::{
    ConnectionPhase, ConnectionState, ConnectionTarget, GoLiveResult,
};
use crate::run_target::{TargetConnections, close_target_connections};
use crate::worker::{ApplyRequest, SyncReply, WorkerCommand, WorkerEvent, answer_sync};
use crate::{ConnectRequest, WarehouseConnector};

/// Warehouse columns older than this are read again on going live.
pub const REFRESH_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const STATEMENT_LOG: &str = "live/statements.sql";

pub enum MetaCommand {
    GoLive {
        id: RequestId,
        details: ConnectionDetails,
        driver_path: Option<PathBuf>,
        relations: Vec<RelationToSync>,
    },
    GoOffline {
        id: RequestId,
    },
    Sync {
        id: RequestId,
        relations: Vec<RelationToSync>,
    },
    Shutdown,
}

/// What the main thread shows of the connection.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveState {
    pub phase: ConnectionPhase,
    pub message: Option<String>,
}

pub fn spawn_meta_worker(
    cache_dir: PathBuf,
    connector: Arc<dyn WarehouseConnector>,
    events: Sender<WorkerEvent>,
    index: Sender<WorkerCommand>,
    shared: ConnectionSlot,
    targets: TargetConnections,
) -> std::io::Result<(Sender<MetaCommand>, JoinHandle<()>)> {
    let (commands, received) = crossbeam_channel::unbounded();
    let handle = std::thread::Builder::new()
        .name("dbt-s2-meta".to_string())
        .spawn(move || {
            let mut worker = MetaWorker {
                cache_dir,
                connector,
                events,
                index,
                warehouse: None,
                details: None,
                shared,
                targets,
            };
            worker.run(&received);
        })?;
    Ok((commands, handle))
}

/// Where going live would connect, or why it cannot, for a consent prompt.
pub fn describe_connection_target(status: &ConnectionStatus) -> ConnectionTarget {
    let message = status.describe_refusal().unwrap_or_default();
    match status {
        ConnectionStatus::Ready(details) => ConnectionTarget::Ready {
            host: details.host(),
            port: details.port(),
            user: details.user(),
            profile: details.profile().to_string(),
            target: details.target().to_string(),
            database: details.database(),
        },
        ConnectionStatus::NeedsVariables(variables) => {
            ConnectionTarget::NeedsVariables {
                variables: variables.clone(),
                message,
            }
        }
        ConnectionStatus::NotSingleStore { .. } => {
            ConnectionTarget::NotSingleStore { message }
        }
    }
}

/// The target live mode would use, when the profile names one.
pub fn find_target(status: &ConnectionStatus) -> Option<String> {
    match status {
        ConnectionStatus::Ready(details) => Some(details.target().to_string()),
        ConnectionStatus::NotSingleStore { target, .. } => Some(target.clone()),
        ConnectionStatus::NeedsVariables(_) => None,
    }
}

struct MetaWorker {
    cache_dir: PathBuf,
    connector: Arc<dyn WarehouseConnector>,
    events: Sender<WorkerEvent>,
    index: Sender<WorkerCommand>,
    warehouse: Option<Arc<dyn Warehouse>>,
    details: Option<ConnectionDetails>,
    /// What the live worker previews on.
    shared: ConnectionSlot,
    /// What it runs scratch statements on for other targets; closed with the live one.
    targets: TargetConnections,
}

impl MetaWorker {
    fn run(&mut self, commands: &Receiver<MetaCommand>) {
        for command in commands {
            match command {
                MetaCommand::GoLive {
                    id,
                    details,
                    driver_path,
                    relations,
                } => self.go_live(id, details, driver_path, relations),
                MetaCommand::GoOffline { id } => {
                    self.close();
                    let state = self.report(ConnectionPhase::Offline, None);
                    self.answer(id, Ok(state));
                }
                MetaCommand::Sync { id, relations } => {
                    self.sync(SyncReply::SyncCatalog(id), relations)
                }
                MetaCommand::Shutdown => break,
            }
        }
        self.close();
    }

    /// Reads the warehouse columns once live when there are none for this connection
    /// yet, or when they are older than a day.
    fn go_live(
        &mut self,
        id: RequestId,
        details: ConnectionDetails,
        driver_path: Option<PathBuf>,
        relations: Vec<RelationToSync>,
    ) {
        self.close();
        let address = details.address();
        let user = details.user();
        let connecting = format!("Connecting to {address} as {user}…");
        self.report(ConnectionPhase::Connecting, Some(connecting));
        let connected = self.connect(&details, driver_path);
        let warehouse = match connected {
            Ok(warehouse) => warehouse,
            Err(error) => {
                let failed = Some(error.to_string());
                let state = self.report(ConnectionPhase::Failed, failed);
                return self.answer(id, Ok(went_live(state)));
            }
        };
        *lock(&self.shared) = Some(Arc::new(LiveConnection {
            warehouse: warehouse.clone(),
            details: details.clone(),
        }));
        self.warehouse = Some(warehouse);
        let refresh = is_refresh_due(&self.cache_dir, &details);
        self.details = Some(details);
        let live = format!(
            "Live on {address} as {user}. dbt S2 only sends read-only statements."
        );
        let state = self.report(ConnectionPhase::Live, Some(live));
        match refresh {
            true => self.sync(SyncReply::GoLive(id, state), relations),
            false => self.answer(id, Ok(went_live(state))),
        }
    }

    fn connect(
        &self,
        details: &ConnectionDetails,
        driver_path: Option<PathBuf>,
    ) -> Result<Arc<dyn Warehouse>, LiveError> {
        let path = self.cache_dir.join(STATEMENT_LOG);
        let statement_log = match StatementLog::open(&path) {
            Ok(statement_log) => statement_log,
            Err(reason) => return Err(LiveError::StatementLog { path, reason }),
        };
        let request = ConnectRequest {
            details: details.clone(),
            driver_path,
            statement_log: Arc::new(statement_log),
        };
        Ok(self.connector.connect(&request)?)
    }

    /// The index worker applies what was read and answers `reply` with the report.
    fn sync(&mut self, reply: SyncReply, relations: Vec<RelationToSync>) {
        let (Some(warehouse), Some(details)) = (&self.warehouse, &self.details) else {
            return answer_sync(&self.events, reply, Err(LiveError::Offline));
        };
        let keys: Vec<RelationKey> = relations
            .iter()
            .map(|relation| relation.relation.clone())
            .collect();
        let snapshot = match sync_catalog(warehouse.as_ref(), &keys) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                if is_connection_gone(&error) {
                    self.close();
                    self.report(ConnectionPhase::Failed, Some(error.to_string()));
                }
                return answer_sync(&self.events, reply, Err(error.into()));
            }
        };
        let address = WarehouseAddress::of(details);
        let path = prepare_snapshot_path(&self.cache_dir, &address);
        if let Err(error) = write_warehouse_snapshot(&path, &address, &snapshot) {
            self.log(MessageType::WARNING, error.to_string());
        }
        let request = ApplyRequest {
            snapshot,
            relations,
            details: details.clone(),
            reply,
        };
        let _ = self
            .index
            .send(WorkerCommand::ApplyWarehouseColumns(Box::new(request)));
    }

    fn close(&mut self) {
        // In this order: the live worker opens a target's connection only while the
        // live one is there.
        *lock(&self.shared) = None;
        close_target_connections(&self.targets);
        if let Some(warehouse) = self.warehouse.take() {
            let _ = warehouse.close();
        }
        self.details = None;
    }

    fn report(
        &self,
        phase: ConnectionPhase,
        message: Option<String>,
    ) -> ConnectionState {
        let state = LiveState { phase, message };
        let _ = self.events.send(WorkerEvent::Connection(state.clone()));
        ConnectionState {
            phase: state.phase,
            target: self
                .details
                .as_ref()
                .map(|details| details.target().to_string()),
            message: state.message,
            columns_read_at: None,
            columns_age_seconds: None,
        }
    }

    fn answer<T: Serialize>(&self, id: RequestId, result: Result<T, LiveError>) {
        let _ = self
            .events
            .send(WorkerEvent::Answer(prepare_response(id, result)));
    }

    fn log(&self, level: MessageType, message: String) {
        let _ = self.events.send(WorkerEvent::Log(level, message));
    }
}

fn went_live(connection: ConnectionState) -> GoLiveResult {
    GoLiveResult {
        connection,
        sync: None,
        sync_error: None,
    }
}

pub fn prepare_response<T: Serialize>(
    id: RequestId,
    result: Result<T, LiveError>,
) -> Response {
    match result.map(|value| serde_json::to_value(value)) {
        Ok(Ok(value)) => Response::new_ok(id, value),
        Ok(Err(error)) => {
            Response::new_err(id, ErrorCode::InternalError as i32, error.to_string())
        }
        Err(error) => error.into_response(id),
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn is_refresh_due(cache_dir: &Path, details: &ConnectionDetails) -> bool {
    let address = WarehouseAddress::of(details);
    let path = prepare_snapshot_path(cache_dir, &address);
    let Ok(kept) = read_warehouse_snapshot(&path, &address) else {
        return true;
    };
    let age = SystemTime::now()
        .duration_since(kept.read_at)
        .unwrap_or_default();
    age > REFRESH_AFTER
}

fn is_connection_gone(error: &WarehouseError) -> bool {
    matches!(
        error,
        WarehouseError::Lost { .. }
            | WarehouseError::Unreachable { .. }
            | WarehouseError::AccessDenied { .. }
            | WarehouseError::Tls { .. }
    )
}
