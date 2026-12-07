//! Stacks for the threads that walk a statement's tree.

use std::sync::{Mutex, PoisonError};

/// Room for every pass over a tree as deep as [`MAX_CHAIN`](crate::MAX_CHAIN) allows:
/// a debug build needs a tenth of it.
pub const WORK_STACK_BYTES: usize = 128 * 1024 * 1024;

/// Runs `work` on a thread with [`WORK_STACK_BYTES`] of stack, and waits for it; on the
/// calling thread when no such thread can start. A panic of `work` panics here.
pub fn run_with_large_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    let waiting = Mutex::new(Some(work));
    let take = || {
        waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    };
    let finished = std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .stack_size(WORK_STACK_BYTES)
            .spawn_scoped(scope, || take().map(|work| work()));
        match spawned {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => None,
        }
    });
    match finished {
        Some(result) => result,
        None => match take() {
            Some(work) => work(),
            None => unreachable!("work that did not finish was not taken"),
        },
    }
}
