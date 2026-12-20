//! The engine's unit tests, over scenarios of their own.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{CommitError, RecordKind, RecordStore};
use tod_core::predicates::{Concern, ExpectedWork, Tally, Violation};
use tod_core::records::{CancelRule, CorrelationId, EventId, Trigger};
use tod_core::verbs::{Lease, Step, StepEnd, WaitRequest};
use tod_kernel::KernelError;

use super::{Hooks, KIND_LIVENESS_CLOCK, KIND_PUSH, Point, evaluate, execute, run, witness};
use crate::faults::{KIND_GRANT, KIND_REFILL, KIND_STOP, Profile};
use crate::ports::{Call, Keys, Method, Outcome, SlotId, Verb, hold};
use crate::report::{FailureId, Oracle, Report};
use crate::roles::fixture::send_request;
use crate::roles::intake::Pump;
use crate::roles::{Did, Role, attempt, classify};
use crate::scenarios::{Push, Scenario};
use crate::slot::{Attempt, Phase, SlotContext};
use crate::world::testing::{arrival, fixture, source, to};

mod recount;
mod rules;
mod work;

const CASE: &str = "engine::tests::case";

mod caps;
mod oracle_regressions;
mod progress;
mod source_text;
mod waves;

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
        decisions: Vec::new(),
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
fn every_seed_of_the_pump_scenario_passes_refills_a_crashed_slot_and_ends_with_end_intake_holding()
{
    let (mut refilled, mut live) = (0, 0);
    for seed in 0..64 {
        let report = run(pumps(2), CASE, seed, Oracle::On);
        passed(&report);
        assert_eq!(
            report.premises["end_intake"], 8,
            "seed {seed}: one premise for each of the eight distinct keys that pumps pushes"
        );
        let records = report.trace.records();
        let refills = records.iter().enumerate();
        for (at, refill) in refills.filter(|(_, d)| d.kind == KIND_REFILL) {
            let picked = records[at..].iter().any(|d| {
                d.kind == super::KIND_PICK && d.value & 0xffff_ffff == u64::from(refill.slot)
            });
            assert!(
                picked,
                "seed {seed}: a pick of the refilled slot follows every refill of the run"
            );
        }
        let stop = records
            .iter()
            .position(|d| d.kind == KIND_STOP)
            .unwrap_or(records.len());
        // A refill at the stop runs in the liveness phase.
        for (at, refill) in records[..stop]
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
        assert!(report.words.is_empty(), "seed {seed}: {}", report.line());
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

/// What one run of the nested step's scenario saw.
struct NestedStep {
    failure: Option<FailureId>,
    /// The snapshots the nested step and the outer role took, in that order.
    snapshots: Vec<tod_core::predicates::Snapshot>,
    /// The last port call ahead of the nested step: the outer call it runs inside.
    host: Option<(SlotId, Method)>,
    /// Whether the read fault the nested step armed stands behind the outer verb.
    armed: Option<bool>,
}

/// Slot 0 runs one `intake`; slot 1's step, nested inside it, takes a snapshot, arms a read fault and, with
/// `fail`, fails.
fn nested_step(seed: u64, fail: bool) -> NestedStep {
    use tod_core::ports::intake::Intake;
    use tod_core::records::Position;

    let snapshots = Arc::new(Mutex::new(Vec::new()));
    let inside = Arc::new(AtomicBool::new(false));
    let armed = Arc::new(Mutex::new(None));
    let (mark, behind) = (Arc::clone(&inside), Arc::clone(&snapshots));
    let left = Arc::clone(&armed);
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
            let intake = ctx.world().host().intake();
            let read = intake.read(&source(0), Position::START, 1);
            *hold(&left, "armed") = Some(read.is_err());
        }
        Ok(if polled.is_ok() {
            Did::Acted
        } else {
            Did::Idle
        })
    });
    let calls: Arc<Mutex<Vec<(SlotId, Method)>>> = Arc::default();
    let host = Arc::new(Mutex::new(None));
    let (at_failure, made) = (Arc::clone(&snapshots), Arc::clone(&calls));
    let hosted = Arc::clone(&host);
    let nested = script(move |ctx| {
        if !inside.load(Ordering::Relaxed) || !hold(&at_failure, "snapshots").is_empty() {
            return Ok(Did::Idle);
        }
        *hold(&hosted, "host") = hold(&made, "calls").last().copied();
        hold(&at_failure, "snapshots").push(ctx.world().snapshot());
        // Only an adapter read consumes this fault; snapshots leave it armed.
        ctx.world().host().intake().fail_next_reads(&source(0), 1);
        if !fail {
            return Ok(Did::Idle);
        }
        Err(crate::report::Failure {
            id: FailureId::UnclassifiedError,
            detail: "failure inside intake".to_owned(),
        })
    });
    let case = scenario(vec![vec![outer], vec![nested]], arrivals(4));
    let hooks = Hooks {
        forced: Some(Box::new(move |slot, call: &Call| {
            hold(&calls, "calls").push((slot, call.method));
            None
        })),
        ..Hooks::default()
    };
    let (report, _) = execute(case, CASE, seed, Oracle::On, hooks);
    NestedStep {
        failure: report.failure.map(|f| f.id),
        snapshots: std::mem::take(&mut *hold(&snapshots, "snapshots")),
        host: *hold(&host, "host"),
        armed: *hold(&armed, "armed"),
    }
}

/// The assertions of one nested step that ran inside the outer call `hosting`.
fn judge_nested_step(seed: u64, hosting: Method, fail: bool, seen: &NestedStep) {
    assert_eq!(
        seen.failure,
        fail.then_some(FailureId::UnclassifiedError),
        "seed {seed}"
    );
    let [at_failure, after_outer] = seen.snapshots.as_slice() else {
        panic!("seed {seed}: expected snapshots inside and after the outer call");
    };
    assert_eq!(
        at_failure == after_outer,
        fail,
        "seed {seed}: nested failure = {fail}"
    );
    assert_eq!(
        seen.host,
        Some((SlotId(0), hosting)),
        "seed {seed}: the outer call that the nested step runs inside"
    );
    assert_eq!(
        seen.armed,
        Some(fail || hosting != Method::Read),
        "seed {seed}, nested failure = {fail}: whether the read fault armed inside the outer call \
         stands behind the outer verb"
    );
}

#[test]
fn a_failure_inside_a_nested_step_keeps_the_outer_call_from_its_adapter() {
    for (seed, hosting, fail) in [
        (1, Method::Commit, false),
        (1, Method::Commit, true),
        (54, Method::Read, false),
        (54, Method::Read, true),
    ] {
        judge_nested_step(seed, hosting, fail, &nested_step(seed, fail));
    }
}

/// The search form of `a_failure_inside_a_nested_step_keeps_the_outer_call_from_its_adapter`. The premise,
/// for the commit and for the read of slot 0's `intake`: a passing run whose nested step runs inside that call.
#[test]
fn a_failure_inside_a_nested_step_keeps_the_outer_call_from_its_adapter_at_a_searched_seed() {
    const SEARCH_BOUND: u64 = 4096;
    for hosting in [Method::Commit, Method::Read] {
        let hosted = |seed: u64| {
            let seen = nested_step(seed, false);
            // At some seeds the scenario ends with an arrival unpushed; such a run reaches no premise.
            (seen.failure.is_none() && seen.host == Some((SlotId(0), hosting))).then_some(seen)
        };
        let premise = format!(
            "a run without the nested failure passes, and slot 1's step nests inside the {hosting:?} \
             of slot 0's intake"
        );
        let nests = crate::search::with_words(&[crate::report::Word::Reorder], SEARCH_BOUND);
        let (seed, seen) = crate::search::first_seed(nests, &premise, hosted);
        judge_nested_step(seed, hosting, false, &seen);
        judge_nested_step(seed, hosting, true, &nested_step(seed, true));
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
        decisions: Vec::new(),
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
    let judgments = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&judgments);
    let hooks = Hooks {
        judgment: Some(Box::new(move |run, point, report| {
            let Point::Change {
                before: Some(before),
                after,
                fence,
                ..
            } = point
            else {
                return;
            };
            let core = run.core();
            let outer = core.flights.get(&SlotId(0)).map(|f| &f.mark);
            let Some(crate::slot::Mark {
                verb: Verb::RegisterWait(id),
                lease: Some(lease),
                ..
            }) = outer
            else {
                return;
            };
            let expected = match (core.phase, core.stack.as_slice()) {
                (Phase::Fault, [SlotId(0), SlotId(1)])
                    if matches!(&core.flights[&SlotId(1)].mark.verb, Verb::Claim(task) if *task == lease.task)
                        && before.task(lease.task).map(|t| t.fencing_token)
                            != after.task(lease.task).map(|t| t.fencing_token) =>
                {
                    None
                }
                (Phase::Liveness, [SlotId(0)])
                    if before.wait(*id).is_none() && after.wait(*id).is_some() =>
                {
                    Some((lease.task, lease.token))
                }
                _ => return,
            };
            hold(&seen, "judgments").push((
                core.phase,
                *fence == expected,
                report.premises.get("i6_c").copied().unwrap_or(0),
            ));
        })),
        ..Hooks::default()
    };
    let (fired, _) = execute(registering(&[2]), CASE, seed, Oracle::On, hooks);
    passed(&fired);
    assert_eq!(
        *hold(&judgments, "judgments"),
        [(Phase::Fault, true, 0), (Phase::Liveness, true, 1)],
        "the nested claim and later wait creation each carry their own fence and i6_c count"
    );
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
    assert_eq!(fired.premises.get("i6_c"), Some(&1));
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

/// When `paused` is true, the role models a kernel that commits the dispatch mark against the operation's
/// version alone while the task's scope is paused.
fn marked(paused: bool) -> Scenario {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{Key, OperationState};
    let (mut sent, mut done) = (None, false);
    let role = holder(move |ctx, _, lease| {
        let Some(id) = sent else {
            let asked = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
                kernel.request_effect(&lease, send_request())
            });
            sent = asked.as_ref().ok().copied();
            return Some(taken(asked.map(|_| ())));
        };
        if std::mem::replace(&mut done, true) {
            return None;
        }
        if !paused {
            let answer = ctx.call(Verb::Dispatch(id), Some(&lease), |kernel| {
                kernel.dispatch(&lease, id)
            });
            return Some(taken(answer.map(|_| ())));
        }
        let host = ctx.world().host().record_store();
        let row = |key: &Key| host.get(key).expect("a read").expect("a stored row");
        let task = ctx.world().task(lease.task).expect("the leased task");
        let scope = row(&Key::Scope(task.scope));
        let Record::Scope(mut held) = scope.record().clone() else {
            panic!("a scope row");
        };
        held.paused_at = Some(ctx.world().store_time());
        let pause = Transaction::new().put(Record::Scope(held), Expect::Version(scope.version()));
        host.commit(pause).expect("the pause");
        let intent = row(&Key::Operation(id));
        let Record::Operation(mut operation) = intent.record().clone() else {
            panic!("an operation row");
        };
        operation.state = OperationState::Dispatched;
        let expect = Expect::Version(intent.version());
        let mark = Transaction::new().put(Record::Operation(operation), expect);
        let store = Arc::clone(ctx.store());
        let answer = ctx.call(Verb::Dispatch(id), Some(&lease), |_| {
            store.commit(mark).map_err(|_| KernelError::Unavailable)
        });
        Some(taken(answer))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_mark_committed_beside_a_paused_scope_fails_the_call_rule() {
    let report = run(marked(true), CASE, 0, Oracle::On);
    let failure = report
        .failure
        .as_ref()
        .expect("the call rule fails the run");
    assert_eq!(
        failure.id,
        FailureId::Clause("admitted.mark".to_owned()),
        "{}",
        failure.detail
    );
    assert_eq!(report.premises["admitted"], 2, "the bind and the mark");
    let granted = run(marked(false), CASE, 0, Oracle::On);
    assert_eq!(granted.premises["admitted"], 2, "the bind and the mark");
    let failed = granted.failure.map(|failure| failure.id);
    assert_ne!(failed, Some(FailureId::Clause("admitted.mark".to_owned())));
}

/// When `settles` is true, the role models a kernel whose settlement puts the task's row as the store holds
/// it.
fn rewritten(settles: bool) -> Scenario {
    use tod_core::ports::record_store::{Expect, Transaction};
    use tod_core::records::Key;
    use tod_core::verbs::Settlement;
    let (mut sent, mut done) = (false, false);
    let role = holder(move |ctx, _, lease| {
        if !std::mem::replace(&mut sent, true) {
            let asked = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
                kernel.request_effect(&lease, send_request())
            });
            return Some(taken(asked.map(|_| ())));
        }
        if !settles || std::mem::replace(&mut done, true) {
            return None;
        }
        let host = ctx.world().host().record_store();
        let row = host.get(&Key::Task(lease.task)).expect("a read");
        let row = row.expect("the leased task");
        let put = Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
        let store = Arc::clone(ctx.store());
        let verb = Verb::SettleWait(correlation(), Settlement::Timeout);
        let answer = ctx.call(verb, None, |_| {
            store.commit(put).map_err(|_| KernelError::Unavailable)
        });
        Some(taken(answer))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_task_put_as_the_store_holds_it_under_a_settlement_s_mark_is_counted_in_both_modes() {
    let (settled, asked) = ("put.same.settle_wait.task", "put.same.request_effect.task");
    let clause = Some(FailureId::Clause("changed.put".to_owned()));
    for oracle in [Oracle::On, Oracle::Off] {
        let report = run(rewritten(true), CASE, 0, oracle);
        assert_eq!((counted(&report, settled), counted(&report, asked)), (1, 1));
        assert_ne!(report.failure.map(|failure| failure.id), clause);
    }
    let report = run(rewritten(true), CASE, 0, Oracle::On);
    assert_eq!(report.premises["changed"], 1);
    let plain = run(rewritten(false), CASE, 0, Oracle::On);
    assert_eq!((counted(&plain, settled), counted(&plain, asked)), (0, 1));
    assert_eq!(plain.premises.get("changed"), None);
    assert_ne!(plain.failure.map(|failure| failure.id), clause);
}

fn settling(wakes: bool) -> Scenario {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{Key, WaitState};
    use tod_core::verbs::Settlement;
    let key = Attempt("register", 0, 0);
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        let host = ctx.world().host().record_store();
        let Some(row) = host.get(&Key::Wait(correlation())).expect("a read") else {
            if ctx.tried(key) {
                return None;
            }
            let stamp = ctx.stamp();
            ctx.remember(key, stamp);
            let (id, due) = (correlation(), ctx.world().store_time());
            let request = WaitRequest::new(id, Trigger::CompletionEvent, due, CancelRule::WithTask);
            let registered = ctx.call(Verb::RegisterWait(id), Some(&lease), |kernel| {
                kernel.register_wait(&lease, request)
            });
            return Some(taken(registered.map(|_| ())));
        };
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let verb = Verb::SettleWait(correlation(), Settlement::Timeout);
        if wakes {
            let settled = ctx.call(verb, None, |kernel| {
                kernel.settle_wait(correlation(), Settlement::Timeout)
            });
            return Some(taken(settled.map(|_| ())));
        }
        let Record::Wait(mut wait) = row.record().clone() else {
            panic!("a wait row");
        };
        wait.state = WaitState::TimedOut;
        let put = Transaction::new().put(Record::Wait(wait), Expect::Version(row.version()));
        let store = Arc::clone(ctx.store());
        let answer = ctx.call(verb, None, |_| {
            store.commit(put).map_err(|_| KernelError::Unavailable)
        });
        Some(taken(answer))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_settlement_that_leaves_a_running_task_unwoken_fails_the_call_rule() {
    let ran = "settle.settle_wait.running";
    let report = run(settling(false), CASE, 0, Oracle::On);
    let failure = report
        .failure
        .as_ref()
        .expect("the call rule fails the run");
    assert_eq!(
        failure.id,
        FailureId::Clause("woke.task".to_owned()),
        "{}",
        failure.detail
    );
    assert_eq!((report.premises["woke"], counted(&report, ran)), (1, 1));
    let unjudged = run(settling(false), CASE, 0, Oracle::Off);
    assert_eq!(counted(&unjudged, ran), 1);
    let failed = unjudged.failure.map(|failure| failure.id);
    assert_ne!(failed, Some(FailureId::Clause("woke.task".to_owned())));
    let woken = run(settling(true), CASE, 0, Oracle::On);
    assert_eq!((woken.premises["woke"], counted(&woken, ran)), (1, 1));
    let failed = woken.failure.map(|failure| failure.id);
    assert_ne!(failed, Some(FailureId::Clause("woke.task".to_owned())));
}

fn stepping(form: u8) -> Scenario {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::Key;
    let (mut asked, mut done) = (false, false);
    let role = holder(move |ctx, event, lease| {
        if matches!(form, 0 | 2) && !std::mem::replace(&mut asked, true) {
            let asked = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
                kernel.request_effect(&lease, send_request())
            });
            return Some(taken(asked.map(|_| ())));
        }
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let effects = (!matches!(form, 1 | 5)).then(send_request);
        let effects = effects.into_iter().collect();
        let step = Step::new(Vec::new(), Vec::new(), effects, StepEnd::Continue);
        let verb = crate::roles::step_verb(&step);
        let answer = match form {
            0 => ctx.call(verb, Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            }),
            3 => ctx.call(verb, Some(&lease), |_| Err(KernelError::Contended)),
            4 => ctx.call(verb, Some(&lease), |_| Err(KernelError::OutOfRange)),
            _ => {
                let host = ctx.world().host().record_store();
                let row = host.get(&Key::Task(lease.task)).expect("a read");
                let row = row.expect("the leased task");
                let Record::Task(mut task) = row.record().clone() else {
                    panic!("a task row");
                };
                (task.grants_since_step, task.woken) = (0, matches!(form, 1 | 5));
                let expect = Expect::Version(row.version());
                let mut put = Transaction::new().put(Record::Task(task), expect);
                if form == 5 {
                    let row = host.get(&Key::Event(event)).expect("a read");
                    let row = row.expect("the task's event");
                    put = put.put(row.record().clone(), Expect::Version(row.version()));
                }
                let store = Arc::clone(ctx.store());
                ctx.call(verb, Some(&lease), |_| {
                    store.commit(put).map_err(|_| KernelError::Unavailable)
                })
            }
        };
        Some(taken(answer))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_step_whose_commit_or_error_departs_from_the_rig_s_statement_fails_its_call_rule() {
    let clause = |name: &str| Some(FailureId::Clause(name.to_owned()));
    let failed = |form, oracle| {
        let report = run(stepping(form), CASE, 0, oracle);
        report.failure.map(|failure| failure.id)
    };
    let rows = [
        (1, "stepped.task"),
        (2, "stepped.intent"),
        (3, "answer.contended"),
        (4, "answer.range"),
        (5, "stepped.put"),
    ];
    let reference = run(stepping(0), CASE, 0, Oracle::On);
    assert_eq!(reference.premises["stepped"], 1);
    assert_eq!(counted(&reference, witness::STEP_REPLACED), 1);
    let kept = reference.failure.map(|failure| failure.id);
    for (form, name) in rows {
        assert_ne!(kept, clause(name));
        assert_eq!(failed(form, Oracle::On), clause(name));
        assert_ne!(failed(form, Oracle::Off), clause(name));
    }
}

/// `faulted` runs one continuing step with a new effect and ends the step's call with `TooLarge`. `fault` 1
/// fails the call's first `Now` after `BlobPut`; `fault` 2 fails the call's second `Get`. All other values
/// preserve normal port handling. The returned `Option` records the result of `kernel.commit_step`.
fn faulted(fault: u8, oracle: Oracle) -> (Report, Option<Result<(), KernelError>>) {
    use crate::ports::Grant;
    let state = Arc::new(Mutex::new((false, false, false, 0_u8)));
    let seen = Arc::clone(&state);
    let forced: super::TestForce = Box::new(move |_, call: &Call| {
        let mut state = hold(&seen, "the step's port calls");
        let (open, stored, fired, gets) = *state;
        if !open || fired {
            return None;
        }
        if call.method == Method::BlobPut {
            state.1 = true;
            return None;
        }
        if call.method == Method::Get {
            state.3 = gets.saturating_add(1);
        }
        let fails = match fault {
            1 => stored && call.method == Method::Now,
            2 => call.method == Method::Get && gets == 1,
            _ => false,
        };
        state.2 = fails;
        fails.then_some(Grant::FailBefore)
    });
    let answered = Arc::new(Mutex::new(None));
    let (sink, open) = (Arc::clone(&answered), Arc::clone(&state));
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let effects = vec![send_request()];
        let step = Step::new(Vec::new(), Vec::new(), effects, StepEnd::Continue);
        let verb = crate::roles::step_verb(&step);
        hold(&open, "the step's port calls").0 = true;
        let answer = ctx.call(verb, Some(&lease), |kernel| {
            let kept = kernel.commit_step(&lease, step);
            *hold(&sink, "the kernel's answer") = Some(kept);
            Err(KernelError::TooLarge)
        });
        hold(&open, "the step's port calls").0 = false;
        Some(taken(answer))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    let hooks = Hooks {
        forced: Some(forced),
        ..Hooks::default()
    };
    let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
    let answer = hold(&answered, "the kernel's answer").take();
    (report, answer)
}

#[test]
fn the_payload_flag_of_a_call_follows_the_grant_of_its_blob_put() {
    let clause = Some(FailureId::Clause("answer.payload".to_owned()));
    let failed = |report: &Report| report.failure.as_ref().map(|failure| failure.id.clone());
    let unavailable = Some(Err(KernelError::Unavailable));
    let (stored, answer) = faulted(1, Oracle::On);
    assert_eq!(answer, unavailable);
    assert_eq!(failed(&stored), clause, "{}", stored.line());
    assert_eq!(counted(&stored, witness::FENCED_TOO_LARGE), 1);
    let (unjudged, answer) = faulted(1, Oracle::Off);
    assert_eq!(answer, unavailable);
    assert_ne!(failed(&unjudged), clause);
    assert_eq!(counted(&unjudged, witness::FENCED_TOO_LARGE), 1);
    let (unstored, answer) = faulted(2, Oracle::On);
    assert_eq!(answer, unavailable);
    assert_ne!(failed(&unstored), clause);
    assert_eq!(counted(&unstored, witness::FENCED_TOO_LARGE), 1);
    let (committed, answer) = faulted(0, Oracle::On);
    assert_eq!(answer, Some(Ok(())));
    assert_ne!(failed(&committed), clause);
    assert_eq!(counted(&committed, witness::FENCED_TOO_LARGE), 1);
}

fn rebinding(moves: bool) -> Scenario {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{Key, TaskId};
    let mut done = false;
    let role = holder(move |ctx, event, _| {
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let host = ctx.world().host().record_store();
        let row = host.get(&Key::Event(event)).expect("a read");
        let row = row.expect("the task's event");
        let Record::Event(mut held) = row.record().clone() else {
            panic!("an event row");
        };
        if moves {
            held.task = TaskId::mint(super::STORE_START, 9);
        }
        let put = Transaction::new().put(Record::Event(held), Expect::Version(row.version()));
        let store = Arc::clone(ctx.store());
        let answer = ctx.call(Verb::Bind(event), None, |_| {
            store.commit(put).map_err(|_| KernelError::Unavailable)
        });
        Some(taken(answer))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_commit_that_gives_a_bound_event_another_task_fails_the_call_rule() {
    let named = |report: &Report| {
        let failure = report.failure.as_ref();
        failure.is_some_and(|failure| failure.detail.contains("rebound.event"))
    };
    let moved = run(rebinding(true), CASE, 0, Oracle::On);
    assert_eq!(moved.premises["rebound"], 1, "{}", moved.line());
    assert!(named(&moved), "{:?}", moved.failure_text());
    let kept = run(rebinding(false), CASE, 0, Oracle::On);
    assert_eq!(kept.premises["rebound"], 1, "{}", kept.line());
    assert!(!named(&kept), "{:?}", kept.failure_text());
    let unjudged = run(rebinding(true), CASE, 0, Oracle::Off);
    assert!(!named(&unjudged), "{:?}", unjudged.failure_text());
}

fn finishing() -> Verb {
    Verb::CommitStep {
        then: StepEnd::Finish,
        handled: Vec::new(),
        waits: Vec::new(),
        destinations: Vec::new(),
    }
}

fn finding_arrival() -> Vec<Push> {
    use tod_core::ports::intake::Arrival;
    use tod_core::records::{DeliveryKey, EventKind};
    vec![Push {
        source: 0,
        ready: Box::new(|_| true),
        content: Box::new(|view| {
            let kind = EventKind::new("request").expect("a valid label");
            let key = DeliveryKey::new("k0").expect("a valid key");
            Arrival::new(key, kind, vec![view.world.subject(0)], b"payload".to_vec())
        }),
    }]
}

#[test]
fn the_window_of_a_finishing_step_holds_the_check_at_each_state_inside_the_call() {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{ClaimState, Key};

    use crate::ports::{Stage, Window};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut calls = 0;
    let role = holder(move |ctx, _, lease| {
        calls += 1;
        if calls > 3 {
            return None;
        }
        let judged = ctx.world().judged().expect("a fixture with links");
        let key = Key::Claim(judged.last[0]);
        let store = Arc::clone(ctx.store());
        let disputes = calls == 2;
        let answer = ctx.call(finishing(), Some(&lease), |_| {
            if disputes {
                let read = store.get(&key).expect("a read").expect("the result");
                let Record::Claim(mut held) = read.record().clone() else {
                    panic!("a claim row");
                };
                held.state = ClaimState::Disputed;
                let expect = Expect::Version(read.version());
                let put = Transaction::new().put(Record::Claim(held), expect);
                store.commit(put).expect("the dispute");
            }
            Err::<(), _>(KernelError::Unavailable)
        });
        hold(&sink, "the windows").push(ctx.window(Stage::Protected));
        Some(taken(answer))
    });
    let mut linked = scenario(vec![vec![pump(), role]], finding_arrival());
    linked.profile.drawn_crashes = false;
    linked.fixture.links = 1;
    let report = run(linked, CASE, 0, Oracle::On);
    let window = |passed, refused| Some((passed, refused));
    let pair = |held: &Option<Window>| held.map(|held| (held.passed, held.refused));
    let windows: Vec<_> = hold(&seen, "the windows").iter().map(pair).collect();
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(
        windows,
        [window(true, false), window(true, true), window(false, true)],
        "{text}"
    );
    let unlinked = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&unlinked);
    let mut asked = false;
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut asked, true) {
            return None;
        }
        let answer = ctx.call(finishing(), Some(&lease), |_| {
            Err::<(), _>(KernelError::Unavailable)
        });
        let held =
            [Stage::Protected, Stage::Size, Stage::Denied].map(|stage| pair(&ctx.window(stage)));
        *hold(&sink, "the window") = Some(held);
        Some(taken(answer))
    });
    let mut bare = scenario(vec![vec![pump(), role]], finding_arrival());
    bare.profile.drawn_crashes = false;
    let _ = run(bare, CASE, 0, Oracle::On);
    let short = window(true, false);
    assert_eq!(*hold(&unlinked, "the window"), Some([None, short, None]));
}

/// The first post-commit read sets the `fresh` cut; the repeated read leaves the cut there.
#[test]
fn the_window_of_a_refusal_is_cut_at_the_last_new_read_of_its_call() {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{ClaimState, Key};

    use crate::ports::{Cut, Stage, Window};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut calls = 0;
    let role = holder(move |ctx, _, lease| {
        calls += 1;
        if calls > 2 {
            return None;
        }
        let judged = ctx.world().judged().expect("a fixture with links");
        let key = Key::Claim(judged.last[0]);
        let store = Arc::clone(ctx.store());
        let again = calls == 1;
        let answer = ctx.call(finishing(), Some(&lease), |_| {
            let read = store.get(&key).expect("a read").expect("the result");
            let Record::Claim(mut held) = read.record().clone() else {
                panic!("a claim row");
            };
            held.state = match held.state {
                ClaimState::Disputed => ClaimState::Verified,
                _ => ClaimState::Disputed,
            };
            let expect = Expect::Version(read.version());
            let put = Transaction::new().put(Record::Claim(held), expect);
            store.commit(put).expect("the move");
            store.get(&key).expect("a read");
            if again {
                store.get(&key).expect("a read");
            }
            Err::<(), _>(KernelError::Unavailable)
        });
        hold(&sink, "the windows").push(ctx.window(Stage::Protected));
        Some(taken(answer))
    });
    let mut linked = scenario(vec![vec![pump(), role]], finding_arrival());
    linked.profile.drawn_crashes = false;
    linked.fixture.links = 1;
    let report = run(linked, CASE, 0, Oracle::On);
    let at = |held, repeated| Cut { held, repeated };
    let disputed = Window {
        passed: true,
        refused: true,
        fresh: at(true, true),
        ahead: at(true, false),
    };
    let verified = Window {
        passed: true,
        refused: true,
        fresh: at(false, false),
        ahead: at(true, false),
    };
    let windows = hold(&seen, "the windows").clone();
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(windows, [Some(disputed), Some(verified)], "{text}");
}

/// A `Park` with an empty `waits` list retains its `Illegal` refusal ground until the call commits an open wait
/// for the task. The read after that commit moves the `fresh` cut past the ground.
#[test]
fn the_window_of_a_plan_refusal_is_cut_at_the_last_new_read_of_its_call() {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{CancelRule, Key, Wait};

    use crate::ports::{Cut, Stage, Window};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut made = false;
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut made, true) {
            return None;
        }
        let store = Arc::clone(ctx.store());
        let now = ctx.world().store_time();
        let park = Verb::CommitStep {
            then: StepEnd::Park,
            handled: Vec::new(),
            waits: Vec::new(),
            destinations: Vec::new(),
        };
        let answer = ctx.call(park, Some(&lease), |_| {
            let read = store.get(&Key::Task(lease.task)).expect("a read");
            let Some(Record::Task(task)) = read.map(|held| held.record().clone()) else {
                panic!("a task row");
            };
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let (scope, home) = (task.scope, task.compartment);
            let wait = Wait::new(correlation(), task.id, trigger, now, rule, scope, home, now);
            let put = Transaction::new().put(Record::Wait(wait), Expect::Absent);
            store.commit(put).expect("the wait");
            store.get(&Key::Wait(correlation())).expect("a read");
            store.get(&Key::Wait(correlation())).expect("a read");
            Err::<(), _>(KernelError::Unavailable)
        });
        let stages = [Stage::Illegal, Stage::Foreign, Stage::Absent];
        hold(&sink, "the windows").push(stages.map(|stage| ctx.window(stage)));
        Some(taken(answer))
    });
    let mut parked = scenario(vec![vec![pump(), role]], one_arrival());
    parked.profile.drawn_crashes = false;
    let report = run(parked, CASE, 0, Oracle::On);
    let at = |held, repeated| Cut { held, repeated };
    let window = |refused| Window {
        passed: true,
        refused,
        fresh: at(false, true),
        ahead: at(false, false),
    };
    let windows = hold(&seen, "the windows").clone();
    let text = report.failure_text().unwrap_or_default();
    let expected = [true, false, false].map(|refused| Some(window(refused)));
    assert_eq!(windows, [expected], "{text}");
}

/// The first registration commits the wait and ends that call's `Stored` windows. The second registration
/// finds the wait `Open` at each of its reads.
#[test]
fn the_window_of_a_found_wait_ends_where_its_call_applies_a_commit() {
    use tod_core::records::WaitState::{Completed, Open};

    use crate::ports::{Cut, Stage, Window};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut calls = 0;
    let role = holder(move |ctx, _, lease| {
        if calls == 2 {
            return None;
        }
        calls += 1;
        let request = wait_request(ctx);
        let verb = Verb::RegisterWait(correlation());
        let answer = ctx.call(verb, Some(&lease), |kernel| {
            kernel.register_wait(&lease, request)
        });
        let stages = [
            Stage::Stored(Open),
            Stage::Stored(Completed),
            Stage::Illegal,
        ];
        let state = answer.as_ref().ok().copied();
        hold(&sink, "the windows").push((state, stages.map(|stage| ctx.window(stage))));
        Some(taken(answer.map(|_| ())))
    });
    let mut registered = scenario(vec![vec![pump(), role]], one_arrival());
    registered.profile.drawn_crashes = false;
    let report = run(registered, CASE, 0, Oracle::On);
    let at = |held, repeated| Cut { held, repeated };
    let window = |held: bool| Window {
        passed: !held,
        refused: held,
        fresh: at(held, true),
        ahead: at(held, false),
    };
    let windows = hold(&seen, "the windows").clone();
    let text = report.failure_text().unwrap_or_default();
    let [(first, stored), (second, found)] = &windows[..] else {
        panic!("two registrations: {windows:?} {text}");
    };
    let standing = stored.map(|window| window.is_some());
    assert_eq!(
        (*first, standing),
        (Some(Open), [false, false, true]),
        "{text}"
    );
    let expected = [true, false, false].map(|held| Some(window(held)));
    assert_eq!((*second, *found), (Some(Open), expected), "{text}");
}

/// The host commits `Dispatched` before `reconcile(id)`, so reconciliation starts with an already-dispatched
/// operation.
#[test]
fn the_window_of_a_settled_operation_ends_where_its_call_commits_or_reaches_the_destination() {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::Key;
    use tod_core::records::OperationState::{Confirmed, Dispatched, Failed, Unknown};

    use crate::ports::{Cut, Stage, Window};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let (mut sent, mut calls) = (None, 0);
    let role = holder(move |ctx, _, lease| {
        let Some(id) = sent else {
            let asked = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
                kernel.request_effect(&lease, send_request())
            });
            sent = asked.as_ref().ok().copied();
            return Some(taken(asked.map(|_| ())));
        };
        if calls == 3 {
            return None;
        }
        calls += 1;
        let looked = calls == 1;
        if looked {
            let host = ctx.world().host().record_store();
            let key = Key::Operation(id);
            let intent = host.get(&key).expect("a read").expect("the intent");
            let Record::Operation(mut operation) = intent.record().clone() else {
                panic!("an operation row");
            };
            operation.state = Dispatched;
            let expect = Expect::Version(intent.version());
            let mark = Transaction::new().put(Record::Operation(operation), expect);
            host.commit(mark).expect("the mark");
        }
        let answer = ctx.call(Verb::Dispatch(id), Some(&lease), |kernel| {
            if looked {
                kernel.reconcile(id)
            } else {
                kernel.dispatch(&lease, id)
            }
        });
        let stages = [Confirmed, Failed, Unknown].map(Stage::Settled);
        let state = answer.as_ref().ok().copied();
        hold(&sink, "the windows").push((state, stages.map(|stage| ctx.window(stage))));
        Some(taken(answer.map(|_| ())))
    });
    let mut dispatched = scenario(vec![vec![pump(), role]], one_arrival());
    dispatched.profile.drawn_crashes = false;
    let report = run(dispatched, CASE, 0, Oracle::On);
    let at = |held, repeated| Cut { held, repeated };
    let window = |held: bool| Window {
        passed: !held,
        refused: held,
        fresh: at(held, true),
        ahead: at(held, false),
    };
    let windows = hold(&seen, "the windows").clone();
    let text = report.failure_text().unwrap_or_default();
    let [(looked, reached), (first, marked), (second, found)] = &windows[..] else {
        panic!("three dispatches: {windows:?} {text}");
    };
    let standing = |windows: &[Option<Window>; 3]| windows.map(|window| window.is_some());
    assert_eq!(
        (*looked, standing(reached)),
        (Some(Dispatched), [false; 3]),
        "{text}"
    );
    assert_eq!(
        (*first, standing(marked)),
        (Some(Confirmed), [false; 3]),
        "{text}"
    );
    let expected = [true, false, false].map(|held| Some(window(held)));
    assert_eq!((*second, *found), (Some(Confirmed), expected), "{text}");
}

#[test]
fn a_window_opens_on_the_last_judged_snapshot_until_a_commit_passes_the_slots_stores() {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::Key;
    use tod_core::records::OperationState::{Confirmed, Failed};

    use crate::roles::settled;
    let built = Arc::new(AtomicU64::new(0));
    let builds = Arc::clone(&built);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let (mut sent, mut judged) = (None, false);
    let role = holder(move |ctx, _, lease| {
        let Some(id) = sent else {
            let asked = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
                kernel.request_effect(&lease, send_request())
            });
            sent = asked.as_ref().ok().copied();
            return Some(taken(asked.map(|_| ())));
        };
        if std::mem::replace(&mut judged, true) {
            return None;
        }
        let mut rows = Vec::new();
        let mut answer = |ctx: &mut SlotContext, said| {
            let before = builds.load(Ordering::Relaxed);
            let answer = ctx.call(Verb::Dispatch(id), Some(&lease), |_| Ok(said));
            let opened = builds.load(Ordering::Relaxed) - before;
            rows.push((opened, settled(ctx, Some(&answer)).is_ok()));
        };
        answer(ctx, Confirmed);
        answer(ctx, Failed);
        let host = ctx.world().host().record_store();
        let row = host.get(&Key::Operation(id)).expect("a read");
        let row = row.expect("the requested operation");
        let Record::Operation(mut held) = row.record().clone() else {
            panic!("an operation row");
        };
        held.state = Confirmed;
        let put = Record::Operation(held);
        let put = Transaction::new().put(put, Expect::Version(row.version()));
        host.commit(put).expect("the host's commit");
        answer(ctx, Confirmed);
        answer(ctx, Failed);
        hold(&sink, "the rows").extend(rows);
        Some(Ok(None))
    });
    let mut answered = scenario(vec![vec![pump(), role]], one_arrival());
    answered.profile.drawn_crashes = false;
    let hooks = Hooks {
        built: Some(built),
        ..Hooks::default()
    };
    let (report, _) = execute(answered, CASE, 0, Oracle::On, hooks);
    let text = report.failure_text().unwrap_or_default();
    let expected = [(0, false), (0, false), (1, true), (1, false)];
    assert_eq!(*hold(&seen, "the rows"), expected, "{text}");
}

/// Slot 0 runs `intake` with a shared flag set while the verb is in flight; slot 1 runs `inner` with the flag.
/// Slot 1 can run `inner` during slot 0's `intake` call only in the fault phase. In the liveness phase slot 0
/// runs `intake` while source 0 holds a delivery to read or to acknowledge, and idles once it holds none.
fn nesting(
    inner: impl FnMut(bool) -> Stepped + Send + 'static,
    after: impl Fn() + Send + 'static,
) -> Scenario {
    let inside = Arc::new(AtomicBool::new(false));
    let (flag, mark) = (Arc::clone(&inside), inside);
    let outer = script(move |ctx| {
        if ctx.phase() == Phase::Liveness && !ctx.world().needs_pump(&source(0)) {
            return Ok(Did::Idle);
        }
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
        "--test-threads=1",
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
        ctx.count(match ctx.phase() {
            Phase::Fault => "fault.drain",
            Phase::Liveness => "liveness.drain",
        });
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
    assert_eq!(report.witnesses.get("fault.drain"), Some(&1));
    assert_eq!(report.witnesses.get("liveness.drain"), Some(&1));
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
        paths: None,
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
    let (mut hooks, cell) = run_handle();
    let world = move || {
        let run = hold(&cell, "the run's handle").upgrade();
        run.expect("the run stands at its port call")
            .world()
            .snapshot()
    };
    let ahead = Arc::new(Mutex::new(None));
    let (held, read) = (Arc::clone(&ahead), world.clone());
    hooks.forced = Some(Box::new(move |_, call: &Call| {
        if call.method == Method::Commit {
            *hold(&held, "the store ahead of a commit") = Some(read());
        }
        None
    }));
    let seen: Seen = Arc::default();
    let refusals = Arc::new(Mutex::new(Vec::new()));
    let (sink, fenced) = (Arc::clone(&seen), Arc::clone(&refusals));
    hooks.watch = Some(Box::new(
        move |slot, call: &Call, outcome: &Outcome, stack: &[SlotId]| {
            let keys = call.keys.clone();
            hold(&sink, "seen").push((slot, call.method, outcome.clone(), stack.to_vec(), keys));
            if matches!(outcome, Outcome::Refused(CommitError::Fenced(_))) {
                let before = hold(&ahead, "the store ahead of a commit").take();
                hold(&fenced, "the refusals").push((before, world()));
            }
        },
    ));
    let (report, _) = execute(mismarked(true, 0, false), CASE, 0, Oracle::On, hooks);
    let seen = hold(&seen, "seen").clone();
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
    let refusals = hold(&refusals, "the refusals");
    let [(Some(before), after)] = refusals.as_slice() else {
        panic!("one commit is answered Fenced: {}", refusals.len());
    };
    let moved = tod_core::predicates::RecordDiff::between(before, after);
    assert_eq!(
        moved.keys(),
        [],
        "the refused commit leaves every record at its version"
    );
    assert!(
        before == after,
        "the refused commit leaves the sources and the destinations as they were"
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
        "485e091ffb85c08cc5691b97f32fd662b8cd1e5394dc99b719e6549beffef2e9",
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
        if ctx.phase() == Phase::Liveness {
            return Ok(Did::Idle);
        }
        let bound = usize::try_from(super::FAULT_BOUND).expect("a bound fits");
        for _ in 0..bound / 4 {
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
        script(move |ctx| {
            if ctx.phase() == Phase::Liveness {
                return Ok(Did::Idle);
            }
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
    let hooks = Hooks {
        judgment: Some(Box::new(move |run, point, _| {
            if let Point::Change { after, .. } = point
                && !run.in_liveness()
            {
                *hold(&sink, "last") = after.sources().get(&source(0)).cloned();
            }
        })),
        ..Hooks::default()
    };
    assert_eq!(crate::seed::cohort(0), 0);
    let (report, _) = execute(pumps(2), CASE, 0, Oracle::On, hooks);
    passed(&report);
    let stop = report
        .trace
        .records()
        .iter()
        .filter(|d| d.kind == KIND_STOP);
    assert_eq!(stop.count(), 1, "the faults stop once");
    let log = hold(&last, "last")
        .clone()
        .expect("a fault-phase snapshot of source 0");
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
        paths: None,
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
    let dropped = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&dropped);
    let capture = on_drop::OnDrop::new(move || {
        seen.store(true, Ordering::Relaxed);
        panic!("a held arrival's capture fails to drop")
    });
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
        .expect("the held arrival fails the run");
    assert_eq!(
        failure.id,
        FailureId::ArrivalHeld,
        "the held arrival's failure stands first, and its capture's panic at the drop stays inside the catch, \
         since the run returned: {}",
        failure.detail
    );
    assert!(
        dropped.load(Ordering::Relaxed),
        "the held arrival's capture was dropped inside the run"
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

#[test]
fn the_fault_bound_ends_its_phase_and_a_held_arrival_is_pushed_in_the_liveness_phase() {
    const COUNT: usize = 110;
    let mut pushes: Vec<Push> = (0..COUNT)
        .map(|at| Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(move |_| arrival(&format!("k{at}"))),
        })
        .collect();
    pushes.push(Push {
        source: 0,
        ready: Box::new(|view| view.in_flight.is_empty() && events(view) >= COUNT),
        content: Box::new(|_| arrival("last")),
    });
    let slots = vec![vec![Box::new(Pump {
        batch: 1..=1,
        hold: Box::new(|_| false),
    }) as Box<dyn Role>]];
    let report = run(scenario(slots, pushes), CASE, 0, Oracle::On);
    passed(&report);
    assert!(
        report.fault_calls >= super::FAULT_BOUND,
        "{}",
        report.line()
    );
    let records = report.trace.records();
    let stop = records
        .iter()
        .position(|d| d.kind == KIND_STOP)
        .expect("the fault phase stops");
    let last = u64::try_from(COUNT).expect("a small count");
    let held = records
        .iter()
        .position(|d| d.kind == KIND_PUSH && d.value == last);
    assert!(
        held.is_some_and(|at| at > stop),
        "the held arrival is pushed after the stop"
    );
}

/// A role step that never idles: with `writes` an intake of the empty source 1, whose commit applies, else no
/// port call.
fn restless(writes: bool) -> Box<dyn Role> {
    script(move |ctx| {
        if writes {
            let polled = ctx.call(Verb::Intake(source(1)), None, |kernel| {
                kernel.intake(&source(1), 1)
            });
            let _ = polled;
        }
        Ok(Did::Acted)
    })
}

/// Runs `scenario`'s fresh copies with the oracle on and off, asserts that the bound fails each run with the
/// round words `rounds`, and that the end conditions' line follows the oracle switch, and returns the two
/// reports, oracle on first.
fn bound_failures(scenario: impl Fn() -> Scenario, rounds: [&str; 2]) -> [Report; 2] {
    let [current, completed] = rounds;
    let words = format!(
        "the round in progress changed a record version: {current}; the last completed round changed a \
         record version: {completed}"
    );
    [Oracle::On, Oracle::Off].map(|oracle| {
        let report = run(scenario(), CASE, 0, oracle);
        let failure = report.failure.as_ref().expect("the bound fails the run");
        assert_eq!(failure.id, FailureId::LivenessBound, "{oracle:?}");
        let ends = failure.detail.contains("end conditions: ");
        assert_eq!(ends, oracle == Oracle::On, "{oracle:?}: {}", failure.detail);
        assert!(
            failure.detail.contains(&words),
            "{oracle:?}: {}",
            failure.detail
        );
        report
    })
}

fn two_arrivals(slots: Vec<Vec<Box<dyn Role>>>) -> Scenario {
    scenario(slots, arrivals(2))
}

#[test]
fn a_role_step_that_never_idles_fails_with_liveness_bound_and_the_end_conditions() {
    let [on, off] = bound_failures(|| two_arrivals(vec![vec![restless(true)]]), ["yes", "none"]);
    let detail = &on.failure.as_ref().expect("a failure").detail;
    assert!(
        detail.contains("end conditions: end_intake(I1.e)"),
        "{detail}"
    );
    assert_eq!(
        on.premises.get("end_intake"),
        Some(&2),
        "the end conditions' counts join the report"
    );
    assert!(off.premises.is_empty());
    for report in [&on, &off] {
        assert_eq!(
            report.liveness_calls, 24,
            "the bound of two arrivals, and no call past it"
        );
    }
}

#[test]
fn a_role_step_that_acts_with_no_port_call_fails_with_liveness_bound_and_no_record_change() {
    let [on, off] = bound_failures(|| two_arrivals(vec![vec![restless(false)]]), ["no", "none"]);
    for report in [&on, &off] {
        assert_eq!(
            report.liveness_calls, 0,
            "the bound counts acting steps with no port call"
        );
    }
}

/// A role step that idles through the fault phase and its first `idle` liveness steps, then acts with no port
/// call without end.
fn late(idle: u32) -> Box<dyn Role> {
    let mut liveness_steps = 0_u32;
    script(move |ctx| {
        if ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        liveness_steps += 1;
        Ok(if liveness_steps <= idle {
            Did::Idle
        } else {
            Did::Acted
        })
    })
}

#[test]
fn the_bound_names_a_completed_round_that_wrote_apart_from_the_round_in_progress() {
    let slots = || vec![vec![held_pump(1..=1)], vec![late(1)]];
    let _ = bound_failures(|| two_arrivals(slots()), ["no", "yes"]);
}

#[test]
fn the_bound_names_the_last_completed_round_and_not_an_earlier_one_that_wrote() {
    let row = tod_core::predicates::Row::new(
        tod_core::records::DeliveryId::new(
            source(0),
            tod_core::records::DeliveryKey::new("k0").expect("a key"),
        ),
        tod_core::predicates::RowKind::Wait(correlation()),
    );
    let planned = tod_core::predicates::PlannedTask::new(vec![row], false);
    let build = || Scenario {
        decisions: Vec::new(),
        expected: ExpectedWork::new(vec![planned.clone()]),
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(
            vec![vec![held_pump(1..=1), keeper(45_000)], vec![late(2)]],
            one_arrival(),
        )
    };
    let [on, _] = bound_failures(build, ["no", "no"]);
    assert!(
        !clock_moves(&on).is_empty(),
        "a clock move starts the cut round"
    );
}

/// Claims the first event's task, keeps its lease and registers one wait that stays `Open`, `deadline_ms`
/// past the store time of the registration, so the store holds a lease expiry and a wait deadline.
fn keeper(deadline_ms: u64) -> Box<dyn Role> {
    let mut registered = false;
    holder(move |ctx, _, lease| {
        if registered {
            return None;
        }
        registered = true;
        let mut request = wait_request(ctx);
        request.deadline = tod_core::records::Timestamp::from_millis(
            ctx.world().store_time().as_millis() + deadline_ms,
        );
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&lease), |kernel| {
            kernel.register_wait(&lease, request)
        });
        Some(taken(result.map(|_| ())))
    })
}

#[test]
fn an_idle_liveness_round_moves_the_store_clock_past_each_nearest_instant_until_none_is_left() {
    let pushes = vec![
        Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(|_| arrival("k0")),
        },
        Push {
            source: 1,
            ready: Box::new(|_| true),
            content: Box::new(|_| arrival("k1")),
        },
    ];
    let scenario = Scenario {
        decisions: Vec::new(),
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(vec![vec![pump(), keeper(45_000)]], pushes)
    };
    let report = run(scenario, CASE, 0, Oracle::Off);
    passed(&report);
    let moves = clock_moves(&report);
    let start = super::STORE_START.as_millis();
    let (expiry, deadline) = (start + tod_core::verbs::LEASE_TERM_MS, start + 45_000);
    assert_eq!(
        moves,
        [expiry + 1, deadline + 1],
        "one move past each instant: {}",
        report.line()
    );
}

/// A role step whose attempt is answered `Contended` while `contended` holds, and else returns `Ok`. Each
/// attempt counts `test.contend` through the slot context.
fn contender(mut contended: impl FnMut() -> bool + Send + 'static) -> Box<dyn Role> {
    script(move |ctx| {
        attempt(ctx, Attempt("contend", 0, 0), |ctx| {
            ctx.count("test.contend");
            let answer = if contended() {
                Err(KernelError::Contended)
            } else {
                Ok(())
            };
            let answered = ctx.call(Verb::Intake(source(0)), None, |_| answer);
            taken(answered)
        })
    })
}

#[test]
fn an_attempt_answered_contended_at_every_opportunity_fails_as_not_live() {
    for oracle in [Oracle::On, Oracle::Off] {
        let slots = vec![vec![pump()], vec![contender(|| true)]];
        let report = run(scenario(slots, arrivals(2)), CASE, 0, oracle);
        let failure = report.failure.as_ref().expect("the run is not live");
        assert_eq!(failure.id, FailureId::NotLive, "{oracle:?}");
        assert!(
            failure.detail.contains("slot 1: the attempt contend 0 0"),
            "{}",
            failure.detail
        );
        assert!(
            report.witnesses.get("test.contend").is_some_and(|n| *n > 0),
            "the seats return to the slot table after the contention check"
        );
        let ends = failure.detail.contains("end conditions: none");
        assert_eq!(ends, oracle == Oracle::On, "{}", failure.detail);
        let counted = report.premises.get("end_intake").copied();
        assert_eq!(counted, (oracle == Oracle::On).then_some(2), "{oracle:?}");
    }
}

#[test]
fn an_attempt_answered_contended_once_and_then_done_passes() {
    let mut first = true;
    let once = move || std::mem::replace(&mut first, false);
    let slots = vec![vec![pump()], vec![contender(once)]];
    let report = run(scenario(slots, arrivals(2)), CASE, 0, Oracle::On);
    passed(&report);
    assert!(report.witnesses.get("test.contend").is_some_and(|n| *n > 1));
}

/// A pump of `batch` that rests through the fault phase.
fn held_pump(batch: std::ops::RangeInclusive<usize>) -> Box<dyn Role> {
    Box::new(Pump {
        batch,
        hold: Box::new(|ctx| ctx.phase() == Phase::Fault),
    })
}

fn clock_moves(report: &Report) -> Vec<u64> {
    let records = report.trace.records();
    let moves = records.iter().filter(|d| d.kind == KIND_LIVENESS_CLOCK);
    moves.map(|d| d.value).collect()
}

#[test]
fn one_arrival_held_until_the_liveness_phase_passes_below_the_bound() {
    let slots = vec![vec![held_pump(2..=2)]];
    let report = run(scenario(slots, one_arrival()), CASE, 0, Oracle::On);
    passed(&report);
    assert_eq!(
        report.fault_calls, 0,
        "the pump rests through the fault phase"
    );
    assert_eq!(
        report.liveness_calls, 14,
        "one delivery, its chunk and the closing empty chunk"
    );
    assert_eq!(report.premises.get("end_intake"), Some(&1));
}

#[test]
fn a_scenario_with_no_task_and_no_arrival_passes() {
    let idle = script(|_| Ok(Did::Idle));
    passed(&run(
        scenario(vec![vec![idle]], Vec::new()),
        CASE,
        0,
        Oracle::On,
    ));
}

#[test]
fn a_verb_that_keeps_calling_stops_at_the_liveness_bound() {
    for oracle in [Oracle::On, Oracle::Off] {
        let version = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&version);
        let calling = script(move |ctx| {
            if ctx.phase() == Phase::Fault {
                return Ok(Did::Idle);
            }
            let polled = ctx.call(Verb::Intake(source(1)), None, |kernel| {
                for _ in 0..1_000 {
                    kernel.intake(&source(1), 1)?;
                }
                Ok(())
            });
            // The version comes from source 1's stored cursor after the adapter executes the verb.
            let store = ctx.world().host().record_store();
            let cursor = store.get(&tod_core::records::Key::SourceCursor(source(1)));
            *hold(&seen, "version") = cursor.ok().flatten().map(|row| row.version());
            taken(polled).map(|_| Did::Acted)
        });
        let report = run(scenario(vec![vec![calling]], arrivals(2)), CASE, 0, oracle);
        let failure = report.failure.as_ref().expect("the bound fails the run");
        assert_eq!(failure.id, FailureId::LivenessBound, "{}", failure.detail);
        assert_eq!(
            report.liveness_calls, 24,
            "the call that brings the count to the bound of 24 reaches its adapter, and the verb's next call is \
             answered with a crash: {}",
            failure.detail
        );
        let ends = failure.detail.contains("end conditions: end_intake(I1.e)");
        assert_eq!(ends, oracle == Oracle::On, "{}", failure.detail);
        let counted = report.premises.get("end_intake").copied();
        assert_eq!(counted, (oracle == Oracle::On).then_some(2), "{oracle:?}");
        let stored = hold(&version, "version").expect("the cursor of source 1 is stored");
        // The cursor starts at version 1. Each six-call empty intake commits it once, so 24 calls bring it to
        // version 5.
        assert_eq!(
            stored, 5,
            "the store applied the commits of 24 port calls and none past them"
        );
    }
}

#[test]
fn a_push_inside_a_read_only_verb_starts_another_round() {
    let mut probed = false;
    let probe = script(move |ctx| {
        if ctx.phase() == Phase::Fault || probed {
            return Ok(Did::Idle);
        }
        probed = true;
        let answered = ctx.probe(&source(1));
        taken(answered.map(|_| ())).map(|_| Did::Acted)
    });
    let pushes = vec![Push {
        source: 0,
        ready: Box::new(|view| view.in_flight.iter().any(|mark| mark.slot == SlotId(1))),
        content: Box::new(|_| arrival("inside")),
    }];
    let report = run(
        scenario(vec![vec![pump()], vec![probe]], pushes),
        CASE,
        0,
        Oracle::On,
    );
    passed(&report);
    assert_eq!(report.premises.get("end_intake"), Some(&1));
    let records = report.trace.records();
    let stop = records.iter().position(|d| d.kind == KIND_STOP);
    let push = records.iter().position(|d| d.kind == KIND_PUSH);
    assert!(
        push > stop && stop.is_some(),
        "the push falls in the liveness phase"
    );
}

#[test]
fn a_lease_expiry_at_the_store_time_moves_the_clock_past_it() {
    let lease = tod_core::verbs::LEASE_TERM_MS;
    let scenario = Scenario {
        decisions: Vec::new(),
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        // The wait deadline and lease expiry are one millisecond apart.
        ..scenario(vec![vec![pump(), keeper(lease - 1)]], one_arrival())
    };
    let report = run(scenario, CASE, 0, Oracle::Off);
    passed(&report);
    let expiry = super::STORE_START.as_millis() + lease;
    assert_eq!(
        clock_moves(&report),
        [expiry, expiry + 1],
        "{}",
        report.line()
    );
}

#[derive(Default)]
struct LostClaim {
    /// When the stored fencing token changes and the claimant receives no lease, `lost` records the claimant's
    /// slot and the stored holder, fencing token and expiry.
    lost: Option<(
        u16,
        tod_core::records::WorkerId,
        u64,
        tod_core::records::Timestamp,
    )>,
    /// The first worker to step in `Phase::Liveness` records the store time, task count and wait count.
    first_liveness_step: Option<(tod_core::records::Timestamp, usize, usize)>,
    /// Each claim that returns a lease adds its slot, worker, token and the store time after the claim.
    leased: Vec<(
        u16,
        tod_core::records::WorkerId,
        u64,
        tod_core::records::Timestamp,
    )>,
    /// The first slot and worker to observe `TaskState::Done` after `finish`.
    finished: Option<(u16, tod_core::records::WorkerId)>,
}

/// The worker makes at most one verb call per step for delivery `k0`. With `rests` it idles through the fault
/// phase.
fn lost_claim_worker(
    slot: u16,
    rests: bool,
    work: ExpectedWork,
    seen: Arc<Mutex<LostClaim>>,
) -> Box<dyn Role> {
    use tod_core::records::{Event, EventStatus, OperationState, TaskState};
    script(move |ctx| {
        if rests && ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        let snapshot = ctx.world().snapshot();
        if ctx.phase() == Phase::Liveness {
            let counts = (snapshot.tasks().count(), snapshot.waits().count());
            let first = &mut hold(&seen, "seen").first_liveness_step;
            first.get_or_insert((snapshot.at(), counts.0, counts.1));
        }
        let of_k0 = |event: &&Event| event.delivery_id.key().as_str() == "k0";
        let Some(event) = snapshot.events().find(of_k0).cloned() else {
            return Ok(Did::Idle);
        };
        let Some(task) = event.task else {
            return attempt(ctx, Attempt("bind", 0, 0), |ctx| {
                let bound = ctx.call(Verb::Bind(event.id), None, |kernel| kernel.bind(event.id));
                taken(bound.map(|_| ()))
            });
        };
        if ctx.lease().is_none() {
            let before = snapshot.task(task).map(|held| held.fencing_token);
            let did = crate::roles::claim(ctx, &work)?;
            let after = ctx.world().snapshot();
            let stored = after.task(task).expect("the bound task is stored");
            let mut seen = hold(&seen, "seen");
            if let Some(lease) = ctx.lease() {
                seen.leased
                    .push((slot, ctx.worker(), lease.token.get(), after.at()));
            } else if Some(stored.fencing_token) != before {
                let holder = stored
                    .lease_holder
                    .expect("a claimed task stores its holder");
                let expiry = stored
                    .lease_expires_at
                    .expect("a claimed task stores its expiry");
                seen.lost = Some((slot, holder, stored.fencing_token.get(), expiry));
            }
            return Ok(did);
        }
        if event.status == EventStatus::Pending {
            let step = Step::new(
                vec![event.id],
                Vec::new(),
                vec![send_request()],
                StepEnd::Continue,
            );
            return attempt(ctx, Attempt("step", 0, 0), |ctx| {
                let verb = crate::roles::step_verb(&step);
                let stepped = crate::roles::fenced(ctx, verb, |kernel, lease| {
                    kernel.commit_step(lease, step)
                });
                taken(stepped.expect("the slot holds a lease"))
            });
        }
        let intended = snapshot
            .operations()
            .find(|held| held.task == task && held.state == OperationState::Intended);
        if let Some(operation) = intended.map(|held| held.id) {
            return attempt(ctx, Attempt("dispatch", 0, 0), |ctx| {
                let verb = Verb::Dispatch(operation);
                let sent = crate::roles::fenced(ctx, verb, |kernel, lease| {
                    kernel.dispatch(lease, operation)
                });
                taken(sent.expect("the slot holds a lease").map(|_| ()))
            });
        }
        let did = crate::roles::finish(ctx, &work)?;
        let done = |held: &tod_core::records::Task| held.state == TaskState::Done;
        if ctx.world().snapshot().task(task).is_some_and(done) {
            let finished = &mut hold(&seen, "seen").finished;
            finished.get_or_insert((slot, ctx.worker()));
        }
        Ok(did)
    })
}

fn lost_claim_scenario() -> (Scenario, Arc<Mutex<LostClaim>>) {
    use tod_core::ports::record_store::Record;
    use tod_core::predicates::{PlannedTask, Row, RowKind};
    use tod_core::records::{DeliveryId, DeliveryKey};
    let key = DeliveryKey::new("k0").expect("a valid key");
    let row = Row::new(DeliveryId::new(source(0), key), RowKind::Effect(to(0)));
    let work = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
    let seen = Arc::new(Mutex::new(LostClaim::default()));
    let slots = vec![
        vec![
            pump(),
            lost_claim_worker(0, true, work.clone(), Arc::clone(&seen)),
        ],
        vec![
            pump(),
            lost_claim_worker(1, false, work.clone(), Arc::clone(&seen)),
        ],
    ];
    let held = |view: &crate::scenarios::View<'_>| {
        let store = view.world.host().record_store();
        let tasks = store.scan(RecordKind::Task).expect("a read");
        let holds = |row: &tod_core::ports::record_store::Versioned| match row.record() {
            Record::Task(task) => task.lease_holder.is_some(),
            _ => false,
        };
        tasks.iter().any(holds)
    };
    let mut pushes = one_arrival();
    pushes.extend((0..4).map(|at| Push {
        source: 1,
        ready: Box::new(held),
        content: Box::new(move |_| arrival(&format!("x{at}"))),
    }));
    let scenario = Scenario {
        expected: work,
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(slots, pushes)
    };
    (scenario, seen)
}

/// The liveness clock advances one millisecond past `expiry` because the lease remains live at `expiry`.
#[test]
fn a_lease_whose_claim_reply_was_lost_moves_the_liveness_clock_past_its_exact_expiry() {
    use crate::faults::{ANSWERED, KIND_MOVE};
    let seed = 2242;
    assert_eq!(crate::seed::cohort(seed), 2, "duplicate and delay");
    let (scenario, seen) = lost_claim_scenario();
    let report = run(scenario, CASE, seed, Oracle::On);
    passed(&report);
    let seen = hold(&seen, "seen");
    let (slot, holder, token, expiry) = seen.lost.expect("a claim applied with no lease returned");
    assert_eq!(slot, 1, "slot 0's worker rests through the fault phase");
    let records = report.trace.records();
    let apply_and_fail = (ANSWERED << 48) | 1;
    let granted = |d: &crate::report::Decision| {
        d.kind == KIND_GRANT && d.slot == 1 && d.value == apply_and_fail
    };
    assert!(records.iter().any(granted), "{}", report.line());
    let onto = |d: &crate::report::Decision| d.kind == KIND_MOVE && d.value == expiry.as_millis();
    assert!(
        records.iter().any(onto),
        "the fault plan moved the store clock onto the expiry: {}",
        report.line()
    );
    assert_eq!(
        seen.first_liveness_step,
        Some((expiry, 1, 0)),
        "the liveness phase starts at the expiry with one task and no wait"
    );
    assert_eq!(
        clock_moves(&report),
        [expiry.as_millis() + 1],
        "one move, one millisecond past the expiry: {}",
        report.line()
    );
    let [(claimer, worker, next, at)] = seen.leased[..] else {
        panic!("one claim returned a lease: {:?}", seen.leased);
    };
    assert_eq!(claimer, 0, "slot 0 runs first in the liveness round");
    assert_eq!(at, crate::roles::fixture::past(expiry));
    assert_ne!(worker, holder, "another worker takes the task");
    assert!(next > token, "the claim raises the fencing token");
    assert_eq!(
        seen.finished,
        Some((0, worker)),
        "the new holder finishes the task"
    );
    assert_eq!(report.premises.get("end_work"), Some(&1));
}

/// The search form of `a_lease_whose_claim_reply_was_lost_moves_the_liveness_clock_past_its_exact_expiry`.
/// The premise: slot 1's claim applied under an apply-and-fail grant and returned no lease, the fault plan
/// moved the store clock onto the stored expiry, and the liveness phase starts at that expiry with one task
/// and no wait.
#[test]
fn a_lease_whose_claim_reply_was_lost_moves_the_liveness_clock_past_its_exact_expiry_at_a_searched_seed()
 {
    use crate::faults::{ANSWERED, KIND_MOVE};
    const SEARCH_BOUND: u64 = 131_072;
    let observed = |seed: u64, oracle: Oracle| {
        let (scenario, seen) = lost_claim_scenario();
        let report = run(scenario, CASE, seed, oracle);
        let seen = std::mem::take(&mut *hold(&seen, "seen"));
        (report, seen)
    };
    let lost_onto_expiry = |seed: u64| {
        let (report, seen) = observed(seed, Oracle::Off);
        let (slot, _, _, expiry) = seen.lost?;
        let records = report.trace.records();
        let apply_and_fail = (ANSWERED << 48) | 1;
        let granted = |d: &crate::report::Decision| {
            d.kind == KIND_GRANT && d.slot == 1 && d.value == apply_and_fail
        };
        let onto =
            |d: &crate::report::Decision| d.kind == KIND_MOVE && d.value == expiry.as_millis();
        let reached = slot == 1
            && records.iter().any(granted)
            && records.iter().any(onto)
            && seen.first_liveness_step == Some((expiry, 1, 0));
        reached.then(|| report.digest())
    };
    let premise = "slot 1's claim applies under an apply-and-fail grant and returns no lease, the fault \
                   plan moves the store clock onto the stored expiry, and the liveness phase starts at \
                   that expiry with one task and no wait";
    let cohort = (0..SEARCH_BOUND).filter(|seed| crate::seed::cohort(*seed) == 2);
    let (seed, searched) = crate::search::first_seed(cohort, premise, lost_onto_expiry);
    let (report, seen) = observed(seed, Oracle::On);
    passed(&report);
    assert_eq!(
        report.digest(),
        searched,
        "seed {seed}: the searched run's schedule"
    );
    let (_, holder, token, expiry) = seen.lost.expect("the premise");
    assert_eq!(
        clock_moves(&report),
        [expiry.as_millis() + 1],
        "seed {seed}: one move, one millisecond past the expiry: {}",
        report.line()
    );
    let [(claimer, worker, next, at)] = seen.leased[..] else {
        panic!("seed {seed}: one claim returned a lease: {:?}", seen.leased);
    };
    assert_eq!(
        claimer, 0,
        "seed {seed}: slot 0 runs first in the liveness round"
    );
    assert_eq!(at, crate::roles::fixture::past(expiry), "seed {seed}");
    assert_ne!(worker, holder, "seed {seed}: another worker takes the task");
    assert!(
        next > token,
        "seed {seed}: the claim raises the fencing token"
    );
    assert_eq!(
        seen.finished,
        Some((0, worker)),
        "seed {seed}: the new holder finishes the task"
    );
    assert_eq!(report.premises.get("end_work"), Some(&1), "seed {seed}");
}

#[test]
fn the_liveness_clock_skips_a_finished_task_s_expiry_and_the_staleness_bounds() {
    let stored = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&stored);
    let mut finished = false;
    let finisher = holder(move |ctx, event, lease| {
        if finished {
            return None;
        }
        finished = true;
        let step = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
        let verb = crate::roles::step_verb(&step);
        let result = ctx.call(verb, Some(&lease), |kernel| {
            kernel.commit_step(&lease, step)
        });
        let store = ctx.world().host().record_store();
        let held = store.get(&tod_core::records::Key::Task(lease.task));
        if let Ok(Some(row)) = held
            && let tod_core::ports::record_store::Record::Task(task) = row.record()
        {
            *hold(&seen, "stored") = Some((task.state, task.lease_expires_at));
        }
        Some(taken(result))
    });
    let scenario = Scenario {
        decisions: Vec::new(),
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(vec![vec![pump(), finisher]], one_arrival())
    };
    let report = run(scenario, CASE, 0, Oracle::Off);
    passed(&report);
    let (state, expiry) = hold(&stored, "stored").expect("the task was finished");
    assert_eq!(state, tod_core::records::TaskState::Done);
    assert!(
        expiry.is_some_and(|at| at > super::STORE_START),
        "the finished task stores a later lease expiry"
    );
    assert_eq!(clock_moves(&report), Vec::<u64>::new(), "{}", report.line());
    assert_eq!(
        report.witnesses.get(witness::ROW_2),
        None,
        "the step's commit carries no wait and no intent"
    );
}

#[test]
fn a_role_step_that_fails_in_the_liveness_phase_ends_it_with_no_verdict() {
    let failing = script(|ctx| {
        if ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        Err(crate::report::Failure {
            id: FailureId::UnclassifiedError,
            detail: "the last slot's failure".to_owned(),
        })
    });
    let slots = vec![vec![pump()], vec![failing]];
    let report = run(scenario(slots, one_arrival()), CASE, 0, Oracle::On);
    let failure = report
        .failure
        .as_ref()
        .expect("the role step fails the run");
    assert_eq!(failure.id, FailureId::UnclassifiedError);
    assert!(
        report.premises.keys().all(|name| !name.starts_with("end_")),
        "no end condition runs after the failure: {:?}",
        report.premises
    );
}

#[test]
fn an_end_condition_fails_a_run_that_ends_below_its_bound() {
    let reports = [Oracle::On, Oracle::Off].map(|oracle| {
        let idle = script(|_| Ok(Did::Idle));
        run(scenario(vec![vec![idle]], one_arrival()), CASE, 0, oracle)
    });
    let failure = reports[0]
        .failure
        .as_ref()
        .expect("the end condition fails");
    assert_eq!(
        failure.id,
        FailureId::End {
            name: "end_intake".to_owned(),
            clauses: vec!["I1.e".to_owned()],
        },
        "{}",
        failure.detail
    );
    passed(&reports[1]);
}

/// One step of a slot as `witnessing` saw it: its worker, its phase, and in the liveness phase whether its
/// intake returned `Ok`.
type Witnessed = Arc<Mutex<Vec<(tod_core::records::WorkerId, Phase, bool)>>>;

/// Pumps, and records each fault-phase step's worker. In the liveness phase each worker first makes one intake
/// of source 1 and records it in `seen`.
fn witnessing(seen: Witnessed) -> Box<dyn Role> {
    let mut pump = pump();
    let mut done = Vec::new();
    script(move |ctx| {
        let worker = ctx.worker();
        if ctx.phase() == Phase::Fault {
            hold(&seen, "seen").push((worker, Phase::Fault, true));
            return pump.step(ctx);
        }
        if done.contains(&worker) {
            return pump.step(ctx);
        }
        done.push(worker);
        let polled = ctx.call(Verb::Intake(source(1)), None, |kernel| {
            kernel.intake(&source(1), 1)
        });
        hold(&seen, "seen").push((worker, Phase::Liveness, polled.is_ok()));
        taken(polled.map(|_| ())).map(|_| Did::Acted)
    })
}

/// The slot of the first refill at or after the fault plan's stop in `report`'s trace.
fn refilled_at_the_stop(report: &Report) -> Option<u16> {
    let records = report.trace.records();
    let stop = records.iter().position(|d| d.kind == KIND_STOP)?;
    let refill = records[stop..].iter().find(|d| d.kind == KIND_REFILL)?;
    Some(refill.slot)
}

#[test]
fn a_slot_crashed_at_the_fault_bound_is_refilled_at_the_stop_and_works_in_the_liveness_phase() {
    let busy = || {
        (0..110).map(|at| Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(move |_| arrival(&format!("k{at}"))),
        })
    };
    let case = |seed| {
        let seen: [Witnessed; 2] = [Arc::default(), Arc::default()];
        let slots = seen.iter().map(|seen| vec![witnessing(Arc::clone(seen))]);
        let report = run(
            scenario(slots.collect(), busy().collect()),
            CASE,
            seed,
            Oracle::On,
        );
        (report, seen.map(|seen| hold(&seen, "seen").clone()))
    };
    // Seed 93 is the first of seeds 0 to 3999 whose fault phase ends at its bound with a slot crashed.
    let seed = 93;
    let (report, seen) = case(seed);
    passed(&report);
    assert!(
        report.fault_calls >= super::FAULT_BOUND,
        "{}",
        report.line()
    );
    let slot =
        refilled_at_the_stop(&report).expect("seed 93 leaves a slot crashed at the fault bound");
    let steps = &seen[usize::from(slot)];
    let crashed = steps
        .iter()
        .rev()
        .find(|(_, phase, _)| *phase == Phase::Fault)
        .map(|(worker, ..)| *worker)
        .expect("the slot stepped in the fault phase");
    assert!(
        steps
            .iter()
            .any(|(worker, phase, ok)| *phase == Phase::Liveness && *ok && *worker != crashed),
        "seed {seed}: slot {slot}'s new worker completes a call in the liveness phase: {steps:?}"
    );
}

#[test]
fn one_arrival_on_each_of_two_sources_held_until_the_liveness_phase_passes_below_the_bound() {
    let pushes = (0..2)
        .map(|source| Push {
            source,
            ready: Box::new(|_| true),
            content: Box::new(move |_| arrival(&format!("k{source}"))),
        })
        .collect();
    let report = run(
        scenario(vec![vec![held_pump(2..=2)]], pushes),
        CASE,
        0,
        Oracle::On,
    );
    passed(&report);
    assert_eq!(
        report.liveness_calls, 28,
        "one lone intake of 14 port calls on each source"
    );
    assert_eq!(report.premises.get("end_intake"), Some(&2));
}

#[test]
fn a_role_after_one_that_idles_at_the_bound_is_not_entered() {
    let (hooks, cell) = run_handle();
    let entered = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&entered);
    let calling = script(move |ctx| {
        if ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        let run = hold(&cell, "run").upgrade().unwrap();
        let ports = wrappers(&cell, ctx, SlotId(0));
        let key = tod_core::records::Key::SourceCursor(source(1));
        for _ in 0..run.liveness_bound() {
            ports.record_store.get(&key).expect("read within the bound");
        }
        assert_eq!(run.spent(), run.liveness_bound());
        assert!(!ctx.is_dead() && !run.failed());
        Ok(Did::Idle)
    });
    let sibling = script(move |ctx| {
        if ctx.phase() == Phase::Liveness {
            seen.store(true, Ordering::Relaxed);
        }
        Ok(Did::Idle)
    });
    let (report, _) = execute(
        scenario(vec![vec![calling, sibling]], arrivals(2)),
        CASE,
        0,
        Oracle::On,
        hooks,
    );
    let failure = report.failure.as_ref().expect("the bound fails the run");
    assert_eq!(failure.id, FailureId::LivenessBound, "{}", failure.detail);
    assert_eq!(report.liveness_calls, 24);
    assert!(
        !entered.load(Ordering::Relaxed),
        "the sibling role is not entered"
    );
}

#[test]
fn a_push_by_a_later_slot_with_no_commit_starts_another_round() {
    let mut pushed = false;
    let direct = script(move |ctx| {
        if ctx.phase() == Phase::Fault || pushed {
            return Ok(Did::Idle);
        }
        pushed = true;
        ctx.world().push(0, arrival("direct"));
        Ok(Did::Acted)
    });
    let report = run(
        scenario(vec![vec![pump()], vec![direct]], Vec::new()),
        CASE,
        0,
        Oracle::On,
    );
    passed(&report);
    assert_eq!(
        report.premises.get("end_intake"),
        Some(&1),
        "the earlier slot stores the push"
    );
}

#[test]
fn an_arrival_that_the_last_idle_step_readies_is_pushed_by_the_closing_sweep() {
    let ready = Arc::new(AtomicBool::new(false));
    let opened = Arc::clone(&ready);
    let opener = script(move |ctx| {
        if ctx.phase() == Phase::Liveness {
            opened.store(true, Ordering::Relaxed);
        }
        Ok(Did::Idle)
    });
    let pushes = vec![Push {
        source: 0,
        ready: Box::new(move |view| view.in_flight.is_empty() && ready.load(Ordering::Relaxed)),
        content: Box::new(|_| arrival("closing")),
    }];
    let report = run(
        scenario(vec![vec![pump()], vec![opener]], pushes),
        CASE,
        0,
        Oracle::On,
    );
    passed(&report);
    assert_eq!(report.premises.get("end_intake"), Some(&1));
    let records = report.trace.records();
    let stop = records.iter().position(|d| d.kind == KIND_STOP);
    let push = records
        .iter()
        .position(|d| d.kind == KIND_PUSH && d.value == 0);
    assert!(
        stop.is_some() && push > stop,
        "the push falls in the liveness phase"
    );
}

/// Acts with no port call for `silent` liveness steps, then probes source 1 once and idles; in the fault phase
/// it idles. `probed` records whether the probe answered.
fn silent_then_probe(silent: u32, probed: Arc<AtomicBool>) -> Box<dyn Role> {
    let mut steps = 0_u32;
    script(move |ctx| {
        if ctx.phase() == Phase::Fault || steps > silent {
            return Ok(Did::Idle);
        }
        steps += 1;
        if steps <= silent {
            return Ok(Did::Acted);
        }
        let answered = ctx.probe(&source(1));
        probed.store(answered.is_ok(), Ordering::Relaxed);
        Ok(Did::Idle)
    })
}

#[test]
fn a_step_that_reaches_the_bound_and_idles_fails_with_liveness_bound() {
    let probed = Arc::new(AtomicBool::new(false));
    let control = run(
        scenario(
            vec![vec![silent_then_probe(0, Arc::clone(&probed))]],
            Vec::new(),
        ),
        CASE,
        0,
        Oracle::Off,
    );
    passed(&control);
    assert!(probed.load(Ordering::Relaxed));
    let probe = control.liveness_calls;
    assert!(probe > 0 && probe < 24, "a probe's port calls: {probe}");
    for oracle in [Oracle::On, Oracle::Off] {
        let probed = Arc::new(AtomicBool::new(false));
        let role = silent_then_probe(24 - probe, Arc::clone(&probed));
        let report = run(scenario(vec![vec![role]], Vec::new()), CASE, 0, oracle);
        let failure = report.failure.as_ref().expect("the bound fails the run");
        assert_eq!(
            failure.id,
            FailureId::LivenessBound,
            "{oracle:?}: {}",
            failure.detail
        );
        assert!(
            probed.load(Ordering::Relaxed),
            "the last call within the bound answered"
        );
        assert_eq!(report.liveness_calls, probe, "no call past the bound");
    }
}

#[test]
fn a_role_behind_one_that_idles_on_a_live_slot_at_the_bound_is_not_entered() {
    let probed = Arc::new(AtomicBool::new(false));
    let scenario_of = |probed: &Arc<AtomicBool>| {
        scenario(
            vec![vec![silent_then_probe(0, Arc::clone(probed))]],
            Vec::new(),
        )
    };
    let probe = run(scenario_of(&probed), CASE, 0, Oracle::Off).liveness_calls;
    assert!(probe > 0 && probe < 24, "a probe's port calls: {probe}");
    let probed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(AtomicBool::new(false));
    let (answered, seen) = (Arc::clone(&probed), Arc::clone(&entered));
    let sibling = script(move |ctx| {
        if answered.load(Ordering::Relaxed) {
            assert!(!ctx.is_dead(), "the probe's last call was within the bound");
            seen.store(true, Ordering::Relaxed);
        }
        Ok(Did::Idle)
    });
    let mut silent = 24 - probe;
    let acting = script(move |ctx| {
        if ctx.phase() == Phase::Fault || silent == 0 {
            return Ok(Did::Idle);
        }
        silent -= 1;
        Ok(Did::Acted)
    });
    let mut scenario = scenario_of(&probed);
    scenario.slots[0].push(sibling);
    scenario.slots.insert(0, vec![acting]);
    let report = run(scenario, CASE, 0, Oracle::On);
    let failure = report.failure.as_ref().expect("the bound fails the run");
    assert_eq!(failure.id, FailureId::LivenessBound, "{}", failure.detail);
    assert!(probed.load(Ordering::Relaxed), "the probe answered");
    assert!(
        !entered.load(Ordering::Relaxed),
        "the role behind the probing role is not entered"
    );
}

#[test]
fn the_liveness_clock_skips_a_cancelled_task_s_expiry() {
    let stored = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&stored);
    let mut cancelled = false;
    let canceller = holder(move |ctx, _, lease| {
        if cancelled {
            return None;
        }
        cancelled = true;
        let verb = Verb::CancelTask(lease.task);
        let result = ctx.call(verb, None, |kernel| kernel.cancel_task(lease.task));
        let store = ctx.world().host().record_store();
        let held = store.get(&tod_core::records::Key::Task(lease.task));
        if let Ok(Some(row)) = held
            && let tod_core::ports::record_store::Record::Task(task) = row.record()
        {
            *hold(&seen, "stored") = Some((task.state, task.lease_expires_at));
        }
        Some(taken(result))
    });
    let scenario = Scenario {
        decisions: Vec::new(),
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(vec![vec![pump(), canceller]], one_arrival())
    };
    let report = run(scenario, CASE, 0, Oracle::Off);
    passed(&report);
    let (state, expiry) = hold(&stored, "stored").expect("the task was cancelled");
    assert_eq!(state, tod_core::records::TaskState::Cancelled);
    assert!(
        expiry.is_some_and(|at| at > super::STORE_START),
        "the cancelled task stores a later lease expiry"
    );
    assert_eq!(clock_moves(&report), Vec::<u64>::new(), "{}", report.line());
}

type Forged = Arc<
    Mutex<
        Option<(
            tod_core::records::FencingToken,
            Option<tod_core::records::Timestamp>,
        )>,
    >,
>;

type Watch = Arc<
    Mutex<
        Option<(
            Arc<tod_core::ports::record_store::InMemoryRecordStore>,
            tod_core::records::TaskId,
        )>,
    >,
>;

fn planted(count: u32, forged: &Forged, done: &Arc<Mutex<bool>>, watch: &Watch) -> Box<dyn Role> {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::Key;
    let (forged, done, watch) = (Arc::clone(forged), Arc::clone(done), Arc::clone(watch));
    let mut finished = false;
    holder(move |ctx, event, lease| {
        let first = *hold(&forged, "forged");
        match first {
            None => {
                let store = ctx.world().host().record_store();
                let row = store.get(&Key::Task(lease.task)).unwrap().unwrap();
                let Record::Task(mut task) = row.record().clone() else {
                    panic!("a task under the task's key");
                };
                task.grants_since_step = count;
                *hold(&forged, "forged") = Some((lease.token, task.lease_expires_at));
                let put =
                    Transaction::new().put(Record::Task(task), Expect::Version(row.version()));
                store.commit(put).expect("the count's put");
                *hold(&watch, "watch") = Some((Arc::new(store.worker()), lease.task));
                Some(Ok(None))
            }
            Some((token, _)) if token == lease.token => None,
            Some(_) if std::mem::replace(&mut finished, true) => None,
            Some(_) => {
                let step = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
                let verb = crate::roles::step_verb(&step);
                let result = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.commit_step(&lease, step)
                });
                *hold(&done, "done") = result.is_ok();
                Some(taken(result))
            }
        }
    })
}

fn resting_scenario(count: u32, forged: &Forged, done: &Arc<Mutex<bool>>) -> Scenario {
    planted_scenario(count, forged, done, &Watch::default())
}

fn planted_scenario(
    count: u32,
    forged: &Forged,
    done: &Arc<Mutex<bool>>,
    watch: &Watch,
) -> Scenario {
    let slots = vec![
        vec![pump(), planted(count, forged, done, watch)],
        vec![planted(count, forged, done, watch)],
    ];
    Scenario {
        decisions: Vec::new(),
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(slots, one_arrival())
    }
}

#[test]
fn the_liveness_clock_moves_past_the_rest_of_a_task_at_the_restart_bound() {
    use tod_core::verbs::LEASE_TERM_MS;
    for (count, rest) in [(7, 0), (8, 10 * LEASE_TERM_MS), (10, 20 * LEASE_TERM_MS)] {
        let (forged, done): (Forged, _) = (Arc::default(), Arc::default());
        let scenario = resting_scenario(count, &forged, &done);
        let report = run(scenario, CASE, 0, Oracle::Off);
        passed(&report);
        let (_, expiry) = hold(&forged, "forged").expect("the first grant");
        let past = expiry.expect("the first grant's expiry").as_millis() + rest + 1;
        assert_eq!(
            clock_moves(&report),
            [past],
            "count {count}: {}",
            report.line()
        );
        assert!(
            *hold(&done, "done"),
            "count {count}: the other worker finishes the task"
        );
    }
}

#[test]
fn the_fault_phase_hands_the_plan_the_rest_s_end_of_a_task_at_the_restart_bound() {
    use tod_core::ports::record_store::Record;
    use tod_core::records::{Key, TaskState, Timestamp};
    use tod_core::verbs::LEASE_TERM_MS;
    type Seen = (u32, Option<Timestamp>, TaskState, Vec<u64>);
    const AT_THE_BOUND: u64 = 450;
    let legs = [(7, 0), (8, 10 * LEASE_TERM_MS), (10, 20 * LEASE_TERM_MS)];
    for (count, rest) in legs {
        let leg = format!("count {count}");
        let mut judged = 0;
        let walked = (2..).step_by(64).filter(|&seed| seed != AT_THE_BOUND);
        for seed in walked.take(16) {
            assert_eq!(crate::seed::cohort(seed), 2, "a cohort with delay");
            let (forged, done): (Forged, _) = (Arc::default(), Arc::default());
            let watch = Watch::default();
            let log: Arc<Mutex<Vec<Seen>>> = Arc::default();
            let (asked, watched) = (Arc::clone(&log), Arc::clone(&watch));
            let every: Arc<Mutex<Vec<Vec<u64>>>> = Arc::default();
            let handed = Arc::clone(&every);
            let hooks = Hooks {
                instants: Some(Box::new(move |instants| {
                    let list = instants.iter().map(|at| at.as_millis()).collect();
                    hold(&handed, "every list").push(list);
                    let planted = hold(&watched, "watch").clone();
                    let Some((store, task)) = planted else { return };
                    let row = store.get(&Key::Task(task)).unwrap().unwrap();
                    let Record::Task(row) = row.into_record() else {
                        panic!("a task under the task's key");
                    };
                    let instants = instants.iter().map(|at| at.as_millis()).collect();
                    let seen = (
                        row.grants_since_step,
                        row.lease_expires_at,
                        row.state,
                        instants,
                    );
                    hold(&asked, "log").push(seen);
                })),
                ..Hooks::default()
            };
            let scenario = planted_scenario(count, &forged, &done, &watch);
            let (report, _) = execute(scenario, CASE, seed, Oracle::Off, hooks);
            let failure = report.failure_text().unwrap_or_default();
            assert_eq!(report.failure, None, "{leg}, seed {seed}: {failure}");
            let (_, expiry) = hold(&forged, "forged").expect("the forge");
            let expiry = expiry.expect("the first grant's expiry");
            let state = TaskState::Running;
            let stands = |seen: &&Seen| (seen.0, seen.1, seen.2) == (count, Some(expiry), state);
            let (expiry, end) = (expiry.as_millis(), expiry.as_millis() + rest);
            for (_, _, _, instants) in hold(&log, "log").iter().filter(stands) {
                judged += 1;
                let what = "a list handed while the forged row stands";
                assert!(instants.contains(&end), "{leg}, seed {seed}: {what}");
                let bare = instants.contains(&expiry);
                let instead = "the rest's end stands in place of the expiry";
                assert!(rest == 0 || !bare, "{leg}, seed {seed}: {instead}");
            }
            let holds_end = |instants: &&Vec<u64>| instants.contains(&end);
            for instants in hold(&every, "every list").iter().filter(holds_end) {
                let what = "the rest's end stands in place of the expiry";
                let bare = instants.contains(&expiry);
                assert!(rest == 0 || !bare, "count {count}, seed {seed}: {what}");
            }
        }
        let what = "some call of the fault phase hands the plan its instants over the forged row";
        assert!(judged > 0, "{leg}: {what}");

        assert_eq!(crate::seed::cohort(AT_THE_BOUND), 2, "a cohort with delay");
        let (forged, done): (Forged, _) = (Arc::default(), Arc::default());
        let scenario = planted_scenario(count, &forged, &done, &Watch::default());
        let (report, _) = execute(scenario, CASE, AT_THE_BOUND, Oracle::Off, Hooks::default());
        let failure = report.failure.as_ref().expect("the lap ends at the bound");
        let print = (failure.id.clone(), failure.detail.as_str());
        let bound = "the liveness phase reached its bound of 24 port calls, where a role step that acted \
                     with no port call counts one; the round in progress changed a record version: yes; \
                     the last completed round changed a record version: no";
        assert_eq!(print, (FailureId::LivenessBound, bound), "{leg}");
        assert_eq!(report.liveness_calls, 23, "{leg}");
    }
}

#[test]
fn the_store_clock_s_reach_ends_where_a_skewed_slot_clock_leaves_the_id_range() {
    let last = (1_u64 << 48) - 1;
    let ahead = 1 + crate::faults::MAX_CLOCK_OFFSET_MS;
    let at = tod_core::records::Timestamp::from_millis;
    let skew = i128::from(crate::faults::MAX_CLOCK_OFFSET_MS);
    assert!(super::reachable_past(at(last - ahead), skew));
    assert!(!super::reachable_past(at(last - ahead + 1), skew));
    assert!(!super::reachable_past(at(u64::MAX), skew));
}

/// The run fails with `liveness-bound` after 1,200 fault-phase port calls. The kernel's intake loop commits
/// source 1's cursor once per six port calls. Each direct call attempts a cursor commit through slot 0's wrapped
/// store, including the first call past the cap. The cursor's version increases by one for each commit within
/// the 1,200-call cap.
#[test]
fn a_verb_that_keeps_calling_a_port_ends_the_run_at_its_cap() {
    use tod_core::ports::record_store::{Expect, Transaction};
    use tod_core::records::Key;
    for (direct, oracle) in [
        (false, Oracle::On),
        (false, Oracle::Off),
        (true, Oracle::On),
        (true, Oracle::Off),
    ] {
        let (hooks, cell) = run_handle();
        let world = Arc::new(Mutex::new(None));
        let kept = Arc::clone(&world);
        let calling = script(move |ctx| {
            let run = hold(&cell, "the run's handle").upgrade();
            let run = run.expect("the run stands while its step runs");
            *hold(&kept, "world") = Some(Arc::clone(&run.world));
            drop(run);
            let ports = direct.then(|| wrappers(&cell, ctx, SlotId(0)));
            let key = Key::SourceCursor(source(1));
            let store = ctx.world().host().record_store();
            let row = store.get(&key).expect("a read").expect("the cursor");
            let (cursor, mut at) = (row.record().clone(), row.version());
            let polled = ctx.call(Verb::Intake(source(1)), None, |kernel| {
                let Some(ports) = ports else {
                    for _ in 0..10_000 {
                        let _ = kernel.intake(&source(1), 1);
                    }
                    return Ok(());
                };
                for _ in 0..10_000 {
                    let put = Transaction::new().put(cursor.clone(), Expect::Version(at));
                    if ports.record_store.commit(put).is_ok() {
                        at += 1;
                    }
                }
                Ok(())
            });
            taken(polled).map(|_| Did::Acted)
        });
        let setup = scenario(vec![vec![calling]], arrivals(2));
        let (report, _) = execute(setup, CASE, 0, oracle, hooks);
        let failure = report.failure.as_ref().expect("the cap fails the run");
        assert_eq!(failure.id, FailureId::LivenessBound, "{}", failure.detail);
        assert!(
            failure.detail.contains("cap of 1200 port calls"),
            "{}",
            failure.detail
        );
        let calls = report.fault_calls + report.liveness_calls;
        assert_eq!(calls, crate::liveness::RUN_BOUND, "{}", report.line());
        assert_eq!(
            report.liveness_calls, 0,
            "the cap ends the fault phase's verb"
        );
        // The cursor starts at version 1.
        let commits = if direct { calls } else { calls / 6 };
        let world = hold(&world, "world").take().expect("the verb ran");
        let row = world
            .host()
            .record_store()
            .get(&Key::SourceCursor(source(1)));
        assert_eq!(
            row.expect("a read").map(|row| row.version()),
            Some(u64::from(commits) + 1),
            "direct {direct}, {oracle:?}: the store applied the commits of the calls under the cap"
        );
    }
}

#[test]
fn a_scenario_s_decisions_lead_the_trace_and_enter_the_digest() {
    let planned = |decisions: Vec<(u16, u64)>| Scenario {
        decisions,
        ..pumps(2)
    };
    let one = run(planned(vec![(0x0410, 7), (0x0411, 9)]), CASE, 3, Oracle::On);
    passed(&one);
    let head: Vec<(u16, u16, u64)> = one.trace.records()[..2]
        .iter()
        .map(|d| (d.kind, d.slot, d.value))
        .collect();
    let whole = crate::report::Decision::NO_SLOT;
    assert_eq!(head, [(0x0410, whole, 7), (0x0411, whole, 9)]);
    let other = run(planned(vec![(0x0410, 7), (0x0411, 8)]), CASE, 3, Oracle::On);
    assert_ne!(one.digest(), other.digest(), "one changed value");
    let none = run(planned(Vec::new()), CASE, 3, Oracle::On);
    assert_eq!(
        none.trace.records(),
        &one.trace.records()[2..],
        "the rest of the trace is the run's own"
    );
}

#[test]
fn a_run_that_ends_with_an_arrival_held_fails_as_arrival_held_with_either_oracle() {
    for oracle in [Oracle::On, Oracle::Off] {
        let mut pushes = arrivals(4);
        pushes.push(Push {
            source: 0,
            ready: Box::new(|_| false),
            content: Box::new(|_| arrival("never")),
        });
        let report = run(scenario(vec![vec![pump()]], pushes), CASE, 0, oracle);
        let failure = report.failure.expect("the held arrival fails the run");
        assert_eq!(failure.id, FailureId::ArrivalHeld, "{oracle:?}");
        assert!(
            failure.detail.contains("ordinals [4]"),
            "{}",
            failure.detail
        );
        let ends = failure.detail.contains("\nend conditions: ");
        assert_eq!(ends, oracle == Oracle::On, "{}", failure.detail);
    }
}

/// `keys` on source 0, each ready once the store holds `after[i]` events, for one pump slot with the batch
/// `batch`, at seed 0, which enables no word, so the fault plan lands no fault; `grant` stands in for the plan's
/// grant at the calls it names.
fn pumped(
    keys: &[String],
    after: &[usize],
    batch: std::ops::RangeInclusive<usize>,
    grant: Option<super::TestForce>,
) -> Report {
    let pushes = keys
        .iter()
        .zip(after)
        .map(|(key, &after)| {
            let key = key.clone();
            Push {
                source: 0,
                ready: Box::new(move |view| events(view) >= after),
                content: Box::new(move |_| arrival(&key)),
            }
        })
        .collect();
    let pump: Box<dyn Role> = Box::new(Pump {
        batch,
        hold: Box::new(|_| false),
    });
    let hooks = Hooks {
        forced: grant,
        ..Hooks::default()
    };
    let (report, _) = execute(
        scenario(vec![vec![pump]], pushes),
        CASE,
        0,
        Oracle::On,
        hooks,
    );
    passed(&report);
    report
}

fn one_pump(keys: &[String], batch: std::ops::RangeInclusive<usize>) -> Report {
    pumped(keys, &vec![0; keys.len()], batch, None)
}

fn counted(report: &Report, name: &str) -> u64 {
    report.witnesses.get(name).copied().unwrap_or(0)
}

fn keys(count: usize) -> Vec<String> {
    (0..count).map(|at| format!("k{at}")).collect()
}

/// `grant` at the `nth` call of `method`, counted from 0 over the run's calls of that method.
fn at_nth(method: Method, nth: usize, grant: crate::ports::Grant) -> Option<super::TestForce> {
    let seen = std::sync::atomic::AtomicUsize::new(0);
    Some(Box::new(move |_, call: &Call| {
        if call.method != method {
            return None;
        }
        let at = seen.fetch_add(1, Ordering::Relaxed);
        (at == nth).then_some(grant)
    }))
}

/// `workload.split_read` counts an intake whose second chunk moved the cursor after a first chunk of the
/// commit bound taken from a larger backlog, and nothing where the backlog at the first read held the bound
/// alone, or the first chunk took less.
#[test]
fn split_read_counts_a_second_chunk_behind_one_cut_at_the_commit_bound() {
    use super::witness::SPLIT_READ;
    use tod_core::ports::intake::COMMIT_BOUND;

    let wide = COMMIT_BOUND + 1;
    let report = one_pump(&keys(wide), wide..=wide);
    assert_eq!(counted(&report, SPLIT_READ), 1, "{}", report.line());
    let report = one_pump(&keys(COMMIT_BOUND), wide..=wide);
    assert_eq!(
        counted(&report, SPLIT_READ),
        0,
        "a bound's read, then an empty one"
    );
    let report = one_pump(&keys(wide), COMMIT_BOUND..=COMMIT_BOUND);
    assert_eq!(
        counted(&report, SPLIT_READ),
        0,
        "two intakes of one chunk each"
    );
    let mut after = vec![0; COMMIT_BOUND];
    after.push(COMMIT_BOUND);
    let report = pumped(&keys(wide), &after, wide..=wide, None);
    assert_eq!(
        counted(&report, SPLIT_READ),
        0,
        "the last delivery came after the first chunk"
    );
    let mut after = vec![0; 27];
    after.extend([27; 9]);
    let report = pumped(&keys(36), &after, 36..=36, None);
    assert_eq!(
        counted(&report, SPLIT_READ),
        0,
        "27, then 9 inside one intake"
    );
    let picks = report
        .trace
        .records()
        .iter()
        .filter(|record| record.kind == crate::roles::intake::PUMP);
    assert_eq!(picks.count(), 1, "one intake took both chunks");
}

/// The backlog behind a read is its own source's. With five deliveries on the peer source: a first chunk that
/// takes all `COMMIT_BOUND` deliveries of source 0 counts no `workload.split_read` where one more lands inside
/// the verb, and a first chunk cut out of `COMMIT_BOUND + 1` counts one.
#[test]
fn split_read_reads_the_backlog_of_its_own_source() {
    use super::witness::SPLIT_READ;
    use tod_core::ports::intake::COMMIT_BOUND;

    let wide = COMMIT_BOUND + 1;
    let two_sources = |at_once: usize, late: bool| {
        let free = |source, key: String| Push {
            source,
            ready: Box::new(|_| true),
            content: Box::new(move |_| arrival(&key)),
        };
        let mut pushes: Vec<Push> = keys(at_once).into_iter().map(|key| free(0, key)).collect();
        pushes.extend((0..5).map(|at| free(1, format!("p{at}"))));
        if late {
            pushes.push(Push {
                source: 0,
                ready: Box::new(move |view| {
                    let cursor = crate::roles::intake::cursor(view.world, &source(0));
                    let stored = cursor.map_or(0, |cursor| cursor.position.get());
                    usize::try_from(stored).is_ok_and(|stored| stored >= at_once)
                }),
                content: Box::new(|_| arrival("late")),
            });
        }
        let pump: Box<dyn Role> = Box::new(Pump {
            batch: wide..=wide,
            hold: Box::new(|_| false),
        });
        let report = run(scenario(vec![vec![pump]], pushes), CASE, 0, Oracle::On);
        passed(&report);
        report
    };
    let report = two_sources(COMMIT_BOUND, true);
    assert_eq!(counted(&report, SPLIT_READ), 0, "{}", report.line());
    let picks = report
        .trace
        .records()
        .iter()
        .filter(|record| record.kind == crate::roles::intake::PUMP);
    assert_eq!(
        picks.count(),
        2,
        "one intake of each source: the late delivery landed inside the verb"
    );
    let report = two_sources(wide, false);
    assert_eq!(counted(&report, SPLIT_READ), 1, "{}", report.line());
}

/// A read whose deliveries repeat a key among themselves counts `REPEAT_INSIDE`, one that meets a key a push
/// ahead of it holds counts `REPEAT_ACROSS`; both land `duplicate`, from the applied commit. Distinct deliveries
/// count and land neither.
#[test]
fn a_commit_that_consumed_a_repeat_counts_its_form_and_lands_duplicate() {
    use super::witness::{REPEAT_ACROSS, REPEAT_INSIDE};
    use crate::report::Word;

    let list = |list: &[&str]| list.iter().map(|&key| key.to_owned()).collect::<Vec<_>>();
    let report = one_pump(&list(&["k0", "k0", "k1"]), 3..=3);
    assert_eq!(counted(&report, REPEAT_INSIDE), 1, "{}", report.line());
    assert_eq!(counted(&report, REPEAT_ACROSS), 0);
    assert!(report.words.contains(&Word::Duplicate));
    let report = pumped(&list(&["k0", "k1", "k0"]), &[0, 0, 2], 2..=2, None);
    assert_eq!(counted(&report, REPEAT_INSIDE), 0, "{}", report.line());
    assert_eq!(counted(&report, REPEAT_ACROSS), 1);
    assert!(report.words.contains(&Word::Duplicate));
    let report = one_pump(&list(&["k0", "k1", "k2"]), 3..=3);
    assert_eq!(
        counted(&report, REPEAT_INSIDE) + counted(&report, REPEAT_ACROSS),
        0
    );
    assert!(!report.words.contains(&Word::Duplicate));
}

/// The repeat and the split count at the applied commit, so a refused `ack` behind it, and the recovery after,
/// take nothing back.
#[test]
fn a_refused_ack_behind_the_commit_keeps_its_repeat_and_its_split() {
    use super::witness::{ACK_AGAIN, FAILED_ACK, REPEAT_INSIDE, SPLIT_READ};
    use crate::ports::Grant;
    use crate::report::Word;
    use tod_core::ports::intake::COMMIT_BOUND;

    let list = ["k0", "k0", "k1"].map(str::to_owned);
    let report = pumped(
        &list,
        &[0; 3],
        3..=3,
        at_nth(Method::Ack, 0, Grant::FailBefore),
    );
    assert_eq!(counted(&report, FAILED_ACK), 1, "{}", report.line());
    assert_eq!(counted(&report, REPEAT_INSIDE), 1);
    assert!(report.words.contains(&Word::Duplicate));
    let wide = COMMIT_BOUND + 1;
    let report = pumped(
        &keys(wide),
        &vec![0; wide],
        wide..=wide,
        at_nth(Method::Ack, 1, Grant::FailBefore),
    );
    assert_eq!(counted(&report, FAILED_ACK), 1, "{}", report.line());
    assert_eq!(counted(&report, SPLIT_READ), 1);
    assert_eq!(
        counted(&report, ACK_AGAIN),
        1,
        "the empty retry acknowledges the lost 31"
    );
}

/// `grants` stand in for the fault plan's grant at the `nth` call of each method, counted from 0 over the run's
/// calls of that method.
fn scripted(grants: Vec<(Method, usize, crate::ports::Grant)>) -> Option<super::TestForce> {
    let seen = Mutex::new(BTreeMap::<String, usize>::new());
    Some(Box::new(move |_, call: &Call| {
        let mut seen = hold(&seen, "seen");
        let count = seen.entry(format!("{:?}", call.method)).or_insert(0);
        let at = *count;
        *count += 1;
        grants
            .iter()
            .find(|(method, nth, _)| *method == call.method && *nth == at)
            .map(|(_, _, grant)| *grant)
    }))
}

/// Through the engine's own hooks: an acknowledgement lost by a refused `ack` or by a commit applied and
/// reported unavailable counts once where the empty retry makes it again; a retry that consumes new deliveries,
/// and a failure-record commit reported unavailable, count nothing.
#[test]
fn ack_again_counts_a_lost_acknowledgement_made_again_by_the_empty_retry_alone() {
    use super::witness::{ACK_AGAIN, APPLIED_UNAVAILABLE, FAILED_ACK, FAILED_SOURCE_READ};
    use crate::ports::Grant;

    let refused = pumped(
        &keys(3),
        &[0; 3],
        3..=3,
        scripted(vec![(Method::Ack, 0, Grant::FailBefore)]),
    );
    assert_eq!(counted(&refused, FAILED_ACK), 1, "{}", refused.line());
    assert_eq!(counted(&refused, ACK_AGAIN), 1);
    let unavailable = pumped(
        &keys(3),
        &[0; 3],
        3..=3,
        scripted(vec![(Method::Commit, 0, Grant::ApplyAndFail)]),
    );
    assert_eq!(
        counted(&unavailable, APPLIED_UNAVAILABLE),
        1,
        "{}",
        unavailable.line()
    );
    assert_eq!(counted(&unavailable, ACK_AGAIN), 1);
    let consuming = pumped(
        &keys(3),
        &[0, 0, 2],
        2..=2,
        scripted(vec![(Method::Ack, 0, Grant::FailBefore)]),
    );
    assert_eq!(counted(&consuming, FAILED_ACK), 1, "{}", consuming.line());
    assert_eq!(
        counted(&consuming, ACK_AGAIN),
        0,
        "the retry consumed a new delivery"
    );
    let failure_record = pumped(
        &keys(3),
        &[0; 3],
        3..=3,
        scripted(vec![
            (Method::Read, 0, Grant::FailBefore),
            (Method::Commit, 0, Grant::ApplyAndFail),
        ]),
    );
    assert_eq!(
        counted(&failure_record, FAILED_SOURCE_READ),
        1,
        "{}",
        failure_record.line()
    );
    assert_eq!(counted(&failure_record, APPLIED_UNAVAILABLE), 1);
    assert_eq!(
        counted(&failure_record, ACK_AGAIN),
        0,
        "a failure record owes no ack"
    );
}

/// When the `grant` hook returns `Some`, its grant overrides the fault plan's grant for that call. The second
/// pump slot rests while `rest` holds.
fn two_pumps(grant: Option<super::TestForce>, rest: impl Fn() -> bool + Send + 'static) -> Report {
    let pushes = keys(3)
        .into_iter()
        .map(|key| Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(move |_| arrival(&key)),
        })
        .collect();
    let first: Box<dyn Role> = Box::new(Pump {
        batch: 3..=3,
        hold: Box::new(|_| false),
    });
    let second: Box<dyn Role> = Box::new(Pump {
        batch: 3..=3,
        hold: Box::new(move |_| rest()),
    });
    let hooks = Hooks {
        forced: grant,
        ..Hooks::default()
    };
    let slots = vec![vec![first], vec![second]];
    let (report, _) = execute(scenario(slots, pushes), CASE, 0, Oracle::On, hooks);
    passed(&report);
    report
}

/// `fault.crash_before_ack` counts a crash at the `ack` behind an applied `intake` commit. A crash at another
/// call behind an applied commit, here the slot's first call after the commit of a failure record, counts
/// `fault.crash_after_commit` alone.
#[test]
fn crash_before_ack_counts_a_crash_at_the_ack_behind_an_intake_commit_alone() {
    use super::witness::{
        ACK_AGAIN, CRASH_AFTER_COMMIT, CRASH_BEFORE_ACK, FAILED_ACK, FAILED_SOURCE_READ,
    };
    use crate::ports::Grant;

    let at_the_ack = two_pumps(scripted(vec![(Method::Ack, 0, Grant::Crash)]), || false);
    assert_eq!(
        counted(&at_the_ack, CRASH_AFTER_COMMIT),
        1,
        "{}",
        at_the_ack.line()
    );
    assert_eq!(counted(&at_the_ack, CRASH_BEFORE_ACK), 1);
    assert_eq!(
        counted(&at_the_ack, ACK_AGAIN),
        1,
        "the other pump acknowledges the position the crash cut"
    );

    let failed = AtomicBool::new(false);
    let crashed = Arc::new(AtomicBool::new(false));
    let alive = Arc::clone(&crashed);
    let last = Mutex::new(BTreeMap::<SlotId, Method>::new());
    let grant: super::TestForce = Box::new(move |slot, call: &Call| {
        let before = hold(&last, "last").insert(slot, call.method);
        if call.method == Method::Read && !failed.swap(true, Ordering::Relaxed) {
            return Some(Grant::FailBefore);
        }
        let behind_commit = before == Some(Method::Commit) && call.method != Method::Ack;
        (behind_commit && !crashed.swap(true, Ordering::Relaxed)).then_some(Grant::Crash)
    });
    let behind_a_failure_record = two_pumps(Some(grant), move || !alive.load(Ordering::Relaxed));
    let line = behind_a_failure_record.line();
    assert_eq!(
        counted(&behind_a_failure_record, FAILED_SOURCE_READ),
        1,
        "{line}"
    );
    assert_eq!(
        counted(&behind_a_failure_record, CRASH_AFTER_COMMIT),
        1,
        "{line}"
    );
    assert_eq!(
        counted(&behind_a_failure_record, CRASH_BEFORE_ACK),
        0,
        "the crashed call is no ack: {line}"
    );

    let repeated = two_pumps(
        scripted(vec![
            (Method::Ack, 0, Grant::FailBefore),
            (Method::Ack, 1, Grant::Crash),
        ]),
        || false,
    );
    let line = repeated.line();
    assert_eq!(counted(&repeated, FAILED_ACK), 1, "{line}");
    assert_eq!(counted(&repeated, ACK_AGAIN), 1, "{line}");
    assert_eq!(
        counted(&repeated, CRASH_AFTER_COMMIT),
        1,
        "the crash lands at the repeated ack, behind an applied commit: {line}"
    );
    assert_eq!(
        counted(&repeated, CRASH_BEFORE_ACK),
        0,
        "the repeated ack's verb holds no pending position: {line}"
    );
}

fn nesting_plan(seed: u64) -> crate::faults::FaultPlan {
    let streams = crate::seed::Streams::new(CASE, seed, 2);
    let profile = Profile {
        drawn_crashes: false,
        ..profile(&[])
    };
    crate::faults::FaultPlan::new(seed, 2, &profile, streams.fault, streams.clock)
}

fn nested_retry(nest: u64, outer: crate::ports::Grant, one_verb: bool) -> (Report, bool) {
    use crate::ports::Grant;
    use std::sync::atomic::AtomicUsize;

    let pushes = keys(3).into_iter().enumerate();
    let pushes = pushes.map(|(at, key)| Push {
        source: 0,
        ready: Box::new(move |view| at < 2 || events(view) >= 2),
        content: Box::new(move |_| arrival(&key)),
    });
    let in_ack = Arc::new(AtomicBool::new(false));
    let (enter, leave, open) = (
        Arc::clone(&in_ack),
        Arc::clone(&in_ack),
        Arc::clone(&in_ack),
    );
    let mut entered = false;
    let first: Box<dyn Role> = if one_verb {
        script(move |ctx| {
            if std::mem::replace(&mut entered, true) {
                return Ok(Did::Idle);
            }
            let _ = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                let _ = kernel.intake(&source(0), 2);
                kernel.intake(&source(0), 2)
            });
            Ok(Did::Acted)
        })
    } else {
        Box::new(Pump {
            batch: 2..=2,
            hold: Box::new(|_| false),
        })
    };
    let second: Box<dyn Role> = Box::new(Pump {
        batch: 2..=2,
        hold: Box::new(move |_| !open.load(Ordering::Relaxed)),
    });
    let (mut hooks, cell) = run_handle();
    let (commits, acks) = (AtomicUsize::new(0), AtomicUsize::new(0));
    hooks.forced = Some(Box::new(move |slot, call: &Call| {
        if slot != SlotId(0) {
            return None;
        }
        match call.method {
            Method::Commit if commits.fetch_add(1, Ordering::Relaxed) == 1 => {
                let run = hold(&cell, "run").upgrade().expect("the run stands");
                run.core().plan = nesting_plan(nest);
                None
            }
            Method::Ack => match acks.fetch_add(1, Ordering::Relaxed) {
                0 => Some(Grant::FailBefore),
                1 => {
                    enter.store(true, Ordering::Relaxed);
                    Some(outer)
                }
                _ => None,
            },
            _ => None,
        }
    }));
    hooks.grant = Some(Box::new(move |slot, _: &Call, _| {
        if slot == SlotId(0) {
            leave.store(false, Ordering::Relaxed);
        }
    }));
    let nested = Arc::new(AtomicBool::new(false));
    let inside = Arc::clone(&nested);
    hooks.watch = Some(Box::new(move |slot, call: &Call, outcome, stack| {
        let acked = call.method == Method::Ack && *outcome == Outcome::Done;
        if slot == SlotId(1) && acked && stack == [SlotId(0), SlotId(1)] {
            inside.store(true, Ordering::Relaxed);
        }
    }));
    let slots = vec![vec![first], vec![second]];
    let (report, _) = execute(
        scenario(slots, pushes.collect()),
        CASE,
        0,
        Oracle::On,
        hooks,
    );
    passed(&report);
    (report, nested.load(Ordering::Relaxed))
}

#[test]
fn ack_again_counts_a_retry_nested_in_a_peer_s_ack_that_is_refused_or_crashed() {
    use super::witness::{ACK_AGAIN, CRASH_AFTER_COMMIT, CRASH_BEFORE_ACK, FAILED_ACK};
    use crate::ports::Grant;

    for (outer, again) in [
        (Grant::FailBefore, 1),
        (Grant::Crash, 1),
        (Grant::Proceed, 0),
    ] {
        let (report, nested) = nested_retry(177, outer, false);
        let line = report.line();
        assert!(
            nested,
            "{outer:?}: the plan of seed 177 orders slot 1's step at slot 0's ack of 3, and slot 1's empty \
             intake acknowledges inside that call: {line}"
        );
        assert_eq!(
            counted(&report, ACK_AGAIN),
            again,
            "{outer:?}: the nested ack retires the lost 2, and counts where slot 0's own ack is refused or \
             crashed: {line}"
        );
        let refused = 1 + u64::from(outer == Grant::FailBefore);
        assert_eq!(counted(&report, FAILED_ACK), refused, "{outer:?}: {line}");
        let crashed = u64::from(outer == Grant::Crash);
        assert_eq!(
            counted(&report, CRASH_AFTER_COMMIT),
            crashed,
            "{outer:?}: {line}"
        );
        assert_eq!(
            counted(&report, CRASH_BEFORE_ACK),
            0,
            "{outer:?}: the nested ack covered slot 0's position ahead of the cut: {line}"
        );
    }
    let (report, nested) = nested_retry(177, Grant::Proceed, true);
    let line = report.line();
    assert!(
        nested,
        "slot 0's two intakes stand in one verb, and slot 1 acknowledges inside the second one's ack: {line}"
    );
    assert_eq!(counted(&report, FAILED_ACK), 1, "{line}");
    assert_eq!(
        counted(&report, ACK_AGAIN),
        0,
        "the mark of slot 0's refused ack ended where its grant was applied, so the verb's next pending \
         position covers the loss: {line}"
    );
}

/// The pump and the probe share a scenario over seeds 0 to 63: every failed store read inside `intake` is a
/// failed store read, and a failed store read of the probe's `intake_health` counts under the general counter
/// alone. The probe alone on slot 0, the pump's slot in the other runs, counts no intake read.
#[test]
fn the_intake_store_read_counter_counts_reads_inside_intake_alone() {
    use crate::roles::intake::Probe;

    let (mut outside, mut inside, mut probed) = (0, 0, 0);
    for seed in 0..64 {
        let probe: Box<dyn Role> = Box::new(Probe::new(vec![0, 1]));
        let report = run(
            scenario(vec![vec![pump()], vec![probe]], arrivals(8)),
            CASE,
            seed,
            Oracle::Off,
        );
        passed(&report);
        let all = counted(&report, witness::FAILED_STORE_READ);
        let intake = counted(&report, witness::FAILED_INTAKE_STORE_READ);
        assert!(intake <= all, "seed {seed}: {intake} of {all}");
        outside += all - intake;
        inside += intake;
        let pumps = run(pumps(1), CASE, seed, Oracle::Off);
        passed(&pumps);
        assert_eq!(
            counted(&pumps, witness::FAILED_INTAKE_STORE_READ),
            counted(&pumps, witness::FAILED_STORE_READ),
            "seed {seed}: a pump's store reads all stand inside intake"
        );
        let probe: Box<dyn Role> = Box::new(Probe::new(vec![0, 1]));
        let alone = run(
            scenario(vec![vec![probe]], Vec::new()),
            CASE,
            seed,
            Oracle::Off,
        );
        passed(&alone);
        assert_eq!(
            counted(&alone, witness::FAILED_INTAKE_STORE_READ),
            0,
            "seed {seed}"
        );
        probed += counted(&alone, witness::FAILED_STORE_READ);
    }
    assert!(
        inside > 0 && outside > 0,
        "{inside} inside, {outside} outside"
    );
    assert!(probed > 0, "the probe alone met a failed store read");
}

/// A delivery pushed and never stored, and a second held until the store holds an event: the run fails as
/// `arrival-held`, and with the oracle on its detail names the end condition the pushed delivery breaks.
#[test]
fn an_arrival_held_failure_names_the_broken_end_condition_with_the_oracle_on() {
    for oracle in [Oracle::On, Oracle::Off] {
        let pushes = vec![
            Push {
                source: 0,
                ready: Box::new(|_| true),
                content: Box::new(|_| arrival("k0")),
            },
            Push {
                source: 0,
                ready: Box::new(|view| events(view) >= 1),
                content: Box::new(|_| arrival("k1")),
            },
        ];
        let idle = script(|_| Ok(Did::Idle));
        let report = run(scenario(vec![vec![idle]], pushes), CASE, 0, oracle);
        let failure = report.failure.expect("the held arrival fails the run");
        assert_eq!(failure.id, FailureId::ArrivalHeld, "{oracle:?}");
        assert!(
            failure.detail.contains("ordinals [1]"),
            "{}",
            failure.detail
        );
        let named = failure
            .detail
            .contains("\nend conditions: end_intake(I1.e)");
        assert_eq!(named, oracle == Oracle::On, "{}", failure.detail);
        assert_eq!(
            failure.detail.contains("end conditions"),
            oracle == Oracle::On
        );
    }
}

mod acks {
    use super::super::Acks;
    use crate::ports::SlotId;
    use crate::world::testing::source;

    const A: SlotId = SlotId(0);
    const B: SlotId = SlotId(1);
    const C: SlotId = SlotId(2);

    /// A lost acknowledgement, by a cut `ack` or by a commit reported unavailable, counts once where a later
    /// intake that found the position stored acknowledges it; an acknowledgement past its start's position
    /// earns nothing and retires the loss it covered.
    #[test]
    fn a_lost_acknowledgement_made_again_by_a_later_intake_counts_once() {
        let mut acks = Acks::default();
        acks.committed(A, source(0), 3, 0);
        assert!(acks.cut(A, 0), "a cut ack");
        assert!(acks.answered(B, &source(0), Some(3), Some(3)));
        assert!(!acks.answered(C, &source(0), Some(3), Some(3)), "retired");
        let mut acks = Acks::default();
        acks.committed(A, source(0), 3, 0);
        assert!(acks.cut(A, 0), "reported unavailable");
        assert!(
            !acks.answered(B, &source(0), Some(5), Some(3)),
            "new deliveries"
        );
        assert!(!acks.answered(C, &source(0), Some(5), Some(5)), "retired");
    }

    /// A commit at the acknowledged position loses nothing, nor does a cut ack whose position a peer already
    /// acknowledged, nor a cut of a slot that holds no pending position.
    #[test]
    fn an_acknowledgement_already_made_is_never_lost() {
        let mut acks = Acks::default();
        acks.committed(A, source(0), 3, 3);
        assert!(!acks.cut(A, 3));
        assert!(!acks.cut(B, 0), "nothing pending");
        assert!(!acks.answered(C, &source(0), Some(4), Some(4)));
        let mut acks = Acks::default();
        acks.committed(A, source(0), 3, 0);
        assert!(
            !acks.answered(B, &source(0), Some(3), Some(3)),
            "nothing lost"
        );
        assert!(!acks.cut(A, 3), "covered by the peer");
        assert!(!acks.answered(C, &source(0), Some(4), Some(4)));
    }

    /// An older loss at 2, then a commit through 5 whose ack is pending: an empty intake nested inside that
    /// ack covers both and earns nothing, since the peer's pending ack covers the loss too.
    #[test]
    fn an_intake_nested_ahead_of_a_peer_s_covering_ack_earns_nothing() {
        let mut acks = Acks::default();
        acks.committed(A, source(0), 2, 0);
        assert!(acks.cut(A, 0));
        acks.committed(C, source(0), 5, 0);
        assert!(!acks.answered(B, &source(0), Some(5), Some(5)));
        assert!(!acks.answered(C, &source(0), None, Some(0)));
        assert!(!acks.answered(A, &source(0), Some(6), Some(6)), "retired");
    }

    /// A peer whose pending position lies below the loss covers none of it: the retry at the loss counts once.
    #[test]
    fn a_peer_pending_below_the_loss_leaves_the_retry_its_count() {
        let mut acks = Acks::default();
        acks.committed(A, source(0), 4, 0);
        assert!(acks.cut(A, 0));
        acks.committed(C, source(0), 2, 0);
        assert!(acks.answered(B, &source(0), Some(4), Some(4)));
    }

    /// A pending position ends with its slot's verb. A loss at 4 and a peer whose intake committed through 4:
    /// while the peer's verb runs, its pending ack covers the loss and the retry counts nothing; once the verb
    /// ended with no ack, the retry at 4 counts.
    #[test]
    fn a_pending_position_ends_with_its_verb() {
        let lost_beside_a_peer = || {
            let mut acks = Acks::default();
            acks.committed(A, source(0), 4, 0);
            assert!(acks.cut(A, 0));
            acks.committed(C, source(0), 4, 0);
            acks
        };
        let mut running = lost_beside_a_peer();
        assert!(!running.answered(B, &source(0), Some(4), Some(4)));
        let mut ended = lost_beside_a_peer();
        ended.ended(C);
        assert!(ended.answered(B, &source(0), Some(4), Some(4)));
    }

    #[test]
    fn a_peer_whose_ack_is_refused_covers_no_loss_until_its_verb_ends() {
        let mut acks = Acks::default();
        acks.committed(A, source(0), 2, 0);
        assert!(acks.cut(A, 0));
        acks.committed(C, source(0), 5, 0);
        acks.refused.insert(C);
        assert!(
            acks.answered(B, &source(0), Some(5), Some(5)),
            "the nested ack through 5 retires the loss at 2 beside a peer whose ack is refused"
        );
        assert!(
            !acks.cut(C, 5),
            "the nested ack covered the peer's position"
        );
        acks.ended(C);
        acks.committed(A, source(0), 7, 5);
        assert!(acks.cut(A, 5));
        acks.committed(C, source(0), 7, 5);
        assert!(
            !acks.answered(B, &source(0), Some(7), Some(7)),
            "the mark ended with the peer's verb, so its next pending position covers a loss"
        );
    }

    /// Two pumps on one source: the outer ack of 2 waits while a nested pump loses its ack of 4. The outer ack
    /// retires nothing past 2; an ack of another source, at the same position, neither counts nor retires the
    /// loss; and a retry at 4 counts once, beside a pending position on the other source.
    #[test]
    fn an_older_acknowledgement_leaves_a_later_loss_outstanding() {
        let mut acks = Acks::default();
        acks.committed(A, source(0), 2, 0);
        acks.committed(B, source(0), 4, 0);
        assert!(acks.cut(B, 0));
        assert!(!acks.answered(A, &source(0), Some(2), Some(0)));
        assert!(
            !acks.answered(A, &source(1), Some(4), Some(4)),
            "another source"
        );
        acks.committed(B, source(1), 6, 0);
        assert!(acks.answered(C, &source(0), Some(4), Some(4)));
        assert!(!acks.answered(C, &source(0), Some(4), Some(4)));
    }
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
            let key = tod_core::records::Key::Wait(correlation());
            let Some(tod_core::ports::record_store::Record::Wait(wait)) = ctx.world().read(&key)
            else {
                return None;
            };
            if wait.state != tod_core::records::WaitState::Open
                || ctx.world().store_time() < wait.deadline
            {
                return None;
            }
            let settle = tod_core::verbs::Settlement::Timeout;
            let verb = Verb::SettleWait(correlation(), settle);
            let result = ctx.call(verb, None, |kernel| {
                kernel.settle_wait(correlation(), settle)
            });
            return Some(taken(result.map(|_| ())));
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

fn cursor_at(position: u64, store_first: bool) -> (Scenario, Hooks, Arc<Mutex<Option<bool>>>) {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    let (hooks, cell) = run_handle();
    let applied = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&applied);
    let role = script(move |ctx| {
        if hold(&seen, "applied").is_some() {
            return Ok(Did::Idle);
        }
        if store_first {
            let first = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            assert_eq!(first.expect("the first intake succeeds").stored.len(), 1);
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
        let (scenario, hooks, applied) = cursor_at(position, false);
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

#[test]
fn repeat_credit_requires_a_covered_range_of_stored_deliveries() {
    use crate::report::Word;

    let observed = [
        (2, false, false),
        (2, true, false),
        (3, true, false),
        (3, true, true),
    ]
    .map(|(position, store_first, extra_key)| {
        let (mut scenario, hooks, applied) = cursor_at(position, store_first);
        scenario.arrivals.extend(one_arrival());
        if extra_key {
            scenario.arrivals.push(Push {
                source: 0,
                ready: Box::new(|_| true),
                content: Box::new(|_| arrival("unstored")),
            });
        }
        let (report, _) = execute(scenario, CASE, 0, Oracle::Off, hooks);
        passed(&report);
        assert_eq!(*hold(&applied, "applied"), Some(true));
        (
            counted(&report, witness::REPEAT_INSIDE),
            counted(&report, witness::REPEAT_ACROSS),
            report.words.contains(&Word::Duplicate),
        )
    });
    assert_eq!(
        observed,
        [(0, 0, false), (0, 1, true), (0, 0, false), (0, 0, false)]
    );
}

/// A role step that calls slot 0's wrapped clock, or its wrapped entropy port, 100,000 times inside an `intake`
/// mark, far above the run's bound of 1,200 clock and entropy calls, through wrappers over the run's engine.
fn local_loop(entropy: bool, cell: Arc<Mutex<std::sync::Weak<super::Run>>>) -> Box<dyn Role> {
    let mut done = false;
    script(move |ctx| {
        if done {
            return Ok(Did::Idle);
        }
        done = true;
        let ports = wrappers(&cell, ctx, SlotId(0));
        let looped = ctx.call(Verb::Intake(source(0)), None, |_| {
            for _ in 0..100_000 {
                if entropy {
                    let _ = ports.entropy.next_u128();
                } else {
                    let _ = ports.clock.now();
                }
            }
            Ok(())
        });
        taken(looped).map(|_| Did::Acted)
    })
}

/// A verb that calls the clock, or the entropy port, in a loop ends its run at the bound of 1,200 such calls
/// with `liveness-bound`, with the oracle on and off, and the run frees its adapters.
#[test]
fn a_verb_that_calls_the_clock_or_the_entropy_port_in_a_loop_ends_its_run_at_the_bound() {
    for entropy in [false, true] {
        for oracle in [Oracle::On, Oracle::Off] {
            let (hooks, cell) = run_handle();
            let role = local_loop(entropy, cell);
            let (report, weak) = execute(
                scenario(vec![vec![role]], Vec::new()),
                CASE,
                0,
                oracle,
                hooks,
            );
            let at = format!("entropy {entropy}, oracle {oracle:?}: {}", report.line());
            let failure = report.failure.as_ref().expect(&at);
            assert_eq!(
                failure.id,
                FailureId::LivenessBound,
                "{at}: {}",
                failure.detail
            );
            assert!(
                failure
                    .detail
                    .contains("its bound of 1200 clock and entropy calls"),
                "{at}: {}",
                failure.detail
            );
            assert!(weak.upgrade().is_none(), "{at}: the run frees its adapters");
        }
    }
}

#[test]
fn a_verb_that_asks_for_the_store_s_version_bound_in_a_loop_ends_its_run_at_the_bound() {
    use crate::liveness::LOCAL_BOUND;
    for oracle in [Oracle::On, Oracle::Off] {
        let (hooks, cell) = run_handle();
        let counts = Arc::new(Mutex::new((0, 0)));
        let seen = Arc::clone(&counts);
        let mut done = false;
        let role = script(move |ctx| {
            if done {
                return Ok(Did::Idle);
            }
            done = true;
            let ports = wrappers(&cell, ctx, SlotId(0));
            let bound = ctx.world().host().record_store().max_version();
            let looped = ctx.call(Verb::Intake(source(0)), None, |_| {
                let run = hold(&cell, "the run's handle").upgrade();
                let ahead = run
                    .expect("the run stands while its step runs")
                    .local_calls();
                hold(&seen, "counts").0 = LOCAL_BOUND - ahead;
                for _ in 0..100_000 {
                    assert_eq!(ports.record_store.max_version(), bound);
                    hold(&seen, "counts").1 += 1;
                }
                Ok(())
            });
            taken(looped).map(|_| Did::Acted)
        });
        let (report, weak) = execute(
            scenario(vec![vec![role]], Vec::new()),
            CASE,
            0,
            oracle,
            hooks,
        );
        let at = format!("oracle {oracle:?}: {}", report.line());
        let failure = report.failure.as_ref().expect(&at);
        assert_eq!(
            failure.id,
            FailureId::LivenessBound,
            "{at}: {}",
            failure.detail
        );
        assert!(
            failure
                .detail
                .contains("its bound of 1200 clock and entropy calls and version queries"),
            "{at}: {}",
            failure.detail
        );
        let (room, answered) = *hold(&counts, "counts");
        assert!(room > 0, "{at}: the loop starts inside the bound");
        assert_eq!(
            answered, room,
            "{at}: the queries inside the bound are answered and no later one"
        );
        assert!(weak.upgrade().is_none(), "{at}: the run frees its adapters");
    }
}

/// The kernel's own clock and entropy calls of an `intake` that stores one event go through the slot's wrappers
/// and the world's watch to the engine's count.
#[test]
fn the_kernels_clock_and_entropy_calls_reach_the_engines_count() {
    let (hooks, cell) = run_handle();
    let counted = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&counted);
    let role = script(move |ctx| {
        if hold(&seen, "counted").is_some() {
            return Ok(Did::Idle);
        }
        let run = hold(&cell, "the run's handle").upgrade();
        let run = run.expect("the run stands while its step runs");
        let before = run.local_calls();
        let polled = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let after = run.local_calls();
        drop(run);
        *hold(&seen, "counted") = Some((before, after));
        taken(polled.map(|_| ())).map(|_| Did::Acted)
    });
    let mut scenario = scenario(vec![vec![role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    let (report, _) = execute(scenario, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    let (before, after) = hold(&counted, "counted").expect("the step ran");
    assert!(
        after > before,
        "the intake's calls counted: {before} to {after}"
    );
}
