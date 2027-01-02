//! [`OsClock`] returns the greatest source reading seen so far. [`OsEntropy`] reads each draw as 16 bytes of a
//! device and panics with [`SHORT_READ`] where the device cannot fill a draw. On Linux, [`exchange::names`]
//! exchanges two directory entries, [`cache`] leases files and drops their cached pages, and [`nowait`] sends
//! without waiting. On Unix, [`sigchld`] restores the default action of `SIGCHLD` and looks for a child's end.
//! [`signals`] registers a stop by SIGTERM or SIGINT and ignores `SIGXFSZ`.
//! On Unix, [`nowait::wait_writable`] and [`nowait::wait_readable`] wait indefinitely for readiness or a terminal event,
//! and [`nowait::readable_within`] bounds that wait.
//! [`nowait::pipe`] makes a pipe whose read end waits for no byte, and [`nowait::held`] counts what a pipe holds.
//!
//! [`cache::lock_index`] requests a nonblocking exclusive record lock on byte 128 of the index file.
//!
//! [`cache::pinned`] opens a path by `openat2` and limits the links and mounts that it follows, [`cache::tick`] reads the
//! time of the kernel's tick, and [`dumps::put`] writes through a borrowed descriptor.

#![deny(unsafe_code)]

#[allow(unsafe_code)]
pub mod cache;
#[cfg(unix)]
#[allow(unsafe_code)]
pub mod dumps;
#[allow(unsafe_code)]
pub mod exchange;
#[allow(unsafe_code)]
pub mod nowait;
#[allow(unsafe_code)]
pub mod sigchld;
#[cfg(unix)]
#[allow(unsafe_code)]
pub mod signals;

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::records::Timestamp;

/// The device that [`OsEntropy::system`] opens for reading.
pub const RANDOM_DEVICE: &str = "/dev/urandom";

/// The panic message of a draw that the device cannot fill with 16 bytes.
pub const SHORT_READ: &str = "the random device gave fewer than 16 bytes for one draw";

type Source = Box<dyn Fn() -> Timestamp + Send + Sync>;

/// The readings of one `OsClock` never decrease over the value's life; a new value starts again from its
/// source's first reading.
pub struct OsClock {
    source: Source,
    last: Mutex<Timestamp>,
}

impl OsClock {
    pub fn new(source: impl Fn() -> Timestamp + Send + Sync + 'static) -> Self {
        Self {
            source: Box::new(source),
            last: Mutex::new(Timestamp::from_millis(0)),
        }
    }

    /// A clock over [`system_millis`].
    #[must_use]
    pub fn system() -> Self {
        Self::new(system_millis)
    }
}

impl fmt::Debug for OsClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let last = *self.last.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("OsClock")
            .field("last", &last)
            .finish_non_exhaustive()
    }
}

/// Milliseconds since the Unix epoch: 0 before the epoch, `u64::MAX` past its range.
#[must_use]
pub fn system_millis() -> Timestamp {
    epoch_millis(SystemTime::now())
}

fn epoch_millis(time: SystemTime) -> Timestamp {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    Timestamp::from_millis(u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

impl Clock for OsClock {
    /// Concurrent `now` calls can call the source at the same time.
    fn now(&self) -> Timestamp {
        let read = (self.source)();
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        *last = (*last).max(read);
        *last
    }
}

/// Each draw is 16 bytes of the device as a little-endian `u128`.
pub struct OsEntropy {
    device: Mutex<Box<dyn Read + Send>>,
}

impl OsEntropy {
    pub fn new(device: impl Read + Send + 'static) -> Self {
        Self {
            device: Mutex::new(Box::new(device)),
        }
    }

    /// Opens [`RANDOM_DEVICE`] read-only once; the source holds the descriptor for its life.
    ///
    /// # Errors
    ///
    /// The error of the device's open.
    pub fn system() -> std::io::Result<Self> {
        File::open(RANDOM_DEVICE).map(Self::new)
    }
}

impl fmt::Debug for OsEntropy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OsEntropy").finish_non_exhaustive()
    }
}

impl Entropy for OsEntropy {
    /// # Panics
    ///
    /// Panics with [`SHORT_READ`] where the device ends or fails before it gives 16 bytes.
    fn next_u128(&self) -> u128 {
        let mut draw = [0; 16];
        let mut device = self.device.lock().unwrap_or_else(PoisonError::into_inner);
        let filled = device.read_exact(&mut draw).is_ok();
        drop(device);
        assert!(filled, "{SHORT_READ}");
        u128::from_le_bytes(draw)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Weak};
    use std::time::{Duration, UNIX_EPOCH};

    use tod_core::ports::clock::Clock;
    use tod_core::records::Timestamp;

    use super::{OsClock, epoch_millis};

    #[test]
    fn epoch_readings_convert_to_whole_milliseconds() {
        for (time, millis) in [
            (UNIX_EPOCH + Duration::from_micros(10_999), 10),
            (UNIX_EPOCH + Duration::from_millis(9), 9),
            (UNIX_EPOCH, 0),
            (UNIX_EPOCH - Duration::from_millis(1), 0),
        ] {
            assert_eq!(epoch_millis(time).as_millis(), millis);
        }
        let overflow = Duration::from_millis(u64::MAX) + Duration::from_millis(1);
        if let Some(time) = UNIX_EPOCH.checked_add(overflow) {
            assert_eq!(epoch_millis(time).as_millis(), u64::MAX);
        }
    }

    #[test]
    fn the_source_runs_outside_the_lock_and_the_greatest_reading_wins() {
        let reads = AtomicU64::new(0);
        let clock = Arc::new_cyclic(|weak: &Weak<OsClock>| {
            let weak = weak.clone();
            OsClock::new(move || {
                if reads.fetch_add(1, Ordering::SeqCst) > 0 {
                    return Timestamp::from_millis(12);
                }
                let clock = weak.upgrade().expect("the clock");
                assert!(
                    clock.last.try_lock().is_ok(),
                    "the source runs outside the lock"
                );
                assert_eq!(clock.now().as_millis(), 12);
                Timestamp::from_millis(10)
            })
        });
        assert_eq!(clock.now().as_millis(), 12);
    }
}
