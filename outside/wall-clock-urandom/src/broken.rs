use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::records::Timestamp;

use crate::{Device, Millis, draw_after, system_millis};

const STEP: u64 = 0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockFault {
    GoesBackEachReading,
    NoFold,
    FoldPerThread,
    RacyFold,
    FollowsALargeStepBack,
    Seconds,
    Micros,
    SinceStart,
    WrapsAt32Bits,
    Frozen,
}

impl ClockFault {
    pub const ALL: [Self; 10] = [
        Self::GoesBackEachReading,
        Self::NoFold,
        Self::FoldPerThread,
        Self::RacyFold,
        Self::FollowsALargeStepBack,
        Self::Seconds,
        Self::Micros,
        Self::SinceStart,
        Self::WrapsAt32Bits,
        Self::Frozen,
    ];

    #[must_use]
    pub const fn what(self) -> &'static str {
        match self {
            Self::GoesBackEachReading => {
                "the n-th reading is n milliseconds below the greatest source reading"
            }
            Self::NoFold => "a reading is the source's reading as read",
            Self::FoldPerThread => "each thread holds its own greatest reading",
            Self::RacyFold => {
                "now loads the greatest reading, reads the source and stores the greater one in three steps"
            }
            Self::FollowsALargeStepBack => {
                "a source reading more than one second below the greatest reading replaces it"
            }
            Self::Seconds => "a reading counts seconds since the epoch",
            Self::Micros => "a reading counts microseconds since the epoch",
            Self::SinceStart => {
                "a reading counts milliseconds since the value's first source reading"
            }
            Self::WrapsAt32Bits => "a reading keeps the low 32 bits of the source's milliseconds",
            Self::Frozen => "every reading is the value's first source reading",
        }
    }
}

pub struct BrokenClock {
    fault: ClockFault,
    source: Millis,
    greatest: AtomicU64,
    readings: AtomicU64,
    first: OnceLock<u64>,
    threads: Mutex<HashMap<ThreadId, u64>>,
}

impl BrokenClock {
    #[must_use]
    pub fn system(fault: ClockFault) -> Self {
        Self::over(fault, system_millis)
    }

    #[must_use]
    pub fn over(fault: ClockFault, source: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self {
            fault,
            source: Box::new(source),
            greatest: AtomicU64::new(0),
            readings: AtomicU64::new(0),
            first: OnceLock::new(),
            threads: Mutex::new(HashMap::new()),
        }
    }

    fn folded(&self, read: u64) -> u64 {
        self.greatest.fetch_max(read, Ordering::SeqCst).max(read)
    }

    fn scaled(&self, raw: u64) -> u64 {
        match self.fault {
            ClockFault::Seconds => raw / 1_000,
            ClockFault::Micros => raw.saturating_mul(1_000),
            ClockFault::SinceStart => raw.saturating_sub(*self.first.get_or_init(|| raw)),
            ClockFault::WrapsAt32Bits => raw & 0xffff_ffff,
            ClockFault::Frozen => *self.first.get_or_init(|| raw),
            _ => raw,
        }
    }
}

impl Clock for BrokenClock {
    fn now(&self) -> Timestamp {
        let nth = self.readings.fetch_add(1, Ordering::SeqCst);
        let millis = match self.fault {
            ClockFault::NoFold => (self.source)(),
            ClockFault::GoesBackEachReading => self.folded((self.source)()).saturating_sub(nth),
            ClockFault::FoldPerThread => {
                let read = (self.source)();
                let mut threads = self.threads.lock().unwrap_or_else(PoisonError::into_inner);
                let held = threads.entry(std::thread::current().id()).or_insert(0);
                *held = (*held).max(read);
                *held
            }
            ClockFault::RacyFold => {
                let held = self.greatest.load(Ordering::SeqCst);
                let next = held.max((self.source)());
                self.greatest.store(next, Ordering::SeqCst);
                next
            }
            ClockFault::FollowsALargeStepBack => {
                let read = (self.source)();
                if read.saturating_add(1_000) < self.greatest.load(Ordering::SeqCst) {
                    self.greatest.store(read, Ordering::SeqCst);
                    read
                } else {
                    self.folded(read)
                }
            }
            _ => self.folded(self.scaled((self.source)())),
        };
        Timestamp::from_millis(millis)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawFault {
    Twice,
    CyclesAPoolOf64,
    RacyState,
    CopyPerThread,
    HighHalfOnly,
    Low80Zero,
    SmallDraw,
    OneReadCall,
    ZeroAfterAFailedRead,
    SameSeedEveryValue,
    SeedIsTheStartSecond,
    EachBuildDiffers,
}

impl DrawFault {
    pub const ALL: [Self; 12] = [
        Self::Twice,
        Self::CyclesAPoolOf64,
        Self::RacyState,
        Self::CopyPerThread,
        Self::HighHalfOnly,
        Self::Low80Zero,
        Self::SmallDraw,
        Self::OneReadCall,
        Self::ZeroAfterAFailedRead,
        Self::SameSeedEveryValue,
        Self::SeedIsTheStartSecond,
        Self::EachBuildDiffers,
    ];

    #[must_use]
    pub const fn what(self) -> &'static str {
        match self {
            Self::Twice => "two calls return each draw of the device",
            Self::CyclesAPoolOf64 => {
                "the first call reads 64 draws and the calls return them in a cycle"
            }
            Self::RacyState => {
                "a SplitMix64 state seeded from the device is loaded and stored in two steps"
            }
            Self::CopyPerThread => {
                "each thread advances its own copy of one SplitMix64 state seeded from the device"
            }
            Self::HighHalfOnly => "a draw is 8 bytes of the device above 64 zero bits",
            Self::Low80Zero => "a draw is 6 bytes of the device above 80 zero bits",
            Self::SmallDraw => "a draw is 4 bytes of the device below 96 zero bits",
            Self::OneReadCall => {
                "a draw is the bytes of one read call above zero bytes for the rest"
            }
            Self::ZeroAfterAFailedRead => "a draw that the device cannot fill is 0",
            Self::SameSeedEveryValue => "every value advances a SplitMix64 state from one constant",
            Self::SeedIsTheStartSecond => {
                "a value advances a SplitMix64 state from the host's time in seconds at its build"
            }
            Self::EachBuildDiffers => {
                "a seeded value starts at the seed plus a count of the values built in the process"
            }
        }
    }
}

static BUILDS: AtomicU64 = AtomicU64::new(0);

pub struct BrokenDraws {
    fault: DrawFault,
    device: Mutex<Device>,
    state: AtomicU64,
    started: OnceLock<()>,
    held: Mutex<Option<u128>>,
    pool: Mutex<(Vec<u128>, usize)>,
    threads: Mutex<HashMap<ThreadId, u64>>,
}

impl BrokenDraws {
    /// # Errors
    ///
    /// `system` propagates any error from opening `/dev/urandom`.
    pub fn system(fault: DrawFault) -> std::io::Result<Self> {
        Ok(Self::over(fault, std::fs::File::open("/dev/urandom")?))
    }

    #[must_use]
    pub fn over(fault: DrawFault, device: impl Read + Send + 'static) -> Self {
        let (start, started) = match fault {
            DrawFault::SameSeedEveryValue => (0x5eed, true),
            DrawFault::SeedIsTheStartSecond => (system_millis() / 1_000, true),
            _ => (0, false),
        };
        let draws = Self {
            fault,
            device: Mutex::new(Box::new(device)),
            state: AtomicU64::new(start),
            started: OnceLock::new(),
            held: Mutex::new(None),
            pool: Mutex::new((Vec::new(), 0)),
            threads: Mutex::new(HashMap::new()),
        };
        if started {
            let _ = draws.started.set(());
        }
        draws
    }

    #[must_use]
    pub fn seeded(fault: DrawFault, seed: u64) -> Self {
        let draws = Self::over(fault, std::io::empty());
        let start = match fault {
            DrawFault::EachBuildDiffers => seed.wrapping_add(BUILDS.fetch_add(1, Ordering::SeqCst)),
            _ => seed,
        };
        draws.state.store(start, Ordering::SeqCst);
        let _ = draws.started.set(());
        draws
    }

    fn bytes<const N: usize>(&self) -> [u8; N] {
        let mut bytes = [0; N];
        let read = self
            .device
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .read_exact(&mut bytes);
        if let Err(error) = read {
            panic!("the random device gave no whole draw: {error}");
        }
        bytes
    }

    fn whole(&self) -> u128 {
        u128::from_be_bytes(self.bytes())
    }

    fn start(&self) {
        self.started.get_or_init(|| {
            let seed = u64::from_be_bytes(self.bytes());
            self.state.store(seed, Ordering::SeqCst);
        });
    }
}

impl Entropy for BrokenDraws {
    fn next_u128(&self) -> u128 {
        match self.fault {
            DrawFault::Twice => {
                let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(draw) = held.take() {
                    return draw;
                }
                let draw = self.whole();
                *held = Some(draw);
                draw
            }
            DrawFault::CyclesAPoolOf64 => {
                let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
                if pool.0.is_empty() {
                    pool.0 = (0..64).map(|_| self.whole()).collect();
                }
                let draw = pool.0[pool.1 % 64];
                pool.1 += 1;
                draw
            }
            DrawFault::RacyState => {
                self.start();
                let state = self.state.load(Ordering::SeqCst);
                let draw = draw_after(state);
                self.state.store(state.wrapping_add(STEP), Ordering::SeqCst);
                draw
            }
            DrawFault::CopyPerThread => {
                self.start();
                let start = self.state.load(Ordering::SeqCst);
                let mut threads = self.threads.lock().unwrap_or_else(PoisonError::into_inner);
                let state = threads.entry(std::thread::current().id()).or_insert(start);
                let draw = draw_after(*state);
                *state = state.wrapping_add(STEP);
                draw
            }
            DrawFault::HighHalfOnly => u128::from(u64::from_be_bytes(self.bytes())) << 64,
            DrawFault::Low80Zero => {
                let bytes: [u8; 6] = self.bytes();
                let high = bytes
                    .iter()
                    .fold(0, |draw, &byte| (draw << 8) | u128::from(byte));
                high << 80
            }
            DrawFault::SmallDraw => u128::from(u32::from_be_bytes(self.bytes())),
            DrawFault::OneReadCall => {
                let mut bytes = [0; 16];
                let read = self
                    .device
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .read(&mut bytes);
                if let Err(error) = read {
                    panic!("the random device gave no whole draw: {error}");
                }
                u128::from_be_bytes(bytes)
            }
            DrawFault::ZeroAfterAFailedRead => {
                let mut bytes = [0; 16];
                let read = self
                    .device
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .read_exact(&mut bytes);
                if read.is_ok() {
                    u128::from_be_bytes(bytes)
                } else {
                    0
                }
            }
            DrawFault::SameSeedEveryValue
            | DrawFault::SeedIsTheStartSecond
            | DrawFault::EachBuildDiffers => {
                self.start();
                draw_after(self.state.fetch_add(STEP, Ordering::Relaxed))
            }
        }
    }
}
