//! These tests compare the engine's counters with an independent recount from grants, outcomes, and snapshots
//! recorded by the hooks.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use tod_core::predicates::{Snapshot, Tally};
use tod_core::records::SourceId;

use super::{CASE, Hooks, arrival, execute, holder, passed, pump, pumps, scenario, witness};
use crate::ports::{Call, Grant, Keys, Method, Outcome, Port, SlotId, hold};
use crate::report::{Counts, Oracle, Report, Word};
use crate::scenarios::{Push, Scenario};

struct Held {
    positions: BTreeMap<SourceId, (usize, usize, usize)>,
    events: usize,
    tasks: usize,
}

enum Seen {
    Grant(SlotId, Method, Keys, Grant),
    After(SlotId, Method, Outcome, usize),
    Snapshot(Held),
}

type Log = Arc<Mutex<Vec<Seen>>>;

fn held(snapshot: &Snapshot) -> Held {
    let positions = snapshot
        .sources()
        .iter()
        .map(|(source, log)| (source.clone(), (log.stored, log.acked, log.pushed.len())));
    Held {
        positions: positions.collect(),
        events: snapshot.events().count(),
        tasks: snapshot.tasks().count(),
    }
}

/// The log preserves hook order across grants, outcomes, and snapshots for the recount.
fn logged(scenario: Scenario, seed: u64) -> (Report, Vec<Seen>) {
    let log: Log = Arc::default();
    let (grants, afters, snapshots) = (Arc::clone(&log), Arc::clone(&log), Arc::clone(&log));
    let hooks = Hooks {
        grant: Some(Box::new(move |slot, call: &Call, grant| {
            let seen = Seen::Grant(slot, call.method, call.keys.clone(), grant);
            hold(&grants, "log").push(seen);
        })),
        watch: Some(Box::new(move |slot, call: &Call, outcome, stack| {
            let seen = Seen::After(slot, call.method, outcome.clone(), stack.len());
            hold(&afters, "log").push(seen);
        })),
        check: Some(Box::new(move |_, after, _| {
            hold(&snapshots, "log").push(Seen::Snapshot(held(after)));
            Tally::default()
        })),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let log = std::mem::take(&mut *hold(&log, "log"));
    (report, log)
}

/// `fault.ack_again` stands outside the recount: ticket 29 narrowed its rule to an acknowledgement that retires a
/// lost position, which the `acks` unit tests and the engine tests of that ticket hold.
const RECOUNTED: [&str; 9] = [
    witness::ROW_1_STORED,
    witness::ROW_1_ACKED,
    witness::ROW_7,
    witness::NESTED_COMMIT,
    witness::APPLIED_UNAVAILABLE,
    witness::CRASH_AFTER_COMMIT,
    witness::FAILED_STORE_READ,
    witness::FAILED_SOURCE_READ,
    witness::FAILED_ACK,
];

/// `recount` counts each witness in `RECOUNTED` at its outcome from `log`.
fn recount(log: &[Seen]) -> Counts {
    let mut counts = Counts::new();
    let mut add = |name: &'static str| *counts.entry(name).or_insert(0) += 1;
    let mut grants: BTreeMap<SlotId, Grant> = BTreeMap::new();
    let mut committed: BTreeSet<SlotId> = BTreeSet::new();
    let mut lost: BTreeSet<SourceId> = BTreeSet::new();
    let mut last: Option<&Held> = None;
    for seen in log {
        match seen {
            Seen::Grant(slot, method, keys, grant) => {
                let after_commit = committed.remove(slot);
                grants.insert(*slot, *grant);
                let cut = matches!(grant, Grant::Crash | Grant::FailBefore);
                if let (Keys::Source(source), Method::Ack, true) = (keys, method, cut) {
                    lost.insert(source.clone());
                }
                match (grant, method) {
                    (Grant::Crash, _) if after_commit => add(witness::CRASH_AFTER_COMMIT),
                    (Grant::FailBefore, Method::Read) => add(witness::FAILED_SOURCE_READ),
                    (Grant::FailBefore, Method::Ack) => add(witness::FAILED_ACK),
                    (Grant::FailBefore, Method::Commit | Method::Deliver) => {}
                    (Grant::FailBefore, read) if read.port() == Port::RecordStore => {
                        add(witness::FAILED_STORE_READ);
                    }
                    _ => {}
                }
            }
            Seen::After(slot, method, outcome, depth) => {
                let applied = *method == Method::Commit && *outcome == Outcome::Done;
                if !applied {
                    committed.remove(slot);
                    continue;
                }
                committed.insert(*slot);
                if grants.get(slot) == Some(&Grant::ApplyAndFail) {
                    add(witness::APPLIED_UNAVAILABLE);
                }
                if *depth > 1 {
                    add(witness::NESTED_COMMIT);
                }
            }
            Seen::Snapshot(now) => {
                let before = last.replace(now);
                let Some(before) = before else { continue };
                for (source, (stored, acked, pushed)) in &now.positions {
                    let (was_stored, was_acked, _) = before.positions[source];
                    if *stored > was_stored && stored <= pushed {
                        add(witness::ROW_1_STORED);
                    }
                    if *acked > was_acked {
                        add(witness::ROW_1_ACKED);
                        if lost.remove(source) {
                            add(witness::ACK_AGAIN);
                        }
                    }
                }
                if now.events > before.events && now.tasks == 0 {
                    add(witness::ROW_7);
                }
            }
        }
    }
    counts
}

#[test]
fn recount_counts_a_stored_advance_onto_the_last_push_but_not_past_it() {
    use tod_core::predicates::SourceLog;
    use tod_core::records::DeliveryKey;

    let snapshot = |stored| {
        let pushes = vec![DeliveryKey::new("k0").expect("a valid key")];
        let source = SourceLog::new(super::source(0), pushes, stored, 0);
        Seen::Snapshot(held(&Snapshot::new(
            crate::engine::STORE_START,
            [],
            [source],
            [],
        )))
    };
    for (position, expected) in [(1, Some(&1)), (2, None)] {
        let counts = recount(&[snapshot(0), snapshot(position)]);
        assert_eq!(
            counts.get(witness::ROW_1_STORED),
            expected,
            "position {position}"
        );
    }
}

/// `late` holds `k0` ready at once and five more arrivals once the store holds a task.
fn late() -> Vec<Push> {
    let mut pushes = super::one_arrival();
    for at in 1..6 {
        pushes.push(Push {
            source: 0,
            ready: Box::new(|view| view.world.snapshot().tasks().next().is_some()),
            content: Box::new(move |_| arrival(&format!("k{at}"))),
        });
    }
    pushes
}

fn compared(name: &str, scenario: impl Fn() -> Scenario, totals: &mut Counts) {
    for seed in 0..64 {
        let (report, log) = logged(scenario(), seed);
        passed(&report);
        let counted = recount(&log);
        let nested = log.iter().any(|seen| match seen {
            Seen::After(_, method, outcome, depth) => {
                let done = *outcome == Outcome::Done;
                let change = match method {
                    Method::Commit | Method::Ack => done,
                    Method::Deliver => true,
                    _ => false,
                };
                change && *depth > 1
            }
            _ => false,
        });
        assert_eq!(
            report.words.contains(&Word::Reorder),
            nested,
            "{name}, seed {seed}: reorder lands where a nested call changed the world: {}",
            report.line()
        );
        if counted.contains_key(witness::APPLIED_UNAVAILABLE) {
            assert!(
                report.words.contains(&Word::Duplicate),
                "{name}, seed {seed}"
            );
        }
        for witness in RECOUNTED {
            let expected = counted.get(witness).copied().unwrap_or(0);
            let found = report.witnesses.get(witness).copied().unwrap_or(0);
            assert_eq!(
                found,
                expected,
                "{name}, seed {seed}, {witness}: {}",
                report.line()
            );
            *totals.entry(witness).or_insert(0) += expected;
        }
    }
}

#[test]
fn the_fault_outcome_counters_and_rows_1_and_7_equal_a_recount_of_the_hooks_log() {
    let mut totals = Counts::new();
    compared("two pumps", || pumps(2), &mut totals);
    compared("three pumps", || pumps(3), &mut totals);
    let binder = || holder(|_, _, _| None);
    let tasked = || scenario(vec![vec![pump(), binder()], vec![pump()]], late());
    compared("a pump beside a task", tasked, &mut totals);
    for witness in RECOUNTED {
        assert!(
            totals.get(witness).copied().unwrap_or(0) > 0,
            "no seed reaches {witness}: {totals:?}"
        );
    }
}
