//! The host clock a store reads, as a plain function value.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tod_core::records::Timestamp;

/// The host clock of a store: each call returns the host's reading in milliseconds.
pub type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// The system's wall clock in milliseconds since the Unix epoch, 0 for a clock before the epoch and the largest
/// time for one past the range.
#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(|| {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        Timestamp::from_millis(millis)
    })
}

/// A clock that reads `at` at every call.
#[must_use]
pub fn fixed_clock(at: Timestamp) -> Clock {
    Arc::new(move || at)
}

/// A clock whose readings a test sets: every clone of the returned function reads the cell.
#[must_use]
pub fn cell_clock(cell: Arc<AtomicU64>) -> Clock {
    Arc::new(move || Timestamp::from_millis(cell.load(Ordering::SeqCst)))
}
