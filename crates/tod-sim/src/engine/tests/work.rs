//! These tests run one task through the engine and pin the witnesses of rows 9, 11 and 13 and of episode 3.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot, Tally};
use tod_core::records::{
    DeliveryId, DeliveryKey, Event, EventId, EventStatus, Key, Operation, OperationId,
    OperationState, Task, TaskId, TaskState, Timestamp, WaitState,
};
use tod_core::verbs::{Lease, Settlement, Step, StepEnd};

use super::{
    CASE, Hooks, arrival, execute, one_arrival, passed, pump, run, scenario, taken, witness,
};
use crate::engine::Point;
use crate::faults::{KIND_FIRED, KIND_STEP_CLOCK, Profile};
use crate::ports::{Call, Grant, Keys, Method, OperationPut, Outcome, SlotId, Verb, hold};
use crate::report::{Failure, FailureId, Oracle, Report};
use crate::roles::fixture::send_request;
use crate::roles::{Did, Role, attempt, classify, fenced};
use crate::scenarios::{Push, Scenario};
use crate::slot::{Attempt, Phase, SlotContext};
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
    /// The worker registers the wait through a `commit_step` with the wait's request and `StepEnd::Continue`.
    inline: bool,
    /// While the worker holds a lease and the open wait has a pending completion, the worker retries
    /// registration until `register_wait` returns `WaitState::Open`.
    repeats: bool,
    /// The registration and the request wait until the store holds an event with the wait's correlation id.
    behind_completion: bool,
    sends: When,
    finish: When,
}

const PLAIN: Work = Work {
    claims: true,
    registers: When::Never,
    inline: false,
    repeats: false,
    behind_completion: false,
    sends: When::Never,
    finish: When::Always,
};

/// The worker increments `DISPATCH_START` before each `dispatch` starts, and the run's report carries the count.
const DISPATCH_START: &str = "test.dispatch_start";

/// The stored event of the delivery `k0`, the bound one where two are stored, with the task it is bound to.
fn task_event(snapshot: &Snapshot) -> Option<(EventId, Option<TaskId>)> {
    let of_k0 = |event: &&Event| event.delivery_id.key().as_str() == "k0";
    let bound = snapshot
        .events()
        .filter(of_k0)
        .find(|event| event.task.is_some());
    let event = bound.or_else(|| snapshot.events().find(of_k0))?;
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
    worker_told(work, unmet, Arc::default())
}

/// The worker increments `again` when a repeated registration returns `WaitState::Open`.
fn worker_told(work: Work, unmet: Arc<AtomicBool>, again: Arc<AtomicU64>) -> Box<dyn Role> {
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
            let first = again.load(Ordering::Relaxed) == 0;
            if work.repeats && first && pending.is_some() && ctx.lease().is_some() {
                return named(ctx, "again", |ctx| {
                    let request = super::wait_request(ctx);
                    let repeated = fenced(ctx, Verb::RegisterWait(wait), |kernel, lease| {
                        kernel.register_wait(lease, request)
                    });
                    if matches!(repeated, Some(Ok(WaitState::Open))) {
                        again.fetch_add(1, Ordering::Relaxed);
                    }
                    judged(repeated)
                });
            }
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
                    Err(error) => {
                        let stored = ctx.world().snapshot().task(task).map(|held| held.state);
                        let moved = matches!(stored, Some(TaskState::Done | TaskState::Cancelled));
                        classify(&error, moved).map(Some)
                    }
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
                let registered = if work.inline {
                    let step = Step::new(Vec::new(), vec![request], Vec::new(), StepEnd::Continue);
                    let verb = crate::roles::step_verb(&step);
                    fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
                } else {
                    let registered = fenced(ctx, Verb::RegisterWait(wait), |kernel, lease| {
                        kernel.register_wait(lease, request)
                    });
                    registered.map(|answer| answer.map(|_| ()))
                };
                if matches!(registered, Some(Ok(()))) {
                    unmet.store(completion.is_none(), Ordering::Relaxed);
                }
                judged(registered)
            });
        }
        let operation = snapshot.operations().find(|held| held.task == task);
        match operation {
            _ if !due(work.sends) => {}
            None if !ready => return Ok(Did::Idle),
            None => {
                return named(ctx, "request", |ctx| {
                    judged(fenced(ctx, Verb::RequestEffect(to(0)), |kernel, lease| {
                        kernel.request_effect(lease, send_request())
                    }))
                });
            }
            Some(held) if held.state == OperationState::Unknown => {
                let id = held.id;
                return named(ctx, "reconcile", |ctx| {
                    let read = ctx.call(Verb::Reconcile(id), None, |kernel| kernel.reconcile(id));
                    taken(read.map(|_| ()))
                });
            }
            Some(held) if held.state != OperationState::Confirmed => {
                let id = held.id;
                return named(ctx, "dispatch", |ctx| {
                    ctx.count(DISPATCH_START);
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

fn dispatch_starts(report: &Report) -> u64 {
    count(report, DISPATCH_START)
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
    let resumed = count(&fired, witness::WAIT_RESUMED_ELSEWHERE);
    assert_eq!(
        resumed,
        0,
        "a takeover with no parked task: {}",
        fired.line()
    );
    let behind = count(&fired, witness::FACT_AFTER_TAKEOVER);
    assert_eq!(
        behind,
        0,
        "a takeover with no outcome behind it: {}",
        fired.line()
    );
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

/// The seeds of cohort 1 with the episode digit `digit`, in rising order, below `SEARCH_BOUND`.
fn cohort_1_seeds(digit: u8) -> impl Iterator<Item = u64> {
    const SEARCH_BOUND: u64 = 4096;
    (0..SEARCH_BOUND).filter(move |seed| {
        crate::seed::cohort(*seed) == 1 && crate::seed::episode_digit(*seed) == digit
    })
}

/// A single `ROW_13_REGISTER_WAIT` witness establishes that episode 2 fired at the first holder's
/// `register_wait`.
#[test]
fn row_9_counts_no_takeover_from_a_first_holder_that_did_not_crash_at_a_searched_seed() {
    let registers = Work {
        registers: When::Always,
        finish: When::Never,
        ..PLAIN
    };
    let given = Work {
        claims: false,
        ..PLAIN
    };
    let scenario = || working(vec![registers, given], &[2], false);
    let fenced = |seed: u64| {
        let report = run(scenario(), CASE, seed, Oracle::Off);
        (count(&report, witness::ROW_13_REGISTER_WAIT) == 1).then(|| report.digest())
    };
    let premise = "row 13's register_wait witness counts once: episode 2 fires at the first holder's \
                   register_wait";
    let (seed, searched) = crate::search::first_seed(cohort_1_seeds(2), premise, fenced);
    let (report, states) = ended(scenario(), seed);
    passed(&report);
    assert_eq!(
        report.digest(),
        searched,
        "seed {seed}: the searched run's schedule"
    );
    assert_eq!(
        states,
        [TaskState::Done],
        "seed {seed}: the other slot finishes the task it was given"
    );
    assert_eq!(
        count(&report, witness::ROW_9),
        0,
        "seed {seed}: {}",
        report.line()
    );
}

const SENDS: Work = Work {
    sends: When::Always,
    ..PLAIN
};

/// The counters track snapshots, changes, and deliveries, in that order.
/// Changes include applied commits, applied acknowledgements, and every deliver that reached its adapter.
fn counted(scenario: Scenario, seed: u64) -> (Report, u64, u64, u64, OpenSets) {
    let cell = || Arc::new(AtomicU64::new(0));
    let (built, changes, delivers) = (cell(), cell(), cell());
    let (count, sent) = (Arc::clone(&changes), Arc::clone(&delivers));
    let mut hooks = Hooks {
        judged: Some(Arc::clone(&built)),
        watch: Some(Box::new(move |_, call: &Call, outcome, _| {
            let done = *outcome == Outcome::Done;
            let deliver = call.method == Method::Deliver;
            let change = deliver || (matches!(call.method, Method::Commit | Method::Ack) && done);
            count.fetch_add(u64::from(change), Ordering::Relaxed);
            sent.fetch_add(u64::from(deliver), Ordering::Relaxed);
        })),
        ..Hooks::default()
    };
    let opened = watch_open(&mut hooks);
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let read = |cell: &AtomicU64| cell.load(Ordering::Relaxed);
    let opened = hold(&opened, "the open set").clone();
    (
        report,
        read(&built),
        read(&changes),
        read(&delivers),
        opened,
    )
}

/// The attempts left open that a judged change carries, with that change's stored operations.
type Opened = (BTreeSet<OperationId>, BTreeMap<OperationId, OperationState>);

#[derive(Clone, Default)]
struct OpenSets {
    at_takeover: Option<BTreeSet<OperationId>>,
    last: Opened,
}

fn watch_open(hooks: &mut Hooks) -> Arc<Mutex<OpenSets>> {
    let opened = Arc::new(Mutex::new(OpenSets::default()));
    let sink = Arc::clone(&opened);
    hooks.judgment = Some(Box::new(move |_, point, _| {
        if let Point::Change {
            before,
            after,
            paths: Some(paths),
            ..
        } = point
        {
            let operations = after
                .operations()
                .map(|held| (held.id, held.state))
                .collect();
            let mut seen = hold(&sink, "the open set");
            // The replacement worker claims the task while its cut send is still Dispatched.
            if after.operations().any(|op| {
                op.state == OperationState::Dispatched
                    && before
                        .and_then(|s| s.task(op.task))
                        .zip(after.task(op.task))
                        .is_some_and(|(old, new)| old.fencing_token != new.fencing_token)
            }) {
                seen.at_takeover.get_or_insert_with(|| paths.open.clone());
            }
            seen.last = (paths.open.clone(), operations);
        }
    }));
    opened
}

#[test]
fn episode_1_counts_row_11_at_another_worker_s_resend_and_each_deliver_takes_a_snapshot() {
    let seed = seed_of(1);
    let (fired, built, changes, delivers, seen) =
        counted(working(vec![SENDS, IDLE], &[1], false), seed);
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
    let (open, operations) = seen.last;
    assert_eq!(operations.len(), 1, "{}", fired.line());
    let ids: BTreeSet<OperationId> = operations.keys().copied().collect();
    assert_eq!(
        seen.at_takeover
            .expect("the replacement worker claimed the task"),
        ids,
        "the cut send must already be open before the resend begins"
    );
    assert_eq!(open, ids, "the cut send left its one operation open");
    let behind = count(&fired, witness::FACT_AFTER_TAKEOVER);
    assert_eq!(behind, 1, "the resend's outcome: {}", fired.line());
    let (plain, built, changes, delivers, seen) =
        counted(working(vec![SENDS, IDLE], &[], false), seed);
    passed(&plain);
    assert_eq!(count(&plain, witness::ROW_11), 0, "{}", plain.line());
    assert_eq!((delivers, built), (1, 1 + changes));
    let (open, operations) = seen.last;
    let states: Vec<OperationState> = operations.into_values().collect();
    assert_eq!(open, BTreeSet::new(), "{}", plain.line());
    assert_eq!(states, [OperationState::Confirmed], "the send confirmed");
    let behind = count(&plain, witness::FACT_AFTER_TAKEOVER);
    assert_eq!(behind, 0, "an outcome with no takeover: {}", plain.line());
}

/// Each `Judged` records one change in a single-task send scenario.
#[derive(Clone, Copy)]
struct Judged {
    /// The task's fencing token changed, and its operation is `Dispatched` in the `after` snapshot.
    claim: bool,
    /// The operation's row version changed, and the `after` snapshot holds it `Unknown`, `Failed`, or
    /// `Confirmed` with a receipt.
    outcome: bool,
    /// The count of `fact.after_takeover` in the engine's report when the change was judged.
    behind: u64,
}

/// `credited` returns the judged changes in judgment order. The engine counts the witnesses of a call before
/// it judges the change that the call made.
fn credited(scenario: Scenario, seed: u64) -> (Report, Vec<Judged>) {
    let judged = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&judged);
    let hooks = Hooks {
        judgment: Some(Box::new(move |run, point, _| {
            let Point::Change { before, after, .. } = point else {
                return;
            };
            let version = |at: &Snapshot, key: &Key| at.records().get(key).map(Versioned::version);
            let claim = after.operations().any(|held| {
                let tokens = before
                    .and_then(|before| before.task(held.task))
                    .zip(after.task(held.task));
                held.state == OperationState::Dispatched
                    && tokens.is_some_and(|(old, new)| old.fencing_token != new.fencing_token)
            });
            let outcome = after.operations().any(|held| {
                let key = Key::Operation(held.id);
                let put = before.and_then(|before| version(before, &key)) != version(after, &key);
                let stored = match held.state {
                    OperationState::Unknown | OperationState::Failed => true,
                    OperationState::Confirmed => held.receipt.is_some(),
                    OperationState::Intended | OperationState::Dispatched => false,
                };
                put && stored
            });
            let counts = &run.core().report.witnesses;
            let behind = counts
                .get(witness::FACT_AFTER_TAKEOVER)
                .copied()
                .unwrap_or(0);
            hold(&sink, "the judged changes").push(Judged {
                claim,
                outcome,
                behind,
            });
        })),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let judged = hold(&judged, "the judged changes").clone();
    (report, judged)
}

#[test]
fn fact_after_takeover_counts_at_the_outcome_s_commit_and_not_at_the_takeover_s_claim() {
    let seed = seed_of(1);
    let (fired, judged) = credited(working(vec![SENDS, IDLE], &[1], false), seed);
    passed(&fired);
    assert_eq!(count(&fired, witness::ROW_11), 1, "{}", fired.line());
    let places = |turn: fn(&Judged) -> bool| -> Vec<usize> {
        let turns = judged.iter().enumerate().filter(|(_, held)| turn(held));
        turns.map(|(at, _)| at).collect()
    };
    let (claims, outcomes) = (places(|held| held.claim), places(|held| held.outcome));
    let (&[claim], &[outcome]) = (claims.as_slice(), outcomes.as_slice()) else {
        panic!("one claim over the cut send and one outcome: {claims:?}, {outcomes:?}");
    };
    assert!(claim < outcome, "the outcome stands behind the claim");
    assert_eq!(
        judged[claim].behind,
        0,
        "at the judgment of the replacement worker's claim: {}",
        fired.line()
    );
    assert_eq!(
        judged[outcome].behind,
        1,
        "at the judgment of the resend's outcome: {}",
        fired.line()
    );
    let moved = judged.iter().position(|held| held.behind > 0);
    assert_eq!(moved, Some(outcome), "the count first moves at the outcome");
    let behind = count(&fired, witness::FACT_AFTER_TAKEOVER);
    assert_eq!(behind, 1, "the run's one outcome: {}", fired.line());
}

/// `Call::commit` preserves receipt presence so `witness::stores_an_outcome` can distinguish `Confirmed` puts with
/// receipts from those without.
#[test]
fn an_outcome_is_a_confirmed_put_with_its_receipt_or_an_unknown_or_failed_put() {
    use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
    use tod_core::records::{CompartmentId, ContentHash, EffectKind, Receipt, ScopeId, Serves};
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect("an id");
    let kind = EffectKind::new("send").expect("a label");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to(0));
    let outcome = |state, receipt: bool| {
        let hash = ContentHash::of(b"x");
        let mut held = Operation::new(id, task, hash, to(0), scope, compartment, at);
        held.state = state;
        held.receipt = receipt.then(|| Receipt::new("r").expect("a receipt"));
        let transaction = Transaction::new().put(Record::Operation(held), Expect::Absent);
        let call = Call::commit(&transaction);
        assert_eq!(call.operations.len(), 1);
        witness::stores_an_outcome(&call.operations[0])
    };
    let rows = [
        (Confirmed, true, true),
        (Confirmed, false, false),
        (Unknown, false, true),
        (Unknown, true, true),
        (Failed, false, true),
        (Failed, true, true),
        (Dispatched, false, false),
        (Dispatched, true, false),
        (Intended, false, false),
        (Intended, true, false),
    ];
    for (state, receipt, expected) in rows {
        let got = outcome(state, receipt);
        assert_eq!(got, expected, "{state:?} with a receipt: {receipt}");
    }
}

/// The role attempts one dispatch on the first `Dispatched` operation using its task's stored lease credentials.
/// `ended` keeps whether the operation stood `Dispatched` when that dispatch returned.
fn second_dispatch(ended: Arc<Mutex<Option<bool>>>) -> Box<dyn Role> {
    super::script(move |ctx: &mut SlotContext| {
        if hold(&ended, "ended").is_some() {
            return Ok(Did::Idle);
        }
        let snapshot = ctx.world().snapshot();
        let marked = snapshot
            .operations()
            .find(|held| held.state == OperationState::Dispatched);
        let Some(held) = marked else {
            return Ok(Did::Idle);
        };
        let task = snapshot.task(held.task).expect("the operation's task");
        let expiry = task.lease_expires_at.expect("the marking worker's lease");
        let lease = Lease::new(task.id, task.fencing_token, expiry);
        let id = held.id;
        let _ = ctx.call(Verb::Dispatch(id), Some(&lease), |kernel| {
            kernel.dispatch(&lease, id)
        });
        let stored = ctx.world().read(&Key::Operation(id));
        let still = matches!(stored, Some(Record::Operation(held)) if held.state == OperationState::Dispatched);
        *hold(&ended, "ended") = Some(still);
        Ok(Did::Acted)
    })
}

/// `Nested` holds what one run of `nested_dispatch` showed of slot 1's dispatch.
struct Nested {
    report: Report,
    /// Slot 1 made a port call inside a port call of slot 0.
    inside: bool,
    /// Slot 1 applied a commit or made a port call at another depth of the stack.
    spoiled: bool,
    /// The engine granted `FailBefore` to a commit of slot 1 that puts an operation `Dispatched`.
    refused: bool,
    /// The operation read `Dispatched` when slot 1's dispatch returned.
    stood: Option<bool>,
    opened: Opened,
}

/// Slot 0 pumps and sends under grants that proceed, and slot 1 runs `second_dispatch`. With `refuse`, every
/// port call of slot 1 proceeds except its commits, which fail before they apply.
fn nested_dispatch(seed: u64, refuse: bool) -> Nested {
    let ended = Arc::new(Mutex::new(None));
    let second = second_dispatch(Arc::clone(&ended));
    let flag = || Arc::new(AtomicBool::new(false));
    let (inside, spoiled, refused) = (flag(), flag(), flag());
    let (seen, own, cut) = (
        Arc::clone(&inside),
        Arc::clone(&spoiled),
        Arc::clone(&refused),
    );
    let mut hooks = Hooks {
        watch: Some(Box::new(
            move |slot, call: &Call, outcome, stack: &[SlotId]| {
                let applied = call.method == Method::Commit && *outcome == Outcome::Done;
                if slot == SlotId(1) {
                    let nested = stack == [SlotId(0), SlotId(1)];
                    seen.fetch_or(nested, Ordering::Relaxed);
                    own.fetch_or(applied || !nested, Ordering::Relaxed);
                }
            },
        )),
        grant: Some(Box::new(move |slot, call: &Call, grant| {
            let dispatched = |put: &OperationPut| put.state == OperationState::Dispatched;
            let marks = call.method == Method::Commit && call.operations.iter().any(dispatched);
            let fails = slot == SlotId(1) && marks && grant == Grant::FailBefore;
            cut.fetch_or(fails, Ordering::Relaxed);
        })),
        forced: Some(Box::new(move |slot, call: &Call| {
            let fails = refuse && slot == SlotId(1) && call.method == Method::Commit;
            let grant = if fails {
                Grant::FailBefore
            } else {
                Grant::Proceed
            };
            (refuse || slot == SlotId(0)).then_some(grant)
        })),
        ..Hooks::default()
    };
    let opened = watch_open(&mut hooks);
    let scenario = Scenario {
        profile: Profile {
            episodes: &[],
            drawn_crashes: false,
            all_words: false,
        },
        ..scenario(vec![vec![pump(), worker(SENDS)], vec![second]], arrivals())
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let read = |flag: &AtomicBool| flag.load(Ordering::Relaxed);
    Nested {
        report,
        inside: read(&inside),
        spoiled: read(&spoiled),
        refused: read(&refused),
        stood: *hold(&ended, "ended"),
        opened: hold(&opened, "the open set").last.clone(),
    }
}

/// At seed 35 a failed read ends slot 1's dispatch of the marked operation inside slot 0's dispatch. At seed 17
/// slot 1's dispatch reaches its own mark of that operation inside slot 0's dispatch, and the mark's commit
/// fails before it applies.
#[test]
fn a_dispatch_that_commits_nothing_inside_the_marking_dispatch_leaves_no_attempt_open() {
    for (seed, refuse) in [(35, false), (17, true)] {
        let run = nested_dispatch(seed, refuse);
        let line = run.report.line();
        assert!(run.inside, "seed {seed}: slot 1 nested: {line}");
        assert!(!run.spoiled, "seed {seed}: slot 1 applied a commit: {line}");
        assert_eq!(
            run.refused, refuse,
            "seed {seed}: a commit of slot 1 that marks the operation fails: {line}"
        );
        assert_eq!(
            run.stood,
            Some(true),
            "seed {seed}: Dispatched at slot 1's return: {line}"
        );
        passed(&run.report);
        let (open, operations) = run.opened;
        assert_eq!(operations.len(), 1, "seed {seed}: {line}");
        assert_eq!(open, BTreeSet::new(), "seed {seed}: {line}");
    }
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
fn completion_intake_records_the_order_even_without_a_settler_or_registration() {
    use crate::report::Word;
    use crate::roles::waits::witness::ROW_5_EARLY;

    for state in [None, Some(WaitState::Open), Some(WaitState::TimedOut)] {
        for seed in [0, 1] {
            for oracle in [Oracle::On, Oracle::Off] {
                let ready = Box::new(move |view: &crate::scenarios::View<'_>| {
                    view.world
                        .snapshot()
                        .wait(super::correlation())
                        .map(|w| w.state)
                        == state
                });
                let worker = if state.is_none() { IDLE } else { REGISTERS };
                let report = run(completed(vec![worker], ready), CASE, seed, oracle);
                passed(&report);
                assert_eq!(count(&report, ROW_5_EARLY), u64::from(state.is_none()));
                assert_eq!(
                    report.words.contains(&Word::Reorder),
                    seed == 1 && state != Some(WaitState::Open)
                );
            }
        }
    }
}

#[test]
fn a_completion_pushed_inside_a_registration_counts_a_racing_push_while_its_wait_is_absent_alone() {
    fn stored() -> crate::scenarios::Read<bool> {
        Box::new(|view| {
            let id = super::correlation();
            view.registering(id) && view.world.read(&Key::Wait(id)).is_some()
        })
    }
    type Condition = fn() -> crate::scenarios::Read<bool>;
    let conditions: [(Condition, u64); 2] = [(registering, 1), (stored, 0)];
    for (ready, racing) in conditions {
        for oracle in [Oracle::On, Oracle::Off] {
            let scenario = completed(vec![REGISTERS], ready());
            let last = u64::try_from(scenario.arrivals.len() - 1).expect("an ordinal");
            let report = run(scenario, CASE, 0, oracle);
            passed(&report);
            let mut records = report.trace.records().iter();
            assert!(
                records.any(|d| d.kind == crate::engine::KIND_PUSH && d.value == last),
                "the completion was pushed, which its condition allows inside the registration alone"
            );
            assert_eq!(
                count(&report, witness::PUSH_DURING_REGISTRATION),
                racing,
                "{}",
                report.line()
            );
        }
    }
}

/// `registration_grants` returns the report from running `I3_SHAPE` at `seed` with `Oracle::On`, and the grant
/// of each applied commit that creates the wait of a `register_wait` whose rule counts its premise, in run order.
fn registration_grants(seed: u64) -> (Report, Vec<Grant>) {
    use crate::scenarios::waits::{I3, I3_SHAPE};
    let commits = Arc::new(Mutex::new(BTreeMap::new()));
    let grants = Arc::new(Mutex::new(Vec::new()));
    let (last, seen) = (Arc::clone(&commits), Arc::clone(&grants));
    let hooks = Hooks {
        grant: Some(Box::new(move |slot, call: &Call, grant| {
            if call.method == Method::Commit {
                hold(&commits, "commits").insert(slot, grant);
            }
        })),
        handed: Some(Box::new(move |mark, start, after| {
            let rule = crate::slot::registration(mark, start, after);
            if matches!(mark.verb, Verb::RegisterWait(_)) && rule.premise_count("registration") == 1
            {
                let grant = hold(&last, "commits").get(&mark.slot).copied();
                hold(&seen, "grants").push(grant.expect("the registration's commit was granted"));
            }
        })),
        ..Hooks::default()
    };
    let plan = crate::plan_tasks::TaskPlan::new(&I3_SHAPE, I3, seed);
    let scenario = crate::scenarios::tasks::scenario(&plan, &I3_SHAPE);
    let (report, _) = execute(scenario, I3, seed, Oracle::On, hooks);
    let grants = hold(&grants, "grants").clone();
    (report, grants)
}

#[test]
fn a_lost_registration_reply_still_counts_the_durable_wait() {
    use crate::roles::waits::witness::ROW_5_REGISTER;
    use crate::scenarios::waits::{I3, I3_SHAPE};
    let run = |oracle| crate::scenarios::tasks::run_shape(&I3_SHAPE, I3, 407, oracle);
    let (on, off) = (run(Oracle::On), run(Oracle::Off));
    passed(&on);
    passed(&off);
    assert_eq!(premises(&on, "registration"), 2);
    assert_eq!(count(&on, ROW_5_REGISTER), 2);
    let (watched, grants) = registration_grants(407);
    assert_eq!(
        (watched.digest(), &watched.witnesses),
        (on.digest(), &on.witnesses),
        "the watched run is the run of seed 407"
    );
    assert_eq!(
        grants,
        [Grant::ApplyAndFail, Grant::ApplyAndFail],
        "of the two registrations that count the premise, each commit applies and loses its reply"
    );
    assert_eq!((on.digest(), on.witnesses), (off.digest(), off.witnesses));

    let run = |oracle| crate::scenarios::tasks::run_shape(&I3_SHAPE, I3, 1527, oracle);
    let (on, off) = (run(Oracle::On), run(Oracle::Off));
    passed(&on);
    passed(&off);
    assert_eq!(premises(&on, "registration"), 2);
    assert_eq!(count(&on, ROW_5_REGISTER), 2);
    let (watched, grants) = registration_grants(1527);
    assert_eq!(
        (watched.digest(), &watched.witnesses),
        (on.digest(), &on.witnesses),
        "the watched run is the run of seed 1527"
    );
    assert_eq!(
        grants,
        [Grant::Proceed, Grant::ApplyAndFail],
        "of the two registrations that count the premise, the second's commit applies and loses its reply"
    );
    assert_eq!((on.digest(), on.witnesses), (off.digest(), off.witnesses));
}

/// The hooks identify a registration whose creating commit lost its reply while the flight's
/// `pending_completion` mark holds. Only the oracle counts the registration rule's premise, so a candidate
/// runs once more with the oracle on.
#[test]
fn a_lost_registration_reply_still_counts_the_durable_wait_at_a_searched_seed() {
    use crate::roles::waits::witness::ROW_5_REGISTER;
    use crate::scenarios::tasks::{run_shape, run_shape_with};
    use crate::scenarios::waits::{I3, I3_SHAPE};
    const SEARCH_BOUND: u64 = 4096;
    let lost_reply = |seed: u64| {
        let (mut hooks, cell) = super::run_handle();
        let armed: Arc<Mutex<BTreeSet<SlotId>>> = Arc::default();
        let lost = Arc::new(AtomicBool::new(false));
        let arms = Arc::clone(&armed);
        hooks.grant = Some(Box::new(move |slot, _: &Call, grant| {
            let mut armed = hold(&arms, "armed");
            armed.remove(&slot);
            if grant == Grant::ApplyAndFail {
                armed.insert(slot);
            }
        }));
        let seen = Arc::clone(&lost);
        hooks.watch = Some(Box::new(move |slot, call: &Call, outcome, _| {
            let run = hold(&cell, "run").upgrade().expect("the run stands");
            let registers = run
                .core()
                .flights
                .get(&slot)
                .and_then(|f| match f.mark.verb {
                    Verb::RegisterWait(id) if f.pending_completion => Some(id),
                    _ => None,
                });
            let Some(id) = registers else {
                return;
            };
            let creates = matches!(&call.keys, Keys::Puts(puts) if puts.contains(&Key::Wait(id)));
            let first = run
                .world
                .stored(&Key::Wait(id))
                .is_some_and(|row| row.version() == 1);
            let armed = hold(&armed, "armed").contains(&slot);
            if armed && creates && first && *outcome == Outcome::Done {
                seen.store(true, Ordering::Relaxed);
            }
        }));
        let off = run_shape_with(&I3_SHAPE, I3, seed, Oracle::Off, hooks);
        let candidate = lost.load(Ordering::Relaxed);
        let on = candidate.then(|| run_shape(&I3_SHAPE, I3, seed, Oracle::On))?;
        registration_judged(&on).then_some((off, on))
    };
    let mut built = Report::new(I3, 0);
    built.premises.insert("registration", 1);
    assert!(
        !registration_judged(&built),
        "a passing candidate with one count"
    );
    built.premises.insert("registration", 2);
    assert!(
        registration_judged(&built),
        "a passing candidate with two counts"
    );
    built.premises.insert("registration", 1);
    built.failure = Some(Failure {
        id: FailureId::UnclassifiedError,
        detail: String::new(),
    });
    assert!(
        registration_judged(&built),
        "a failing candidate with one count"
    );
    let premise = "a commit applies under an apply-and-fail grant and creates the wait of a register_wait \
                   in flight at its first version, while the flight's mark says that its completion was \
                   pending at the verb's start, and the run with the oracle on fails or counts the \
                   registration rule's premise twice";
    let duplicates = crate::search::with_words(&[crate::report::Word::Duplicate], SEARCH_BOUND);
    let (seed, (off, on)) = crate::search::first_seed(duplicates, premise, lost_reply);
    passed(&on);
    passed(&off);
    assert_eq!(count(&on, ROW_5_REGISTER), 2, "seed {seed}");
    assert_eq!(
        (on.digest(), on.witnesses),
        (off.digest(), off.witnesses),
        "seed {seed}"
    );
}

/// The lost registration reply search accepts a candidate if its oracle-on run fails or counts the registration
/// rule's premise exactly twice.
fn registration_judged(on: &Report) -> bool {
    on.failure.is_some() || premises(on, "registration") == 2
}

/// The search form of the seed list's entry 1351, which failed `sim::i3::` by I6.c and I6.d with the lease's
/// fence taken out of the kernel's further look. The premise: a `register_wait` or `commit_step` in flight,
/// behind its first applied commit, sends a commit that puts a wait the store already holds, the further
/// look's settlement, while the stored token of the lease's task differs from the lease's. The kernel's fence
/// refuses that commit, and the run passes.
#[test]
fn a_further_look_under_a_lost_lease_is_fenced_at_a_searched_seed() {
    use tod_core::ports::record_store::CommitError;

    use crate::scenarios::tasks::run_shape_with;
    use crate::scenarios::waits::{I3, I3_SHAPE};
    const SEARCH_BOUND: u64 = 32_768;
    let stale_look = |seed: u64, oracle: Oracle| {
        let (mut hooks, cell) = super::run_handle();
        let sent: Arc<Mutex<Option<(SlotId, TaskId)>>> = Arc::default();
        let outcomes: Arc<Mutex<Vec<(TaskId, Outcome)>>> = Arc::default();
        let sends = Arc::clone(&sent);
        hooks.grant = Some(Box::new(move |slot, call: &Call, grant| {
            let run = hold(&cell, "run").upgrade().expect("the run stands");
            // A commit behind the verb's first applied commit is a further look's.
            let lease = run
                .core()
                .flights
                .get(&slot)
                .and_then(|f| match f.mark.verb {
                    Verb::RegisterWait(_) | Verb::CommitStep { .. } if f.has_applied => {
                        f.mark.lease.clone()
                    }
                    _ => None,
                });
            let (Some(lease), Keys::Puts(puts)) = (lease, &call.keys) else {
                return;
            };
            let stored = |key: &Key| matches!(key, Key::Wait(_)) && run.world.stored(key).is_some();
            let token = run.world.task(lease.task).map(|task| task.fencing_token);
            let reaches = matches!(grant, Grant::Proceed | Grant::ApplyAndFail);
            if reaches && puts.iter().any(stored) && token != Some(lease.token) {
                *hold(&sends, "sent") = Some((slot, lease.task));
            }
        }));
        let seen = Arc::clone(&outcomes);
        hooks.watch = Some(Box::new(move |slot, call: &Call, outcome, _| {
            let sent = hold(&sent, "sent").take_if(|(from, _)| *from == slot);
            if let (Some((_, task)), Method::Commit) = (sent, call.method) {
                hold(&seen, "outcomes").push((task, outcome.clone()));
            }
        }));
        let report = run_shape_with(&I3_SHAPE, I3, seed, oracle, hooks);
        let outcomes = std::mem::take(&mut *hold(&outcomes, "outcomes"));
        (report, outcomes)
    };
    let premise = "a register_wait or commit_step in flight, behind its first applied commit, sends a \
                   commit that puts a wait the store already holds, the further look's settlement, \
                   while the stored token of the lease's task differs from the lease's";
    let reached = |seed: u64| (!stale_look(seed, Oracle::Off).1.is_empty()).then_some(());
    let words = [crate::report::Word::Reorder, crate::report::Word::Delay];
    let range = crate::search::with_words(&words, SEARCH_BOUND);
    let (seed, ()) = crate::search::first_seed(range, premise, reached);
    let (report, outcomes) = stale_look(seed, Oracle::On);
    assert!(!outcomes.is_empty(), "seed {seed}: {premise}");
    for (task, outcome) in outcomes {
        assert_eq!(
            outcome,
            Outcome::Refused(CommitError::Fenced(task)),
            "seed {seed}: the lease's fence refuses the look's commit"
        );
    }
    passed(&report);
}

/// The search targets the grant that seed 451 exercises in `sim/seeds.txt`.
#[test]
fn a_task_that_stood_above_ten_grants_is_granted_at_a_searched_seed() {
    use crate::plan_tasks::TaskPlan;
    use crate::roles::restarts::Restarts;
    use crate::roles::worker::Stepper;
    use crate::scenarios::tasks::{captured, scenario};
    use crate::scenarios::waits::{I6_CRASH_SHAPE, I6_RESTED, cases};
    const SEARCH_BOUND: u64 = 1_024;
    let rested = |seed: u64, oracle: Oracle| {
        let (mut hooks, cell) = super::run_handle();
        let ahead: Arc<Mutex<Option<(SlotId, Task)>>> = Arc::default();
        let grants: Arc<Mutex<Vec<u32>>> = Arc::default();
        let (sent, sends) = (Arc::clone(&cell), Arc::clone(&ahead));
        hooks.grant = Some(Box::new(move |slot, call: &Call, _| {
            let Keys::Puts(puts) = &call.keys else {
                return;
            };
            let run = hold(&sent, "run").upgrade().expect("the run stands");
            let stored = puts.iter().find_map(|key| match key {
                Key::Task(id) => run.world.task(*id),
                _ => None,
            });
            *hold(&sends, "ahead") = stored.map(|task| (slot, task));
        }));
        let seen = Arc::clone(&grants);
        hooks.watch = Some(Box::new(move |slot, _: &Call, _, _| {
            let put = hold(&ahead, "ahead").take_if(|(from, _)| *from == slot);
            let Some((_, before)) = put else {
                return;
            };
            let run = hold(&cell, "run").upgrade().expect("the run stands");
            let after = run.world.task(before.id).expect("the stored task");
            let granted = after.state == TaskState::Running
                && after.fencing_token > before.fencing_token
                && after.lease_expires_at.is_some();
            if granted && before.grants_since_step > 10 {
                hold(&seen, "grants").push(before.grants_since_step);
            }
        }));
        let report = captured(I6_RESTED, seed, || {
            let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_RESTED, seed);
            plan.worker = true;
            let mut scenario = scenario(&plan, &I6_CRASH_SHAPE);
            let plan = Arc::new(plan);
            scenario.slots[0].push(Box::new(Restarts::new(Arc::clone(&plan))));
            scenario.slots.push(vec![Box::new(Stepper::new(plan))]);
            execute(scenario, I6_RESTED, seed, oracle, hooks).0
        });
        let grants = std::mem::take(&mut *hold(&grants, "grants"));
        (report, grants)
    };
    let premise = "an applied commit grants a task that stood at more than ten grants";
    let reached = |seed: u64| (!rested(seed, Oracle::Off).1.is_empty()).then_some(());
    let (seed, ()) = crate::search::first_seed(0..SEARCH_BOUND, premise, reached);
    let (report, grants) = rested(seed, Oracle::On);
    assert!(!grants.is_empty(), "seed {seed}: {premise}");
    passed(&report);
    let listed = cases().into_iter().find(|case| case.name == I6_RESTED);
    let listed = (listed.expect("the listed case").run)(seed, Oracle::On);
    assert_eq!(
        report.digest(),
        listed.digest(),
        "seed {seed}: the listed run"
    );
}

fn puts_wait(call: &Call) -> bool {
    matches!(&call.keys, Keys::Puts(puts) if puts.contains(&Key::Wait(super::correlation())))
}

/// `WaitCommits` records grants and adapter outcomes for commits that put the wait.
type WaitCommits = (Vec<Grant>, Vec<Outcome>);
/// The wait's stored state and the status of its completion.
type Ends = (Option<WaitState>, Option<EventStatus>);

/// The hook forces `ApplyAndFail` on each intake commit that stores an event.
fn forced_registration(
    wait_grant: fn(u64) -> Option<Grant>,
    seed: u64,
) -> (Report, WaitCommits, Ends) {
    let behind = Work {
        behind_completion: true,
        ..REGISTERS
    };
    let offered = AtomicU64::new(0);
    let forced: crate::engine::TestForce = Box::new(move |_, call: &Call| {
        let Keys::Puts(puts) = &call.keys else {
            return None;
        };
        if puts_wait(call) {
            return wait_grant(offered.fetch_add(1, Ordering::Relaxed));
        }
        let cursor = puts.iter().any(|key| matches!(key, Key::SourceCursor(_)));
        let event = puts.iter().any(|key| matches!(key, Key::Event(_)));
        (cursor && event).then_some(Grant::ApplyAndFail)
    });
    let granted = Arc::new(Mutex::new(Vec::new()));
    let outcomes = Arc::new(Mutex::new(Vec::new()));
    let ends = Arc::new(Mutex::new((None, None)));
    let (grants, applied, last) = (
        Arc::clone(&granted),
        Arc::clone(&outcomes),
        Arc::clone(&ends),
    );
    let hooks = Hooks {
        forced: Some(forced),
        grant: Some(Box::new(move |_, call: &Call, grant| {
            if puts_wait(call) {
                hold(&grants, "granted").push(grant);
            }
        })),
        watch: Some(Box::new(move |_, call: &Call, outcome, _| {
            if puts_wait(call) {
                hold(&applied, "outcomes").push(outcome.clone());
            }
        })),
        check: Some(Box::new(move |_, after, _| {
            let id = super::correlation();
            let mut events = after.events();
            let completion = events.find(|event| event.correlation_id == Some(id));
            *hold(&last, "ends") = (
                after.wait(id).map(|held| held.state),
                completion.map(|event| event.status),
            );
            Tally::default()
        })),
        ..Hooks::default()
    };
    let scenario = completed(vec![behind, IDLE], Box::new(|_| true));
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let commits = (
        hold(&granted, "granted").clone(),
        hold(&outcomes, "outcomes").clone(),
    );
    let ends = *hold(&ends, "ends");
    (report, commits, ends)
}

#[test]
fn row_5_counts_the_applied_commits_whose_replies_are_lost() {
    use crate::report::Word;
    use crate::roles::waits::witness::{ROW_5_EARLY, ROW_5_REGISTER};

    for seed in [0, 1] {
        let lost_first = |nth| (nth == 0).then_some(Grant::ApplyAndFail);
        let (report, (granted, outcomes), ends) = forced_registration(lost_first, seed);
        passed(&report);
        assert_eq!(
            (granted, outcomes),
            (vec![Grant::ApplyAndFail], vec![Outcome::Done]),
            "seed {seed}: the one commit that puts the wait applied, and its reply is lost"
        );
        let settled = (Some(WaitState::Completed), Some(EventStatus::Handled));
        assert_eq!(ends, settled, "seed {seed}");
        let lost = count(&report, witness::APPLIED_UNAVAILABLE);
        assert!(lost >= 2, "seed {seed}: {}", report.line());
        assert_eq!(count(&report, ROW_5_EARLY), 1, "{}", report.line());
        assert_eq!(count(&report, ROW_5_REGISTER), 1, "{}", report.line());
        assert_eq!(premises(&report, "registration"), 1, "{}", report.line());
        assert_eq!(report.words.contains(&Word::Reorder), seed == 1);
    }
}

#[test]
fn a_registration_whose_commits_fail_before_they_apply_counts_no_row_5_register() {
    use crate::report::Word;
    use crate::roles::waits::witness::{ROW_5_EARLY, ROW_5_REGISTER};

    for seed in [0, 1] {
        let (report, (granted, outcomes), ends) =
            forced_registration(|_| Some(Grant::FailBefore), seed);
        passed(&report);
        assert!(!granted.is_empty(), "seed {seed}: a registration was tried");
        let refused = granted.iter().all(|grant| *grant == Grant::FailBefore);
        assert!(refused, "seed {seed}: {granted:?}");
        assert_eq!(outcomes, [], "seed {seed}: the store saw no such commit");
        assert_eq!(ends, (None, Some(EventStatus::Pending)), "seed {seed}");
        assert_eq!(count(&report, ROW_5_EARLY), 1, "{}", report.line());
        assert_eq!(count(&report, ROW_5_REGISTER), 0, "{}", report.line());
        assert_eq!(premises(&report, "registration"), 0, "{}", report.line());
        assert_eq!(report.words.contains(&Word::Reorder), seed == 1);
    }
}

#[test]
fn a_step_that_creates_its_wait_beside_a_pending_completion_counts_row_5_at_the_intake_alone() {
    use crate::roles::waits::witness::{ROW_5_EARLY, ROW_5_REGISTER};

    let inline = Work {
        behind_completion: true,
        inline: true,
        ..REGISTERS
    };
    for seed in [0, 1] {
        let mut counted = Vec::new();
        for oracle in [Oracle::On, Oracle::Off] {
            let created = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&created);
            let watch: crate::engine::TestWatch = Box::new(move |_, call: &Call, outcome, _| {
                if let Keys::Puts(puts) = &call.keys
                    && puts.contains(&Key::Wait(super::correlation()))
                    && *outcome == Outcome::Done
                {
                    let task = puts.iter().any(|key| matches!(key, Key::Task(_)));
                    let event = puts.iter().any(|key| matches!(key, Key::Event(_)));
                    hold(&sink, "created").push((task, event));
                }
            });
            let hooks = Hooks {
                watch: Some(watch),
                ..Hooks::default()
            };
            let scenario = completed(vec![inline, IDLE], Box::new(|_| true));
            let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
            passed(&report);
            assert_eq!(
                *hold(&created, "created"),
                [(true, true)],
                "seed {seed}: one applied commit puts the wait, with the task record of a step and the \
                 completion it takes"
            );
            assert_eq!(count(&report, ROW_5_EARLY), 1, "{}", report.line());
            assert_eq!(count(&report, ROW_5_REGISTER), 0, "{}", report.line());
            counted.push(report.witnesses);
        }
        assert_eq!(counted[0], counted[1], "seed {seed}: the oracle switch");
    }
}

#[test]
fn a_repeated_registration_of_a_stored_wait_beside_its_pending_completion_counts_no_row_5() {
    use crate::roles::waits::witness::{ROW_5_EARLY, ROW_5_REGISTER};

    let repeats = Work {
        repeats: true,
        ..REGISTERS
    };
    for seed in [0, 1] {
        let mut counted = Vec::new();
        for oracle in [Oracle::On, Oracle::Off] {
            let again = Arc::new(AtomicU64::new(0));
            let open = Box::new(|view: &crate::scenarios::View<'_>| {
                let wait = view.world.read(&Key::Wait(super::correlation()));
                matches!(wait, Some(Record::Wait(wait)) if wait.state == WaitState::Open)
            });
            let mut scenario = completed(vec![IDLE], open);
            scenario.slots[0][1] = worker_told(repeats, Arc::default(), Arc::clone(&again));
            let report = run(scenario, CASE, seed, oracle);
            passed(&report);
            assert_eq!(
                again.load(Ordering::Relaxed),
                1,
                "seed {seed}: one registration of the stored wait beside its pending completion"
            );
            assert_eq!(count(&report, ROW_5_EARLY), 0, "{}", report.line());
            assert_eq!(count(&report, ROW_5_REGISTER), 0, "{}", report.line());
            counted.push(report.witnesses);
        }
        assert_eq!(counted[0], counted[1], "seed {seed}: the oracle switch");
    }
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
    // A completion that never arrives is left out of the plan, since a run that ends with a planned arrival
    // unpushed fails as `arrival-held`.
    let unmet = working(vec![REGISTERS, IDLE], &[], false);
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
            count(&report, crate::roles::waits::witness::ROW_5_REGISTER),
            0
        );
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
    for lap in 0..128 {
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

const GIVEN: Work = Work {
    claims: false,
    ..SENDS
};

#[test]
fn episode_2_counts_row_13_for_request_effect_and_for_dispatch_under_its_own_name() {
    let names = [
        witness::ROW_13_REGISTER_WAIT,
        witness::ROW_13_REQUEST_EFFECT,
        witness::ROW_13_DISPATCH,
    ];
    for (digit, name) in [(3, names[1]), (4, names[2])] {
        let mut fired_laps = 0;
        for lap in 0..64 {
            let seed = seed_of(digit) + 64 * lap;
            let (report, states) = ended(working(vec![SENDS, GIVEN], &[2], false), seed);
            passed(&report);
            if fired(&report) != Some(2) {
                continue;
            }
            fired_laps += 1;
            assert_eq!(
                states,
                [TaskState::Done],
                "seed {seed}: the other slot finishes the work"
            );
            for other in names {
                let expected = u64::from(other == name);
                assert_eq!(
                    count(&report, other),
                    expected,
                    "seed {seed}, {other}: {}",
                    report.line()
                );
            }
            let behind = count(&report, witness::FACT_AFTER_TAKEOVER);
            assert_eq!(
                behind,
                0,
                "seed {seed}: an outcome behind a claim whose first holder did not crash: {}",
                report.line()
            );
        }
        assert!(
            fired_laps > 0,
            "some lap fires the episode at the verb of digit {digit}"
        );
    }
}

fn plan(key: &str, cancelled: bool) -> ExpectedWork {
    let key = DeliveryKey::new(key).expect("a valid key");
    let delivery = DeliveryId::new(super::source(0), key);
    let row = Row::new(delivery, RowKind::Effect(to(0)));
    ExpectedWork::new(vec![PlannedTask::new(vec![row], cancelled)])
}

/// The episode that `report`'s trace says fired.
fn fired(report: &Report) -> Option<u64> {
    let records = report.trace.records();
    let fired = records.iter().find(|d| d.kind == KIND_FIRED);
    fired.map(|d| d.value)
}

/// The profile and the seed of episode 1 or 4, in cohort 1.
fn aimed(episode: u8) -> (&'static [u8], u64) {
    match episode {
        1 => (&[1], seed_of(1)),
        4 => (&[4], seed_of(6)),
        other => panic!("episode 1 or 4: {other}"),
    }
}

#[test]
fn episodes_1_and_4_fire_by_whether_the_plan_cancels_the_dispatching_task() {
    for cancelled in [false, true] {
        for episode in [1, 4] {
            let (episodes, seed) = aimed(episode);
            let scenario = Scenario {
                expected: plan("k0", cancelled),
                ..working(vec![SENDS, IDLE], episodes, false)
            };
            let report = run(scenario, CASE, seed, Oracle::On);
            passed(&report);
            let expected = ((episode == 4) == cancelled).then_some(u64::from(episode));
            assert_eq!(
                fired(&report),
                expected,
                "episode {episode}, cancelled {cancelled}"
            );
            let lost = u64::from(episode == 1 && !cancelled);
            assert_eq!(count(&report, witness::ROW_11), lost, "{}", report.line());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Passes,
    AtEndWork,
    AtI1c,
}

/// Episode 1 fires and episode 4 stays idle, so the task reads as not planned for cancellation. `AtEndWork`
/// checks firing in the oracle-on report; `AtI1c` checks firing in the report from `unjudged`.
fn reads_as_not_cancelled(name: &str, end: End, scenario: impl Fn(&'static [u8]) -> Scenario) {
    for episode in [1, 4] {
        let (episodes, seed) = aimed(episode);
        let at = format!("{name}, episode {episode}");
        let report = if end == End::AtI1c {
            judge_twins(scenario(episodes), seed, &at)
        } else {
            run(scenario(episodes), CASE, seed, Oracle::On)
        };
        let episodic = (end == End::AtI1c).then(|| unjudged(scenario(episodes), seed, &at));
        let expected = (episode == 1).then_some(1);
        let read = episodic.as_ref().unwrap_or(&report);
        assert_eq!(fired(read), expected, "{name}, episode {episode}");
        let at_end_work = |failure: &Failure| matches!(&failure.id, FailureId::End { name, .. } if name == "end_work");
        let ended = match report.failure.as_ref() {
            None => Some(End::Passes),
            Some(failure) if at_end_work(failure) => Some(End::AtEndWork),
            Some(failure) if failure.id == FailureId::Clause("I1.c".into()) => Some(End::AtI1c),
            Some(_) => None,
        };
        assert_eq!(
            ended,
            Some(end),
            "{name}, episode {episode}, seed {seed}: {:?}",
            report.failure
        );
    }
}

/// In the oracle-on run of the two-event case, the first judgment over both events reads `I1.c` while the
/// snapshot's operation set is empty, and the report's count of dispatch starts is zero at the run's end.
/// The trace's count of recorded decisions stays constant from that judgment through the run's end.
fn judge_twins(scenario: Scenario, seed: u64, at: &str) -> Report {
    let first = Arc::new(OnceLock::new());
    let seen = Arc::clone(&first);
    let hooks = Hooks {
        judgment: Some(Box::new(move |run, point, report| {
            if let crate::engine::Point::Change { after, .. } = point
                && events_of(after, "k0").count() == 2
            {
                seen.get_or_init(|| {
                    (
                        report.failure.as_ref().map(|failure| failure.id.clone()),
                        after.operations().next().is_none(),
                        run.core().report.trace.records().len(),
                    )
                });
            }
        })),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let (failure, no_operation, decided) = first.get().expect("a snapshot containing both events");
    assert_eq!(failure, &Some(FailureId::Clause("I1.c".into())), "{at}");
    assert!(
        no_operation,
        "{at}: the worker has no operation to dispatch"
    );
    assert_eq!(
        report.trace.records().len(),
        *decided,
        "{at}: the trace's records at the run's end and at the judgment that reads I1.c: {}",
        report.line()
    );
    assert_eq!(
        dispatch_starts(&report),
        0,
        "{at}: no dispatch starts behind the judgment that reads I1.c: {}",
        report.line()
    );
    report
}

/// A `deliver` counts where the fault plan answers it: under a `dispatch`, in the fault phase and inside its
/// bound. The oracle-off run of the same scenario counts at least one dispatch start, which shows that the
/// count `judge_twins` reads is live.
fn unjudged(scenario: Scenario, seed: u64, at: &str) -> Report {
    let (mut hooks, cell) = super::run_handle();
    let delivers = Arc::new(AtomicU64::new(0));
    let count = Arc::clone(&delivers);
    hooks.grant = Some(Box::new(move |slot, call: &Call, _| {
        let Some(run) = hold(&cell, "run").upgrade() else {
            return;
        };
        let core = run.core();
        let dispatch = core.flights.get(&slot);
        let dispatch = dispatch.is_some_and(|flight| matches!(flight.mark.verb, Verb::Dispatch(_)));
        let spent = core.spent[0].saturating_add(core.silent[0]);
        let answered = core.phase == Phase::Fault && spent <= crate::engine::FAULT_BOUND;
        if call.method == Method::Deliver && dispatch && answered {
            count.fetch_add(1, Ordering::Relaxed);
        }
    }));
    let (report, _) = execute(scenario, CASE, seed, Oracle::Off, hooks);
    passed(&report);
    let delivers = delivers.load(Ordering::Relaxed);
    assert!(delivers > 0, "{at}: a deliver that the fault plan answers");
    assert!(
        dispatch_starts(&report) > 0,
        "{at}: the worker's count of dispatch starts: {}",
        report.line()
    );
    report
}

#[test]
fn a_correlated_event_of_the_planned_delivery_names_no_cancelled_task() {
    let behind = Work {
        behind_completion: true,
        ..SENDS
    };
    reads_as_not_cancelled("a correlated event", End::AtEndWork, |episodes| {
        let mut scenario = Scenario {
            expected: plan("c0", true),
            ..working(vec![behind, IDLE], episodes, false)
        };
        scenario.arrivals.push(Push {
            source: 0,
            ready: Box::new(|view| view.world.snapshot().tasks().next().is_some()),
            content: Box::new(|view| {
                let snapshot = view.world.snapshot();
                let task = snapshot.tasks().next().expect("the bound task").id;
                let correlated = arrival("c0").with_correlation_id(super::correlation());
                correlated.with_task(task)
            }),
        });
        scenario
    });
}

/// A role that runs `setup` ahead of `inner` in each step and enters `inner` once `setup` returns `None`.
fn behind(
    mut setup: impl FnMut(&mut SlotContext) -> Option<Stepped> + Send + 'static,
    mut inner: Box<dyn Role>,
) -> Box<dyn Role> {
    super::script(move |ctx| match setup(ctx) {
        Some(stepped) => stepped,
        None => inner.step(ctx),
    })
}

fn events_of<'a>(snapshot: &'a Snapshot, key: &'a str) -> impl Iterator<Item = &'a Event> {
    let events = snapshot.events();
    events.filter(move |event| event.delivery_id.key().as_str() == key)
}

/// Puts `record` through the host handle, over `version` where the store holds the key.
fn host_put(ctx: &SlotContext, record: Record, version: Option<u64>) {
    let expect = version.map_or(Expect::Absent, Expect::Version);
    let store = ctx.world().host().record_store();
    let put = Transaction::new().put(record, expect);
    store.commit(put).expect("the host handle's put applies");
}

#[test]
fn a_planned_delivery_with_two_events_names_no_cancelled_task_in_either_key_order() {
    for twin_first in [false, true] {
        let name = format!("two events of one delivery, the second first {twin_first}");
        reads_as_not_cancelled(&name, End::AtI1c, |episodes| {
            let twin = move |ctx: &mut SlotContext| {
                let snapshot = ctx.world().snapshot();
                let mut stored = events_of(&snapshot, "k0");
                let (Some(event), None) = (stored.next(), stored.next()) else {
                    return None;
                };
                event.task?;
                let later = crate::engine::STORE_START.as_millis() + 10_000_000;
                let at = Timestamp::from_millis(if twin_first { 1 } else { later });
                let twin = Event {
                    id: EventId::mint(at, 7).expect("a time inside the id range"),
                    task: None,
                    ..event.clone()
                };
                assert_eq!(
                    twin.id < event.id,
                    twin_first,
                    "the twin's place in key order"
                );
                host_put(ctx, Record::Event(twin), None);
                None
            };
            let mut scenario = Scenario {
                expected: plan("k0", true),
                ..working(vec![IDLE, IDLE], episodes, false)
            };
            scenario.slots[0][1] = behind(twin, worker(SENDS));
            scenario
        });
    }
}

#[test]
fn a_planned_delivery_bound_to_another_task_names_no_cancelled_task() {
    reads_as_not_cancelled("another task's delivery", End::AtEndWork, |episodes| {
        let bind_k1 = |ctx: &mut SlotContext| {
            let snapshot = ctx.world().snapshot();
            let Some(event) = events_of(&snapshot, "k1").next() else {
                return Some(Ok(Did::Idle));
            };
            if event.task.is_some() {
                return None;
            }
            let id = event.id;
            Some(named(ctx, "bind the other task", |ctx| {
                let bound = ctx.call(Verb::Bind(id), None, |kernel| kernel.bind(id));
                taken(bound.map(|_| ()))
            }))
        };
        let mut scenario = Scenario {
            expected: plan("k1", true),
            ..working(vec![IDLE, IDLE], episodes, false)
        };
        scenario.slots[0][1] = behind(bind_k1, worker(SENDS));
        scenario.arrivals.push(Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(|_| arrival("k1")),
        });
        scenario
    });
}

/// The stored task of `k0` with its store version.
fn stored_task(ctx: &SlotContext) -> Option<(Task, u64)> {
    let (_, task) = task_event(&ctx.world().snapshot())?;
    let store = ctx.world().host().record_store();
    let row = store.get(&Key::Task(task?)).expect("a read")?;
    match row.record() {
        Record::Task(task) => Some((task.clone(), row.version())),
        other => panic!("a task record: {other:?}"),
    }
}

/// With `Oracle::On`, the first snapshot containing a task with `lease_expires_at == Some(far)` must report
/// `lease.long` as its sole violation.
fn fails_by_lease_long_alone(scenario: Scenario, seed: u64, far: Timestamp) {
    let shown = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&shown);
    let check: crate::engine::TestCheck = Box::new(move |_, after, ordinal| {
        let mut tasks = after.tasks();
        if let Some(task) = tasks.find(|task| task.lease_expires_at == Some(far)) {
            let row = &after.records()[&Key::Task(task.id)];
            let ms = after.at().as_millis();
            hold(&sink, "shown").get_or_insert(format!(
                "1 violation(s) at snapshot {ordinal}, store time {ms} ms\n  rests lease.long: {row:?}"
            ));
        }
        Tally::default()
    });
    let hooks = Hooks {
        check: Some(check),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let detail = hold(&shown, "shown").take().expect("a stored far expiry");
    let id = FailureId::Clause("lease.long".to_owned());
    assert_eq!(report.failure, Some(Failure { id, detail }), "seed {seed}");
}

#[test]
fn a_stored_expiry_out_of_a_slot_clock_s_reach_arms_no_episode_2() {
    let far = Timestamp::from_millis(1 << 50);
    let stretch = move |ctx: &mut SlotContext| {
        let (task, version) = stored_task(ctx)?;
        if ctx.lease().is_some() && task.lease_expires_at != Some(far) {
            let stretched = Task {
                lease_expires_at: Some(far),
                ..task
            };
            host_put(ctx, Record::Task(stretched), Some(version));
        }
        None
    };
    let scenario = |edited: bool| {
        let mut scenario = working(vec![IDLE, IDLE], &[2], false);
        let registers = worker(REGISTERS);
        scenario.slots[0][1] = if edited {
            behind(stretch, registers)
        } else {
            registers
        };
        scenario
    };
    let seed = seed_of(2);
    // `Oracle::Off` turns off the predicates, the call rules and the end conditions, so `passed` rejects only other
    // failures here, such as a bound, a panic, `not-live` or an unclassified error of a role step.
    let edited = run(scenario(true), CASE, seed, Oracle::Off);
    passed(&edited);
    assert_eq!(fired(&edited), None, "{}", edited.line());
    assert_eq!(count(&edited, witness::ROW_13_REGISTER_WAIT), 0);
    let judged = run(scenario(true), CASE, seed, Oracle::On);
    let clause = judged.failure.as_ref().map(|failure| &failure.id);
    let long = FailureId::Clause("lease.long".to_owned());
    assert_eq!(
        clause,
        Some(&long),
        "an expiry of 2^50 ms: {}",
        judged.line()
    );
    fails_by_lease_long_alone(scenario(true), seed, far);
    let stored = run(scenario(false), CASE, seed, Oracle::On);
    passed(&stored);
    assert_eq!(
        fired(&stored),
        Some(2),
        "the kernel's own expiry arms the episode"
    );
}

#[test]
fn a_stored_expiry_out_of_a_slot_clock_s_reach_arms_no_episode_2_at_a_searched_seed() {
    let far = Timestamp::from_millis(1 << 50);
    let stretch = move |ctx: &mut SlotContext| {
        let (task, version) = stored_task(ctx)?;
        if ctx.lease().is_some() && task.lease_expires_at != Some(far) {
            let stretched = Task {
                lease_expires_at: Some(far),
                ..task
            };
            host_put(ctx, Record::Task(stretched), Some(version));
        }
        None
    };
    let scenario = move |edited: bool| {
        let mut scenario = working(vec![IDLE, IDLE], &[2], false);
        let registers = worker(REGISTERS);
        scenario.slots[0][1] = if edited {
            behind(stretch, registers)
        } else {
            registers
        };
        scenario
    };
    let armed = |seed: u64| {
        let stored = run(scenario(false), CASE, seed, Oracle::Off);
        (fired(&stored) == Some(2)).then(|| stored.digest())
    };
    let premise = "the scenario as it stands arms episode 2 at register_wait on the expiry the kernel \
                   stored";
    let (seed, searched) = crate::search::first_seed(cohort_1_seeds(2), premise, armed);
    let stored = run(scenario(false), CASE, seed, Oracle::On);
    passed(&stored);
    assert_eq!(
        stored.digest(),
        searched,
        "seed {seed}: the searched run's schedule"
    );
    let (mut hooks, cell) = super::run_handle();
    let created = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&created);
    hooks.watch = Some(Box::new(move |slot, call: &Call, outcome, _| {
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        let (registers, faulting) = {
            let core = run.core();
            let registers =
                core.flights
                    .get(&slot)
                    .and_then(|f| match (&f.mark.verb, &f.mark.lease) {
                        (Verb::RegisterWait(id), Some(lease)) => Some((*id, lease.task)),
                        _ => None,
                    });
            (registers, core.phase == Phase::Fault)
        };
        let Some((id, task)) = registers else {
            return;
        };
        let creates = matches!(&call.keys, Keys::Puts(puts) if puts.contains(&Key::Wait(id)));
        let first = run
            .world
            .stored(&Key::Wait(id))
            .is_some_and(|row| row.version() == 1);
        let stretched = run
            .world
            .task(task)
            .is_some_and(|held| held.lease_expires_at == Some(far));
        if faulting && creates && first && stretched && *outcome == Outcome::Done {
            seen.store(true, Ordering::Relaxed);
        }
    }));
    // `Oracle::Off` turns off the predicates, the call rules and the end conditions, so `passed` rejects only other
    // failures here, such as a bound, a panic, `not-live` or an unclassified error of a role step.
    let (edited, _) = execute(scenario(true), CASE, seed, Oracle::Off, hooks);
    passed(&edited);
    assert_eq!(fired(&edited), None, "seed {seed}: {}", edited.line());
    assert_eq!(
        count(&edited, witness::ROW_13_REGISTER_WAIT),
        0,
        "seed {seed}"
    );
    assert!(
        created.load(Ordering::Relaxed),
        "seed {seed}: in the fault phase, a register_wait commit creates its wait while the task stores the \
         far expiry"
    );
    fails_by_lease_long_alone(scenario(true), seed, far);
}

#[test]
fn a_later_holder_s_fenced_verb_fires_no_episode_3() {
    let holds = Work {
        finish: When::Never,
        ..PLAIN
    };
    let mut later_in_the_fault_phase = 0;
    for lap in 0..64 {
        let seed = 5 + 8 * 5 + 64 * lap;
        let aimed = (crate::seed::cohort(seed), crate::seed::episode_digit(seed));
        assert_eq!(
            aimed,
            (5, 5),
            "a cohort with delay and the digit of episode 3"
        );
        let calls = Arc::new(AtomicU64::new(0));
        let claims = Arc::new(Mutex::new(Vec::new()));
        let (counted, at, sink) = (Arc::clone(&calls), Arc::clone(&calls), Arc::clone(&claims));
        let hooks = Hooks {
            grant: Some(Box::new(move |_, _: &Call, _| {
                counted.fetch_add(1, Ordering::Relaxed);
            })),
            watch: Some(Box::new(move |slot, call: &Call, outcome, _| {
                let claim =
                    matches!(&call.keys, Keys::Puts(puts) if matches!(puts[..], [Key::Task(_)]));
                if claim && *outcome == Outcome::Done {
                    hold(&sink, "claims").push((slot, at.load(Ordering::Relaxed)));
                }
            })),
            ..Hooks::default()
        };
        let scenario = working(vec![holds, PLAIN], &[3], false);
        let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
        passed(&report);
        let claims = hold(&claims, "claims").clone();
        if claims.first().map(|(slot, _)| *slot) != Some(SlotId(0)) {
            continue;
        }
        let faulted = |(slot, call): &(SlotId, u64)| {
            *slot == SlotId(1) && *call <= u64::from(report.fault_calls)
        };
        later_in_the_fault_phase += u32::from(claims.iter().any(faulted));
        assert_eq!(fired(&report), None, "seed {seed}: {}", report.line());
        assert_eq!(count(&report, witness::EPISODE_3), 0, "seed {seed}");
    }
    assert!(
        later_in_the_fault_phase > 0,
        "some lap has the other slot claim behind the first holder while faults run"
    );
}

/// The instants the fault plan reads over `snapshot`: every stored lease expiry, the deadline of each `Open`
/// wait and every staleness bound, in ascending order.
fn instants_of(snapshot: &Snapshot) -> Vec<u64> {
    let expiries = snapshot.tasks().filter_map(|task| task.lease_expires_at);
    let open = |wait: &&tod_core::records::Wait| wait.state == WaitState::Open;
    let deadlines = snapshot.waits().filter(open).map(|wait| wait.deadline);
    let bounds = snapshot.cursors().map(|cursor| {
        let since = cursor.checked_at.unwrap_or(cursor.created_at);
        Timestamp::from_millis(since.as_millis() + cursor.stale_after_ms)
    });
    let mut instants: Vec<u64> = expiries
        .chain(deadlines)
        .chain(bounds)
        .map(Timestamp::as_millis)
        .collect();
    instants.sort_unstable();
    instants
}

/// What the hooks of the instants test saw, in the run's order: the instants a call handed the fault plan, or a
/// snapshot's instants with whether it holds a finished task's expiry beside a settled wait.
enum Read {
    Asked(Vec<u64>),
    Held(Vec<u64>, bool),
}

#[test]
fn the_fault_plan_gets_every_stored_expiry_each_open_deadline_and_every_staleness_bound() {
    let finishes = Work {
        registers: When::Always,
        ..PLAIN
    };
    let mut behind_the_finish = 0;
    for lap in 0..16 {
        let seed = 2 + 64 * lap;
        assert_eq!(crate::seed::cohort(seed), 2, "a cohort with delay");
        let log: Arc<Mutex<Vec<Read>>> = Arc::default();
        let (asked, held) = (Arc::clone(&log), Arc::clone(&log));
        let hooks = Hooks {
            instants: Some(Box::new(move |instants| {
                let mut instants: Vec<u64> = instants.iter().map(|at| at.as_millis()).collect();
                instants.sort_unstable();
                hold(&asked, "log").push(Read::Asked(instants));
            })),
            check: Some(Box::new(move |_, after, _| {
                let finished =
                    |task: &Task| task.state == TaskState::Done && task.lease_expires_at.is_some();
                let settled = after.waits().any(|wait| wait.state != WaitState::Open);
                let ended = after.tasks().any(finished) && settled;
                hold(&held, "log").push(Read::Held(instants_of(after), ended));
                Tally::default()
            })),
            ..Hooks::default()
        };
        let open = Box::new(|view: &crate::scenarios::View<'_>| {
            let snapshot = view.world.snapshot();
            snapshot.wait(super::correlation()).is_some()
        });
        let scenario = completed(vec![finishes, IDLE], open);
        let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
        passed(&report);
        let log = std::mem::take(&mut *hold(&log, "log"));
        let mut last: Option<(&Vec<u64>, bool)> = None;
        for read in &log {
            match read {
                Read::Held(instants, ended) => last = Some((instants, *ended)),
                Read::Asked(instants) => {
                    let (held, ended) = last.expect("the fixture's snapshot stands first");
                    assert_eq!(instants, held, "seed {seed}");
                    behind_the_finish += u32::from(ended);
                }
            }
        }
    }
    assert!(
        behind_the_finish > 0,
        "some call asks the plan over a finished task's expiry beside a settled wait"
    );
}

#[test]
fn the_instants_hook_reads_the_run_s_phase_through_the_run_handle() {
    let seed = 2;
    assert_eq!(crate::seed::cohort(seed), 2, "a cohort with delay");
    let (mut hooks, cell) = super::run_handle();
    let asked = Arc::new(AtomicU64::new(0));
    let count = Arc::clone(&asked);
    hooks.instants = Some(Box::new(move |_| {
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        assert!(
            !run.in_liveness(),
            "the engine hands the fault plan its instants in the fault phase"
        );
        count.fetch_add(1, Ordering::Relaxed);
    }));
    let scenario = working(vec![PLAIN, IDLE], &[], false);
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    passed(&report);
    assert!(
        asked.load(Ordering::Relaxed) > 0,
        "some call of the fault phase hands the plan its instants: {}",
        report.line()
    );
}

#[test]
fn a_dispatch_that_starts_behind_its_send_mark_fires_no_episode_2() {
    let marked = |ctx: &mut SlotContext| {
        let snapshot = ctx.world().snapshot();
        let intended = |held: &&Operation| held.state == OperationState::Intended;
        let operation = snapshot.operations().find(intended)?.clone();
        let key = Key::Operation(operation.id);
        let version = snapshot.records()[&key].version();
        let sent = Operation {
            state: OperationState::Dispatched,
            ..operation
        };
        host_put(ctx, Record::Operation(sent), Some(version));
        None
    };
    let scenario = |edited: bool| {
        let mut scenario = working(vec![IDLE, GIVEN], &[2], false);
        let sends = worker(SENDS);
        scenario.slots[0][1] = if edited { behind(marked, sends) } else { sends };
        scenario
    };
    let fires = |lap: &u64| {
        let (report, _) = ended(scenario(false), seed_of(4) + 64 * lap);
        fired(&report) == Some(2)
    };
    let lap = (0..64)
        .find(fires)
        .expect("some lap fires the episode at the send mark");
    let (report, states) = ended(scenario(true), seed_of(4) + 64 * lap);
    passed(&report);
    assert_eq!(states, [TaskState::Done]);
    assert_eq!(
        fired(&report),
        None,
        "no commit of the dispatch moves the operation from Intended"
    );
    assert_eq!(
        count(&report, witness::ROW_13_DISPATCH),
        0,
        "{}",
        report.line()
    );
}
