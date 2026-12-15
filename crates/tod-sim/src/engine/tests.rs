//! The engine's unit tests, over scenarios of their own.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{CommitError, RecordKind, RecordStore};
use tod_core::predicates::{Concern, ExpectedWork, Tally, Violation};
use tod_core::records::{CancelRule, CorrelationId, EventId, Trigger};
use tod_core::verbs::{Lease, Step, StepEnd, WaitRequest};
use tod_kernel::KernelError;

use super::{Hooks, Point, evaluate, execute, run, witness};
use crate::faults::{KIND_GRANT, KIND_REFILL, Profile};
use crate::ports::{Call, Keys, Method, Outcome, SlotId, Verb, hold};
use crate::report::{FailureId, Oracle, Report};
use crate::roles::fixture::send_request;
use crate::roles::intake::Pump;
use crate::roles::{Did, Role, attempt, classify};
use crate::scenarios::{Push, Scenario};
use crate::slot::{Attempt, SlotContext};
use crate::world::testing::{arrival, fixture, source, to};

const CASE: &str = "engine::tests::case";

mod oracle_regressions;
mod source_text;

#[path = "../../tests/support/nested_panic.rs"]
mod nested;

mod defining_commit;
mod idle_marks;
mod witness_table;

type Stepped = Result<Did, crate::report::Failure>;

/// A role step of a test's own.
struct Script(Box<dyn FnMut(&mut SlotContext) -> Stepped + Send>);

impl Role for Script {
    fn step(&mut self, ctx: &mut SlotContext) -> Stepped {
        (self.0)(ctx)
    }
}

fn script(step: impl FnMut(&mut SlotContext) -> Stepped + Send + 'static) -> Box<dyn Role> {
    Box::new(Script(Box::new(step)))
}

fn pump() -> Box<dyn Role> {
    Box::new(Pump {
        batch: 1..=3,
        hold: Box::new(|_| false),
    })
}

fn events(view: &crate::scenarios::View<'_>) -> usize {
    let store = view.world.host().record_store();
    store.scan(RecordKind::Event).expect("a read").len()
}

/// `count` arrivals on source 0: the first half ready at once, each later one once the store holds as many
/// events as half its ordinal, so later pushes land inside running verbs.
fn arrivals(count: usize) -> Vec<Push> {
    (0..count)
        .map(|at| Push {
            source: 0,
            ready: Box::new(move |view| at < count / 2 || events(view) >= at / 2),
            content: Box::new(move |_| arrival(&format!("k{at}"))),
        })
        .collect()
}

const fn profile(episodes: &'static [u8]) -> Profile {
    Profile {
        episodes,
        drawn_crashes: true,
        all_words: false,
    }
}

fn scenario(slots: Vec<Vec<Box<dyn Role>>>, arrivals: Vec<Push>) -> Scenario {
    Scenario {
        slots,
        fixture: fixture(),
        arrivals,
        expected: ExpectedWork::new(Vec::new()),
        profile: profile(&[]),
    }
}

/// `slots` slots that loop the pump step on source 0.
fn pumps(slots: usize) -> Scenario {
    scenario((0..slots).map(|_| vec![pump()]).collect(), arrivals(8))
}

/// One `after` as the test's watch saw it: the slot, the method, the outcome and the stack.
type Entry = (SlotId, Method, Outcome, Vec<SlotId>, Keys);
type Seen = Arc<Mutex<Vec<Entry>>>;

fn watched(scenario: Scenario, seed: u64) -> (Report, Vec<Entry>) {
    let seen: Seen = Arc::default();
    let sink = Arc::clone(&seen);
    let hooks = Hooks {
        watch: Some(Box::new(
            move |slot, call: &Call, outcome: &Outcome, stack: &[SlotId]| {
                let entry = (
                    slot,
                    call.method,
                    outcome.clone(),
                    stack.to_vec(),
                    call.keys.clone(),
                );
                hold(&sink, "seen").push(entry);
            },
        )),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, seed, Oracle::On, hooks);
    let seen = hold(&seen, "seen").clone();
    (report, seen)
}

fn passed(report: &Report) {
    assert_eq!(
        report.failure,
        None,
        "{}",
        report.failure_text().unwrap_or_default()
    );
}

#[test]
fn one_seed_gives_one_digest_and_the_oracle_switch_changes_neither_digest_nor_witnesses() {
    for seed in [3, 5, 7, 13, 21, 63] {
        let on = run(pumps(2), CASE, seed, Oracle::On);
        passed(&on);
        assert_eq!(
            on.digest(),
            run(pumps(2), CASE, seed, Oracle::On).digest(),
            "seed {seed}"
        );
        let built = Arc::new(AtomicU64::new(0));
        let hooks = Hooks {
            built: Some(Arc::clone(&built)),
            ..Hooks::default()
        };
        let (off, _) = execute(pumps(2), CASE, seed, Oracle::Off, hooks);
        passed(&off);
        assert_eq!(
            built.load(Ordering::Relaxed),
            0,
            "seed {seed}: neither pump nor engine builds a full world snapshot with the oracle off"
        );
        let counted = Arc::new(AtomicU64::new(0));
        let hooks = Hooks {
            built: Some(Arc::clone(&counted)),
            ..Hooks::default()
        };
        let (again, _) = execute(pumps(2), CASE, seed, Oracle::On, hooks);
        assert_eq!(again.digest(), on.digest(), "seed {seed}");
        assert!(
            counted.load(Ordering::Relaxed) > 1,
            "seed {seed}: the oracle on builds the fixture's snapshot and one for each change"
        );
        assert_eq!(off.digest(), on.digest(), "seed {seed}: the oracle switch");
        assert_eq!(
            off.witnesses, on.witnesses,
            "seed {seed}: the oracle switch"
        );
        assert!(
            off.premises.is_empty() && off.accepted.is_empty(),
            "the oracle off evaluates nothing"
        );
        let calls = Arc::new(Mutex::new(0_u32));
        let counted = Arc::clone(&calls);
        let check: super::TestCheck = Box::new(move |_, _, _| {
            *hold(&counted, "calls") += 1;
            Tally::default()
        });
        let hooks = Hooks {
            check: Some(check),
            ..Hooks::default()
        };
        let _ = execute(pumps(2), CASE, seed, Oracle::Off, hooks);
        assert_eq!(
            *hold(&calls, "calls"),
            0,
            "the oracle off judges no oracle snapshot"
        );
        assert!(on.premises.get("i1_a").is_some_and(|count| *count > 0));
    }
    let zero = run(pumps(2), CASE, 0, Oracle::On).digest();
    assert_ne!(zero, run(pumps(2), CASE, 1, Oracle::On).digest());
}

#[test]
fn every_seed_of_the_pump_scenario_passes_and_a_crashed_slot_is_refilled() {
    let (mut refilled, mut live) = (0, 0);
    for seed in 0..64 {
        let report = run(pumps(2), CASE, seed, Oracle::On);
        passed(&report);
        let records = report.trace.records();
        for (at, refill) in records
            .iter()
            .enumerate()
            .filter(|(_, d)| d.kind == KIND_REFILL)
        {
            refilled += 1;
            let picked = records[at..].iter().any(|d| {
                d.kind == super::KIND_PICK && d.value & 0xffff_ffff == u64::from(refill.slot)
            });
            assert!(picked, "seed {seed}: the refilled slot runs again");
            let called = records[at..]
                .iter()
                .any(|d| d.kind == KIND_GRANT && d.slot == refill.slot);
            live += usize::from(called);
        }
    }
    assert!(refilled > 0, "some seed crashes a slot and refills it");
    assert!(
        live > 0,
        "some refilled slot's port call reaches the engine through the new worker"
    );
}

#[test]
fn in_cohort_0_no_step_nests() {
    for seed in [0, 8, 16, 24, 32] {
        assert_eq!(crate::seed::cohort(seed), 0);
        let (report, seen) = watched(pumps(3), seed);
        passed(&report);
        assert!(!seen.is_empty(), "seed {seed}: the slots made port calls");
        assert!(
            seen.iter().all(|(.., stack, _)| stack.len() == 1),
            "seed {seed}"
        );
        assert_eq!(report.witnesses.get(witness::NESTED_COMMIT), None);
    }
}

/// Where `seen` holds a commit of another slot that applied inside a running `intake`, with the running slot's
/// next commit answered `Conflict` by the store.
fn nested_conflict(seen: &[Entry]) -> bool {
    seen.iter()
        .enumerate()
        .any(|(at, (inner, method, outcome, stack, keys))| {
            let [outer, top] = stack.as_slice() else {
                return false;
            };
            if *method != Method::Commit
                || *outcome != Outcome::Done
                || top != inner
                || outer == inner
            {
                return false;
            }
            if !seen[..at].iter().any(|(slot, method, outcome, ..)| {
                slot == outer && *method == Method::Get && *outcome == Outcome::Done
            }) {
                return false;
            }
            let outer_next = seen[at..]
                .iter()
                .find(|(slot, method, ..)| slot == outer && *method == Method::Commit);
            matches!(
                outer_next,
                Some((_, _, Outcome::Refused(CommitError::Conflict(key)), _, _))
                    if matches!(keys, Keys::Puts(puts) if puts.contains(key))
            )
        })
}

#[test]
fn a_nested_commit_lands_between_two_port_calls_of_a_running_intake() {
    // Each slot enters at most one intake, so the outer read and conflict belong to the same call.
    let once = || {
        let mut called = false;
        script(move |ctx| {
            if std::mem::replace(&mut called, true) {
                return Ok(Did::Idle);
            }
            let _ = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            Ok(Did::Acted)
        })
    };
    let case = scenario(vec![vec![once()], vec![once()]], one_arrival());
    let (report, seen) = watched(case, 6);
    passed(&report);
    assert!(nested_conflict(&seen), "seed 6: {seen:?}");
    assert!(report.witnesses[witness::NESTED_COMMIT] > 0);
}

#[test]
fn three_slots_reach_two_nested_steps_and_never_three() {
    let mut deepest = 0;
    for seed in 0..64 {
        let (report, seen) = watched(pumps(3), seed);
        passed(&report);
        for (slot, .., stack, _) in &seen {
            assert!(stack.len() <= 3, "seed {seed}: {stack:?}");
            assert_eq!(
                stack.last(),
                Some(slot),
                "the calling slot's frame is the top one"
            );
            let mut frames = stack.clone();
            frames.sort();
            frames.dedup();
            assert_eq!(
                frames.len(),
                stack.len(),
                "seed {seed}: a slot on the stack is entered"
            );
            deepest = deepest.max(stack.len());
        }
        if seen.iter().any(|(.., stack, _)| stack.len() == 3) {
            let again = run(pumps(3), CASE, seed, Oracle::On);
            assert_eq!(again.digest(), report.digest(), "seed {seed}");
        }
    }
    assert_eq!(deepest, 3, "some seed reaches two nested steps");
}

fn checked(seed: u64, check: super::TestCheck, watch: Option<super::TestWatch>) -> Report {
    let hooks = Hooks {
        check: Some(check),
        watch,
        ..Hooks::default()
    };
    execute(pumps(2), CASE, seed, Oracle::On, hooks).0
}

fn violation(clause: &'static str) -> Tally {
    let concern = Concern::Source(source(0));
    let found = Violation::new("test_check", clause, concern);
    Tally::new(vec![found], BTreeMap::new(), BTreeMap::new())
}

#[test]
fn a_test_check_sees_an_acknowledgement_that_moved_no_record() {
    let seen = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&seen);
    let check: super::TestCheck = Box::new(move |before, after, _| {
        if let Some(before) = before
            && before.records() == after.records()
            && before
                .sources()
                .values()
                .zip(after.sources().values())
                .any(|(a, b)| a.acked != b.acked)
        {
            flag.store(true, Ordering::Relaxed);
        }
        Tally::default()
    });
    passed(&checked(0, check, None));
    assert!(
        seen.load(Ordering::Relaxed),
        "an ack snapshot moves the acknowledged length alone"
    );
}

/// Asserts that the failure text holds the seed and both A6 command lines for `case`. The check reads the text's
/// form alone: a fixture built from a test-only hook or a direct `evaluate` call has no test or binary case that
/// these lines select.
fn holds_replay_lines(report: &Report, case: &str, seed: u64) {
    let text = report.failure_text().expect("a failure text");
    assert!(text.contains(&format!("at seed {seed}")), "{text}");
    let test = format!("replay: TOD_SEED={seed} cargo test -p tod-sim -- {case} --exact");
    let binary = format!(
        "replay: cargo run --release --locked --bin tod-sim -- --seed {seed} --case {case}"
    );
    assert!(text.contains(&test) && text.contains(&binary), "{text}");
}

/// Asserts that the failed run's trace is a strict prefix of the trace of the same seed with no failing check,
/// so no decision follows the failure.
fn stops_at_the_failure(failed: &Report, seed: u64) {
    let full = checked(seed, Box::new(|_, _, _| Tally::default()), None);
    passed(&full);
    let (cut, whole) = (failed.trace.records(), full.trace.records());
    assert!(
        cut.len() < whole.len() && whole.starts_with(cut),
        "seed {seed}"
    );
    assert!(failed.fault_calls < full.fault_calls, "seed {seed}");
    let grants = cut.iter().filter(|d| d.kind == KIND_GRANT).count();
    assert_eq!(
        u64::try_from(grants).expect("a count"),
        u64::from(failed.fault_calls),
        "seed {seed}: no port call reaches the plan after the failure"
    );
}

#[test]
fn a_check_that_fails_at_step_5_ends_the_run_with_its_clause_the_seed_and_the_replay_commands() {
    let check = || -> super::TestCheck {
        Box::new(|_, _, ordinal| {
            if ordinal == 5 {
                violation("T.5")
            } else {
                Tally::default()
            }
        })
    };
    let first = checked(9, check(), None);
    let again = checked(9, check(), None);
    assert_eq!(first.digest(), again.digest());
    let failure = first.failure.as_ref().expect("a failed run");
    assert_eq!(failure.id, FailureId::Clause("T.5".to_owned()));
    holds_replay_lines(&first, CASE, 9);
    stops_at_the_failure(&first, 9);
    let text = first.failure_text().expect("a failure text");
    assert!(
        text.contains("at snapshot 5"),
        "the state at failure: {text}"
    );
}

/// A check that fails at the first snapshot taken while two frames stand on the stack.
fn nested_failure(seed: u64) -> Report {
    let deep = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&deep);
    let watch: super::TestWatch = Box::new(move |_, _, _, stack| {
        flag.store(stack.len() > 1, Ordering::Relaxed);
    });
    let check: super::TestCheck = Box::new(move |_, _, _| {
        if deep.load(Ordering::Relaxed) {
            violation("T.nested")
        } else {
            Tally::default()
        }
    });
    checked(seed, check, Some(watch))
}

#[test]
fn a_check_that_fails_inside_a_nested_step_ends_the_run() {
    let nested = FailureId::Clause("T.nested".to_owned());
    let found = (0..64).find(|&seed| {
        let report = nested_failure(seed);
        report.failure.is_some_and(|failure| failure.id == nested)
    });
    let seed = found.expect("some seed's check fails at a snapshot inside a nested step");
    let (first, again) = (nested_failure(seed), nested_failure(seed));
    assert_eq!(first.digest(), again.digest(), "seed {seed}");
    holds_replay_lines(&first, CASE, seed);
    stops_at_the_failure(&first, seed);
}

#[test]
fn a_failure_inside_a_nested_step_keeps_the_outer_call_from_its_adapter() {
    for fail in [false, true] {
        let snapshots = Arc::new(Mutex::new(Vec::new()));
        let inside = Arc::new(AtomicBool::new(false));
        let (mark, behind) = (Arc::clone(&inside), Arc::clone(&snapshots));
        let outer = script(move |ctx| {
            if !hold(&behind, "snapshots").is_empty() {
                return Ok(Did::Idle);
            }
            mark.store(true, Ordering::Relaxed);
            let polled = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            mark.store(false, Ordering::Relaxed);
            let mut held = hold(&behind, "snapshots");
            if !held.is_empty() {
                held.push(ctx.world().snapshot());
            }
            Ok(if polled.is_ok() {
                Did::Acted
            } else {
                Did::Idle
            })
        });
        let at_failure = Arc::clone(&snapshots);
        let nested = script(move |ctx| {
            if !inside.load(Ordering::Relaxed) || !hold(&at_failure, "snapshots").is_empty() {
                return Ok(Did::Idle);
            }
            hold(&at_failure, "snapshots").push(ctx.world().snapshot());
            if !fail {
                return Ok(Did::Idle);
            }
            Err(crate::report::Failure {
                id: FailureId::UnclassifiedError,
                detail: "failure inside intake".to_owned(),
            })
        });
        let case = scenario(vec![vec![outer], vec![nested]], arrivals(4));
        let report = run(case, CASE, 1, Oracle::On);
        let held = hold(&snapshots, "snapshots");
        assert_eq!(
            report.failure.map(|f| f.id),
            fail.then_some(FailureId::UnclassifiedError)
        );
        let [at_failure, after_outer] = held.as_slice() else {
            panic!("seed 1: expected snapshots inside and after the outer call");
        };
        assert_eq!(
            at_failure == after_outer,
            fail,
            "seed 1: nested failure = {fail}"
        );
    }
}

fn correlation() -> CorrelationId {
    CorrelationId::mint(super::STORE_START, 77).expect("a time inside the id range")
}

fn taken(
    result: Result<(), KernelError>,
) -> Result<Option<crate::roles::Class>, crate::report::Failure> {
    result
        .err()
        .map(|error| classify(&error, false))
        .transpose()
}

/// The stored event of source 0's first push, with the task it is bound to.
fn first_event(ctx: &SlotContext) -> Option<(EventId, Option<tod_core::records::TaskId>)> {
    use tod_core::records::{DeliveryId, DeliveryKey};
    let delivery = DeliveryId::new(source(0), DeliveryKey::new("k0").expect("a valid key"));
    let event = ctx.world().unique_event(&delivery)?;
    Some((event.id, event.task))
}

/// Binds the first event and claims its task, one verb a step; then `then` runs under the lease, and the step
/// idles once `then` returns `None`.
fn holder(
    mut then: impl FnMut(
        &mut SlotContext,
        EventId,
        Lease,
    ) -> Option<Result<Option<crate::roles::Class>, crate::report::Failure>>
    + Send
    + 'static,
) -> Box<dyn Role> {
    script(move |ctx| {
        let Some((event, task)) = first_event(ctx) else {
            return Ok(Did::Idle);
        };
        let Some(task) = task else {
            return attempt(ctx, Attempt("bind", 0, 0), |ctx| {
                let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
                taken(bound.map(|_| ()))
            });
        };
        let Some(lease) = ctx.lease().cloned() else {
            return attempt(ctx, Attempt("claim", 0, 0), |ctx| {
                match ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task)) {
                    Ok(lease) => {
                        ctx.keep_lease(lease);
                        Ok(None)
                    }
                    Err(error) => classify(&error, false).map(Some),
                }
            });
        };
        match then(ctx, event, lease) {
            Some(result) => result.map(|_| Did::Acted),
            None => Ok(Did::Idle),
        }
    })
}

fn one_arrival() -> Vec<Push> {
    vec![Push {
        source: 0,
        ready: Box::new(|_| true),
        content: Box::new(|_| arrival("k0")),
    }]
}

fn wait_request(ctx: &SlotContext) -> WaitRequest {
    let deadline =
        tod_core::records::Timestamp::from_millis(ctx.world().store_time().as_millis() + 60_000);
    WaitRequest::new(
        correlation(),
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
    )
}

/// Registers the wait under the lease once, then settles it by its timeout once the store time reaches the
/// deadline, so no wait stays `Open`.
fn registrar() -> Box<dyn Role> {
    let key = Attempt("register", 0, 0);
    holder(move |ctx, _, lease| {
        match ctx
            .world()
            .read(&tod_core::records::Key::Wait(correlation()))
        {
            None if !ctx.tried(key) => {
                let stamp = ctx.stamp();
                ctx.remember(key, stamp);
                let request = wait_request(ctx);
                let verb = Verb::RegisterWait(correlation());
                let result = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.register_wait(&lease, request)
                });
                if result.is_err() {
                    ctx.drop_lease();
                }
                Some(taken(result.map(|_| ())))
            }
            Some(tod_core::ports::record_store::Record::Wait(wait))
                if wait.state == tod_core::records::WaitState::Open
                    && ctx.world().store_time() >= wait.deadline =>
            {
                let verb = Verb::SettleWait(correlation(), tod_core::verbs::Settlement::Timeout);
                let result = ctx.call(verb, None, |kernel| {
                    kernel.settle_wait(correlation(), tod_core::verbs::Settlement::Timeout)
                });
                Some(taken(result.map(|_| ())))
            }
            _ => None,
        }
    })
}

fn registering(episodes: &'static [u8]) -> Scenario {
    Scenario {
        profile: Profile {
            drawn_crashes: false,
            ..profile(episodes)
        },
        ..scenario(vec![vec![pump(), registrar()], vec![pump()]], one_arrival())
    }
}

#[test]
fn episode_2_fences_the_register_wait_and_keeps_the_claim_from_i6_c() {
    let seed = 17;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 2)
    );
    let fired = run(registering(&[2]), CASE, seed, Oracle::On);
    passed(&fired);
    let built = Arc::new(AtomicU64::new(0));
    let hooks = Hooks {
        built: Some(Arc::clone(&built)),
        ..Hooks::default()
    };
    let (off, _) = execute(registering(&[2]), CASE, seed, Oracle::Off, hooks);
    passed(&off);
    assert_eq!(built.load(Ordering::Relaxed), 0);
    assert_eq!(off.digest(), fired.digest());
    assert_eq!(off.witnesses, fired.witnesses);
    assert_eq!(
        fired.witnesses.get(witness::ROW_13_REGISTER_WAIT),
        Some(&1),
        "{}",
        fired.line()
    );
    let judged = fired.premises.get("i6_c").copied().unwrap_or(0);
    assert_eq!(
        judged,
        0,
        "the claim's difference, inside an unfenced verb: {}",
        fired.line()
    );
    let plain = run(registering(&[]), CASE, seed, Oracle::On);
    passed(&plain);
    assert_eq!(plain.witnesses.get(witness::ROW_13_REGISTER_WAIT), None);
    assert!(
        plain.premises["i6_c"] >= 1,
        "the registration's commit is judged under its lease"
    );
}

/// Runs one `commit_step` under the lease that handles the first event with one intent and no wait, marked as
/// carrying a wait it does not hold. With `stale`, the lease's token is one past the stored one.
fn mismarked(stale: bool, destination: usize, foreign_task: bool) -> Scenario {
    let mut done = false;
    let role = holder(move |ctx, event, lease| {
        if done {
            return None;
        }
        done = true;
        let lease = if stale {
            Lease::new(
                lease.task,
                lease.token.successor().expect("a later token"),
                lease.expires_at,
            )
        } else {
            lease
        };
        let step = Step::new(
            vec![event],
            Vec::new(),
            vec![send_request()],
            StepEnd::Continue,
        );
        let verb = Verb::CommitStep {
            then: StepEnd::Continue,
            handled: vec![event],
            waits: vec![correlation()],
            destinations: vec![to(destination)],
        };
        let mut marked = lease.clone();
        if foreign_task {
            marked.task = tod_core::records::TaskId::mint(super::STORE_START, 741).unwrap();
            assert_ne!(marked.task, lease.task);
        }
        let result = ctx.call(verb, Some(&marked), |kernel| {
            kernel.commit_step(&lease, step)
        });
        Some(taken(result))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_step_whose_first_applied_commit_leaves_its_wait_unstored_fails_the_call_rule() {
    let report = run(mismarked(false, 0, false), CASE, 0, Oracle::On);
    let failure = report
        .failure
        .as_ref()
        .expect("the call rule fails the run");
    assert_eq!(
        failure.id,
        FailureId::Clause("I6.g".to_owned()),
        "{}",
        failure.detail
    );
    assert_eq!(report.premises["commit_step"], 1);
    assert_eq!(
        report.witnesses[witness::ROW_2],
        1,
        "the first applied commit puts the step's intent"
    );
}

/// Slot 0 runs `intake` with a shared flag set while the verb is in flight; slot 1 runs `inner` with the flag.
fn nesting(
    inner: impl FnMut(bool) -> Stepped + Send + 'static,
    after: impl Fn() + Send + 'static,
) -> Scenario {
    let inside = Arc::new(AtomicBool::new(false));
    let (flag, mark) = (Arc::clone(&inside), inside);
    let outer = script(move |ctx| {
        mark.store(true, Ordering::Relaxed);
        let polled = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        mark.store(false, Ordering::Relaxed);
        after();
        Ok(if polled.is_ok() {
            Did::Acted
        } else {
            Did::Idle
        })
    });
    let mut inner = inner;
    let nested = script(move |_| inner(flag.load(Ordering::Relaxed)));
    scenario(vec![vec![outer], vec![nested]], arrivals(4))
}

/// `fixture_run` uses `TOD_SEED` and returns the report text on failure.
fn fixture_run(case: crate::report::Case) -> Option<String> {
    let seed = crate::seed::read_seed();
    crate::report::run_case(&[case], case.name, seed, &mut std::io::stdout()).err()
}

/// At `TOD_SEED`, the suite accepts a passing run or a failure with ID `panic` and payload `detail`.
fn passes_or_panics(case: crate::report::Case, detail: &str) {
    if let Some(text) = fixture_run(case) {
        let planned = text.contains(&format!("\nfailure: panic: {detail}\n"));
        assert!(planned, "{text}");
    }
}

/// At `TOD_SEED`, the replay target panics with the report text on failure.
fn replay_target(case: crate::report::Case) {
    if let Some(text) = fixture_run(case) {
        panic!("{text}");
    }
}

fn child(args: &[&str], seed: u64, nextest: bool) -> (bool, String, String) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args(args).env("TOD_SEED", seed.to_string());
    if nextest {
        command.env("NEXTEST", "1");
    } else {
        command.env_remove("NEXTEST");
    }
    let run = command.output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (run.status.success(), text(run.stdout), text(run.stderr))
}

fn replay_arguments(text: &str) -> Vec<&str> {
    let line = text.lines().last().expect("a replay line");
    let (_, arguments) = line.split_once(" -- ").expect("the harness's arguments");
    arguments.split(' ').chain(["--nocapture"]).collect()
}

const SUITE_CASES: [&str; 2] = [
    "engine::tests::the_nested_panic_fixture_passes_or_panics_with_its_planned_detail",
    "engine::tests::the_opaque_panic_fixture_passes_or_panics_with_its_planned_detail",
];

const TWO_PASSED_TWO_IGNORED: &str = "test result: ok. 2 passed; 0 failed; 2 ignored;";

fn fixture_lines(seed: u64) -> [String; 2] {
    [nested::NESTED_PANIC, OPAQUE_PANIC].map(|case| (case.run)(seed, Oracle::On).line())
}

#[test]
fn the_nested_panic_fixture_passes_or_panics_with_its_planned_detail() {
    passes_or_panics(nested::NESTED_PANIC, "the nested step's own panic");
}

#[test]
#[ignore = "the target of the replay line that this fixture's failure text prints"]
fn nested_panic_fixture() {
    replay_target(nested::NESTED_PANIC);
}

#[test]
fn the_panic_fixtures_hold_at_every_seed_in_a_run_of_more_tests() {
    let filters = [
        "tests::nested_panic_fixtur",
        "tests::opaque_panic_fixtur",
        "panic_fixture_passes_or_panics",
        "--nocapture",
    ];
    for case in [nested::NESTED_PANIC, OPAQUE_PANIC] {
        let panics = |seed: &u64| {
            let failure = (case.run)(*seed, Oracle::On).failure;
            failure.is_some_and(|failure| failure.id == FailureId::Panic)
        };
        assert!((0..64).any(|seed| panics(&seed)), "{}", case.name);
    }
    for seed in 0..64_u64 {
        let lines = fixture_lines(seed);
        for nextest in [true, false] {
            let (passed, output, _) = child(&filters, seed, nextest);
            assert!(passed, "seed {seed}, nextest {nextest}: {output}");
            assert!(
                output.contains(TWO_PASSED_TWO_IGNORED),
                "seed {seed}, nextest {nextest}: the filters select the four tests: {output}"
            );
            assert!(
                lines.iter().all(|line| output.contains(line)),
                "seed {seed}, nextest {nextest}: each suite's case ran its fixture at the seed: {output}"
            );
            for target in [nested::NESTED_PANIC.name, OPAQUE_PANIC.name] {
                assert!(
                    output.contains(&format!("test {target} ... ignored, the target of")),
                    "seed {seed}, nextest {nextest}: {target} stays ignored: {output}"
                );
            }
        }
    }
}

#[test]
fn the_panic_fixtures_hold_under_a_runner_that_names_each_test() {
    let targets = [nested::NESTED_PANIC.name, OPAQUE_PANIC.name];
    for case in [nested::NESTED_PANIC, OPAQUE_PANIC] {
        let failure = (case.run)(1, Oracle::On).failure;
        let panics = failure.is_some_and(|failure| failure.id == FailureId::Panic);
        assert!(panics, "{}: seed 1 nests the panic", case.name);
    }
    for seed in 0..64_u64 {
        let lines = fixture_lines(seed);
        for nextest in [true, false] {
            let at = format!("seed {seed}, nextest {nextest}");
            for exact in [&[][..], &["--exact"][..]] {
                let names = [&SUITE_CASES[..], &targets[..], exact, &["--nocapture"]].concat();
                let (passed, output, _) = child(&names, seed, nextest);
                assert!(passed, "{at}, {exact:?}: {output}");
                assert!(
                    output.contains(TWO_PASSED_TWO_IGNORED),
                    "{at}, {exact:?}: both suite's cases ran and no replay target: {output}"
                );
                assert!(
                    lines.iter().all(|line| output.contains(line)),
                    "{at}, {exact:?}: each suite's case ran its fixture at the seed: {output}"
                );
            }
            for (name, line) in SUITE_CASES.iter().zip(&lines) {
                let (passed, output, _) = child(&["--exact", name, "--nocapture"], seed, nextest);
                assert!(passed, "{at}, {name}: {output}");
                assert!(
                    output.contains("test result: ok. 1 passed; 0 failed; 0 ignored;"),
                    "{at}, {name}: the process runs the one suite's case: {output}"
                );
                assert!(
                    output.contains(line),
                    "{at}, {name}: the suite's case ran its fixture at the seed: {output}"
                );
            }
        }
    }
    for name in targets {
        let (passed, output, _) = child(&["--exact", name, "--nocapture"], 1, true);
        assert!(passed, "{name}: {output}");
        assert!(
            output.contains("test result: ok. 0 passed; 0 failed; 1 ignored;"),
            "{name}: a process that names a replay target with no `--ignored` starts no test: {output}"
        );
    }
}

/// The report's replay arguments select the fixture's replay target.
#[test]
fn the_nested_panic_fixture_replays_its_seed_and_digest() {
    let case = nested::NESTED_PANIC;
    let (report, weak) = execute(
        nested::nested_panic(),
        case.name,
        1,
        Oracle::On,
        Hooks::default(),
    );
    let failure = report.failure.as_ref().expect("seed 1 nests the role");
    assert_eq!(failure.id, FailureId::Panic);
    assert_eq!(failure.detail, "the nested step's own panic");
    assert!(weak.upgrade().is_none());
    holds_replay_lines(&report, case.name, 1);
    let printed = (case.run)(1, Oracle::On).failure_text();
    let printed = printed.expect("a failure text at seed 1");
    let arguments = replay_arguments(&printed);
    for (seed, nextest) in [(1, true), (1, false), (0, true), (0, false)] {
        let at = format!("seed {seed}, nextest {nextest}");
        let expected = (case.run)(seed, Oracle::On);
        let (passed, output, error) = child(&arguments, seed, nextest);
        assert_eq!(passed, seed == 0, "{at}: {output}");
        let result = if seed == 0 {
            "test result: ok. 1 passed; 0 failed; 0 ignored;"
        } else {
            "test result: FAILED. 0 passed; 1 failed; 0 ignored;"
        };
        assert!(output.contains(result), "{at}: {output}");
        assert!(output.contains(&expected.line()), "{at}: {output}");
        if let Some(text) = expected.failure_text() {
            let planned = "\nfailure: panic: the nested step's own panic\n";
            assert!(text.contains(planned), "{at}: {text}");
            assert!(error.contains(&text), "{at}: {error}");
        }
    }
    passed(&run(pumps(2), CASE, 5, Oracle::On));
}

#[test]
fn a_completed_steps_reported_word_survives_a_later_roles_drain() {
    use crate::report::Word;

    let mut first = true;
    let producer = script(move |ctx| {
        if std::mem::take(&mut first) {
            ctx.changed(Word::Duplicate);
            return Ok(Did::Acted);
        }
        Ok(Did::Idle)
    });
    let drain = script(|ctx| {
        let words = ctx.take_changed();
        ctx.count("drain");
        assert!(words.is_empty(), "words from an earlier step: {words:?}");
        Ok(Did::Idle)
    });
    let report = run(
        scenario(vec![vec![producer, drain]], vec![]),
        CASE,
        0,
        Oracle::Off,
    );
    passed(&report);
    assert_eq!(report.witnesses.get("drain"), Some(&1));
    assert!(report.words.contains(&Word::Duplicate));
}

#[test]
fn a_role_panic_keeps_the_slots_counts_and_reported_word() {
    let role = script(|ctx| {
        ctx.count("role.work");
        ctx.count("role.work");
        ctx.changed(crate::report::Word::Duplicate);
        panic!("after counting");
    });
    let report = run(scenario(vec![vec![role]], vec![]), CASE, 0, Oracle::Off);
    assert_eq!(report.failure.as_ref().unwrap().detail, "after counting");
    assert_eq!(report.witnesses.get("role.work"), Some(&2));
    assert!(report.words.contains(&crate::report::Word::Duplicate));
}

#[test]
fn a_role_panic_precedes_the_held_arrivals_drop_panic() {
    let capture = on_drop::OnDrop::new(|| panic!("arrival destructor"));
    let never = Push {
        source: 0,
        ready: Box::new(move |_| {
            let _held = &capture;
            false
        }),
        content: Box::new(|_| arrival("never")),
    };
    let dropped = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&dropped);
    let capture = on_drop::OnDrop::new(move || seen.store(true, Ordering::Relaxed));
    let role = script(move |_| {
        let _held = &capture;
        panic!("role step");
    });
    let (report, weak) = execute(
        scenario(vec![vec![role]], vec![never]),
        CASE,
        0,
        Oracle::Off,
        Hooks::default(),
    );
    assert_eq!(report.failure.as_ref().unwrap().detail, "role step");
    assert!(
        !dropped.load(Ordering::Relaxed),
        "the running role's destructor stays inert during unwind"
    );
    assert!(weak.upgrade().is_none());
}

#[test]
fn a_failure_that_stood_before_a_panic_stays() {
    let scenario = || {
        let failed = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&failed);
        nesting(
            move |inside| {
                if inside {
                    failed.store(true, Ordering::Relaxed);
                    return Err(crate::report::Failure {
                        id: FailureId::UnclassifiedError,
                        detail: "the nested step's failure".to_owned(),
                    });
                }
                Ok(Did::Idle)
            },
            move || {
                assert!(
                    !seen.load(Ordering::Relaxed),
                    "the outer step's panic after the failure"
                )
            },
        )
    };
    let found = (0..64).find_map(|seed| {
        let report = run(scenario(), CASE, seed, Oracle::On);
        report
            .failure
            .filter(|f| f.id == FailureId::UnclassifiedError)
    });
    let kept = found.expect("some seed fails inside a nested step and then panics");
    assert_eq!(kept.detail, "the nested step's failure");
}

#[test]
fn a_verb_that_retries_on_a_dead_slot_past_the_bound_fails_with_dead_slot_bound() {
    let found = (0..64).find(|&seed| {
        let looping = script(|ctx| {
            let result = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                let mut last = kernel.intake(&source(0), 1);
                for _ in 0..200 {
                    if last.is_ok() {
                        break;
                    }
                    last = kernel.intake(&source(0), 1);
                }
                last
            });
            Ok(if result.is_ok() {
                Did::Acted
            } else {
                Did::Idle
            })
        });
        let report = run(
            scenario(vec![vec![looping], vec![pump()]], arrivals(6)),
            CASE,
            seed,
            Oracle::On,
        );
        report
            .failure
            .is_some_and(|failure| failure.id == FailureId::DeadSlotBound)
    });
    assert!(
        found.is_some(),
        "a crashed slot's retries reach the dead-slot bound"
    );
}

#[test]
fn after_run_returns_the_slot_table_is_empty_and_the_run_is_freed() {
    let (report, weak) = execute(pumps(3), CASE, 13, Oracle::On, Hooks::default());
    passed(&report);
    assert!(weak.upgrade().is_none(), "no slot keeps the engine alive");
}

#[test]
fn a_violation_through_the_evaluation_entry_names_its_clause_the_seed_and_the_state() {
    let world = crate::world::World::new(1, super::STORE_START, fixture());
    world.push(0, arrival("k0"));
    let held = world.snapshot();
    let logs = held.sources().values().map(|log| {
        let acked = if log.source == source(0) {
            1
        } else {
            log.acked
        };
        tod_core::predicates::SourceLog::new(
            log.source.clone(),
            log.pushed.clone(),
            log.stored,
            acked,
        )
    });
    let records = held.records().values().cloned();
    let destinations = held.destinations().values().cloned();
    let edited = tod_core::predicates::Snapshot::new(held.at(), records, logs, destinations);
    let mut report = Report::new(CASE, 41);
    let point = Point::Change {
        before: None,
        after: &edited,
        fence: None,
        step: None,
        registration: None,
    };
    assert!(evaluate(&mut report, 7, &point));
    let failure = report.failure.as_ref().expect("the edited value fails");
    assert_eq!(failure.id, FailureId::Clause("I1.b".to_owned()));
    holds_replay_lines(&report, CASE, 41);
    let text = report.failure_text().expect("a failure text");
    assert!(text.contains("at snapshot 7"), "{text}");
    assert!(text.contains("acked: 1"), "the state at failure: {text}");
}

#[test]
fn episode_2_nests_the_claim_inside_the_holders_commit_and_refuses_that_commit() {
    let (report, seen) = watched(registering(&[2]), 17);
    passed(&report);
    let claimed = |(slot, method, outcome, stack, keys): &Entry| {
        let puts = match keys {
            Keys::Puts(puts) => puts.as_slice(),
            _ => &[],
        };
        let task = puts.iter().find_map(|key| match key {
            tod_core::records::Key::Task(task) => Some(*task),
            _ => None,
        });
        let nested = *slot == SlotId(1) && stack.as_slice() == [SlotId(0), SlotId(1)];
        task.filter(|_| nested && *method == Method::Commit && *outcome == Outcome::Done)
    };
    let (claim, task) = seen
        .iter()
        .enumerate()
        .find_map(|(at, entry)| claimed(entry).map(|task| (at, task)))
        .expect("the other slot's claim applies inside the holder's call");
    let holder = seen[claim..]
        .iter()
        .filter(|(slot, method, ..)| *slot == SlotId(0) && *method == Method::Commit);
    let mut refusals = holder.map(|(_, _, outcome, ..)| outcome.clone());
    let task_key = tod_core::records::Key::Task(task);
    let outer = refusals.next();
    let fenced = Outcome::Refused(CommitError::Fenced(task));
    let conflict = Outcome::Refused(CommitError::Conflict(task_key));
    assert!(
        outer == Some(fenced.clone()) || outer == Some(conflict.clone()),
        "the holder's outer commit is refused on the claimed task: {outer:?}"
    );
    if outer == Some(conflict.clone()) {
        let rest: Vec<Outcome> = refusals.collect();
        let end = rest.iter().position(|outcome| *outcome == fenced);
        let end =
            end.expect("the holder's verb ends at a commit answered Fenced on the claimed task");
        assert!(
            rest[..end].iter().all(|outcome| *outcome == conflict),
            "only conflicts on the claimed task stand ahead of the fence: {rest:?}"
        );
    }
}

#[test]
fn a_refused_step_meets_the_fence_and_is_not_judged() {
    let (report, seen) = watched(mismarked(true, 0, false), 0);
    passed(&report);
    let fenced = seen.iter().any(|(_, method, outcome, ..)| {
        *method == Method::Commit && matches!(outcome, Outcome::Refused(CommitError::Fenced(_)))
    });
    assert!(fenced, "the stale step's commit is answered Fenced");
    assert_eq!(report.premises.get("commit_step"), None);
    assert_eq!(
        report.witnesses.get(witness::ROW_10),
        Some(&1),
        "a stale lease's commit meets the fence"
    );
}

#[test]
fn an_arrival_is_pushed_inside_a_running_verb() {
    let during = Arc::new(AtomicBool::new(false));
    let found = (0..64).any(|seed| {
        let flag = Arc::clone(&during);
        let mut pushes = arrivals(2);
        pushes.push(Push {
            source: 0,
            ready: Box::new(|view| events(view) >= 1),
            content: Box::new(move |view| {
                flag.store(!view.in_flight.is_empty(), Ordering::Relaxed);
                arrival("late")
            }),
        });
        let report = run(
            scenario(vec![vec![pump()], vec![pump()]], pushes),
            CASE,
            seed,
            Oracle::On,
        );
        passed(&report);
        during.load(Ordering::Relaxed)
    });
    assert!(
        found,
        "some seed pushes an arrival while a verb is in flight"
    );
}

#[test]
fn the_end_point_names_its_end_condition_with_its_clauses() {
    let world = crate::world::World::new(1, super::STORE_START, fixture());
    world.push(0, arrival("k0"));
    let last = world.snapshot();
    let mut report = Report::new(CASE, 3);
    let expected = ExpectedWork::new(Vec::new());
    let point = Point::End {
        last: &last,
        expected: &expected,
    };
    assert!(evaluate(&mut report, 2, &point));
    let failure = report
        .failure
        .as_ref()
        .expect("an unstored push fails end_intake");
    let FailureId::End { name, clauses } = &failure.id else {
        panic!("an end condition's id: {:?}", failure.id);
    };
    assert_eq!(
        (name.as_str(), clauses.as_slice()),
        ("end_intake", ["I1.e".to_owned()].as_slice())
    );
    assert!(
        report.premises.contains_key("end_work"),
        "every end condition runs"
    );
}

/// One seed's digest, pinned, so a debug and a release run of this test show one digest across profiles.
#[test]
fn one_seeds_digest_is_the_same_in_every_profile() {
    let report = run(pumps(2), CASE, 13, Oracle::On);
    passed(&report);
    let hex: String = report
        .digest()
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(
        hex,
        "84b811f118882e46aaddfd792a5c6b8a4b70fc4b8d4f98226a24c18eac3ad173",
        "{}",
        report.line()
    );
}

use crate::ports::on_drop;

/// A nested step of slot 1 that panics with a payload whose own `Drop` panics.
fn opaque_panic() -> Scenario {
    nesting(
        |inside| {
            if inside {
                std::panic::panic_any(on_drop::OnDrop::new(|| panic!("the payload's own drop")));
            }
            Ok(Did::Idle)
        },
        || {},
    )
}

/// The opaque-payload panic under the full libtest path of `opaque_panic_fixture`, whose name feeds the run's
/// streams.
const OPAQUE_PANIC: crate::report::Case = crate::report::Case {
    name: "engine::tests::opaque_panic_fixture",
    invariant: 0,
    run: |seed, oracle| Report {
        replay: crate::report::Replay::IgnoredTest,
        ..run(opaque_panic(), OPAQUE_PANIC.name, seed, oracle)
    },
};

#[test]
fn the_opaque_panic_fixture_passes_or_panics_with_its_planned_detail() {
    passes_or_panics(OPAQUE_PANIC, "a panic payload that is not text");
}

#[test]
#[ignore = "the target of the replay line that this fixture's failure text prints"]
fn opaque_panic_fixture() {
    replay_target(OPAQUE_PANIC);
}

#[test]
fn a_panic_payload_whose_drop_panics_gives_a_report_and_frees_the_run() {
    let panicked = |seed| {
        let report = (OPAQUE_PANIC.run)(seed, Oracle::On);
        report.failure.is_some_and(|f| f.id == FailureId::Panic)
    };
    assert!(!panicked(0), "the fixture passes at the default seed");
    let seed = (0..64)
        .find(|&seed| panicked(seed))
        .expect("some seed nests the panicking step");
    let (run, weak) = execute(
        opaque_panic(),
        OPAQUE_PANIC.name,
        seed,
        Oracle::On,
        Hooks::default(),
    );
    assert!(weak.upgrade().is_none(), "the run frees its adapters");
    assert_eq!(run.failure.as_ref().map(|f| &f.id), Some(&FailureId::Panic));
    holds_replay_lines(&run, OPAQUE_PANIC.name, seed);
    let report = (OPAQUE_PANIC.run)(seed, Oracle::On);
    assert_eq!(report.line(), run.line(), "the fixture runs its scenario");
    let text = report.failure_text().expect("a failure text");
    assert!(text.contains("a panic payload that is not text"), "{text}");
    assert!(text.contains(&format!("at seed {seed}")), "{text}");
    let printed: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("replay: "))
        .collect();
    assert_eq!(
        printed,
        [
            "replay: TOD_SEED=1 cargo test -p tod-sim -- engine::tests::opaque_panic_fixture --exact --ignored"
        ],
        "the fixture's failure text prints the line of its replay target alone"
    );
    let (passed, output, error) = child(&replay_arguments(&text), seed, false);
    assert!(!passed, "seed {seed}: {output}");
    assert!(
        output.contains("1 failed"),
        "the filter selects the fixture: {output}"
    );
    assert!(output.contains(&report.line()), "{output}");
    assert!(error.contains(&text), "{error}");
}

/// A first role that runs the pump and reports `Idle` where its slot died or `failed` is set, and a second role
/// that sets `entered` where it is entered on a dead slot or after `failed` was set.
fn guarded(
    failed: &Arc<AtomicBool>,
    died: &Arc<AtomicBool>,
    entered: &Arc<AtomicBool>,
) -> Vec<Box<dyn Role>> {
    let (stop, dead, seen) = (Arc::clone(failed), Arc::clone(died), Arc::clone(entered));
    let mut inner = pump();
    let first = script(move |ctx| {
        let stepped = inner.step(ctx);
        if ctx.is_dead() {
            dead.store(true, Ordering::Relaxed);
        }
        if ctx.is_dead() || stop.load(Ordering::Relaxed) {
            return Ok(Did::Idle);
        }
        stepped
    });
    let stop = Arc::clone(failed);
    let second = script(move |ctx| {
        if ctx.is_dead() || stop.load(Ordering::Relaxed) {
            seen.store(true, Ordering::Relaxed);
        }
        Ok(Did::Idle)
    });
    vec![first, second]
}

#[test]
fn a_role_after_a_crash_in_the_same_step_is_not_entered() {
    let flags = || Arc::new(AtomicBool::new(false));
    let (failed, died, entered) = (flags(), flags(), flags());
    for seed in 0..64 {
        let slots = vec![guarded(&failed, &died, &entered), vec![pump()]];
        let report = run(scenario(slots, arrivals(8)), CASE, seed, Oracle::On);
        passed(&report);
        assert!(
            !entered.load(Ordering::Relaxed),
            "seed {seed}: a dead slot's next role ran"
        );
    }
    assert!(
        died.load(Ordering::Relaxed),
        "some seed crashes the guarded slot inside its first role"
    );
}

#[test]
fn a_role_after_a_failure_in_the_same_step_is_not_entered() {
    let flags = || Arc::new(AtomicBool::new(false));
    let (failed, died, entered) = (flags(), flags(), flags());
    let mark = Arc::clone(&failed);
    let check: super::TestCheck = Box::new(move |_, _, ordinal| {
        if ordinal == 2 {
            mark.store(true, Ordering::Relaxed);
            violation("T.first-change")
        } else {
            Tally::default()
        }
    });
    let hooks = Hooks {
        check: Some(check),
        ..Hooks::default()
    };
    let slots = vec![guarded(&failed, &died, &entered)];
    let (report, _) = execute(scenario(slots, arrivals(4)), CASE, 0, Oracle::On, hooks);
    let failure = report.failure.as_ref().expect("the check fails the run");
    assert_eq!(failure.id, FailureId::Clause("T.first-change".to_owned()));
    assert!(
        !entered.load(Ordering::Relaxed),
        "a role ran after the run failed"
    );
}

#[test]
fn calls_past_the_fault_bound_inside_one_step_draw_nothing_from_the_plan() {
    let looping = script(|ctx| {
        let bound = usize::try_from(super::FAULT_BOUND).expect("a bound fits");
        for _ in 0..bound + 100 {
            let _ = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
        }
        Ok(Did::Acted)
    });
    let report = run(
        scenario(vec![vec![looping]], Vec::new()),
        CASE,
        5,
        Oracle::On,
    );
    passed(&report);
    assert!(report.fault_calls > super::FAULT_BOUND, "{}", report.line());
    let drawn = [
        crate::faults::KIND_CLOCK,
        crate::faults::KIND_ORDER,
        KIND_GRANT,
    ];
    let draws: Vec<u32> = report
        .trace
        .records()
        .iter()
        .filter(|d| d.slot == 0 && drawn.contains(&d.kind))
        .map(|d| d.call)
        .collect();
    assert_eq!(
        draws.iter().max(),
        Some(&super::FAULT_BOUND),
        "the last drawn call is the bound's"
    );
}

#[test]
fn silent_steps_rotate_their_roles_and_spend_the_fault_bound() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let bound = usize::try_from(super::FAULT_BOUND).expect("a bound fits");
    let role = |name: char| {
        let order = Arc::clone(&order);
        script(move |_| {
            let mut seen = hold(&order, "order");
            if seen.len() > bound {
                return Err(crate::report::Failure {
                    id: FailureId::UnclassifiedError,
                    detail: "a silent step past the bound".to_owned(),
                });
            }
            seen.push(name);
            Ok(Did::Acted)
        })
    };
    let roles = vec![role('a'), role('b')];
    let report = run(scenario(vec![roles], Vec::new()), CASE, 0, Oracle::On);
    passed(&report);
    let seen = hold(&order, "order").clone();
    assert_eq!(
        seen.len(),
        bound,
        "each silent step counts toward the bound"
    );
    let alternates = seen
        .iter()
        .enumerate()
        .all(|(at, name)| *name == if at % 2 == 0 { 'a' } else { 'b' });
    assert!(alternates, "a step starts behind the role that acted last");
    assert_eq!(report.fault_calls, 0, "silent steps make no port call");
}

#[test]
fn in_cohort_0_the_fault_phase_runs_until_every_arrival_is_stored_and_acknowledged() {
    let last = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&last);
    let check: super::TestCheck = Box::new(move |_, after, _| {
        *hold(&sink, "last") = after.sources().get(&source(0)).cloned();
        Tally::default()
    });
    assert_eq!(crate::seed::cohort(0), 0);
    passed(&checked(0, check, None));
    let log = hold(&last, "last").clone().expect("a snapshot of source 0");
    assert_eq!(
        (log.pushed.len(), log.stored, log.acked),
        (8, 8, 8),
        "the fault phase ends on idle slots with the work done"
    );
}

#[test]
fn i1_b_runs_on_every_snapshot_that_holds_an_acknowledgement() {
    let expected = Arc::new(AtomicU64::new(0));
    let sum = Arc::clone(&expected);
    let check: super::TestCheck = Box::new(move |_, after, _| {
        let acked = after.sources().values().filter(|log| log.acked > 0).count();
        sum.fetch_add(u64::try_from(acked).expect("a count"), Ordering::Relaxed);
        Tally::default()
    });
    let report = checked(3, check, None);
    passed(&report);
    let expected = expected.load(Ordering::Relaxed);
    assert!(expected > 0, "some snapshot holds an acknowledgement");
    assert_eq!(report.premises.get("i1_b").copied(), Some(expected));
}

#[test]
fn a_settled_wait_edited_at_the_same_version_fails_i3_c() {
    let held = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&held);
    let check: super::TestCheck = Box::new(move |_, after, _| {
        if after.wait(correlation()).is_some() {
            *hold(&sink, "held") = Some(after.clone());
        }
        Tally::default()
    });
    let hooks = Hooks {
        check: Some(check),
        ..Hooks::default()
    };
    let (report, _) = execute(registering(&[]), CASE, 17, Oracle::On, hooks);
    passed(&report);
    let base = hold(&held, "held")
        .clone()
        .expect("a snapshot holds the wait");
    let key = tod_core::records::Key::Wait(correlation());
    let with = |state| {
        let records = base.records().values().cloned().map(|row| {
            let version = row.version();
            match row.into_record() {
                tod_core::ports::record_store::Record::Wait(mut wait)
                    if wait.correlation_id == correlation() =>
                {
                    wait.state = state;
                    let record = tod_core::ports::record_store::Record::Wait(wait);
                    tod_core::ports::record_store::Versioned::new(record, version)
                }
                record => tod_core::ports::record_store::Versioned::new(record, version),
            }
        });
        let logs = base.sources().values().cloned();
        let destinations = base.destinations().values().cloned();
        tod_core::predicates::Snapshot::new(base.at(), records, logs, destinations)
    };
    let before = with(tod_core::records::WaitState::Completed);
    let after = with(tod_core::records::WaitState::Cancelled);
    assert_eq!(
        before.records()[&key].version(),
        after.records()[&key].version(),
        "the edit keeps the wait's version"
    );
    let mut judged = Report::new(CASE, 17);
    let point = Point::Change {
        before: Some(&before),
        after: &after,
        fence: None,
        step: None,
        registration: None,
    };
    assert!(evaluate(&mut judged, 2, &point));
    let failure = judged.failure.as_ref().expect("the edit fails");
    assert_eq!(
        failure.id,
        FailureId::Clause("I3.c".to_owned()),
        "{}",
        failure.detail
    );
}

/// When `stale` is true, the mark uses `lease.token.successor()`, but the store applies the commit under `lease`.
/// On later invocations, the role can dispatch an `Intended` operation from any step for `lease.task`.
fn sends_and_continues(stale: bool) -> Scenario {
    let mut done = false;
    let role = holder(move |ctx, event, lease| {
        if done {
            let snapshot = ctx.world().snapshot();
            let intended = tod_core::records::OperationState::Intended;
            let mut held = snapshot.operations();
            let operation = held
                .find(|op| op.task == lease.task && op.state == intended)?
                .id;
            let sent = ctx.call(Verb::Dispatch(operation), Some(&lease), |kernel| {
                kernel.dispatch(&lease, operation)
            });
            return Some(taken(sent.map(|_| ())));
        }
        done = true;
        let token = if stale {
            lease.token.successor().expect("a later token")
        } else {
            lease.token
        };
        let marked = Lease::new(lease.task, token, lease.expires_at);
        let step = Step::new(
            vec![event],
            Vec::new(),
            vec![send_request()],
            StepEnd::Continue,
        );
        let verb = Verb::CommitStep {
            then: StepEnd::Continue,
            handled: vec![event],
            waits: Vec::new(),
            destinations: vec![to(0)],
        };
        let result = ctx.call(verb, Some(&marked), |kernel| {
            kernel.commit_step(&lease, step)
        });
        Some(taken(result))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_commit_applied_under_a_stale_fenced_mark_fails_i6_c() {
    let report = run(sends_and_continues(true), CASE, 0, Oracle::On);
    let failure = report.failure.as_ref().expect("i6_c fails the run");
    assert_eq!(
        failure.id,
        FailureId::Clause("I6.c, I6.d".to_owned()),
        "{}",
        failure.detail
    );
    assert!(report.premises["i6_c"] >= 1);
}

#[test]
fn a_continuing_step_with_a_destination_and_no_wait_passes_i1_f() {
    let report = run(sends_and_continues(false), CASE, 0, Oracle::On);
    passed(&report);
    assert_eq!(
        report.premises.get("commit_step"),
        Some(&1),
        "{}",
        report.line()
    );
}

#[test]
fn a_staleness_bound_draws_a_clock_move_only_within_reach_of_a_slot_clock() {
    let last = (1_u64 << 48) - 1 - crate::faults::MAX_CLOCK_OFFSET_MS - 1;
    for (bound, expected) in [(last, vec![last - 1, last, last + 1]), (last + 1, vec![])] {
        let mut targets = std::collections::BTreeSet::new();
        for seed in 0..64 {
            let probe = script(|ctx| {
                let _ = ctx.probe(&source(0));
                Ok(Did::Idle)
            });
            let mut case = scenario(vec![vec![probe]], vec![]);
            case.fixture.sources.truncate(1);
            case.fixture.sources[0].stale_after_ms = bound - super::STORE_START.as_millis();
            let report = run(case, CASE, seed, Oracle::On);
            passed(&report);
            targets.extend(
                report
                    .trace
                    .records()
                    .iter()
                    .filter(|d| d.kind == crate::faults::KIND_MOVE)
                    .map(|d| d.value),
            );
        }
        assert_eq!(
            targets.into_iter().collect::<Vec<_>>(),
            expected,
            "bound {bound}"
        );
    }
}

/// Slot 0 runs `intake`; slot 1, the first time it runs inside that verb, runs the pump and then panics.
fn commit_then_panic() -> Scenario {
    let inside = Arc::new(AtomicBool::new(false));
    let (flag, mark) = (Arc::clone(&inside), inside);
    let outer = script(move |ctx| {
        mark.store(true, Ordering::Relaxed);
        let polled = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        mark.store(false, Ordering::Relaxed);
        Ok(if polled.is_ok() {
            Did::Acted
        } else {
            Did::Idle
        })
    });
    let nested = script(move |ctx| {
        if flag.load(Ordering::Relaxed) {
            let _ = pump().step(ctx);
            std::panic::panic_any(String::from("the nested step's panic after its commit"));
        }
        Ok(Did::Idle)
    });
    scenario(vec![vec![outer], vec![nested]], arrivals(4))
}

#[test]
fn a_nested_commit_lands_reorder_although_its_step_panics() {
    let landed = (0..64).find_map(|seed| {
        let report = run(commit_then_panic(), CASE, seed, Oracle::On);
        let panicked = report
            .failure
            .as_ref()
            .is_some_and(|f| f.id == FailureId::Panic);
        let committed = report.witnesses.contains_key(witness::NESTED_COMMIT);
        (panicked && committed).then_some(report)
    });
    let report = landed.expect("some seed applies a nested commit and then panics");
    assert!(
        report.words.contains(&crate::report::Word::Reorder),
        "{}",
        report.line()
    );
}

#[test]
fn a_panicking_destructor_of_a_role_or_an_arrival_fails_the_run_inside_the_catch() {
    let role = || {
        let capture = on_drop::OnDrop::new(|| panic!("a role's capture fails to drop"));
        script(move |_| {
            let _held = &capture;
            Ok(Did::Idle)
        })
    };
    let (report, weak) = execute(
        scenario(vec![vec![role()], vec![pump()]], arrivals(2)),
        CASE,
        0,
        Oracle::On,
        Hooks::default(),
    );
    let failure = report
        .failure
        .as_ref()
        .expect("the drop's panic fails the run");
    assert_eq!(failure.id, FailureId::Panic);
    assert!(failure.detail.contains("a role's capture fails to drop"));
    assert!(weak.upgrade().is_none(), "the run frees its adapters");
    let capture = on_drop::OnDrop::new(|| panic!("a held arrival's capture fails to drop"));
    let never = Push {
        source: 0,
        ready: Box::new(move |_| {
            let _held = &capture;
            false
        }),
        content: Box::new(|_| arrival("never")),
    };
    let report = run(
        scenario(vec![vec![pump()]], vec![never]),
        CASE,
        0,
        Oracle::On,
    );
    let failure = report
        .failure
        .as_ref()
        .expect("the drop's panic fails the run");
    assert!(
        failure
            .detail
            .contains("a held arrival's capture fails to drop")
    );
}

#[test]
fn a_pushed_arrival_whose_capture_fails_to_drop_keeps_its_push_record() {
    let capture = on_drop::OnDrop::new(|| panic!("a pushed arrival's capture fails to drop"));
    let push = Push {
        source: 0,
        ready: Box::new(move |_| {
            let _held = &capture;
            true
        }),
        content: Box::new(|_| arrival("k0")),
    };
    let report = run(
        scenario(vec![vec![pump()]], vec![push]),
        CASE,
        0,
        Oracle::On,
    );
    let failure = report
        .failure
        .as_ref()
        .expect("the drop's panic fails the run");
    assert_eq!(failure.id, FailureId::Panic);
    assert!(
        failure
            .detail
            .contains("a pushed arrival's capture fails to drop"),
        "{}",
        failure.detail
    );
    let pushes: Vec<u64> = report
        .trace
        .records()
        .iter()
        .filter(|decision| decision.kind == super::KIND_PUSH)
        .map(|decision| decision.value)
        .collect();
    assert_eq!(pushes, [0], "the delivered arrival's push record");
}

/// The variable that the child process of `a_banner_that_standard_error_refuses_ends_the_run_as_a_report` sets,
/// so that `banner_child` runs its seed.
#[cfg(target_os = "linux")]
const FULL_STDERR: &str = "TOD_SIM_FULL_STDERR";

/// Where `FULL_STDERR` is set, runs seed 0 of the pump scenario and prints its failure to standard output; else
/// returns at once.
#[cfg(target_os = "linux")]
#[test]
fn banner_child() {
    if std::env::var_os(FULL_STDERR).is_none() {
        return;
    }
    let report = run(pumps(2), CASE, 0, Oracle::On);
    let failure = report.failure.map(|f| (f.id.to_string(), f.detail));
    println!("banner child: {failure:?}");
}

/// A child process of this test binary runs `banner_child` with the harness's capture off and standard error
/// on `/dev/full`, where every write fails: the banner's write fails inside the run's catch, and the run ends as
/// a report with the failure id `panic`, whose detail names the failed write.
#[cfg(target_os = "linux")]
#[test]
fn a_banner_that_standard_error_refuses_ends_the_run_as_a_report() {
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens for writing");
    let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args([
            "--exact",
            "engine::tests::banner_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(FULL_STDERR, "1")
        .stderr(full)
        .output()
        .expect("run the child");
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the child's run returns a report: {said}"
    );
    assert!(
        said.contains("banner child: Some((\"panic\", \"failed printing to stderr"),
        "{said}"
    );
}

/// A hook that hands the test the run's handle, with the handle's cell for the test's role step.
fn run_handle() -> (Hooks, Arc<Mutex<std::sync::Weak<super::Run>>>) {
    let cell = Arc::new(Mutex::new(std::sync::Weak::new()));
    let hooks = Hooks {
        run: Some(Arc::clone(&cell)),
        ..Hooks::default()
    };
    (hooks, cell)
}

fn witness_plan(seed: u64) -> crate::faults::FaultPlan {
    let streams = crate::seed::Streams::new(CASE, seed, 2);
    crate::faults::FaultPlan::new(
        seed,
        2,
        &Profile {
            all_words: true,
            ..profile(&[])
        },
        streams.fault,
        streams.clock,
    )
}

/// When `foreign_task` is true, the mark names a different task from the one that owns the stored wait.
fn continuing(foreign_task: bool) -> Scenario {
    let mut done = false;
    let role = holder(move |ctx, event, lease| {
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let step = Step::new(
            vec![event],
            vec![wait_request(ctx)],
            Vec::new(),
            StepEnd::Continue,
        );
        let verb = Verb::CommitStep {
            then: StepEnd::Continue,
            handled: vec![event],
            waits: vec![correlation()],
            destinations: Vec::new(),
        };
        let mut marked = lease.clone();
        if foreign_task {
            marked.task = tod_core::records::TaskId::mint(super::STORE_START, 741).unwrap();
            assert_ne!(marked.task, lease.task);
        }
        let result = ctx.call(verb, Some(&marked), |kernel| {
            kernel.commit_step(&lease, step)
        });
        Some(taken(result))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn witness_wait_must_be_stored_under_the_lease_task() {
    for (foreign_task, oracle, count) in [
        (false, Oracle::On, Some(&1)),
        (false, Oracle::Off, Some(&1)),
        (true, Oracle::Off, None),
    ] {
        let report = run(continuing(foreign_task), CASE, 0, oracle);
        passed(&report);
        let stored = report.premises.get("commit_step").copied().unwrap_or(0);
        assert_eq!(
            stored,
            u64::from(oracle == Oracle::On),
            "{foreign_task} {oracle:?}"
        );
        assert_eq!(
            report.witnesses.get(witness::ROW_2),
            count,
            "{foreign_task} {oracle:?}: {}",
            report.line()
        );
    }
}

#[test]
fn witness_operation_must_match_the_marked_destination_and_task() {
    for (destination, foreign_task, count) in
        [(0, false, Some(&1)), (0, true, None), (1, false, None)]
    {
        let report = run(
            mismarked(false, destination, foreign_task),
            CASE,
            0,
            Oracle::Off,
        );
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_2),
            count,
            "{destination} {foreign_task}"
        );
    }
}

#[test]
fn witness_cancel_requires_the_first_attempt_to_apply() {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{Key, TaskState};
    // The first commit returns `Err(Unavailable)` at seeds 10 and 142 but applies only at seed 142.
    for (seed, refuse, applies, count) in [
        (0, false, true, Some(&1)),
        (10, false, false, None),
        (0, true, false, None),
        (142, false, true, Some(&1)),
    ] {
        let (hooks, cell) = run_handle();
        let first_applied = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&first_applied);
        let mut done = false;
        let role = script(move |ctx| {
            if std::mem::replace(&mut done, true) {
                return Ok(Did::Idle);
            }
            let ports = wrappers(&cell, ctx, SlotId(0));
            let run = hold(&cell, "run").upgrade().unwrap();
            let (_, task) = bound_by_the_host(&run.world);
            let store = run.world.host().record_store();
            let row = store.get(&Key::Task(task)).unwrap().unwrap();
            let Record::Task(mut cancelled) = row.record().clone() else {
                panic!("a task under the task's key");
            };
            cancelled.state = TaskState::Cancelled;
            cancelled.fencing_token = cancelled.fencing_token.successor().unwrap();
            let stored = |run: &super::Run| run.world.task(task).map(|held| held.state);
            ctx.call(Verb::CancelTask(task), None, |_| {
                let expect = if refuse {
                    Expect::Absent
                } else {
                    Expect::Version(row.version())
                };
                let put = |expect| Transaction::new().put(Record::Task(cancelled.clone()), expect);
                let first = ports.record_store.commit(put(expect));
                let applied = stored(&run) == Some(TaskState::Cancelled);
                *hold(&seen, "applied") = Some(applied);
                if seed != 0 {
                    assert_eq!(first, Err(CommitError::Unavailable));
                    run.core().plan.stop();
                } else if refuse {
                    assert!(matches!(first, Err(CommitError::Conflict(_))), "{first:?}");
                } else {
                    first.unwrap();
                }
                if !applied {
                    ports
                        .record_store
                        .commit(put(Expect::Version(row.version())))
                        .unwrap();
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(stored(&run), Some(TaskState::Cancelled));
            Ok(Did::Acted)
        });
        let (report, _) = execute(
            scenario(vec![vec![role], vec![]], vec![]),
            CASE,
            seed,
            Oracle::Off,
            hooks,
        );
        passed(&report);
        assert_eq!(
            *hold(&first_applied, "applied"),
            Some(applies),
            "{seed} {refuse}"
        );
        assert_eq!(
            report.witnesses.get(witness::ROW_14),
            count,
            "{seed} {refuse}"
        );
    }
}

#[test]
fn witness_grant_words_exclude_a_grant_cut_short_by_nested_failure() {
    use crate::ports::{Engine, Grant};
    use crate::report::{Failure, Word};
    for (seed, grant, word) in [
        (404, Grant::ApplyAndFail, Word::Duplicate),
        (328, Grant::FailBefore, Word::Delay),
        (177, Grant::Crash, Word::Crash),
    ] {
        // No nested failure, a nested step that fails, and a nested step that panics.
        for cut in [None, Some(false), Some(true)] {
            let (hooks, cell) = run_handle();
            let entering = Arc::new(AtomicBool::new(false));
            let inside = Arc::clone(&entering);
            let mut done = false;
            let outer = script(move |_| {
                if std::mem::replace(&mut done, true) {
                    return Ok(Did::Idle);
                }
                let run = hold(&cell, "run").upgrade().unwrap();
                entering.store(true, Ordering::Relaxed);
                let used = run.before(SlotId(0), &Call::plain(Method::Deliver));
                entering.store(false, Ordering::Relaxed);
                assert_eq!(used, if cut.is_some() { Grant::Crash } else { grant });
                Ok(Did::Idle)
            });
            let inner = script(move |_| match cut {
                Some(panics) if inside.load(Ordering::Relaxed) => {
                    if panics {
                        std::panic::panic_any(String::from("the nested step's panic"));
                    }
                    Err(Failure {
                        id: FailureId::Clause("inner".into()),
                        detail: String::new(),
                    })
                }
                _ => Ok(Did::Idle),
            });
            let mut scenario = scenario(vec![vec![outer], vec![inner]], vec![]);
            scenario.profile.all_words = true;
            scenario.fixture.sources.clear();
            let (report, _) = execute(scenario, CASE, seed, Oracle::Off, hooks);
            assert_eq!(report.fault_calls, 1, "outer call reached the plan");
            let failed = cut.map(|panics| {
                if panics {
                    FailureId::Panic
                } else {
                    FailureId::Clause("inner".into())
                }
            });
            assert_eq!(report.failure.map(|f| f.id), failed, "{seed} {cut:?}");
            assert_eq!(
                report.words.contains(&word),
                cut.is_none(),
                "{seed} {word:?} {cut:?}"
            );
        }
    }
}

#[test]
fn witness_takeover_must_follow_the_crash_grant() {
    for (seed, count) in [(90, Some(&1)), (177, None)] {
        let (hooks, cell) = run_handle();
        let work = Arc::new(Mutex::new(None));
        let ready = Arc::clone(&work);
        let first = Arc::clone(&cell);
        let mut done = false;
        let outer = script(move |ctx| {
            if std::mem::replace(&mut done, true) {
                return Ok(Did::Idle);
            }
            let event = ctx
                .call(Verb::Intake(source(0)), None, |kernel| {
                    kernel.intake(&source(0), 1)
                })
                .unwrap()
                .stored[0];
            let task = ctx
                .call(Verb::Bind(event), None, |kernel| kernel.bind(event))
                .unwrap()
                .unwrap();
            let lease = ctx
                .call(Verb::Claim(task), None, |kernel| kernel.claim(task))
                .unwrap();
            let run = hold(&first, "run").upgrade().unwrap();
            run.move_store(crate::roles::fixture::past(lease.expires_at));
            *hold(&ready, "takeover") = Some((event, lease.task));
            run.core().plan = witness_plan(seed);
            assert!(
                ctx.call(Verb::Intake(source(0)), None, |kernel| kernel
                    .intake(&source(0), 1))
                    .is_err()
            );
            assert!(ctx.is_dead());
            Ok(Did::Idle)
        });
        let inner = script(move |ctx| {
            let Some((event, task)) = hold(&work, "takeover").take() else {
                return Ok(Did::Idle);
            };
            let run = hold(&cell, "run").upgrade().unwrap();
            assert_eq!(run.core().stack.len(), if seed == 177 { 2 } else { 1 });
            run.core().plan.stop();
            let lease = ctx
                .call(Verb::Claim(task), None, |kernel| kernel.claim(task))
                .unwrap();
            let step = Step::new(vec![event], vec![], vec![], StepEnd::Finish);
            ctx.call(crate::roles::step_verb(&step), Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            })
            .unwrap();
            assert_eq!(
                run.world.task(task).unwrap().state,
                tod_core::records::TaskState::Done
            );
            Ok(Did::Acted)
        });
        let (report, _) = execute(
            scenario(vec![vec![outer], vec![inner]], one_arrival()),
            CASE,
            0,
            Oracle::Off,
            hooks,
        );
        passed(&report);
        assert_eq!(report.witnesses.get(witness::ROW_9), count, "{seed}");
    }
}

/// Wrappers of `slot` over the run's engine, so a role step reaches a port that no kernel verb names.
fn wrappers(
    cell: &Arc<Mutex<std::sync::Weak<super::Run>>>,
    ctx: &SlotContext,
    slot: SlotId,
) -> tod_core::ports::wiring::Ports {
    let run = hold(cell, "the run's handle").upgrade();
    let engine: Arc<dyn crate::ports::Engine> = run.expect("the run stands while its step runs");
    let adapters = Arc::new(ctx.world().host().worker());
    crate::ports::slot_ports(slot, adapters, engine).0
}

/// The host kernel's port calls bypass the engine.
fn bound_by_the_host(
    world: &crate::world::World,
) -> (tod_kernel::Kernel, tod_core::records::TaskId) {
    let worker = tod_core::records::WorkerId::mint(super::STORE_START, 99).expect("an id");
    let host = tod_kernel::Kernel::new(world.host().ports(), worker);
    world.push(0, arrival("k0"));
    let taken = host.intake(&source(0), 1).expect("an intake");
    let bound = host.bind(taken.stored[0]).expect("a bind");
    (host, bound.expect("a new task"))
}

/// One slot whose one step commits source 0's cursor at `position` through the slot's wrapped record store,
/// inside an `intake` mark, with one arrival pushed on source 0 ahead of it.
fn cursor_at(position: u64) -> (Scenario, Hooks, Arc<Mutex<Option<bool>>>) {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    let (hooks, cell) = run_handle();
    let applied = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&applied);
    let role = script(move |ctx| {
        if hold(&seen, "applied").is_some() {
            return Ok(Did::Idle);
        }
        let ports = wrappers(&cell, ctx, SlotId(0));
        let key = tod_core::records::Key::SourceCursor(source(0));
        let store = ctx.world().host().record_store();
        let row = store
            .get(&key)
            .expect("a read")
            .expect("the fixture's cursor");
        let Record::SourceCursor(mut cursor) = row.record().clone() else {
            panic!("a cursor under the cursor's key");
        };
        cursor.position = tod_core::records::Position::new(position).expect("a position past 0");
        let put =
            Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(row.version()));
        let committed = ctx.call(Verb::Intake(source(0)), None, |_| {
            ports
                .record_store
                .commit(put)
                .map_err(|_| KernelError::Unavailable)
        });
        *hold(&seen, "applied") = Some(committed.is_ok());
        Ok(Did::Acted)
    });
    let mut scenario = scenario(vec![vec![role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    (scenario, hooks, applied)
}

/// Row 1's stored count reads a commit that moves source 0's cursor over a pushed delivery: onto the one push it
/// counts once, and past it, where the source's log holds no delivery at the new position, it counts nothing.
#[test]
fn a_commit_that_moves_the_stored_position_past_the_last_push_counts_no_row_1() {
    for (position, counted) in [(1, Some(&1)), (2, None)] {
        let (scenario, hooks, applied) = cursor_at(position);
        assert_eq!(crate::seed::cohort(0), 0, "seed 0 draws no fault");
        let (report, _) = execute(scenario, CASE, 0, Oracle::Off, hooks);
        passed(&report);
        assert_eq!(*hold(&applied, "applied"), Some(true), "the commit applied");
        assert_eq!(
            report.witnesses.get(witness::ROW_1_STORED),
            counted,
            "position {position}: {}",
            report.line()
        );
    }
}
