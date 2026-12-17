//! The read-only port to SingleStore: statements only the guard and a few typed
//! builders can create, the `Warehouse` trait, its limits and errors, and a fake.

mod collect;
mod connection;
mod contract;
mod decorators;
mod fake;
mod guard;
mod identity;
mod reading;
mod statements;

use std::path::PathBuf;
use std::time::Duration;

use arrow::datatypes::SchemaRef;
use arrow::record_batch::RecordBatch;

pub use collect::{Collected, ResultCollector};
pub use connection::{
    ConnectionDetails, Encryption, ResourcePool, Secret, SessionSetup,
    SessionStatement, SettingValue,
};
pub use contract::check_port_contract;
pub use decorators::{LoggedWarehouse, PrintSqlWarehouse, StatementLog};
pub use fake::{FakeAnswer, FakeWarehouse};
pub use guard::{NotReadOnly, ReadOnlySql, RefusalReason, prepare_read_only_statement};
pub use identity::{
    SessionDetails, WarehouseIdentity, check_reading_answer, check_string_rules,
};
pub use s2_catalog::ConversionLevel;
pub use statements::{
    MAX_NAMES_PER_STATEMENT, StatementKind, explain_statement, identify_statement,
    list_columns_statement, list_tables_statement, profile_statement,
    reading_check_statement, session_details_statement, show_profile_statement,
    standardize_database_name,
};

/// Read-only access to the warehouse. There is no `execute`: every statement is a
/// [`ReadOnlySql`]. One statement runs at a time per channel; channels run side by side.
pub trait Warehouse: Send + Sync {
    fn query(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
        limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError>;

    /// Column names and types, without rows.
    fn describe(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
    ) -> Result<ResultShape, WarehouseError>;

    /// Safe to call from any thread while `query` runs on another.
    fn cancel_running(&self, channel: Channel)
    -> Result<CancelOutcome, WarehouseError>;

    fn close(&self) -> Result<(), WarehouseError>;

    /// Ends the channel's session when nothing runs on it, so that it does not stay on
    /// the warehouse; the next statement on the channel opens a new one. A channel with
    /// a statement running is left alone.
    fn close_session(&self, channel: Channel) -> Result<(), WarehouseError>;

    /// How the server converts values, as its session reported when it opened;
    /// `None` when that is not known.
    fn conversion_level(&self) -> Option<ConversionLevel> {
        None
    }
}

/// How many queries run side by side, each on a lane of its own.
pub const QUERY_LANES: usize = 4;

/// One of the `QUERY_LANES` sessions the user's own queries run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Lane(u8);

impl Lane {
    /// Every lane, the lowest first.
    pub const ALL: [Lane; QUERY_LANES] = [Lane(0), Lane(1), Lane(2), Lane(3)];

    /// The lane at `index`, 0-based; `None` from `QUERY_LANES` on.
    pub fn new(index: usize) -> Option<Lane> {
        Lane::ALL.get(index).copied()
    }

    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    /// `query 1` to `query 4`: lanes are numbered from 1 where a person reads them.
    pub fn name(self) -> &'static str {
        ["query 1", "query 2", "query 3", "query 4"][self.index()]
    }
}

/// Each channel is its own session: the user's statement does not wait for
/// metadata reads, nor the other way round, and each query runs on a lane of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Checks on save, explains and profiles, and the command line.
    Interactive,
    Metadata,
    /// One query the user started; it does not wait for another lane.
    Query(Lane),
}

impl Channel {
    /// Every channel: interactive, metadata, then the lanes.
    pub const ALL: [Channel; 2 + QUERY_LANES] = [
        Channel::Interactive,
        Channel::Metadata,
        Channel::Query(Lane::ALL[0]),
        Channel::Query(Lane::ALL[1]),
        Channel::Query(Lane::ALL[2]),
        Channel::Query(Lane::ALL[3]),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Channel::Interactive => "interactive",
            Channel::Metadata => "metadata",
            Channel::Query(lane) => lane.name(),
        }
    }

    /// The channel's place in `Channel::ALL`, for tables with an entry per channel.
    pub fn index(self) -> usize {
        match self {
            Channel::Interactive => 0,
            Channel::Metadata => 1,
            Channel::Query(lane) => 2 + lane.index(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowHandling {
    Keep,
    /// Count the rows and drop them as they arrive (profile).
    CountAndDiscard,
}

/// How long a statement may run before it is stopped on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeLimit {
    Within(Duration),
    /// Only the caller's cancel stops it: the caller owns the clock.
    Unlimited,
}

impl TimeLimit {
    /// The time allowed, or `None` for no limit.
    pub fn within(self) -> Option<Duration> {
        match self {
            TimeLimit::Within(limit) => Some(limit),
            TimeLimit::Unlimited => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryLimits {
    pub max_rows: usize,
    pub max_bytes: usize,
    pub timeout: TimeLimit,
    pub rows: RowHandling,
}

impl QueryLimits {
    /// 200 rows, 16 MiB, 60 s.
    pub fn preview() -> QueryLimits {
        QueryLimits {
            max_rows: 200,
            max_bytes: 16 * 1024 * 1024,
            timeout: TimeLimit::Within(Duration::from_secs(60)),
            rows: RowHandling::Keep,
        }
    }

    /// Column and table lists: every row, 256 MiB, 60 s.
    pub fn catalog() -> QueryLimits {
        QueryLimits {
            max_rows: usize::MAX,
            max_bytes: 256 * 1024 * 1024,
            ..QueryLimits::preview()
        }
    }

    pub fn max_rows(mut self, max_rows: usize) -> Self {
        self.max_rows = max_rows;
        self
    }

    pub fn max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = TimeLimit::Within(timeout);
        self
    }

    /// The statement runs until it ends or is cancelled.
    pub fn no_time_limit(mut self) -> Self {
        self.timeout = TimeLimit::Unlimited;
        self
    }

    pub fn rows(mut self, rows: RowHandling) -> Self {
        self.rows = rows;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoppedBy {
    EndOfResult,
    /// More rows exist than were kept.
    RowCap,
    ByteCap,
}

#[derive(Debug, Clone)]
pub struct QueryResult {
    pub schema: SchemaRef,
    /// Empty with `RowHandling::CountAndDiscard`.
    pub batches: Vec<RecordBatch>,
    pub rows: usize,
    pub bytes: usize,
    pub stopped_by: StoppedBy,
    pub elapsed: Duration,
}

#[derive(Debug, Clone)]
pub struct ResultShape {
    pub schema: SchemaRef,
}

impl ResultShape {
    /// Name and engine type of every column; the engine type is the driver's
    /// `sql.database_type_name`, else the Arrow type.
    pub fn columns(&self) -> Vec<(String, String)> {
        self.schema
            .fields()
            .iter()
            .map(|field| {
                let engine_type = field
                    .metadata()
                    .get("sql.database_type_name")
                    .cloned()
                    .unwrap_or_else(|| field.data_type().to_string());
                (field.name().clone(), engine_type)
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    Cancelled,
    NothingRunning,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WarehouseError {
    #[error("Cannot reach {address} ({reason}). dbt S2 stays offline.")]
    Unreachable { address: String, reason: String },
    #[error(
        "SingleStore refused the login for {user} on {address} ({code}). Check the user \
         and password in your dbt profile. dbt S2 stays offline."
    )]
    AccessDenied {
        user: String,
        address: String,
        code: i32,
    },
    #[error(
        "Cannot connect to {address} with encryption ({reason}). dbt S2 stays offline."
    )]
    Tls { address: String, reason: String },
    #[error(
        "Cannot go live: the SingleStore driver was not found. Tried:\n{}\nSet \
         dbtS2.live.driverPath to the file, then restart the dbt S2 server.",
        list_paths(tried)
    )]
    DriverNotFound { tried: Vec<PathBuf> },
    #[error(
        "Cannot go live: {} is not a SingleStore driver that loads here ({reason}).",
        path.display()
    )]
    DriverUnusable { path: PathBuf, reason: String },
    #[error(
        "Cannot go live: the SingleStore driver was already loaded from {}. To use {}, \
         restart the dbt S2 server.",
        loaded.display(),
        requested.display()
    )]
    DriverAlreadyLoaded { loaded: PathBuf, requested: PathBuf },
    #[error(
        "Cannot go live: the dbt profile's {key} {problem}. dbt S2 does not send it to \
         the driver."
    )]
    UnsafeSetting { key: String, problem: String },
    #[error("Cannot go live: the dbt profile cannot be used to connect: {message}")]
    Profile { message: String },
    #[error(
        "Cannot go live: this session uses sql_mode {mode}, which changes where text \
         values end. dbt S2 cannot promise read-only statements under it."
    )]
    StringRules { mode: String },
    #[error(
        "SingleStore at {address} reads comments or strings differently from dbt S2 \
         ({difference}). dbt S2 stays offline."
    )]
    ReadingRules { address: String, difference: String },
    #[error("{message} (SingleStore {code})")]
    Rejected {
        code: i32,
        sqlstate: String,
        message: String,
    },
    #[error("cancelled")]
    Cancelled,
    #[error("stopped after {} (time limit)", describe_duration(*after))]
    TimedOut { after: Duration },
    #[error(
        "the connection to SingleStore was lost ({reason}); the next statement reconnects"
    )]
    Lost { reason: String },
}

fn list_paths(paths: &[PathBuf]) -> String {
    let lines: Vec<String> = paths
        .iter()
        .map(|path| format!("  {}", path.display()))
        .collect();
    lines.join("\n")
}

/// `0.4 s` below ten seconds, `12 s` from ten, `1 min 05 s` from sixty.
pub fn describe_duration(duration: Duration) -> String {
    let seconds = duration.as_secs_f64();
    if seconds < 10.0 {
        return format!("{seconds:.1} s");
    }
    let whole = duration.as_secs();
    match whole {
        0..60 => format!("{whole} s"),
        _ => format!("{} min {:02} s", whole / 60, whole % 60),
    }
}

#[cfg(test)]
mod tests;
