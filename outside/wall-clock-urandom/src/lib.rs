//! `WallClock` adapts the host's wall time to the port `Clock`; `DeviceDraws` and `SeededDraws` adapt the random
//! device and a SplitMix64 stream to the port `Entropy`.

use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::records::Timestamp;

#[cfg(feature = "mutants")]
pub mod broken;
pub mod compare;
pub mod further;
pub mod sequence;

/// A time source: each call returns milliseconds since the Unix epoch.
pub type Millis = Box<dyn Fn() -> u64 + Send + Sync>;

pub type Device = Box<dyn Read + Send>;

/// The host's wall time in whole milliseconds since the Unix epoch. A host time before the epoch reads 0, and
/// a count above `u64::MAX` reads `u64::MAX`.
#[must_use]
pub fn system_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// `now` returns the running maximum of source readings for each `WallClock` instance. A reading is therefore
/// at least every reading that an earlier completed call returned, on any thread, while the source steps back.
pub struct WallClock {
    source: Millis,
    greatest: AtomicU64,
}

impl WallClock {
    #[must_use]
    pub fn system() -> Self {
        Self::over(system_millis)
    }

    /// `now` calls `source` once for each reading.
    #[must_use]
    pub fn over(source: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self {
            source: Box::new(source),
            greatest: AtomicU64::new(0),
        }
    }
}

impl Clock for WallClock {
    fn now(&self) -> Timestamp {
        let read = (self.source)();
        let before = self.greatest.fetch_max(read, Ordering::SeqCst);
        Timestamp::from_millis(before.max(read))
    }
}

/// Each draw is the next 16 bytes of the device, most significant byte first. One lock covers the 16 bytes of
/// a draw, so overlapping calls read disjoint bytes. A device that fails or ends inside a draw panics the
/// caller after the lock is released.
pub struct DeviceDraws {
    device: Mutex<Device>,
}

impl DeviceDraws {
    /// # Errors
    ///
    /// `system` propagates any error from opening `/dev/urandom`.
    pub fn system() -> std::io::Result<Self> {
        Ok(Self::over(File::open("/dev/urandom")?))
    }

    #[must_use]
    pub fn over(device: impl Read + Send + 'static) -> Self {
        Self {
            device: Mutex::new(Box::new(device)),
        }
    }
}

impl Entropy for DeviceDraws {
    fn next_u128(&self) -> u128 {
        let mut bytes = [0; 16];
        let read = self
            .device
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .read_exact(&mut bytes);
        if let Err(error) = read {
            panic!("the random device gave no whole draw: {error}");
        }
        u128::from_be_bytes(bytes)
    }
}

const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

/// The SplitMix64 output for the state `z`.
#[must_use]
pub const fn mixed(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The draw that follows the SplitMix64 state `state`: the next two outputs, the first as the high 64 bits.
#[must_use]
pub const fn draw_after(state: u64) -> u128 {
    let high = mixed(state.wrapping_add(GAMMA));
    let low = mixed(state.wrapping_add(GAMMA.wrapping_mul(2)));
    ((high as u128) << 64) | low as u128
}

/// Equal seeds produce identical sequences of SplitMix64 draws. One atomic addition advances the state by the
/// two outputs of a draw, so overlapping calls take different draws.
pub struct SeededDraws {
    state: AtomicU64,
}

impl SeededDraws {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self {
            state: AtomicU64::new(seed),
        }
    }
}

impl Entropy for SeededDraws {
    fn next_u128(&self) -> u128 {
        let step = GAMMA.wrapping_mul(2);
        draw_after(self.state.fetch_add(step, Ordering::Relaxed))
    }
}
