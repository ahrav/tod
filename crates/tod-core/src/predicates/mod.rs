//! The oracle of the simulation rig: pure functions that judge snapshots of the store and of the adapters'
//! histories against the clauses of invariants 1, 2, 3, 5 and 6.
//!
//! A state function takes one snapshot, a step function two consecutive snapshots, and an end condition the
//! final snapshot with the expected work. Each returns a [`Tally`]: its violations, each with exactly one clause
//! id, and a count of the instances whose premise held, keyed by the function's name. An end condition also
//! counts the accepted states that the contract leaves open. `docs/DECISIONS.md` states each function's clause
//! under "The oracle's predicates and end conditions". Every function computes its result from the values it
//! takes.

mod end;
mod snapshot;
mod state;
mod step;

use std::collections::{BTreeMap, BTreeSet};

pub use end::{
    ExpectedWork, PlannedTask, Row, RowKind, end_intake, end_operations, end_waits, end_work,
};
pub use snapshot::{DestinationLog, HeldWrite, RecordDiff, Snapshot, SourceLog};
pub use state::{i1_a, i1_b, i3_a, i5_e};
pub use step::{i2_a, i3_c, i3_d, i6_c, i6_h};

use crate::records::{DeliveryId, Key, SourceId};

/// `Concern::Planned` identifies an unmatched planned task by its ordinal in the expected work.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Concern {
    Key(Key),
    Source(SourceId),
    Delivery(DeliveryId),
    Planned(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub function: &'static str,
    pub clause: &'static str,
    pub concern: Concern,
}

impl Violation {
    #[must_use]
    pub const fn new(function: &'static str, clause: &'static str, concern: Concern) -> Self {
        Self {
            function,
            clause,
            concern,
        }
    }
}

/// Premise counts are keyed by function name and accepted-state counts by state name. Every function that ran
/// holds a premise entry, also at zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    pub violations: Vec<Violation>,
    pub premises: BTreeMap<&'static str, u64>,
    pub accepted: BTreeMap<&'static str, u64>,
}

impl Tally {
    #[must_use]
    pub const fn new(
        violations: Vec<Violation>,
        premises: BTreeMap<&'static str, u64>,
        accepted: BTreeMap<&'static str, u64>,
    ) -> Self {
        Self {
            violations,
            premises,
            accepted,
        }
    }

    /// `premise_count` returns 0 for an unknown `function` or one with a recorded count of zero.
    #[must_use]
    pub fn premise_count(&self, function: &str) -> u64 {
        self.premises.get(function).copied().unwrap_or(0)
    }

    /// `accepted_count` returns 0 for an unknown `state`.
    #[must_use]
    pub fn accepted_count(&self, state: &str) -> u64 {
        self.accepted.get(state).copied().unwrap_or(0)
    }

    /// `clauses` returns the distinct clause ids in lexicographic order.
    #[must_use]
    pub fn clauses(&self) -> Vec<&'static str> {
        let clauses: BTreeSet<_> = self.violations.iter().map(|found| found.clause).collect();
        clauses.into_iter().collect()
    }

    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }

    /// `join` keeps the order of the violations, `self`'s first. Each total by name saturates at `u64::MAX`.
    #[must_use]
    pub fn join(mut self, other: Self) -> Self {
        self.violations.extend(other.violations);
        for (into, from) in [
            (&mut self.premises, other.premises),
            (&mut self.accepted, other.accepted),
        ] {
            for (name, count) in from {
                let total = into.entry(name).or_insert(0);
                *total = total.saturating_add(count);
            }
        }
        self
    }
}

/// `Check` records premises and violations under `function` and acceptances under their state's name.
struct Check {
    function: &'static str,
    tally: Tally,
}

impl Check {
    fn new(function: &'static str) -> Self {
        let mut tally = Tally::default();
        tally.premises.insert(function, 0);
        Self { function, tally }
    }

    fn premise(&mut self) {
        let count = self.tally.premises.entry(self.function).or_insert(0);
        *count = count.saturating_add(1);
    }

    fn fail(&mut self, clause: &'static str, concern: Concern) {
        let violation = Violation::new(self.function, clause, concern);
        self.tally.violations.push(violation);
    }

    fn accept(&mut self, state: &'static str) {
        let count = self.tally.accepted.entry(state).or_insert(0);
        *count = count.saturating_add(1);
    }

    fn done(self) -> Tally {
        self.tally
    }
}

#[must_use]
pub fn check_state(snapshot: &Snapshot) -> Tally {
    i1_a(snapshot).join(i1_b(snapshot)).join(i3_a(snapshot))
}

#[must_use]
pub fn check_step(before: &Snapshot, after: &Snapshot) -> Tally {
    let tally = i3_c(before, after).join(i3_d(before, after));
    tally.join(i6_h(before, after)).join(i2_a(before, after))
}

#[must_use]
pub fn check_end(last: &Snapshot, expected: &ExpectedWork) -> Tally {
    let tally = end_intake(last).join(end_operations(last));
    tally.join(end_waits(last)).join(end_work(last, expected))
}
