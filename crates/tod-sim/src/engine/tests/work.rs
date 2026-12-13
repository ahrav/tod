//! These tests run one task through the engine and pin the witnesses of rows 9, 11 and 13 and of episode 3.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::predicates::{Snapshot, Tally};
use tod_core::records::{EventId, EventStatus, Key, OperationState, TaskId, TaskState, WaitState};
use tod_core::verbs::{Settlement, Step, StepEnd};

use super::{
    CASE, Hooks, arrival, execute, one_arrival, passed, pump, run, scenario, taken, witness,
};
use crate::faults::{KIND_STEP_CLOCK, Profile};
use crate::ports::{Call, Grant, Keys, Method, Outcome, SlotId, Verb, hold};
use crate::report::{Failure, Oracle, Report};
use crate::roles::fixture::send_request;
use crate::roles::{Did, Role, attempt, classify, fenced};
use crate::scenarios::{Push, Scenario};
use crate::slot::{Attempt, SlotContext};
use crate::world::testing::to;

/// When a worker takes a part of its work: at every lease, under the first lease its role claimed, or never.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Always,
    FirstLease,
    Never,
}

#[derive(Clone, Copy)]
struct Work {
    claims: bool,
    registers: When,
    /// The registration waits until the store holds the wait's completion.
    behind_completion: bool,
    sends: When,
    finish: When,
}

const PLAIN: Work = Work {
    claims: true,
    registers: When::Never,
    behind_completion: false,
    sends: When::Never,
    finish: When::Always,
};

/// The stored event of the delivery `k0`, with the task it is bound to.
fn task_event(snapshot: &Snapshot) -> Option<(EventId, Option<TaskId>)> {
    let mut events = snapshot.events();
    let event = events.find(|event| event.delivery_id.key().as_str() == "k0")?;
    Some((event.id, event.task))
}

type Class = Result<Option<crate::roles::Class>, Failure>;
type Stepped = Result<Did, Failure>;

fn judged<T>(result: Option<Result<T, tod_kernel::KernelError>>) -> Class {
    let result = result.expect("the slot holds a lease");
    taken(result.map(|_| ()))
}

/// `attempt` with the attempt's name ahead of a failure's detail.
fn named(
    ctx: &mut SlotContext,
    name: &'static str,
    act: impl FnOnce(&mut SlotContext) -> Class,
) -> Stepped {
    let stepped = attempt(ctx, Attempt(name, 0, 0), act);
    stepped.map_err(|failure| Failure {
        detail: format!("{name}: {}", failure.detail),
        ..failure
    })
}

/// A role over the task of `k0`, one verb a step: it binds the event, claims the task where `work.claims`,
/// and under its lease registers one wait, requests and dispatches one effect, and finishes, as `work` says.
fn worker(work: Work) -> Box<dyn Role> {
    worker_seen(work, Arc::default())
}

/// `worker`, which stores in `unmet` whether the registration that succeeded began with no completion stored.
fn worker_seen(work: Work, unmet: Arc<AtomicBool>) -> Box<dyn Role> {
    let mut leases = 0_u32;
    super::script(move |ctx: &mut SlotContext| {
        let snapshot = ctx.world().snapshot();
        let Some((event, task)) = task_event(&snapshot) else {
            return Ok(Did::Idle);
        };
        let Some(task) = task else {
            return named(ctx, "bind", |ctx| {
                let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
                taken(bound.map(|_| ()))
            });
        };
        let stored = snapshot.task(task).expect("the bound task is stored");
        if matches!(stored.state, TaskState::Done | TaskState::Cancelled) {
            return Ok(Did::Idle);
        }
        let wait = super::correlation();
        let completion = snapshot
            .events()
            .find(|event| event.correlation_id == Some(wait));
        if let Some(open) = snapshot
            .wait(wait)
            .filter(|held| held.state == WaitState::Open)
        {
            let pending = completion.filter(|event| event.status == EventStatus::Pending);
            let due = ctx.world().store_time() >= open.deadline;
            let settlement = pending
                .map(|event| Settlement::Completion(event.id))
                .or_else(|| due.then_some(Settlement::Timeout));
            if let Some(settlement) = settlement {
                return named(ctx, "settle", |ctx| {
                    let verb = Verb::SettleWait(wait, settlement);
                    let settled =
                        ctx.call(verb, None, |kernel| kernel.settle_wait(wait, settlement));
                    taken(settled.map(|_| ()))
                });
            }
        }
        if ctx.lease().is_none() {
            if !work.claims {
                return Ok(Did::Idle);
            }
            return named(ctx, "claim", |ctx| {
                match ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task)) {
                    Ok(lease) => {
                        leases += 1;
                        ctx.keep_lease(lease);
                        Ok(None)
                    }
                    Err(error) => classify(&error, false).map(Some),
                }
            });
        }
        let due = |when: When| match when {
            When::Always => true,
            When::FirstLease => leases == 1,
            When::Never => false,
        };
        let ready = completion.is_some() || !work.behind_completion;
        if due(work.registers) && ready && snapshot.wait(wait).is_none() {
            return named(ctx, "register", |ctx| {
                let request = super::wait_request(ctx);
                let registered = fenced(ctx, Verb::RegisterWait(wait), |kernel, lease| {
                    kernel.register_wait(lease, request)
                });
                if matches!(registered, Some(Ok(_))) {
                    unmet.store(completion.is_none(), Ordering::Relaxed);
                }
                judged(registered)
            });
        }
        let operation = snapshot.operations().find(|held| held.task == task);
        match operation {
            _ if !due(work.sends) => {}
            None => {
                return named(ctx, "request", |ctx| {
                    judged(fenced(ctx, Verb::RequestEffect(to(0)), |kernel, lease| {
                        kernel.request_effect(lease, send_request())
                    }))
                });
            }
            Some(held) if held.state != OperationState::Confirmed => {
                let id = held.id;
                return named(ctx, "dispatch", |ctx| {
                    judged(fenced(ctx, Verb::Dispatch(id), |kernel, lease| {
                        kernel.dispatch(lease, id)
                    }))
                });
            }
            _ => {}
        }
        let open = snapshot
            .wait(wait)
            .is_some_and(|held| held.state == WaitState::Open);
        if open || !due(work.finish) {
            return Ok(Did::Idle);
        }
        named(ctx, "finish", |ctx| {
            let step = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
            let verb = crate::roles::step_verb(&step);
            judged(fenced(ctx, verb, |kernel, lease| {
                kernel.commit_step(lease, step)
            }))
        })
    })
}

/// `k0` on source 0, ready at once, and eleven arrivals on source 1 that widen the liveness bound.
fn arrivals() -> Vec<Push> {
    let mut pushes = one_arrival();
    for at in 0..11 {
        pushes.push(Push {
            source: 1,
            ready: Box::new(|_| true),
            content: Box::new(move |_| arrival(&format!("x{at}"))),
        });
    }
    pushes
}

fn working(slots: Vec<Work>, episodes: &'static [u8], drawn_crashes: bool) -> Scenario {
    let slots = slots.into_iter().map(|work| vec![pump(), worker(work)]);
    Scenario {
        profile: Profile {
            episodes,
            drawn_crashes,
            all_words: false,
        },
        ..scenario(slots.collect(), arrivals())
    }
}

/// The first seed of cohort 1 with the episode digit `digit`.
fn seed_of(digit: u8) -> u64 {
    let aimed =
        |seed: &u64| crate::seed::cohort(*seed) == 1 && crate::seed::episode_digit(*seed) == digit;
    (0..64)
        .find(aimed)
        .expect("a seed of the cohort and the digit")
}

const IDLE: Work = Work {
    claims: false,
    finish: When::Never,
    ..PLAIN
};

fn count(report: &Report, name: &'static str) -> u64 {
    report.witnesses.get(name).copied().unwrap_or(0)
}

/// The report of `scenario` at `seed` with the state of each task in the run's last snapshot of a change.
fn ended(scenario: Scenario, seed: u64) -> (Report, Vec<TaskState>) {
    let last = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&last);
    let check: crate::engine::TestCheck = Box::new(move |_, after, _| {
        *hold(&sink, "last") = after.tasks().map(|task| task.state).collect();
        Tally::default()
    });
    let hooks = Hooks {
        check: Some(check),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let states = hold(&last, "last").clone();
    (report, states)
}

#[test]
fn episode_3_counts_once_and_row_9_counts_the_refilled_worker_s_finish() {
    let seed = seed_of(5);
    let fired = run(
        working(vec![PLAIN, IDLE], &[3], false),
        CASE,
        seed,
        Oracle::On,
    );
    passed(&fired);
    assert_eq!(count(&fired, witness::EPISODE_3), 1, "{}", fired.line());
    assert_eq!(count(&fired, witness::ROW_9), 1, "{}", fired.line());
    let plain = run(
        working(vec![PLAIN, IDLE], &[], false),
        CASE,
        seed,
        Oracle::On,
    );
    passed(&plain);
    assert_eq!(count(&plain, witness::EPISODE_3), 0, "{}", plain.line());
    assert_eq!(count(&plain, witness::ROW_9), 0, "{}", plain.line());
}

#[test]
fn row_9_counts_no_takeover_that_leaves_the_task_unfinished() {
    let first_lease = Work {
        finish: When::FirstLease,
        ..PLAIN
    };
    let seed = seed_of(5);
    let (report, states) = ended(working(vec![first_lease, IDLE], &[3], false), seed);
    passed(&report);
    assert_eq!(
        states,
        [TaskState::Running],
        "the second holder leaves the task unfinished"
    );
    assert_eq!(count(&report, witness::EPISODE_3), 1, "{}", report.line());
    assert_eq!(count(&report, witness::ROW_9), 0, "{}", report.line());
}

#[test]
fn row_9_counts_no_takeover_from_a_first_holder_that_did_not_crash() {
    let registers = Work {
        registers: When::Always,
        finish: When::Never,
        ..PLAIN
    };
    let given = Work {
        claims: false,
        ..PLAIN
    };
    let seed = seed_of(2);
    let (report, states) = ended(working(vec![registers, given], &[2], false), seed);
    passed(&report);
    assert_eq!(
        count(&report, witness::ROW_13_REGISTER_WAIT),
        1,
        "{}",
        report.line()
    );
    assert_eq!(
        states,
        [TaskState::Done],
        "the other slot finishes the task it was given"
    );
    assert_eq!(count(&report, witness::ROW_9), 0, "{}", report.line());
}

const SENDS: Work = Work {
    sends: When::Always,
    ..PLAIN
};

/// The report of `scenario` at `seed` with the count of snapshots built and the count of changes seen: applied
/// commits, applied acknowledgements and delivers that reached their adapter.
fn counted(scenario: Scenario, seed: u64) -> (Report, u64, u64, u64) {
    let cell = || Arc::new(AtomicU64::new(0));
    let (built, changes, delivers) = (cell(), cell(), cell());
    let (count, sent) = (Arc::clone(&changes), Arc::clone(&delivers));
    let hooks = Hooks {
        built: Some(Arc::clone(&built)),
        watch: Some(Box::new(move |_, call: &Call, outcome, _| {
            let done = *outcome == Outcome::Done;
            let deliver = call.method == Method::Deliver;
            let change = deliver || (matches!(call.method, Method::Commit | Method::Ack) && done);
            count.fetch_add(u64::from(change), Ordering::Relaxed);
            sent.fetch_add(u64::from(deliver), Ordering::Relaxed);
        })),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let read = |cell: &AtomicU64| cell.load(Ordering::Relaxed);
    (report, read(&built), read(&changes), read(&delivers))
}

#[test]
fn episode_1_counts_row_11_at_another_worker_s_resend_and_each_deliver_takes_a_snapshot() {
    let seed = seed_of(1);
    let (fired, built, changes, delivers) = counted(working(vec![SENDS, IDLE], &[1], false), seed);
    passed(&fired);
    assert_eq!(count(&fired, witness::ROW_11), 1, "{}", fired.line());
    assert_eq!(
        delivers, 1,
        "the crash cut the first send ahead of its deliver"
    );
    assert_eq!(
        built,
        1 + changes,
        "one snapshot for the fixture and one for each change"
    );
    let (plain, built, changes, delivers) = counted(working(vec![SENDS, IDLE], &[], false), seed);
    passed(&plain);
    assert_eq!(count(&plain, witness::ROW_11), 0, "{}", plain.line());
    assert_eq!((delivers, built), (1, 1 + changes));
}

const REGISTERS: Work = Work {
    registers: When::Always,
    finish: When::Never,
    ..PLAIN
};

/// `working`'s scenario with the completion of the worker's wait as one more arrival of source 0, pushed once
/// `ready` holds.
fn completed(slots: Vec<Work>, ready: crate::scenarios::Read<bool>) -> Scenario {
    let mut scenario = working(slots, &[], false);
    scenario.arrivals.push(Push {
        source: 0,
        ready,
        content: Box::new(|_| arrival("c0").with_correlation_id(super::correlation())),
    });
    scenario
}

fn premises(report: &Report, name: &'static str) -> u64 {
    report.premises.get(name).copied().unwrap_or(0)
}

#[test]
fn a_registration_that_starts_with_its_completion_pending_counts_one_premise_of_its_rule() {
    let behind = Work {
        behind_completion: true,
        ..REGISTERS
    };
    let scenario = completed(vec![behind, IDLE], Box::new(|_| true));
    let report = run(scenario, CASE, 0, Oracle::On);
    passed(&report);
    assert_eq!(premises(&report, "registration"), 1, "{}", report.line());
    let unmet = completed(vec![REGISTERS, IDLE], Box::new(|_| false));
    let report = run(unmet, CASE, 0, Oracle::On);
    passed(&report);
    assert_eq!(premises(&report, "registration"), 0, "{}", report.line());
}

/// The arrival is ready once a `register_wait` is in flight.
fn registering() -> crate::scenarios::Read<bool> {
    Box::new(|view| {
        let marked = |mark: &crate::slot::Mark| matches!(mark.verb, Verb::RegisterWait(_));
        view.in_flight.iter().any(marked)
    })
}

#[test]
fn a_completion_taken_in_inside_the_registration_is_no_premise_of_its_rule() {
    let mut inside = 0;
    for seed in 0..256 {
        let (unmet, met_at_commit) = (Arc::default(), Arc::new(AtomicBool::new(false)));
        let sink = Arc::clone(&met_at_commit);
        let check: crate::engine::TestCheck = Box::new(move |before, after, _| {
            let wait = super::correlation();
            let stored = |held: &Snapshot| {
                let mut events = held.events();
                events.any(|event| event.correlation_id == Some(wait))
            };
            let created = |held: &Snapshot| held.wait(wait).is_none() && after.wait(wait).is_some();
            if before.is_some_and(|before| created(before) && stored(before)) {
                sink.store(true, Ordering::Relaxed);
            }
            Tally::default()
        });
        let hooks = Hooks {
            check: Some(check),
            ..Hooks::default()
        };
        let mut scenario = completed(vec![IDLE, IDLE], registering());
        scenario.slots[0][1] = worker_seen(REGISTERS, Arc::clone(&unmet));
        scenario.profile.drawn_crashes = true;
        let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
        passed(&report);
        if !(unmet.load(Ordering::Relaxed) && met_at_commit.load(Ordering::Relaxed)) {
            continue;
        }
        inside += 1;
        assert_eq!(
            premises(&report, "registration"),
            0,
            "seed {seed}: {}",
            report.line()
        );
    }
    assert!(
        inside > 0,
        "some seed takes the completion in between the start mark and the commit"
    );
}

#[test]
fn a_completion_that_lost_to_a_timeout_counts_one_accepted_state() {
    let late = Box::new(|view: &crate::scenarios::View<'_>| {
        let snapshot = view.world.snapshot();
        let wait = snapshot.wait(super::correlation());
        wait.is_some_and(|wait| wait.state != WaitState::Open)
    });
    let report = run(completed(vec![REGISTERS, IDLE], late), CASE, 0, Oracle::On);
    passed(&report);
    assert_eq!(
        report.accepted.get("lost_completion_pending"),
        Some(&1),
        "{}",
        report.line()
    );
}

#[test]
fn an_arrival_that_a_clock_move_between_steps_readies_is_pushed_ahead_of_the_next_pick() {
    let mut scenario = working(vec![PLAIN, IDLE], &[3], false);
    let ordinal = u64::try_from(scenario.arrivals.len()).expect("an ordinal");
    scenario.arrivals.push(Push {
        source: 1,
        ready: Box::new(|view| view.world.store_time() > crate::engine::STORE_START),
        content: Box::new(|_| arrival("late")),
    });
    let report = run(scenario, CASE, seed_of(5), Oracle::On);
    passed(&report);
    assert_eq!(count(&report, witness::EPISODE_3), 1, "{}", report.line());
    let records = report.trace.records();
    let pushed =
        |d: &&crate::report::Decision| d.kind == crate::engine::KIND_PUSH && d.value == ordinal;
    let push = records
        .iter()
        .position(|d| pushed(&d))
        .expect("the arrival is pushed");
    let moved = records.iter().position(|d| d.kind == KIND_STEP_CLOCK);
    let moved = moved.expect("episode 3 moves the store clock between two steps");
    assert!(moved < push, "the clock move readies the arrival");
    let picks = records[moved..push]
        .iter()
        .filter(|d| d.kind == crate::engine::KIND_PICK);
    assert_eq!(picks.count(), 0, "{:?}", &records[moved..=push]);
}

/// What the hooks saw of slot 0 in one run of episode 2: a crash grant ahead of the other slot's nested claim,
/// one behind it, and then a claim of its own that applied.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
struct Seen {
    crashed_ahead: bool,
    claimed_inside: bool,
    crashed_behind: bool,
    claimed_again: bool,
}

#[test]
fn row_9_counts_no_claim_behind_a_second_holder_although_the_first_holder_crashed_later() {
    let first_lease = Work {
        registers: When::FirstLease,
        ..PLAIN
    };
    let given = Work {
        claims: false,
        finish: When::Never,
        ..PLAIN
    };
    let mut reached = 0;
    for lap in 0..64 {
        let seed = seed_of(2) + 64 * lap;
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (crashes, claims) = (Arc::clone(&seen), Arc::clone(&seen));
        let last = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&last);
        let hooks = Hooks {
            grant: Some(Box::new(move |slot, _: &Call, grant| {
                let mut seen = hold(&crashes, "seen");
                if slot == SlotId(0) && grant == Grant::Crash {
                    seen.crashed_behind = seen.claimed_inside;
                    seen.crashed_ahead |= !seen.claimed_inside;
                }
            })),
            watch: Some(Box::new(move |slot, call: &Call, outcome, stack| {
                let claim =
                    matches!(&call.keys, Keys::Puts(puts) if matches!(puts[..], [Key::Task(_)]));
                if !claim || *outcome != Outcome::Done {
                    return;
                }
                let mut seen = hold(&claims, "seen");
                if slot == SlotId(1) && stack.len() == 2 {
                    seen.claimed_inside = true;
                } else if slot == SlotId(0) && seen.crashed_behind && !seen.claimed_again {
                    seen.claimed_again = true;
                }
            })),
            check: Some(Box::new(move |_, after, _| {
                *hold(&sink, "last") = after.tasks().map(|task| task.state).collect();
                Tally::default()
            })),
            ..Hooks::default()
        };
        let scenario = working(vec![first_lease, given], &[2], true);
        let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
        passed(&report);
        let seen = *hold(&seen, "seen");
        let done = *hold(&last, "last") == [TaskState::Done];
        if seen.crashed_ahead || !(seen.crashed_behind && seen.claimed_again && done) {
            continue;
        }
        reached += 1;
        assert_eq!(
            count(&report, witness::ROW_9),
            0,
            "seed {seed}: {}",
            report.line()
        );
    }
    assert!(
        reached > 0,
        "some lap crashes the first holder behind the other slot's claim"
    );
}
