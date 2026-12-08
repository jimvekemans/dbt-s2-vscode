//! Locks that outlive a panic of another holder. A panicking render or request
//! poisons the lock it held; the guarded values are records and caches that the next
//! compile rewrites, so later requests read on instead of panicking in turn.

use std::sync::{
    Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::{Mutex, RwLock};

    use super::{lock, read, write};

    #[test]
    fn a_mutex_poisoned_by_a_panicking_holder_still_locks() {
        let mutex = Mutex::new(1);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _held = mutex.lock();
            panic!("a holder panics");
        }));
        assert!(mutex.is_poisoned());
        *lock(&mutex) += 1;
        assert_eq!(*lock(&mutex), 2);
    }

    #[test]
    fn a_rwlock_poisoned_by_a_panicking_writer_still_reads_and_writes() {
        let rwlock = RwLock::new(1);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _held = rwlock.write();
            panic!("a writer panics");
        }));
        assert!(rwlock.is_poisoned());
        *write(&rwlock) += 1;
        assert_eq!(*read(&rwlock), 2);
    }
}
