//! A hand-written fake of the port: answers programmed per statement text.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use arrow::array::{Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use s2_catalog::ConversionLevel;

use crate::collect::{Collected, ResultCollector};
use crate::contract::{CONTRACT_SLOW, CONTRACT_THREE_ROWS, CONTRACT_UNKNOWN_COLUMN};
use crate::statements::identify_statement;
use crate::{
    CancelOutcome, Channel, QueryLimits, QueryResult, ReadOnlySql, ResultShape,
    StoppedBy, TimeLimit, Warehouse, WarehouseError, WarehouseIdentity,
};

const DESCRIBE_TIMEOUT: TimeLimit = TimeLimit::Within(Duration::from_secs(60));

#[derive(Debug, Clone)]
pub enum FakeAnswer {
    /// At least one batch, for the schema; it may hold no rows.
    Rows(Vec<RecordBatch>),
    Error(WarehouseError),
    /// Runs until cancelled or timed out.
    UntilCancelled,
}

#[derive(Default)]
struct Run {
    cancelled: Mutex<bool>,
    wake: Condvar,
}

pub struct FakeWarehouse {
    answers: Mutex<HashMap<String, FakeAnswer>>,
    sent: Mutex<Vec<(Channel, String)>>,
    /// Held while a statement runs on the channel, one entry per channel.
    busy: [Mutex<()>; Channel::ALL.len()],
    running: [Mutex<Option<Arc<Run>>>; Channel::ALL.len()],
    /// The channels whose session was ended, in order.
    closed_sessions: Mutex<Vec<Channel>>,
}

impl Default for FakeWarehouse {
    fn default() -> Self {
        FakeWarehouse::new()
    }
}

impl FakeWarehouse {
    /// Knows the identify statement and what the port contract sends.
    pub fn new() -> FakeWarehouse {
        let fake = FakeWarehouse {
            answers: Mutex::new(HashMap::new()),
            sent: Mutex::new(Vec::new()),
            busy: std::array::from_fn(|_| Mutex::new(())),
            running: std::array::from_fn(|_| Mutex::new(None)),
            closed_sessions: Mutex::new(Vec::new()),
        };
        fake.answer(
            identify_statement().as_str(),
            FakeAnswer::Rows(vec![identity_batch()]),
        )
        .answer(
            CONTRACT_THREE_ROWS,
            FakeAnswer::Rows(vec![three_rows_batch()]),
        )
        .answer(
            CONTRACT_UNKNOWN_COLUMN,
            FakeAnswer::Error(WarehouseError::Rejected {
                code: 1054,
                sqlstate: "42S22".to_string(),
                message: "Unknown column 's2_no_such_column' in 'field list'"
                    .to_string(),
            }),
        )
        .answer(CONTRACT_SLOW, FakeAnswer::UntilCancelled)
    }

    pub fn answer(self, sql: &str, answer: FakeAnswer) -> Self {
        lock(&self.answers).insert(sql.to_string(), answer);
        self
    }

    /// Every statement received, in order.
    pub fn sent(&self) -> Vec<(Channel, String)> {
        lock(&self.sent).clone()
    }

    /// The channels `close_session` ended the session of, in order; a channel with a
    /// statement running is not among them.
    pub fn closed_sessions(&self) -> Vec<Channel> {
        lock(&self.closed_sessions).clone()
    }

    fn find_answer(&self, statement: &ReadOnlySql, channel: Channel) -> FakeAnswer {
        lock(&self.sent).push((channel, statement.as_str().to_string()));
        let answer = lock(&self.answers).get(statement.as_str()).cloned();
        answer.unwrap_or_else(|| {
            FakeAnswer::Error(WarehouseError::Rejected {
                code: 1064,
                sqlstate: "42000".to_string(),
                message: format!("the fake has no answer for {:?}", statement.as_str()),
            })
        })
    }

    /// Waits for a cancel or the timeout, and says which came first.
    fn run_until_cancelled(
        &self,
        channel: Channel,
        timeout: TimeLimit,
    ) -> WarehouseError {
        let run = Arc::new(Run::default());
        *lock(&self.running[channel.index()]) = Some(run.clone());
        let started = Instant::now();
        let mut cancelled = lock(&run.cancelled);
        while !*cancelled {
            let wait = match timeout_left(timeout, started) {
                Some(left) if left.is_zero() => break,
                Some(left) => left,
                None => NO_LIMIT_WAKE,
            };
            cancelled = run
                .wake
                .wait_timeout(cancelled, wait)
                .map(|(guard, _)| guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
        let was_cancelled = *cancelled;
        drop(cancelled);
        *lock(&self.running[channel.index()]) = None;
        match was_cancelled {
            true => WarehouseError::Cancelled,
            false => WarehouseError::TimedOut {
                after: started.elapsed(),
            },
        }
    }
}

impl Warehouse for FakeWarehouse {
    fn query(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
        limits: &QueryLimits,
    ) -> Result<QueryResult, WarehouseError> {
        let _one_at_a_time = lock(&self.busy[channel.index()]);
        let started = Instant::now();
        match self.find_answer(statement, channel) {
            FakeAnswer::Error(error) => Err(error),
            FakeAnswer::UntilCancelled => {
                Err(self.run_until_cancelled(channel, limits.timeout))
            }
            FakeAnswer::Rows(batches) => {
                let schema = batches
                    .first()
                    .map(|batch| batch.schema())
                    .unwrap_or_else(|| Arc::new(Schema::empty()));
                let mut collector = ResultCollector::new(limits, started);
                let mut stopped_by = StoppedBy::EndOfResult;
                for batch in batches {
                    if let Collected::Stop(reason) = collector.take(batch) {
                        stopped_by = reason;
                        break;
                    }
                }
                Ok(collector.finish(schema, stopped_by))
            }
        }
    }

    fn describe(
        &self,
        statement: &ReadOnlySql,
        channel: Channel,
    ) -> Result<ResultShape, WarehouseError> {
        let _one_at_a_time = lock(&self.busy[channel.index()]);
        match self.find_answer(statement, channel) {
            FakeAnswer::Error(error) => Err(error),
            FakeAnswer::UntilCancelled => {
                Err(self.run_until_cancelled(channel, DESCRIBE_TIMEOUT))
            }
            FakeAnswer::Rows(batches) => Ok(ResultShape {
                schema: batches
                    .first()
                    .map(|batch| batch.schema())
                    .unwrap_or_else(|| Arc::new(Schema::empty())),
            }),
        }
    }

    fn cancel_running(
        &self,
        channel: Channel,
    ) -> Result<CancelOutcome, WarehouseError> {
        let Some(run) = lock(&self.running[channel.index()]).clone() else {
            return Ok(CancelOutcome::NothingRunning);
        };
        *lock(&run.cancelled) = true;
        run.wake.notify_all();
        Ok(CancelOutcome::Cancelled)
    }

    fn close(&self) -> Result<(), WarehouseError> {
        for channel in Channel::ALL {
            self.cancel_running(channel)?;
        }
        Ok(())
    }

    fn close_session(&self, channel: Channel) -> Result<(), WarehouseError> {
        if self.busy[channel.index()].try_lock().is_ok() {
            lock(&self.closed_sessions).push(channel);
        }
        Ok(())
    }

    fn conversion_level(&self) -> Option<ConversionLevel> {
        let answer = lock(&self.answers)
            .get(identify_statement().as_str())
            .cloned();
        let Some(FakeAnswer::Rows(batches)) = answer else {
            return None;
        };
        let result = QueryResult {
            schema: batches.first()?.schema(),
            rows: batches.iter().map(RecordBatch::num_rows).sum(),
            batches,
            bytes: 0,
            stopped_by: StoppedBy::EndOfResult,
            elapsed: Duration::ZERO,
        };
        WarehouseIdentity::read(&result).ok()?.conversion_level
    }
}

/// How much of the time limit is left, `None` for no limit.
fn timeout_left(timeout: TimeLimit, started: Instant) -> Option<Duration> {
    timeout
        .within()
        .map(|limit| limit.saturating_sub(started.elapsed()))
}

/// A statement with no time limit waits in steps this long for its cancel.
const NO_LIMIT_WAKE: Duration = Duration::from_secs(3600);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn identity_batch() -> RecordBatch {
    let text = |name: &str| Field::new(name, DataType::Utf8, true);
    let schema = Schema::new(vec![
        text("current_user()"),
        text("@@memsql_version"),
        text("@@sql_mode"),
        text("@@data_conversion_compatibility_level"),
    ]);
    RecordBatch::try_new(
        Arc::new(schema),
        vec![
            Arc::new(StringArray::from(vec!["fake@%"])),
            Arc::new(StringArray::from(vec!["10.10.0"])),
            Arc::new(StringArray::from(vec![
                "STRICT_ALL_TABLES,NO_AUTO_CREATE_USER",
            ])),
            Arc::new(StringArray::from(vec!["8.0"])),
        ],
    )
    .expect("a fixed batch")
}

fn three_rows_batch() -> RecordBatch {
    let schema = Schema::new(vec![Field::new("n", DataType::Int64, false)]);
    RecordBatch::try_new(
        Arc::new(schema),
        vec![Arc::new(Int64Array::from(vec![1, 2, 3]))],
    )
    .expect("a fixed batch")
}
