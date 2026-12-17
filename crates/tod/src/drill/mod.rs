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
            Self::KillAfterAccept => operations_end,
        }
    }
}

/// `kill-after-accept` uses `operations_end` as its end condition.
fn operations_end(last: &Snapshot) -> Tally {
    end_operations(last, &ExpectedWork::default())
}

/// `Recovery::Left` selects the control run for comparison with `Recovery::Played`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    Played,
    Left,
}

pub fn seed() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_nanos() as u64)
}
