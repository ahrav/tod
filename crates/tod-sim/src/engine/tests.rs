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
use crate::slot::{Attempt, SlotContext};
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
            off.premises.is_empty(),
            "the oracle off evaluates no predicate"
        );
        assert!(on.premises.get("i1_a").is_some_and(|count| *count > 0));
    }
    let zero = run(pumps(2), CASE, 0, Oracle::On).digest();
    assert_ne!(zero, run(pumps(2), CASE, 1, Oracle::On).digest());
}

#[test]
fn every_seed_of_the_pump_scenario_passes_and_ends_with_end_intake_holding() {
    let mut refilled = 0;
    for seed in 0..64 {
        let report = run(pumps(2), CASE, seed, Oracle::On);
        passed(&report);
        assert!(report.premises["end_intake"] > 0, "seed {seed}");
        let refills = report
            .trace
            .records()
            .iter()
            .filter(|d| d.kind == KIND_REFILL);
        refilled += refills.count();
    }
    assert!(refilled > 0, "some seed crashes a slot and refills it");
}

#[test]
fn in_cohort_0_no_step_nests() {
    for seed in [0, 8, 16, 24, 32] {
        let (report, seen) = watched(pumps(3), seed);
        passed(&report);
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
    assert_eq!(
        first.digest(),
        again.digest(),
        "no decision follows the failure"
    );
    assert_eq!(first.trace, again.trace);
    let failure = first.failure.as_ref().expect("a failed run");
    assert_eq!(failure.id, FailureId::Clause("T.5".to_owned()));
    let text = first.failure_text().expect("a failure text");
    assert!(text.contains("at seed 9"), "{text}");
    assert!(
        text.contains(&format!(
            "TOD_SEED=9 cargo test -p tod-sim -- {CASE} --exact"
        )),
        "{text}"
    );
    assert!(text.contains(&format!("--seed 9 --case {CASE}")), "{text}");
    assert!(
        text.contains("at snapshot 5"),
        "the state at failure: {text}"
    );
}

#[test]
fn a_check_that_fails_inside_a_nested_step_ends_the_run() {
    let deep = Arc::new(AtomicBool::new(false));
    let found = (0..64).find(|&seed| {
        let flag = Arc::clone(&deep);
        let watch: super::TestWatch = Box::new(move |_, _, _, stack| {
            flag.store(stack.len() > 1, Ordering::Relaxed);
        });
        let flag = Arc::clone(&deep);
        let check: super::TestCheck = Box::new(move |_, _, _| {
            if flag.load(Ordering::Relaxed) {
                violation("T.nested")
            } else {
                Tally::default()
            }
        });
        let report = checked(seed, check, Some(watch));
        report
            .failure
            .is_some_and(|failure| failure.id == FailureId::Clause("T.nested".to_owned()))
    });
    assert!(
        found.is_some(),
        "some seed's check fails at a snapshot inside a nested step"
    );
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
        ready: Box::new(|view| events(view) >= COUNT),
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

#[test]
fn a_role_step_that_never_idles_fails_with_liveness_bound_and_the_end_conditions() {
    let restless = script(|ctx| {
        let polled = ctx.call(Verb::Intake(source(1)), None, |kernel| {
            kernel.intake(&source(1), 1)
        });
        let _ = polled;
        Ok(Did::Acted)
    });
    let report = run(
        scenario(vec![vec![restless]], arrivals(2)),
        CASE,
        0,
        Oracle::On,
    );
    let failure = report.failure.as_ref().expect("the bound fails the run");
    assert_eq!(failure.id, FailureId::LivenessBound);
    assert!(
        failure.detail.contains("end conditions: end_intake(I1.e)"),
        "{}",
        failure.detail
    );
    assert!(
        failure.detail.contains("changed a record version"),
        "{}",
        failure.detail
    );
}

/// Claims the first event's task, keeps its lease and registers one wait that stays `Open`, so the store holds
/// a lease expiry and a later wait deadline.
fn keeper() -> Box<dyn Role> {
    let mut registered = false;
    holder(move |ctx, _, lease| {
        if registered {
            return None;
        }
        registered = true;
        let request = wait_request(ctx);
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
        ..scenario(vec![vec![pump(), keeper()]], pushes)
    };
    let report = run(scenario, CASE, 0, Oracle::Off);
    passed(&report);
    let moves: Vec<u64> = report
        .trace
        .records()
        .iter()
        .filter(|d| d.kind == KIND_LIVENESS_CLOCK)
        .map(|d| d.value)
        .collect();
    let start = super::STORE_START.as_millis();
    let (expiry, deadline) = (start + tod_core::verbs::LEASE_TERM_MS, start + 60_000);
    assert_eq!(
        moves,
        [expiry + 1, deadline + 1],
        "one move past each instant: {}",
        report.line()
    );
}

#[test]
fn a_panic_inside_a_nested_step_fails_the_run_and_the_next_run_passes() {
    let inside = Arc::new(AtomicBool::new(false));
    let found = (0..64).find_map(|seed| {
        let (flag, mark) = (Arc::clone(&inside), Arc::clone(&inside));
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
        let panicky = script(move |_| {
            assert!(!flag.load(Ordering::Relaxed), "the nested step's own panic");
            Ok(Did::Idle)
        });
        let report = run(
            scenario(vec![vec![outer], vec![panicky]], arrivals(4)),
            CASE,
            seed,
            Oracle::On,
        );
        (report.failure.as_ref().map(|f| f.id.clone()) == Some(FailureId::Panic)).then_some(report)
    });
    let report = found.expect("some seed nests the panicking step");
    let text = report.failure_text().expect("a failure text");
    assert!(text.contains("the nested step's own panic"), "{text}");
    assert!(text.contains("replay: TOD_SEED="), "{text}");
    assert!(
        text.contains("replay: cargo run --release --locked --bin tod-sim -- --seed"),
        "{text}"
    );
    passed(&run(pumps(2), CASE, 5, Oracle::On));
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
fn an_attempt_answered_contended_at_every_opportunity_fails_as_not_live() {
    let contender = script(|ctx| {
        attempt(ctx, Attempt("contend", 0, 0), |ctx| {
            let answered: Result<(), KernelError> = ctx.call(Verb::Intake(source(0)), None, |_| {
                Err(KernelError::Contended)
            });
            taken(ctx, answered)
        })
    });
    let report = run(
        scenario(vec![vec![pump(), contender]], arrivals(2)),
        CASE,
        0,
        Oracle::On,
    );
    let failure = report.failure.as_ref().expect("the run is not live");
    assert_eq!(failure.id, FailureId::NotLive);
    assert!(failure.detail.contains("contend 0 0"), "{}", failure.detail);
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
