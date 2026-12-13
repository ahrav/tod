//! The engine's unit tests, over scenarios of their own.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{CommitError, RecordKind, RecordStore};
use tod_core::predicates::{Concern, ExpectedWork, Tally, Violation};
use tod_core::records::{CancelRule, CorrelationId, EventId, Trigger};
use tod_core::verbs::{EffectRequest, Lease, Step, StepEnd, WaitRequest};
use tod_kernel::KernelError;

use super::{Hooks, KIND_LIVENESS_CLOCK, KIND_PUSH, Point, evaluate, execute, run, witness};
use crate::faults::{KIND_REFILL, KIND_STOP, Profile};
use crate::ports::{Call, Method, Outcome, SlotId, Verb, hold};
use crate::report::{FailureId, Oracle, Report};
use crate::roles::intake::Pump;
use crate::roles::{Did, Role, attempt, classify};
use crate::scenarios::{Push, Scenario};
use crate::slot::{Attempt, Phase, SlotContext};
use crate::world::testing::{arrival, fixture, source, to};

const CASE: &str = "engine::tests::case";

type Stepped = Result<Did, crate::report::Failure>;

/// A role step of a test's own.
struct Script(Box<dyn FnMut(&mut SlotContext) -> Stepped + Send>);

impl Role for Script {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, crate::report::Failure> {
        (self.0)(ctx)
    }
}

fn script(
    step: impl FnMut(&mut SlotContext) -> Result<Did, crate::report::Failure> + Send + 'static,
) -> Box<dyn Role> {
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
type Entry = (SlotId, Method, Outcome, Vec<SlotId>);
type Seen = Arc<Mutex<Vec<Entry>>>;

fn watched(scenario: Scenario, seed: u64) -> (Report, Vec<Entry>) {
    let seen: Seen = Arc::default();
    let sink = Arc::clone(&seen);
    let hooks = Hooks {
        watch: Some(Box::new(
            move |slot, call: &Call, outcome: &Outcome, stack: &[SlotId]| {
                let entry = (slot, call.method, outcome.clone(), stack.to_vec());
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
        let off = run(pumps(2), CASE, seed, Oracle::Off);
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
            "the oracle off builds no snapshot"
        );
        assert!(on.premises.get("i1_a").is_some_and(|count| *count > 0));
    }
    let zero = run(pumps(2), CASE, 0, Oracle::On).digest();
    assert_ne!(zero, run(pumps(2), CASE, 1, Oracle::On).digest());
}

#[test]
fn every_seed_of_the_pump_scenario_passes_refills_a_crashed_slot_and_ends_with_end_intake_holding()
{
    let mut refilled = 0;
    for seed in 0..64 {
        let report = run(pumps(2), CASE, seed, Oracle::On);
        passed(&report);
        assert_eq!(
            report.premises["end_intake"], 8,
            "seed {seed}: one premise for each of the eight distinct keys that pumps pushes"
        );
        let records = report.trace.records();
        let stop = records
            .iter()
            .position(|d| d.kind == KIND_STOP)
            .unwrap_or(records.len());
        // A refill at the stop runs in the liveness phase, which draws no pick.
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
        }
    }
    assert!(refilled > 0, "some seed crashes a slot and refills it");
}

#[test]
fn in_cohort_0_no_step_nests() {
    for seed in [0, 8, 16, 24, 32] {
        assert_eq!(crate::seed::cohort(seed), 0);
        let (report, seen) = watched(pumps(3), seed);
        passed(&report);
        assert!(!seen.is_empty(), "seed {seed}: the slots made port calls");
        assert!(
            seen.iter().all(|(.., stack)| stack.len() == 1),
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
        .any(|(at, (inner, method, outcome, stack))| {
            let [outer, .., top] = stack.as_slice() else {
                return false;
            };
            if *method != Method::Commit || *outcome != Outcome::Done || top != inner {
                return false;
            }
            let outer_next = seen[at..]
                .iter()
                .find(|(slot, method, ..)| slot == outer && *method == Method::Commit);
            matches!(
                outer_next,
                Some((.., Outcome::Refused(CommitError::Conflict(_)), _))
            )
        })
}

#[test]
fn a_nested_commit_lands_between_two_port_calls_of_a_running_intake() {
    let found = (0..64).find(|&seed| {
        let (report, seen) = watched(pumps(2), seed);
        passed(&report);
        nested_conflict(&seen)
    });
    let seed = found.expect("a seed nests a commit inside a running intake");
    let report = run(pumps(2), CASE, seed, Oracle::On);
    assert!(report.witnesses[witness::NESTED_COMMIT] > 0, "seed {seed}");
}

#[test]
fn three_slots_reach_two_nested_steps_and_never_three() {
    let mut deepest = 0;
    for seed in 0..64 {
        let (report, seen) = watched(pumps(3), seed);
        passed(&report);
        for (slot, .., stack) in &seen {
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
        if seen.iter().any(|(.., stack)| stack.len() == 3) {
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

/// Asserts that the failure text names the seed and both replay commands.
fn replays(report: &Report, seed: u64) {
    let text = report.failure_text().expect("a failure text");
    assert!(text.contains(&format!("at seed {seed}")), "{text}");
    let test = format!("replay: TOD_SEED={seed} cargo test -p tod-sim -- {CASE} --exact");
    let binary = format!(
        "replay: cargo run --release --locked --bin tod-sim -- --seed {seed} --case {CASE}"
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
    replays(&first, 9);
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
    replays(&first, seed);
    stops_at_the_failure(&first, seed);
}

fn correlation() -> CorrelationId {
    CorrelationId::mint(super::STORE_START, 77).expect("a time inside the id range")
}

fn taken(
    ctx: &mut SlotContext,
    result: Result<(), KernelError>,
) -> Result<Option<crate::roles::Class>, crate::report::Failure> {
    let _ = ctx;
    result
        .err()
        .map(|error| classify(&error, false))
        .transpose()
}

/// The stored event of source 0's first push, with the task it is bound to.
fn first_event(ctx: &SlotContext) -> Option<(EventId, Option<tod_core::records::TaskId>)> {
    let snapshot = ctx.world().snapshot();
    let event = snapshot.events().next()?;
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
                taken(ctx, bound.map(|_| ()))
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
    let mut registered = false;
    holder(move |ctx, _, lease| {
        let snapshot = ctx.world().snapshot();
        match snapshot.wait(correlation()) {
            None if !registered => {
                registered = true;
                let request = wait_request(ctx);
                let verb = Verb::RegisterWait(correlation());
                let result = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.register_wait(&lease, request)
                });
                if result.is_err() {
                    ctx.drop_lease();
                }
                Some(taken(ctx, result.map(|_| ())))
            }
            Some(wait)
                if wait.state == tod_core::records::WaitState::Open
                    && ctx.world().store_time() >= wait.deadline =>
            {
                let verb = Verb::SettleWait(correlation(), tod_core::verbs::Settlement::Timeout);
                let result = ctx.call(verb, None, |kernel| {
                    kernel.settle_wait(correlation(), tod_core::verbs::Settlement::Timeout)
                });
                Some(taken(ctx, result.map(|_| ())))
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

fn effect() -> EffectRequest {
    let kind = tod_core::records::EffectKind::new("send").expect("a label");
    EffectRequest::new(kind, to(0), b"x".to_vec())
}

/// Runs one `commit_step` under the lease that handles the first event with one intent and no wait, marked as
/// carrying a wait it does not hold. With `stale`, the lease's token is one past the stored one.
fn mismarked(stale: bool) -> Scenario {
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
        let step = Step::new(vec![event], Vec::new(), vec![effect()], StepEnd::Continue);
        let verb = Verb::CommitStep {
            handled: vec![event],
            waits: vec![correlation()],
            destinations: vec![to(0)],
        };
        let result = ctx.call(verb, Some(&lease), |kernel| {
            kernel.commit_step(&lease, step)
        });
        Some(taken(ctx, result))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    scenario
}

#[test]
fn a_step_whose_first_applied_commit_leaves_its_wait_unstored_fails_the_call_rule() {
    let report = run(mismarked(false), CASE, 0, Oracle::On);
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
        "the mark carries a wait and an intent"
    );
    let refused = run(mismarked(true), CASE, 0, Oracle::On);
    passed(&refused);
    assert_eq!(
        refused.premises.get("commit_step"),
        None,
        "a refused step is not judged"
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

fn panicking() -> Scenario {
    nesting(
        |inside| {
            assert!(!inside, "the nested step's own panic");
            Ok(Did::Idle)
        },
        || {},
    )
}

#[test]
fn the_fault_bound_ends_its_phase_and_a_held_arrival_is_pushed_in_the_liveness_phase() {
    const COUNT: usize = 300;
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
    bound_failures(|| two_arrivals(slots()), ["no", "yes"]);
}

#[test]
fn the_bound_names_the_last_completed_round_and_not_an_earlier_one_that_wrote() {
    // Round 1 stores the arrival and claims its task, round 2 writes nothing and ends with a clock move, and
    // round 3 acts without end. One planned task gives the phase a bound of 2 * (8 + 31) port calls.
    let row = tod_core::predicates::Row::new(
        tod_core::records::DeliveryId::new(
            source(0),
            tod_core::records::DeliveryKey::new("k0").expect("a key"),
        ),
        tod_core::predicates::RowKind::Wait(correlation()),
    );
    let planned = tod_core::predicates::PlannedTask::new(vec![row], false);
    let build = || Scenario {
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
        Some(taken(ctx, result.map(|_| ())))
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
    // The cursors' staleness bounds stand at 60 000 ms past the start, which the liveness phase does not read.
    let (expiry, deadline) = (start + tod_core::verbs::LEASE_TERM_MS, start + 45_000);
    assert_eq!(
        moves,
        [expiry + 1, deadline + 1],
        "one move past each instant: {}",
        report.line()
    );
}

#[test]
fn a_panic_inside_a_nested_step_fails_the_run_and_the_next_run_passes() {
    let failed = |report: &Report| report.failure.as_ref().map(|f| f.id.clone());
    let panicked =
        |seed| failed(&run(panicking(), CASE, seed, Oracle::On)) == Some(FailureId::Panic);
    let seed = (0..64)
        .find(|&seed| panicked(seed))
        .expect("some seed nests the panicking step");
    let (report, weak) = execute(panicking(), CASE, seed, Oracle::On, Hooks::default());
    assert!(
        weak.upgrade().is_none(),
        "a panicked run frees its adapters"
    );
    let text = report.failure_text().expect("a failure text");
    assert!(text.contains("the nested step's own panic"), "{text}");
    replays(&report, seed);
    passed(&run(pumps(2), CASE, 5, Oracle::On));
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
            taken(ctx, answered)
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
    let text = report.failure_text().expect("a failure text");
    assert!(text.contains("at seed 41"), "{text}");
    assert!(text.contains("at snapshot 7"), "{text}");
    assert!(text.contains("acked: 1"), "the state at failure: {text}");
    assert!(
        text.contains(&format!(
            "TOD_SEED=41 cargo test -p tod-sim -- {CASE} --exact"
        )),
        "{text}"
    );
}

#[test]
fn episode_2_nests_the_claim_inside_the_holders_commit_and_refuses_that_commit() {
    let (report, seen) = watched(registering(&[2]), 17);
    passed(&report);
    let claim = seen.iter().position(|(slot, method, outcome, stack)| {
        *slot == SlotId(1)
            && *method == Method::Commit
            && *outcome == Outcome::Done
            && stack.as_slice() == [SlotId(0), SlotId(1)]
    });
    let claim = claim.expect("the other slot's claim applies inside the holder's call");
    let outer = seen[claim..]
        .iter()
        .find(|(slot, method, ..)| *slot == SlotId(0) && *method == Method::Commit);
    assert!(
        matches!(
            outer,
            Some((
                ..,
                Outcome::Refused(CommitError::Fenced(_) | CommitError::Conflict(_)),
                _
            ))
        ),
        "the holder's outer commit is refused: {outer:?}"
    );
    let fenced = seen[claim..].iter().any(|(slot, _, outcome, _)| {
        *slot == SlotId(0) && matches!(outcome, Outcome::Refused(CommitError::Fenced(_)))
    });
    assert!(fenced, "the holder's verb ends at a commit answered Fenced");
}

#[test]
fn a_refused_step_meets_the_fence_and_is_not_judged() {
    let (report, seen) = watched(mismarked(true), 0);
    passed(&report);
    let fenced = seen.iter().any(|(_, method, outcome, _)| {
        *method == Method::Commit && matches!(outcome, Outcome::Refused(CommitError::Fenced(_)))
    });
    assert!(fenced, "the stale step's commit is answered Fenced");
    assert_eq!(report.premises.get("commit_step"), None);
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
            // The adapter's own state after the verb: the version of source 1's stored cursor.
            let store = ctx.world().host().record_store();
            let cursor = store.get(&tod_core::records::Key::SourceCursor(source(1)));
            *hold(&seen, "version") = cursor.ok().flatten().map(|row| row.version());
            taken(ctx, polled).map(|_| Did::Acted)
        });
        let report = run(scenario(vec![vec![calling]], arrivals(2)), CASE, 0, oracle);
        let failure = report.failure.as_ref().expect("the bound fails the run");
        assert_eq!(failure.id, FailureId::LivenessBound, "{}", failure.detail);
        assert_eq!(
            report.liveness_calls, 24,
            "the verb's call at the bound reaches no adapter: {}",
            failure.detail
        );
        let ends = failure.detail.contains("end conditions: end_intake(I1.e)");
        assert_eq!(ends, oracle == Oracle::On, "{}", failure.detail);
        let counted = report.premises.get("end_intake").copied();
        assert_eq!(counted, (oracle == Oracle::On).then_some(2), "{oracle:?}");
        let stored = hold(&version, "version").expect("the cursor of source 1 is stored");
        // The fixture stores the cursor at version 1, and each empty intake of six port calls commits it once.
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
        taken(ctx, answered.map(|_| ())).map(|_| Did::Acted)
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
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        // The wait's deadline falls one millisecond ahead of the lease's expiry, so the first move lands on it.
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
        let verb = Verb::CommitStep {
            handled: vec![event],
            waits: Vec::new(),
            destinations: Vec::new(),
        };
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
        Some(taken(ctx, result))
    });
    let scenario = Scenario {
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
        taken(ctx, polled.map(|_| ())).map(|_| Did::Acted)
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
        (0..300).map(|at| Push {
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
    // Seed 77 is the first of 0 to 3999 whose fault phase ends at its bound with a slot crashed.
    let seed = 77;
    let (report, seen) = case(seed);
    passed(&report);
    assert!(
        report.fault_calls >= super::FAULT_BOUND,
        "{}",
        report.line()
    );
    let slot =
        refilled_at_the_stop(&report).expect("seed 77 leaves a slot crashed at the fault bound");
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
    let entered = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&entered);
    let calling = script(|ctx| {
        if ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        let polled = ctx.call(Verb::Intake(source(1)), None, |kernel| {
            for _ in 0..1_000 {
                kernel.intake(&source(1), 1)?;
            }
            Ok(())
        });
        let _ = polled;
        Ok(Did::Idle)
    });
    let sibling = script(move |ctx| {
        if ctx.phase() == Phase::Liveness {
            seen.store(true, Ordering::Relaxed);
        }
        Ok(Did::Idle)
    });
    let report = run(
        scenario(vec![vec![calling, sibling]], arrivals(2)),
        CASE,
        0,
        Oracle::On,
    );
    let failure = report.failure.as_ref().expect("the bound fails the run");
    assert_eq!(failure.id, FailureId::LivenessBound, "{}", failure.detail);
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
        Some(taken(ctx, result))
    });
    let scenario = Scenario {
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
