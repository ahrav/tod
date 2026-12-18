use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{draw_after, mixed};

const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub const fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(GAMMA);
        mixed(self.0)
    }

    pub const fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

pub struct Stream {
    state: u64,
    draw: [u8; 16],
    used: usize,
    most: usize,
    left: Option<usize>,
}

impl Stream {
    #[must_use]
    pub const fn new(seed: u64, most: usize) -> Self {
        Self {
            state: seed,
            draw: [0; 16],
            used: 16,
            most,
            left: None,
        }
    }

    #[must_use]
    pub const fn ending_after(mut self, bytes: usize) -> Self {
        self.left = Some(bytes);
        self
    }
}

impl Read for Stream {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let count = bytes
            .len()
            .min(self.most)
            .min(self.left.unwrap_or(usize::MAX));
        for byte in &mut bytes[..count] {
            if self.used == 16 {
                self.draw = draw_after(self.state).to_be_bytes();
                self.state = self.state.wrapping_add(GAMMA.wrapping_mul(2));
                self.used = 0;
            }
            *byte = self.draw[self.used];
            self.used += 1;
        }
        if let Some(left) = &mut self.left {
            *left -= count;
        }
        Ok(count)
    }
}

#[derive(Clone, Default)]
pub struct Settable {
    time: Arc<AtomicU64>,
}

impl Settable {
    pub fn set(&self, millis: u64) {
        self.time.store(millis, Ordering::SeqCst);
    }

    pub fn source(&self) -> impl Fn() -> u64 + Send + Sync + 'static {
        let time = Arc::clone(&self.time);
        move || time.load(Ordering::SeqCst)
    }

    /// The spin loop widens the window for concurrent clock reads to overlap.
    pub fn slow_source(&self) -> impl Fn() -> u64 + Send + Sync + 'static {
        let time = Arc::clone(&self.time);
        move || {
            for _ in 0..256 {
                std::hint::spin_loop();
            }
            time.load(Ordering::SeqCst)
        }
    }
}

pub fn zigzag() -> impl Fn() -> u64 + Send + Sync + 'static {
    let reads = AtomicU64::new(0);
    move || {
        let nth = reads.fetch_add(1, Ordering::SeqCst);
        1_000_000 + 10 * nth - 15 * (nth % 2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockStep {
    Set(u64),
    Read,
}

pub fn clock_sequence(rng: &mut Rng) -> Vec<ClockStep> {
    let mut time = 1_000_000 + rng.below(1_000_000);
    let mut steps = vec![ClockStep::Set(time), ClockStep::Read];
    for _ in 0..4 + rng.below(37) {
        time = match rng.below(10) {
            0..=5 => time + rng.below(5_001),
            6 | 7 => time.saturating_sub(1 + rng.below(5_000)),
            8 => time.saturating_sub(1_001 + rng.below(99_000)),
            _ => time + (1 << 32) + rng.below(1_000),
        };
        steps.push(ClockStep::Set(time));
        steps.extend((0..=rng.below(3)).map(|_| ClockStep::Read));
    }
    steps
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawSequence {
    pub seed: u64,
    pub most: usize,
    pub draws: usize,
}

pub fn draw_sequence(rng: &mut Rng) -> DrawSequence {
    let seed = rng.next();
    let most = usize::try_from(1 + rng.below(24)).unwrap_or(1);
    let draws = usize::try_from(1 + rng.below(200)).unwrap_or(1);
    DrawSequence { seed, most, draws }
}
