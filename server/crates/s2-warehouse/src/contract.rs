//! What every adapter of the port must do, checked against any `&dyn Warehouse`.

use std::thread;
use std::time::{Duration, Instant};

use crate::guard::prepare_read_only_statement;
use crate::identity::{WarehouseIdentity, check_string_rules};
use crate::statements::identify_statement;
use crate::{
    CancelOutcome, Channel, QueryLimits, RowHandling, StoppedBy, Warehouse,
    WarehouseError,
};

pub(crate) const CONTRACT_THREE_ROWS: &str =
    "select 1 as n union all select 2 union all select 3";
pub(crate) const CONTRACT_UNKNOWN_COLUMN: &str =
    "select s2_no_such_column from (select 1 as n) as t";
pub(crate) const CONTRACT_SLOW: &str = "select sleep(30)";

const CANCEL_WITHIN: Duration = Duration::from_secs(2);

/// Panics, naming the broken promise, when `warehouse` does not keep the port's
/// contract. Sends only the identify statement and the three SELECTs above.
pub fn check_port_contract(warehouse: &dyn Warehouse) {
    check_identify(warehouse);
    check_limits(warehouse);
    check_describe_and_rejection(warehouse);
    check_cancel_from_another_thread(warehouse);
    check_timeout(warehouse);
    warehouse.close().expect("close");
    check_identify(warehouse);
    warehouse.close().expect("close a second time");
}

fn check_identify(warehouse: &dyn Warehouse) {
    for channel in [Channel::Interactive, Channel::Metadata] {
        let result = warehouse
            .query(&identify_statement(), channel, &QueryLimits::preview())
            .unwrap_or_else(|error| panic!("identify on {channel:?}: {error}"));
        assert_eq!(result.rows, 1, "identify returns one row");
        let identity = WarehouseIdentity::read(&result).expect("identify is readable");
        assert!(!identity.version.is_empty(), "identify names the version");
        check_string_rules(&identity).expect("default string rules");
    }
}

fn check_limits(warehouse: &dyn Warehouse) {
    let three_rows = prepare_read_only_statement(CONTRACT_THREE_ROWS).expect("guarded");
    let channel = Channel::Interactive;
    let all = warehouse
        .query(&three_rows, channel, &QueryLimits::preview())
        .expect("three rows");
    assert_eq!((all.rows, all.stopped_by), (3, StoppedBy::EndOfResult));
    assert_eq!(count_batch_rows(&all.batches), 3, "kept rows");

    let capped = warehouse
        .query(&three_rows, channel, &QueryLimits::preview().max_rows(2))
        .expect("two of three rows");
    assert_eq!((capped.rows, capped.stopped_by), (2, StoppedBy::RowCap));
    assert_eq!(count_batch_rows(&capped.batches), 2, "kept rows at the cap");

    let counted = warehouse
        .query(
            &three_rows,
            channel,
            &QueryLimits::preview().rows(RowHandling::CountAndDiscard),
        )
        .expect("counted rows");
    assert_eq!(counted.rows, 3, "rows counted");
    assert!(counted.batches.is_empty(), "counted rows are not kept");
}

fn check_describe_and_rejection(warehouse: &dyn Warehouse) {
    let three_rows = prepare_read_only_statement(CONTRACT_THREE_ROWS).expect("guarded");
    let shape = warehouse
        .describe(&three_rows, Channel::Metadata)
        .expect("describe");
    let names: Vec<String> =
        shape.columns().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["n"], "describe names the columns");

    let unknown =
        prepare_read_only_statement(CONTRACT_UNKNOWN_COLUMN).expect("guarded");
    for channel in [Channel::Interactive, Channel::Metadata] {
        match warehouse.query(&unknown, channel, &QueryLimits::preview()) {
            Err(WarehouseError::Rejected { code: 1054, .. }) => {}
            other => panic!("an unknown column is rejected with 1054, got {other:?}"),
        }
        match warehouse.describe(&unknown, channel) {
            Err(WarehouseError::Rejected { code: 1054, .. }) => {}
            other => panic!("describe rejects an unknown column with 1054: {other:?}"),
        }
    }
    check_identify(warehouse);
}

fn check_cancel_from_another_thread(warehouse: &dyn Warehouse) {
    let nothing = warehouse
        .cancel_running(Channel::Interactive)
        .expect("cancel");
    assert_eq!(nothing, CancelOutcome::NothingRunning, "nothing runs yet");
    let slow = prepare_read_only_statement(CONTRACT_SLOW).expect("guarded");
    thread::scope(|scope| {
        let running = scope.spawn(|| {
            warehouse.query(&slow, Channel::Interactive, &QueryLimits::preview())
        });
        let waited = Instant::now();
        while warehouse
            .cancel_running(Channel::Interactive)
            .expect("cancel")
            == CancelOutcome::NothingRunning
        {
            assert!(
                waited.elapsed() < Duration::from_secs(5),
                "the query never ran"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let cancelled_at = Instant::now();
        let other_channel = warehouse
            .query(
                &identify_statement(),
                Channel::Metadata,
                &QueryLimits::preview(),
            )
            .expect("the other channel answers while one is busy");
        assert_eq!(other_channel.rows, 1);
        let outcome = running.join().expect("the query thread");
        assert!(
            matches!(outcome, Err(WarehouseError::Cancelled)),
            "a cancelled query reports Cancelled, got {outcome:?}"
        );
        assert!(
            cancelled_at.elapsed() < CANCEL_WITHIN,
            "cancel took {:?}",
            cancelled_at.elapsed()
        );
    });
    check_identify(warehouse);
}

fn check_timeout(warehouse: &dyn Warehouse) {
    let slow = prepare_read_only_statement(CONTRACT_SLOW).expect("guarded");
    let limits = QueryLimits::preview().timeout(Duration::from_millis(500));
    let started = Instant::now();
    let outcome = warehouse.query(&slow, Channel::Metadata, &limits);
    assert!(
        matches!(outcome, Err(WarehouseError::TimedOut { .. })),
        "a query past its timeout reports TimedOut, got {outcome:?}"
    );
    assert!(
        started.elapsed() < Duration::from_millis(500) + CANCEL_WITHIN,
        "the timeout took {:?}",
        started.elapsed()
    );
    check_identify(warehouse);
}

fn count_batch_rows(batches: &[arrow::record_batch::RecordBatch]) -> usize {
    batches.iter().map(|batch| batch.num_rows()).sum()
}
