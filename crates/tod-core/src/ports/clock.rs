use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::records::Timestamp;

pub trait Clock: Send + Sync {
    /// Successive `now` calls return nondecreasing timestamps.
    #[must_use]
    fn now(&self) -> Timestamp;
}

/// The reading of a clock from [`InMemoryClock::new`] changes only through [`InMemoryClock::advance`] and
/// [`InMemoryClock::set`], and each keeps it nondecreasing.
#[derive(Debug)]
pub struct InMemoryClock {
    reading: Mutex<Timestamp>,
    tick: u64,
}

impl InMemoryClock {
    #[must_use]
    pub const fn new(start: Timestamp) -> Self {
        Self {
            reading: Mutex::new(start),
            tick: 0,
        }
    }

    /// The reading starts at `start`. Each `now` call returns the current reading, then advances it by one
    /// millisecond, saturating at the largest timestamp.
    #[must_use]
    pub const fn ticking(start: Timestamp) -> Self {
        Self {
            reading: Mutex::new(start),
            tick: 1,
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
        let mut reading = self.lock();
        let now = *reading;
        *reading = Timestamp::from_millis(now.as_millis().saturating_add(self.tick));
        now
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
