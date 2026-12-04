//! Row cap, byte cap and row handling, the same for every adapter.

use std::time::Instant;

use arrow::datatypes::SchemaRef;
use arrow::record_batch::RecordBatch;

use crate::{QueryLimits, QueryResult, RowHandling, StoppedBy};

/// Takes batches as they arrive and says when to stop reading.
pub struct ResultCollector {
    limits: QueryLimits,
    started: Instant,
    batches: Vec<RecordBatch>,
    rows: usize,
    bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collected {
    ReadMore,
    /// Stop reading: cancel the statement before releasing the result.
    Stop(StoppedBy),
}

impl ResultCollector {
    pub fn new(limits: &QueryLimits, started: Instant) -> ResultCollector {
        ResultCollector {
            limits: *limits,
            started,
            batches: Vec::new(),
            rows: 0,
            bytes: 0,
        }
    }

    pub fn take(&mut self, batch: RecordBatch) -> Collected {
        if batch.num_rows() == 0 {
            return Collected::ReadMore;
        }
        if self.rows >= self.limits.max_rows {
            return Collected::Stop(StoppedBy::RowCap);
        }
        let batch_bytes = batch.get_array_memory_size();
        if self.bytes + batch_bytes > self.limits.max_bytes {
            return Collected::Stop(StoppedBy::ByteCap);
        }
        let room = self.limits.max_rows - self.rows;
        let kept = batch.num_rows().min(room);
        self.rows += kept;
        self.bytes += batch_bytes;
        if self.limits.rows == RowHandling::Keep {
            self.batches.push(batch.slice(0, kept));
        }
        match kept < batch.num_rows() {
            true => Collected::Stop(StoppedBy::RowCap),
            false => Collected::ReadMore,
        }
    }

    pub fn finish(self, schema: SchemaRef, stopped_by: StoppedBy) -> QueryResult {
        QueryResult {
            schema,
            batches: self.batches,
            rows: self.rows,
            bytes: self.bytes,
            stopped_by,
            elapsed: self.started.elapsed(),
        }
    }
}
