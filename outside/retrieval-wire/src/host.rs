//! `Host` supplies each consumer life with a clock and an entropy source at its start.

use std::cell::{Cell, RefCell};
use std::fmt;
#[cfg(feature = "mutants")]
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::records::Timestamp;
#[cfg(feature = "mutants")]
use wall_clock_urandom::broken::{BrokenClock, BrokenDraws, ClockFault, DrawFault};

use crate::wire::Tick;

/// Milliseconds since the Unix epoch at tick 0 of a made world.
pub const BASE: u64 = 1_797_000_000_000;

const SEED: u64 = 0x7a11_5eed;

#[derive(Clone)]
pub struct Ports {
    pub clock: Arc<dyn Clock>,
    pub entropy: Arc<dyn Entropy>,
}

impl fmt::Debug for Ports {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ports")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClockKind {
    #[default]
    Host,
    Skewed(i64),
    Unmoved,
    #[cfg(feature = "mutants")]
    Wall,
    #[cfg(feature = "mutants")]
    Os,
    #[cfg(feature = "mutants")]
    System,
    #[cfg(feature = "mutants")]
    Broken(ClockFault),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawKind {
    #[default]
    Shared,
    SameSeed,
    #[cfg(feature = "mutants")]
    Device,
    #[cfg(feature = "mutants")]
    Os,
    #[cfg(feature = "mutants")]
    System,
    #[cfg(feature = "mutants")]
    Broken(DrawFault),
}

#[derive(Clone)]
pub struct Host {
    time: Arc<InMemoryClock>,
    shared: Arc<InMemoryEntropy>,
    #[cfg(feature = "mutants")]
    device: Arc<AtomicU64>,
    pub clock: ClockKind,
    pub draws: DrawKind,
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Host({:?}, {:?})", self.clock, self.draws)
    }
}

impl Default for Host {
    fn default() -> Self {
        let (clock, draws) = LAID.get();
        Host::new(clock, draws)
    }
}

struct Skewed {
    time: Arc<InMemoryClock>,
    by: i64,
    greatest: Mutex<u64>,
}

impl Clock for Skewed {
    fn now(&self) -> Timestamp {
        let read = self.time.now().as_millis().saturating_add_signed(self.by);
        let mut greatest = self.greatest.lock().unwrap_or_else(PoisonError::into_inner);
        *greatest = (*greatest).max(read);
        Timestamp::from_millis(*greatest)
    }
}

#[cfg(feature = "mutants")]
struct Device(Arc<AtomicU64>);

#[cfg(feature = "mutants")]
impl std::io::Read for Device {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        for chunk in bytes.chunks_mut(8) {
            let state = self
                .0
                .fetch_add(0x9e37_79b9_7f4a_7c15, std::sync::atomic::Ordering::SeqCst);
            let word = wall_clock_urandom::mixed(state).to_be_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        Ok(bytes.len())
    }
}

impl Host {
    pub fn new(clock: ClockKind, draws: DrawKind) -> Self {
        Host {
            time: Arc::new(InMemoryClock::new(Timestamp::from_millis(BASE))),
            shared: Arc::new(InMemoryEntropy::new(SEED)),
            #[cfg(feature = "mutants")]
            device: Arc::new(AtomicU64::new(SEED)),
            clock,
            draws,
        }
    }

    pub fn at(&self, tick: Tick) {
        self.time.set(Timestamp::from_millis(BASE + tick));
    }

    pub fn start(&self) -> Ports {
        let time = self.time.clone();
        let clock: Arc<dyn Clock> = match self.clock {
            ClockKind::Host => time,
            ClockKind::Skewed(by) => Arc::new(Skewed {
                time,
                by,
                greatest: Mutex::new(0),
            }),
            ClockKind::Unmoved => Arc::new(InMemoryClock::new(Timestamp::from_millis(BASE))),
            #[cfg(feature = "mutants")]
            ClockKind::Wall => Arc::new(wall_clock_urandom::WallClock::over(move || {
                time.now().as_millis()
            })),
            #[cfg(feature = "mutants")]
            ClockKind::Os => Arc::new(tod_host_os::OsClock::new(move || time.now())),
            #[cfg(feature = "mutants")]
            ClockKind::System => Arc::new(tod_host_os::OsClock::system()),
            #[cfg(feature = "mutants")]
            ClockKind::Broken(fault) => {
                Arc::new(BrokenClock::over(fault, move || time.now().as_millis()))
            }
        };
        let entropy: Arc<dyn Entropy> = match self.draws {
            DrawKind::Shared => self.shared.clone(),
            DrawKind::SameSeed => Arc::new(InMemoryEntropy::new(SEED)),
            #[cfg(feature = "mutants")]
            DrawKind::Device => Arc::new(wall_clock_urandom::DeviceDraws::over(Device(
                self.device.clone(),
            ))),
            #[cfg(feature = "mutants")]
            DrawKind::Os => Arc::new(tod_host_os::OsEntropy::new(Device(self.device.clone()))),
            #[cfg(feature = "mutants")]
            DrawKind::System => match tod_host_os::OsEntropy::system() {
                Ok(source) => Arc::new(source),
                Err(error) => panic!("the random device does not open: {error}"),
            },
            #[cfg(feature = "mutants")]
            DrawKind::Broken(fault) => {
                Arc::new(BrokenDraws::over(fault, Device(self.device.clone())))
            }
        };
        Ports { clock, entropy }
    }
}

thread_local! {
    static LAID: Cell<(ClockKind, DrawKind)> = const { Cell::new((ClockKind::Host, DrawKind::Shared)) };
    static CURRENT: RefCell<Option<Host>> = const { RefCell::new(None) };
}

/// `under` runs `play` with each new world on a host that uses `clock` and `draws`.
pub fn under<T>(clock: ClockKind, draws: DrawKind, play: impl FnOnce() -> T) -> T {
    let before = LAID.replace((clock, draws));
    let out = play();
    LAID.set(before);
    out
}

pub(crate) fn enter(host: &Host) {
    CURRENT.set(Some(host.clone()));
}

pub(crate) fn current() -> Host {
    CURRENT.with_borrow(|host| host.clone()).unwrap_or_default()
}
