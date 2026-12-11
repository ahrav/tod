//! `Clock` reads a worker's time, with its in-memory adapter and its conformance suite.
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::records::Timestamp;

/// A worker's clock: the time prefix of the ids the worker mints. Every stored time is the record store's.
pub trait Clock: Send + Sync {
    /// Successive `now` calls return nondecreasing timestamps.
    #[must_use]
    fn now(&self) -> Timestamp;
}

/// The reading changes only through [`InMemoryClock::advance`] and [`InMemoryClock::set`], and each keeps it
/// nondecreasing.
#[derive(Debug)]
pub struct InMemoryClock {
    reading: Mutex<Timestamp>,
}

impl InMemoryClock {
    /// A clock that reads `start`.
    #[must_use]
    pub const fn new(start: Timestamp) -> Self {
        Self {
            reading: Mutex::new(start),
        }
    }

    /// `advance` moves the reading forward by `millis`, saturating at the largest timestamp.
    pub fn advance(&self, millis: u64) {
        let mut reading = self.lock();
        *reading = Timestamp::from_millis(reading.as_millis().saturating_add(millis));
    }

    /// `set` moves the reading to `at` when `at` is later and keeps the reading otherwise.
    pub fn set(&self, at: Timestamp) {
        let mut reading = self.lock();
        *reading = (*reading).max(at);
    }

    fn lock(&self) -> MutexGuard<'_, Timestamp> {
        self.reading.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Clock for InMemoryClock {
    fn now(&self) -> Timestamp {
        *self.lock()
    }
}

/// `conformance` panics if any of 16 successive readings falls below the preceding reading.
pub fn conformance(clock: &dyn Clock) {
    let mut last = clock.now();
    for _ in 0..16 {
        let next = clock.now();
        assert!(next >= last, "two readings do not go back");
        last = next;
    }
}
