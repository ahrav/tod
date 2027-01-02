//! These tests compare the engine's counters with an independent recount from grants, outcomes, and snapshots
//! recorded by the hooks, and from the start of each role step.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use tod_core::predicates::{Snapshot, Tally};
use tod_core::records::SourceId;

use super::{CASE, Hooks, arrival, execute, holder, passed, pump, pumps, scenario, witness};
use crate::ports::{Call, Grant, Keys, Method, Outcome, Port, SlotId, hold};
use crate::report::{Counts, Failure, Oracle, Report, Word};
use crate::roles::{Did, Role};
use crate::scenarios::{Push, Scenario};
use crate::slot::SlotContext;

struct Held {
    positions: BTreeMap<SourceId, (usize, usize, usize)>,
    events: usize,
    tasks: usize,
}

enum Seen {
    Step(SlotId),
    Grant(SlotId, Method, Keys, Grant),
    After(SlotId, Method, Outcome, usize),
    Snapshot(Held),
}

type Log = Arc<Mutex<Vec<Seen>>>;

struct Stepped {
    slot: SlotId,
    role: Box<dyn Role>,
    log: Log,
}

impl Role for Stepped {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        hold(&self.log, "log").push(Seen::Step(self.slot));
        self.role.step(ctx)
    }
}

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

/// The log preserves the order of step starts, grants, outcomes, and snapshots for the recount.
fn logged(mut scenario: Scenario, seed: u64) -> (Report, Vec<Seen>) {
    let log: Log = Arc::default();
    for (at, roles) in scenario.slots.iter_mut().enumerate() {
        let slot = SlotId(u16::try_from(at).expect("a slot number fits in u16"));
        for role in std::mem::take(roles) {
            let log = Arc::clone(&log);
            roles.push(Box::new(Stepped { slot, role, log }));
        }
    }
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

const RECOUNTED: [&str; 10] = [
    witness::ROW_1_STORED,
    witness::ROW_1_ACKED,
    witness::ROW_7,
    witness::NESTED_COMMIT,
    witness::APPLIED_UNAVAILABLE,
    witness::CRASH_AFTER_COMMIT,
    witness::FAILED_STORE_READ,
    witness::FAILED_SOURCE_READ,
    witness::FAILED_ACK,
    witness::ACK_AGAIN,
];

/// `recount` counts each witness in `RECOUNTED` at its outcome from `log`.
fn recount(log: &[Seen]) -> Counts {
    let mut counts = Counts::new();
    let mut add = |name: &'static str| *counts.entry(name).or_insert(0) += 1;
    let mut grants: BTreeMap<SlotId, Grant> = BTreeMap::new();
    let mut committed: BTreeSet<SlotId> = BTreeSet::new();
    let mut last: Option<&Held> = None;
    let mut changed: Option<(SlotId, Method)> = None;
    let mut began: BTreeMap<SlotId, &Held> = BTreeMap::new();
    let mut owed: BTreeMap<SlotId, (&SourceId, usize)> = BTreeMap::new();
    let mut lost: BTreeMap<&SourceId, BTreeSet<usize>> = BTreeMap::new();
    let refused = |from: usize, peer: SlotId| {
        let next = log[from..].iter().find_map(|seen| match seen {
            Seen::Grant(slot, method, _, grant) if *slot == peer => Some((*method, *grant)),
            _ => None,
        });
        matches!(next, Some((Method::Ack, Grant::Crash | Grant::FailBefore)))
    };
    for (at, seen) in log.iter().enumerate() {
        match seen {
            Seen::Step(slot) => {
                if let Some(held) = last {
                    began.insert(*slot, held);
                }
            }
            Seen::Grant(slot, method, keys, grant) => {
                let after_commit = committed.remove(slot);
                grants.insert(*slot, *grant);
                let cut = matches!(grant, Grant::Crash | Grant::FailBefore);
                if let (Some((source, position)), Keys::Source(acked), Method::Ack, true) =
                    (owed.remove(slot), keys, method, cut)
                    && source == acked
                    && last.is_some_and(|held| position > held.positions[source].1)
                {
                    lost.entry(source).or_default().insert(position);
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
                let done = *outcome == Outcome::Done;
                let moves = matches!(method, Method::Commit | Method::Ack);
                changed = (done && moves).then_some((*slot, *method));
                let applied = *method == Method::Commit && done;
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
                let change = changed.take();
                let Some(before) = before else { continue };
                for (source, (stored, acked, pushed)) in &now.positions {
                    let (was_stored, was_acked, _) = before.positions[source];
                    if *stored > was_stored && stored <= pushed {
                        add(witness::ROW_1_STORED);
                    }
                    if let Some((slot, Method::Commit)) = change
                        && *stored > was_stored
                        && stored > acked
                    {
                        if grants.get(&slot) == Some(&Grant::ApplyAndFail) {
                            lost.entry(source).or_default().insert(*stored);
                        } else {
                            owed.insert(slot, (source, *stored));
                        }
                    }
                    if *acked <= was_acked {
                        continue;
                    }
                    add(witness::ROW_1_ACKED);
                    let Some((slot, Method::Ack)) = change else {
                        continue;
                    };
                    let positions = lost.entry(source).or_default();
                    let kept = positions.split_off(&(acked + 1));
                    let retired = std::mem::replace(positions, kept);
                    let Some(highest) = retired.last() else {
                        continue;
                    };
                    let later = began
                        .get(&slot)
                        .is_some_and(|held| *acked <= held.positions[source].0);
                    let covered = owed.iter().any(|(peer, (pending, position))| {
                        *pending == source && position >= highest && !refused(at, *peer)
                    });
                    if later && !covered {
                        add(witness::ACK_AGAIN);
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

fn source_at(pushed: usize, stored: usize, acked: usize) -> Seen {
    use tod_core::predicates::SourceLog;
    use tod_core::records::DeliveryKey;

    let key = |at: usize| DeliveryKey::new(&format!("k{at}")).expect("a valid key");
    let pushes = (0..pushed).map(key).collect();
    let source = SourceLog::new(super::source(0), pushes, stored, acked);
    Seen::Snapshot(held(&Snapshot::new(
        crate::engine::STORE_START,
        [],
        [source],
        [],
    )))
}

#[test]
fn recount_counts_a_stored_advance_onto_the_last_push_but_not_past_it() {
    let snapshot = |stored| source_at(1, stored, 0);
    for (position, expected) in [(1, Some(&1)), (2, None)] {
        let counts = recount(&[snapshot(0), snapshot(position)]);
        assert_eq!(
            counts.get(witness::ROW_1_STORED),
            expected,
            "position {position}"
        );
    }
}

#[test]
fn recount_counts_an_acknowledgement_made_again_once_for_the_lost_positions_it_retires() {
    const A: SlotId = SlotId(0);
    const B: SlotId = SlotId(1);
    let granted = |slot, method, grant| {
        let keys = match method {
            Method::Ack => Keys::Source(super::source(0)),
            _ => Keys::Puts(Vec::new()),
        };
        Seen::Grant(slot, method, keys, grant)
    };
    let done = |slot, method, depth, stored, acked| {
        [
            granted(slot, method, Grant::Proceed),
            Seen::After(slot, method, Outcome::Done, depth),
            source_at(8, stored, acked),
        ]
    };
    let empty_intake = |log: &mut Vec<Seen>, slot, depth, stored, acked| {
        log.push(Seen::Step(slot));
        log.extend(done(slot, Method::Commit, depth, stored, acked));
        log.extend(done(slot, Method::Ack, depth, stored, stored));
    };
    let again = |log: &[Seen]| recount(log).get(witness::ACK_AGAIN).copied().unwrap_or(0);

    let mut log = vec![source_at(8, 0, 0), Seen::Step(A)];
    log.extend(done(A, Method::Commit, 1, 2, 0));
    log.push(granted(A, Method::Ack, Grant::FailBefore));
    assert_eq!(again(&log), 0, "a refused ack alone");
    empty_intake(&mut log, B, 1, 2, 0);
    assert_eq!(again(&log), 1, "a later intake acknowledges the lost 2");
    for position in [3, 4] {
        log.push(Seen::Step(A));
        log.extend(done(A, Method::Commit, 1, position, position - 1));
        empty_intake(&mut log, B, 2, position, position - 1);
        log.push(granted(A, Method::Ack, Grant::FailBefore));
        assert_eq!(
            again(&log),
            1,
            "{position} is acknowledged inside its refused ack, with no lost position at or below it"
        );
    }
    log.push(Seen::Step(A));
    log.extend(done(A, Method::Commit, 1, 5, 4));
    log.push(granted(A, Method::Ack, Grant::Crash));
    log.push(Seen::Step(B));
    log.extend(done(B, Method::Commit, 1, 6, 4));
    empty_intake(&mut log, A, 2, 6, 4);
    log.push(granted(B, Method::Ack, Grant::FailBefore));
    assert_eq!(
        again(&log),
        2,
        "an intake nested in a refused ack acknowledges the 5 that a crash cut"
    );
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
