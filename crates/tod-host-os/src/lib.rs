//! [`OsClock`] returns the greatest source reading seen so far. [`OsEntropy`] reads each draw as 16 bytes of a
//! device and panics with [`SHORT_READ`] where the device cannot fill a draw.

#![forbid(unsafe_code)]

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

/// Milliseconds since the Unix epoch: 0 before the epoch, `u64::MAX` past its range.
#[must_use]
pub fn system_millis() -> Timestamp {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Timestamp::from_millis(u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

impl Clock for OsClock {
    fn now(&self) -> Timestamp {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        *last = (*last).max((self.source)());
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

impl Entropy for OsEntropy {
    /// # Panics
    ///
    /// Panics with [`SHORT_READ`] where the device ends or fails before it gives 16 bytes.
    fn next_u128(&self) -> u128 {
        let mut draw = [0; 16];
        let mut device = self.device.lock().unwrap_or_else(PoisonError::into_inner);
        if device.read_exact(&mut draw).is_err() {
            panic!("{SHORT_READ}");
        }
        u128::from_le_bytes(draw)
    }
}
