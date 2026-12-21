pub mod verdict;

#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
pub mod cancel_wait;
#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
pub mod kill;
#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
pub mod stop_intake;
#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
pub mod world;

use tod_core::predicates::{ExpectedWork, Snapshot, Tally, end_intake, end_operations, end_waits};

pub const DESTINATION: &str = "test";

/// The largest seed that `seed` draws, 2^53 - 1, which a JSON reader of 64-bit floats holds exactly.
pub const SEED_BOUND: u64 = (1 << 53) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drill {
    StopIntake,
    CancelWait,
    KillAfterAccept,
}

impl Drill {
    pub const ALL: [Self; 3] = [Self::StopIntake, Self::CancelWait, Self::KillAfterAccept];

    pub const fn name(self) -> &'static str {
        match self {
            Self::StopIntake => "stop-intake",
            Self::CancelWait => "cancel-wait",
            Self::KillAfterAccept => "kill-after-accept",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|drill| drill.name() == name)
    }

    pub const fn invariants(self) -> &'static [&'static str] {
        match self {
            Self::StopIntake => &["I5"],
            Self::CancelWait => &["I3"],
            Self::KillAfterAccept => &["I2"],
        }
    }

    pub const fn faults(self) -> &'static [&'static str] {
        match self {
            Self::StopIntake => &["delay"],
            Self::CancelWait => &["reorder"],
            Self::KillAfterAccept => &["crash", "duplicate"],
        }
    }

    pub const fn named_predicates(self) -> [&'static str; 2] {
        match self {
            Self::StopIntake => ["i5_e", "end_intake"],
            Self::CancelWait => ["i3_c", "end_waits"],
            Self::KillAfterAccept => ["i2_a", "end_operations"],
        }
    }

    pub fn end(self) -> fn(&Snapshot) -> Tally {
        match self {
            Self::StopIntake => end_intake,
            Self::CancelWait => end_waits,
            Self::KillAfterAccept => |last| end_operations(last, &ExpectedWork::default()),
        }
    }
}

/// `Recovery::Left` selects the control run for comparison with `Recovery::Played`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    Played,
    Left,
}

pub fn seed() -> u64 {
    seed_at(std::time::SystemTime::now())
}

fn seed_at(time: std::time::SystemTime) -> u64 {
    let since = time.duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_nanos() as u64 & SEED_BOUND)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn clock_seed_uses_the_low_53_nanosecond_bits_or_zero_before_the_epoch() {
        let period = 1_u64 << 53;
        for (nanos, expected) in [
            (0, 0),
            (period - 1, period - 1),
            (period, 0),
            (period + 7, 7),
        ] {
            assert_eq!(
                super::seed_at(UNIX_EPOCH + Duration::from_nanos(nanos)),
                expected
            );
        }
        assert_eq!(super::seed_at(UNIX_EPOCH - Duration::from_nanos(1)), 0);
    }
}
