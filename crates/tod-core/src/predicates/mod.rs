//! The oracle of the simulation rig: pure functions that judge snapshots of the store and of the adapters'
//! histories against the clauses of invariants 1, 2, 3, 5 and 6.
//!
//! A state function takes one snapshot, a step function two consecutive snapshots, and an end condition the
//! final snapshot with the expected work. Each returns a [`Tally`]: its violations, each with exactly one clause
//! id, and a count of the instances whose premise held, keyed by the function's name. An end condition also
//! counts the accepted states that the contract leaves open. `docs/decisions/` states each function's clause
//! under "The oracle's predicates and end conditions" and "The end conditions, and how a row and a task are
//! found". `i1_c` reports one I1.c violation per delivery with two or more events. Its decision file is
//! `docs/decisions/210-the-oracle-names-a-second-event-of-one-delivery-under-i1-c.md`.
//!
//! [`causal_root`] follows one trace entry's `cause` over one snapshot and returns the entry's [`Root`] or one
//! [`PathFault`].

mod end;
mod path;
mod snapshot;
mod state;
mod step;

use std::collections::BTreeMap;

pub use end::{
    ExpectedWork, PlannedTask, Row, RowKind, end_intake, end_operations, end_waits, end_work,
};
pub use path::{PathFault, Root, causal_root};
pub use snapshot::{DestinationLog, HeldWrite, RecordDiff, Snapshot, SourceLog};
pub use state::{i1_a, i1_b, i1_c, i3_a, i5_e};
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
#[must_use]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    pub violations: Vec<Violation>,
    pub premises: BTreeMap<&'static str, u64>,
    pub accepted: BTreeMap<&'static str, u64>,
}

impl Tally {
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

    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }

    /// `join` keeps the order of the violations, `self`'s first. Each total by name saturates at `u64::MAX`.
    pub fn join(mut self, other: Self) -> Self {
        self.violations.extend(other.violations);
        for (name, count) in other.premises {
            add(&mut self.premises, name, count);
        }
        for (name, count) in other.accepted {
            add(&mut self.accepted, name, count);
        }
        self
    }
}

fn add(counts: &mut BTreeMap<&'static str, u64>, name: &'static str, by: u64) {
    let count = counts.entry(name).or_insert(0);
    *count = count.saturating_add(by);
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
        add(&mut self.tally.premises, self.function, 1);
    }

    fn fail(&mut self, clause: &'static str, concern: Concern) {
        let violation = Violation::new(self.function, clause, concern);
        self.tally.violations.push(violation);
    }

    fn accept(&mut self, state: &'static str) {
        add(&mut self.tally.accepted, state, 1);
    }
}

pub fn check_state(snapshot: &Snapshot) -> Tally {
    let tally = i1_a(snapshot).join(i1_b(snapshot));
    tally.join(i1_c(snapshot)).join(i3_a(snapshot))
}

pub fn check_step(before: &Snapshot, after: &Snapshot) -> Tally {
    let tally = i3_c(before, after).join(i3_d(before, after));
    tally.join(i6_h(before, after)).join(i2_a(before, after))
}

pub fn check_end(last: &Snapshot, expected: &ExpectedWork) -> Tally {
    let tally = end_intake(last).join(end_operations(last, expected));
    tally.join(end_waits(last)).join(end_work(last, expected))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::snapshot::fixture::{Fixture, source, task_id, token};
    use super::{
        Concern, ExpectedWork, Tally, Violation, check_end, check_state, check_step, i5_e, i6_c,
    };
    use crate::records::Position;
    use crate::verbs::{HealthState, IntakeHealth};

    #[test]
    fn every_function_that_ran_holds_a_premise_entry_also_at_zero() {
        let empty = Fixture::new(10).snapshot();
        let names = |tally: Tally| -> Vec<_> { tally.premises.into_iter().collect() };
        let zero = |functions: &[&'static str]| -> Vec<_> {
            let mut entries: Vec<_> = functions.iter().map(|name| (*name, 0)).collect();
            entries.sort_unstable();
            entries
        };
        assert_eq!(
            names(check_state(&empty)),
            zero(&["i1_a", "i1_b", "i1_c", "i3_a"])
        );
        let step = check_step(&empty, &empty);
        assert_eq!(names(step), zero(&["i3_c", "i3_d", "i6_h", "i2_a"]));
        let end = check_end(&empty, &ExpectedWork::default());
        let ends = ["end_intake", "end_operations", "end_waits", "end_work"];
        assert_eq!(names(end), zero(&ends));
        let fenced = i6_c(&empty, &empty, task_id(1), token(1));
        assert_eq!(names(fenced), zero(&["i6_c"]));
        let answer = IntakeHealth::new(HealthState::Quiet, Position::START, 0);
        let probe = i5_e(&empty, &source("alpha"), &answer);
        assert_eq!(
            (
                probe.premise_count("i1_a"),
                probe.accepted_count("blocked_task")
            ),
            (0, 0)
        );
        assert_eq!(names(probe), [("i5_e", 1)]);
    }

    #[test]
    fn join_keeps_every_violation_also_an_equal_one() {
        let violation = Violation::new("i1_a", "I1.a", Concern::Planned(0));
        let tally = || Tally::new(vec![violation.clone()], BTreeMap::new(), BTreeMap::new());
        let joined = tally().join(tally());
        assert_eq!(joined.violations, [violation.clone(), violation.clone()]);
    }

    #[test]
    fn a_joined_count_saturates() {
        let counts = |by: u64| BTreeMap::from([("held", by)]);
        let tally = |by: u64| Tally::new(Vec::new(), counts(by), counts(by));
        let joined = tally(u64::MAX - 1).join(tally(3));
        assert_eq!(joined.premise_count("held"), u64::MAX);
        assert_eq!(joined.accepted_count("held"), u64::MAX);
        let joined = tally(2).join(tally(3));
        assert_eq!(
            (joined.premise_count("held"), joined.accepted_count("held")),
            (5, 5)
        );
    }
}
