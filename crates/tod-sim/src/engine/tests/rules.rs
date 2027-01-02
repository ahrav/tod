//! These tests pin rules of the engine that the first probe of its tests found unheld.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::CommitError;
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Tally};
use tod_core::records::{DeliveryId, DeliveryKey, Key, Timestamp};
use tod_core::verbs::{HealthState, IntakeHealth};

use super::{
    CASE, Hooks, KIND_PUSH, Point, arrival, arrivals, clock_moves, correlation, evaluate, execute,
    fixture, holder, nesting, one_arrival, passed, profile, pump, pumps, registering, run,
    scenario, script, source, taken, to, violation, witness,
};
use crate::faults::Profile;
use crate::ports::{Call, Keys, Method, Outcome, SlotId, Verb, hold};
use crate::report::{Failure, FailureId, Oracle, Report, Word};
use crate::roles::{Did, Role};
use crate::scenarios::{Push, Scenario};
use crate::slot::Phase;

fn panicking() -> Scenario {
    nesting(
        |inside| {
            if inside {
                std::panic::panic_any(String::from("the nested step's own panic"));
            }
            Ok(Did::Idle)
        },
        || {},
    )
}

fn calm(scenario: Scenario) -> Scenario {
    Scenario {
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario
    }
}

#[test]
fn the_fixture_and_each_applied_commit_and_acknowledgement_take_one_snapshot_each() {
    let mut unavailable = 0;
    for seed in 0..64 {
        let built = Arc::new(AtomicU64::new(0));
        let changes = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&changes);
        let hooks = Hooks {
            judged: Some(Arc::clone(&built)),
            watch: Some(Box::new(move |_, call: &Call, outcome, _| {
                let done = *outcome == Outcome::Done;
                let change = match call.method {
                    Method::Commit | Method::Ack => done,
                    Method::Deliver => true,
                    _ => false,
                };
                count.fetch_add(u64::from(change), Ordering::Relaxed);
            })),
            ..Hooks::default()
        };
        let (report, _) = execute(pumps(3), CASE, seed, Oracle::On, hooks);
        passed(&report);
        let applied = report.witnesses.get(witness::APPLIED_UNAVAILABLE);
        unavailable += applied.copied().unwrap_or(0);
        assert_eq!(
            built.load(Ordering::Relaxed),
            1 + changes.load(Ordering::Relaxed),
            "seed {seed}: one snapshot for the fixture and one for each change"
        );
    }
    assert!(
        unavailable > 0,
        "some seed applies a commit that reports Unavailable"
    );
}

#[test]
fn the_end_point_names_its_first_condition_and_lists_every_violation_and_says_so_twice() {
    let world = crate::world::World::new(1, crate::engine::STORE_START, fixture());
    world.push(0, arrival("k0"));
    let last = world.snapshot();
    let delivery = DeliveryId::new(source(0), DeliveryKey::new("k0").expect("a valid key"));
    let planned = PlannedTask::new(vec![Row::new(delivery, RowKind::Effect(to(0)))], false);
    let expected = ExpectedWork::new(vec![planned]);
    let point = Point::End {
        last: &last,
        expected: &expected,
    };
    let mut report = Report::new(CASE, 3);
    assert!(evaluate(&mut report, 2, &point));
    let failure = report.failure.clone().expect("two end conditions fail");
    let id = FailureId::End {
        name: "end_intake".to_owned(),
        clauses: vec!["I1.e".to_owned()],
    };
    assert_eq!(failure.id, id, "{}", failure.detail);
    let head = "3 violation(s) at snapshot 2, ";
    assert!(failure.detail.starts_with(head), "{}", failure.detail);
    let listed: Vec<&str> = failure.detail.lines().skip(1).collect();
    assert_eq!(listed.len(), 3, "{}", failure.detail);
    let held = |line: &str| listed.iter().filter(|listed| **listed == line).count();
    let delivery =
        r#"  end_intake I1.e: DeliveryId { source: SourceId("alpha"), key: DeliveryKey("k0") }"#;
    assert_eq!(held(delivery), 1, "{}", failure.detail);
    let log = r#"  end_intake I1.e: Some(SourceLog { source: SourceId("alpha"), pushed: [DeliveryKey("k0")], stored: 0, acked: 0 })"#;
    assert_eq!(held(log), 1, "{}", failure.detail);
    let planned = "  end_work I6.i: planned task 0";
    assert_eq!(held(planned), 1, "{}", failure.detail);
    assert!(
        evaluate(&mut report, 3, &point),
        "a point with a violation says so where the report already holds a failure"
    );
    assert_eq!(report.failure, Some(failure), "the first failure stays");
}

#[test]
fn a_panic_frees_a_run_whose_slot_table_still_holds_seats() {
    let crowded = || {
        let mut scenario = panicking();
        scenario.slots.push(vec![pump()]);
        scenario.slots.push(vec![pump()]);
        scenario
    };
    let panicked = |seed| {
        let failure = run(crowded(), CASE, seed, Oracle::On).failure;
        failure.is_some_and(|failure| failure.id == FailureId::Panic)
    };
    let seed = (0..64)
        .find(|&seed| panicked(seed))
        .expect("some seed nests the panicking step");
    let (report, weak) = execute(crowded(), CASE, seed, Oracle::On, Hooks::default());
    assert_eq!(
        report.failure.map(|failure| failure.id),
        Some(FailureId::Panic)
    );
    assert!(
        weak.upgrade().is_none(),
        "the seats left in the slot table are dropped with the run"
    );
}

#[test]
fn a_role_after_a_failure_at_the_step_s_last_port_call_is_not_entered() {
    let flag = || Arc::new(AtomicBool::new(false));
    let (failed, alive, entered) = (flag(), flag(), flag());
    let mark = Arc::clone(&failed);
    let check: crate::engine::TestCheck = Box::new(move |_, after, _| {
        if after.tasks().next().is_none() {
            return Tally::default();
        }
        mark.store(true, Ordering::Relaxed);
        violation("T.first-task")
    });
    let hooks = Hooks {
        check: Some(check),
        ..Hooks::default()
    };
    let (stop, live) = (Arc::clone(&failed), Arc::clone(&alive));
    let binder = script(move |ctx| {
        let Some((event, None)) = super::first_event(ctx) else {
            return Ok(Did::Idle);
        };
        let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let stopped = stop.load(Ordering::Relaxed);
        live.store(stopped && !ctx.is_dead(), Ordering::Relaxed);
        taken(bound.map(|_| ())).map(|_| Did::Idle)
    });
    let (stop, seen) = (Arc::clone(&failed), Arc::clone(&entered));
    let second = script(move |_| {
        seen.store(stop.load(Ordering::Relaxed), Ordering::Relaxed);
        Ok(Did::Idle)
    });
    let slots = vec![vec![pump()], vec![binder, second]];
    let scenario = calm(scenario(slots, one_arrival()));
    let (report, _) = execute(scenario, CASE, 0, Oracle::On, hooks);
    let failure = report.failure.as_ref().expect("the check fails the run");
    assert_eq!(failure.id, FailureId::Clause("T.first-task".to_owned()));
    assert!(
        alive.load(Ordering::Relaxed),
        "the bind's commit is its verb's last port call, so the slot is live behind the failure"
    );
    assert!(
        !entered.load(Ordering::Relaxed),
        "the second role ran behind the first role's failure"
    );
}

fn pushes(report: &Report) -> Vec<u64> {
    let records = report.trace.records();
    let pushes = records.iter().filter(|d| d.kind == KIND_PUSH);
    pushes.map(|d| d.value).collect()
}

#[test]
fn a_held_arrival_holds_back_no_later_one_and_each_sees_the_count_pushed_before_it() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let push = |ordinal: usize, ready: crate::scenarios::Read<bool>| {
        let sink = Arc::clone(&seen);
        Push {
            source: 0,
            ready,
            content: Box::new(move |view| {
                hold(&sink, "seen").push((ordinal, view.pushed));
                arrival(&format!("k{ordinal}"))
            }),
        }
    };
    let arrivals = vec![
        push(0, Box::new(|view| super::events(view) >= 1)),
        push(1, Box::new(|_| true)),
        push(2, Box::new(|_| true)),
    ];
    let report = run(scenario(vec![vec![pump()]], arrivals), CASE, 0, Oracle::On);
    passed(&report);
    assert_eq!(
        pushes(&report),
        [1, 2, 0],
        "the trace holds each push's ordinal"
    );
    assert_eq!(*hold(&seen, "seen"), [(1, 0), (2, 1), (0, 2)]);
}

/// `woken` returns the report of one pump over `k0` and `k1`; with `late`, `k1` is ready once the pump has
/// idled.
fn woken(late: bool) -> Report {
    let idled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&idled);
    let mut inner = pump();
    let pump = script(move |ctx| {
        let stepped = inner.step(ctx);
        if ctx.phase() == Phase::Fault && matches!(stepped, Ok(Did::Idle)) {
            flag.store(true, Ordering::Relaxed);
        }
        stepped
    });
    let mut arrivals = one_arrival();
    arrivals.push(Push {
        source: 0,
        ready: Box::new(move |_| !late || idled.load(Ordering::Relaxed)),
        content: Box::new(|_| arrival("k1")),
    });
    assert_eq!(crate::seed::cohort(0), 0);
    run(scenario(vec![vec![pump]], arrivals), CASE, 0, Oracle::On)
}

#[test]
fn a_push_wakes_a_slot_that_idled_so_the_fault_phase_takes_the_arrival_in() {
    let (late, at_once) = (woken(true), woken(false));
    passed(&late);
    passed(&at_once);
    assert_eq!(pushes(&late), [0, 1]);
    assert_eq!(
        late.liveness_calls,
        at_once.liveness_calls,
        "the liveness phase finds no intake left: {}",
        late.line()
    );
    assert_eq!(late.fault_calls, at_once.fault_calls, "{}", late.line());
}

#[test]
fn the_end_conditions_judge_the_scenario_s_expected_work() {
    let delivery = DeliveryId::new(source(0), DeliveryKey::new("k0").expect("a valid key"));
    let planned = PlannedTask::new(vec![Row::new(delivery, RowKind::Effect(to(0)))], false);
    let unworked = Scenario {
        expected: ExpectedWork::new(vec![planned]),
        ..scenario(vec![vec![pump()]], one_arrival())
    };
    let report = run(unworked, CASE, 0, Oracle::On);
    let failure = report.failure.as_ref().expect("no slot works the plan");
    let id = FailureId::End {
        name: "end_work".to_owned(),
        clauses: vec!["I6.i".to_owned()],
    };
    assert_eq!(failure.id, id, "{}", failure.detail);
}

/// `recorder` stores the lease of its slot's memory at each step and idles.
fn recorder(seen: &Arc<Mutex<Option<tod_core::verbs::Lease>>>) -> Box<dyn Role> {
    let sink = Arc::clone(seen);
    script(move |ctx| {
        if let Some(lease) = ctx.lease() {
            *hold(&sink, "seen") = Some(lease.clone());
        }
        Ok(Did::Idle)
    })
}

#[test]
fn episode_2_keeps_the_claim_s_lease_in_the_other_slot_and_counts_no_row_10() {
    let seen = Arc::new(Mutex::new(None));
    let mut fired = registering(&[2]);
    fired.slots[1].push(recorder(&seen));
    let (report, entries) = super::watched(fired, 17);
    passed(&report);
    assert_eq!(
        report.witnesses.get(witness::ROW_13_REGISTER_WAIT),
        Some(&1)
    );
    assert_eq!(
        report.witnesses.get(witness::ROW_10),
        None,
        "the holder's lease was current at its verb's start mark: {}",
        report.line()
    );
    let claimed = entries
        .iter()
        .find_map(|(slot, method, outcome, stack, keys)| {
            let nested = *slot == SlotId(1) && stack.as_slice() == [SlotId(0), SlotId(1)];
            let applied = *method == Method::Commit && *outcome == Outcome::Done;
            match keys {
                Keys::Puts(puts) if nested && applied => puts.iter().find_map(|key| match key {
                    tod_core::records::Key::Task(task) => Some(*task),
                    _ => None,
                }),
                _ => None,
            }
        });
    let lease = hold(&seen, "seen").clone();
    let lease = lease.expect("the other slot's memory holds the lease of the engine's claim");
    assert_eq!(Some(lease.task), claimed);
    let plain = Arc::new(Mutex::new(None));
    let mut unfired = registering(&[]);
    unfired.slots[1].push(recorder(&plain));
    passed(&run(unfired, CASE, 17, Oracle::On));
    assert_eq!(
        *hold(&plain, "seen"),
        None,
        "with no episode the other slot claims nothing"
    );
}

/// What slot 0 commits ahead of its `register_wait`, under that verb's mark and lease. Each commit puts the
/// marked wait through the slot's wrapped record store, so episode 2's trigger is met there, and carries no
/// fence.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ahead {
    /// A put of the marked wait with no guard, and no registration behind it.
    PutAlone,
    /// The same put, then the registration.
    Put,
    /// A put of the marked wait under a check of the task's version, then the registration.
    CheckedPut,
}

/// One commit through `ports` that carries no fence and puts the marked wait under `expect`: the wait `Open`,
/// as `register_wait` stores it for `request`, for the task that `world` holds under the lease. With `checked`
/// the commit also checks that task's version.
fn put_wait(
    world: &crate::world::World,
    ports: &tod_core::ports::wiring::Ports,
    lease: &tod_core::verbs::Lease,
    request: &tod_core::verbs::WaitRequest,
    checked: bool,
    expect: tod_core::ports::record_store::Expect,
) -> Result<(), CommitError> {
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    let key = Key::Task(lease.task);
    let row = world.host().record_store().get(&key).expect("a read");
    let row = row.expect("the lease's task");
    let Record::Task(task) = row.record() else {
        panic!("a task under the task's key");
    };
    let wait = tod_core::records::Wait::new(
        request.correlation_id,
        task.id,
        request.trigger,
        request.deadline,
        request.cancel_rule,
        task.scope,
        task.compartment,
        world.store_time(),
    );
    let mut transaction = Transaction::new();
    if checked {
        transaction = transaction.check(key, Expect::Version(row.version()));
    }
    let put = transaction.put(Record::Wait(wait), expect);
    ports.record_store.commit(put)
}

/// Slot 0 holds the task and makes the commit of `ahead` under the mark of `register_wait` with its lease.
/// Later it settles a wait that stands `Open` by its timeout, once the store's time reaches the deadline.
fn under_the_mark(episodes: &'static [u8], ahead: Ahead) -> (Scenario, Hooks) {
    use tod_core::ports::record_store::{Expect, Record};
    use tod_core::records::WaitState;
    use tod_core::verbs::Settlement;
    let (hooks, cell) = super::run_handle();
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        if done {
            let stored = ctx.world().read(&Key::Wait(correlation()));
            let Some(Record::Wait(wait)) = stored else {
                return None;
            };
            if wait.state != WaitState::Open || ctx.world().store_time() < wait.deadline {
                return None;
            }
            let verb = Verb::SettleWait(correlation(), Settlement::Timeout);
            let result = ctx.call(verb, None, |kernel| {
                kernel.settle_wait(correlation(), Settlement::Timeout)
            });
            return Some(taken(result.map(|_| ())));
        }
        done = true;
        let request = super::wait_request(ctx);
        let ports = super::wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&lease), |kernel| {
            let checked = ahead == Ahead::CheckedPut;
            let put = put_wait(
                &run.world,
                &ports,
                &lease,
                &request,
                checked,
                Expect::Absent,
            );
            if ahead == Ahead::PutAlone {
                return put.map_err(|_| tod_kernel::KernelError::Unavailable);
            }
            kernel.register_wait(&lease, request).map(|_| ())
        });
        Some(taken(result))
    });
    let scenario = Scenario {
        profile: Profile {
            drawn_crashes: false,
            ..profile(episodes)
        },
        ..scenario(vec![vec![pump(), role], vec![pump()]], one_arrival())
    };
    (scenario, hooks)
}

#[test]
fn in_episode_2_an_unfenced_commit_under_the_stale_lease_fails_i6_c_and_counts_no_row_13() {
    let (scenario, hooks) = under_the_mark(&[2], Ahead::PutAlone);
    let (report, _) = execute(scenario, CASE, 17, Oracle::On, hooks);
    let failure = report
        .failure
        .as_ref()
        .expect("the unfenced commit applies under the stale lease");
    let id = FailureId::Clause("I6.c, I6.d".to_owned());
    assert_eq!(failure.id, id, "{}", failure.detail);
    assert!(
        report.witnesses.get(witness::NESTED_COMMIT) >= Some(&1),
        "{}",
        report.line()
    );
    for name in [witness::ROW_13_REGISTER_WAIT, witness::ROW_10] {
        assert_eq!(report.witnesses.get(name), None, "{}", report.line());
    }
    let (scenario, hooks) = under_the_mark(&[], Ahead::PutAlone);
    let (plain, _) = execute(scenario, CASE, 17, Oracle::On, hooks);
    passed(&plain);
    assert!(
        plain.premises["i6_c"] >= 1,
        "the commit is judged under its current lease"
    );
}

/// The outcomes of slot 0's commits from the other slot's nested claim on, in `scenario` at seed 17.
fn holder_commits((scenario, hooks): (Scenario, Hooks), oracle: Oracle) -> (Report, Vec<Outcome>) {
    let seen: Arc<Mutex<Vec<(SlotId, Outcome, bool)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let hooks = Hooks {
        watch: Some(Box::new(move |slot, call: &Call, outcome, stack| {
            let task = |key: &Key| matches!(key, Key::Task(_));
            let claims = matches!(&call.keys, Keys::Puts(puts) if puts.iter().any(task));
            if call.method == Method::Commit {
                hold(&sink, "seen").push((slot, outcome.clone(), claims && stack.len() == 2));
            }
        })),
        ..hooks
    };
    let (report, _) = execute(scenario, CASE, 17, oracle, hooks);
    let seen = hold(&seen, "seen").clone();
    let claim = seen.iter().position(|(slot, outcome, nested_claim)| {
        *slot == SlotId(1) && *outcome == Outcome::Done && *nested_claim
    });
    let claim = claim.expect("the other slot's claim applies inside the holder's call");
    let holder = seen[claim..].iter().filter(|(slot, ..)| *slot == SlotId(0));
    let outcomes = holder.map(|(_, outcome, _)| outcome.clone()).collect();
    (report, outcomes)
}

#[test]
fn row_13_counts_no_fence_behind_a_conflict_whose_transaction_carried_no_fence() {
    let (report, outcomes) = holder_commits(under_the_mark(&[2], Ahead::CheckedPut), Oracle::On);
    passed(&report);
    let [
        Outcome::Refused(CommitError::Conflict(Key::Task(task))),
        rest @ ..,
    ] = outcomes.as_slice()
    else {
        panic!("the holder's checked put meets a conflict on the task: {outcomes:?}");
    };
    assert_eq!(
        rest.first(),
        Some(&Outcome::Refused(CommitError::Fenced(*task)))
    );
    assert_eq!(
        report.witnesses.get(witness::ROW_13_REGISTER_WAIT),
        None,
        "{}",
        report.line()
    );
}

#[test]
fn row_13_counts_no_fence_behind_an_applied_commit_of_the_stale_holder() {
    let (report, outcomes) = holder_commits(under_the_mark(&[2], Ahead::Put), Oracle::Off);
    passed(&report);
    let [Outcome::Done, rest @ ..] = outcomes.as_slice() else {
        panic!("the holder's unguarded put applies: {outcomes:?}");
    };
    assert!(
        matches!(rest.first(), Some(Outcome::Refused(CommitError::Fenced(_)))),
        "the registration behind it meets the fence: {outcomes:?}"
    );
    assert_eq!(
        report.witnesses.get(witness::ROW_13_REGISTER_WAIT),
        None,
        "{}",
        report.line()
    );
}

#[test]
fn row_14_counts_a_cancel_once_at_its_first_applied_commit() {
    let mut cancelled = false;
    let canceller = holder(move |ctx, _, lease| {
        if cancelled {
            return None;
        }
        cancelled = true;
        let verb = Verb::CancelTask(lease.task);
        let result = ctx.call(verb, None, |kernel| kernel.cancel_task(lease.task));
        Some(taken(result))
    });
    let scenario = calm(scenario(vec![vec![pump(), canceller]], one_arrival()));
    let (report, seen) = super::watched(scenario, 0);
    assert_eq!(report.failure.as_ref().map(|failure| &failure.id), None);
    let calls = seen.iter().filter(|(.., keys)| {
        let task = |key: &tod_core::records::Key| matches!(key, tod_core::records::Key::Task(_));
        matches!(keys, Keys::Puts(puts) if puts.iter().any(task))
    });
    assert!(
        calls.count() >= 2,
        "the claim and the cancel each put the task"
    );
    assert_eq!(
        report.witnesses.get(witness::ROW_14),
        Some(&1),
        "{}",
        report.line()
    );
    assert_eq!(report.premises.get("i6_h"), Some(&1), "{}", report.line());
}

/// `Probed` holds each probe's answer with whether its end mark said it is judged.
type Probed = Arc<Mutex<Vec<(IntakeHealth, bool)>>>;

fn prober(seen: &Probed, probes: usize) -> Box<dyn Role> {
    let sink = Arc::clone(seen);
    let mut left = probes;
    script(move |ctx| {
        if left == 0 || ctx.phase() == Phase::Liveness {
            return Ok(Did::Idle);
        }
        left -= 1;
        if let Ok(probe) = ctx.probe(&source(0)) {
            hold(&sink, "seen").push(probe);
        }
        Ok(Did::Acted)
    })
}

#[test]
fn i5_e_judges_exactly_the_probes_whose_end_mark_says_judged() {
    let (mut judged, mut unjudged) = (0, 0);
    for seed in 0..64 {
        let seen: Probed = Arc::default();
        let slots = vec![vec![prober(&seen, 12)], vec![pump()], vec![pump()]];
        let report = run(scenario(slots, arrivals(8)), CASE, seed, Oracle::On);
        passed(&report);
        let probes = hold(&seen, "seen").clone();
        let expected = probes.iter().filter(|(_, judged)| *judged).count();
        let expected = u64::try_from(expected).expect("a count");
        let found = report.premises.get("i5_e").copied().unwrap_or(0);
        assert_eq!(found, expected, "seed {seed}: {}", report.line());
        judged += expected;
        unjudged += probes.iter().filter(|(_, judged)| !*judged).count();
    }
    assert!(judged > 0, "some probe is judged");
    assert!(
        unjudged > 0,
        "some probe meets a commit or a clock move inside its call"
    );
}

#[test]
fn a_probe_is_judged_at_the_store_s_time_at_the_probe() {
    let seen: Probed = Arc::default();
    let sink = Arc::clone(&seen);
    let mut probed = false;
    let late = script(move |ctx| {
        if probed {
            return Ok(Did::Idle);
        }
        probed = true;
        let bound = fixture().sources[0].stale_after_ms;
        let past = ctx.world().store_time().as_millis() + bound + 1;
        ctx.world().move_store(Timestamp::from_millis(past));
        let probe = ctx.probe(&source(0)).expect("the probe answers");
        hold(&sink, "seen").push(probe);
        Ok(Did::Acted)
    });
    let report = run(
        calm(scenario(vec![vec![late]], Vec::new())),
        CASE,
        0,
        Oracle::On,
    );
    passed(&report);
    let probes = hold(&seen, "seen").clone();
    let states: Vec<_> = probes
        .iter()
        .map(|(answer, judged)| (answer.state, *judged))
        .collect();
    assert_eq!(
        states,
        [(HealthState::Stale, true)],
        "one judged probe past the staleness bound answers Stale"
    );
    assert_eq!(report.premises.get("i5_e"), Some(&1));
}

#[test]
fn a_failure_inside_a_nested_step_keeps_the_outer_call_from_its_adapter() {
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::intake::Intake;
    use tod_core::records::Position;

    let mut nested_failures = 0;
    for seed in 0..64 {
        let at_failure = Arc::new(Mutex::new(None));
        let behind_verb = Arc::new(Mutex::new(None));
        let inside = Arc::new(AtomicBool::new(false));
        let (mark, failed, behind) = (
            Arc::clone(&inside),
            Arc::clone(&at_failure),
            Arc::clone(&behind_verb),
        );
        let outer = script(move |ctx| {
            mark.store(true, Ordering::Relaxed);
            let polled = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            mark.store(false, Ordering::Relaxed);
            if hold(&failed, "failed").is_some() {
                hold(&behind, "behind").get_or_insert_with(|| {
                    let world = ctx.world();
                    let read = world.host().intake().read(&source(0), Position::START, 1);
                    (world.snapshot(), read.err().map(|error| error.kind()))
                });
            }
            Ok(if polled.is_ok() {
                Did::Acted
            } else {
                Did::Idle
            })
        });
        let sink = Arc::clone(&at_failure);
        let nested = script(move |ctx| {
            if !inside.load(Ordering::Relaxed) {
                return Ok(Did::Idle);
            }
            *hold(&sink, "failed") = Some(ctx.world().snapshot());
            // Only an adapter read consumes this fault; snapshots leave it armed.
            ctx.world().host().intake().fail_next_reads(&source(0), 1);
            Err(Failure {
                id: FailureId::UnclassifiedError,
                detail: "the nested step's failure".to_owned(),
            })
        });
        let slots = vec![vec![outer], vec![nested]];
        let report = run(scenario(slots, arrivals(4)), CASE, seed, Oracle::On);
        let held = hold(&at_failure, "failed").clone();
        let Some(held) = held else { continue };
        nested_failures += 1;
        let id = report.failure.map(|failure| failure.id);
        assert_eq!(id, Some(FailureId::UnclassifiedError), "seed {seed}");
        let (behind, read_error) = hold(&behind_verb, "behind")
            .clone()
            .expect("the outer verb returned after the nested failure");
        assert_eq!(
            behind, held,
            "seed {seed}: the world behind the outer verb is the world at the failure"
        );
        assert_eq!(
            read_error,
            Some(PortErrorKind::Unavailable),
            "seed {seed}: the outer call consumed the adapter's next read fault"
        );
    }
    assert!(nested_failures > 0, "some seed nests the failing step");
}

#[test]
fn a_slot_s_decision_behind_the_failure_writes_no_trace_record() {
    const MARK: u16 = 0x02ff;
    let marking = |fail: bool| {
        let mut polled = false;
        let stepper = script(move |ctx| {
            if polled {
                return Ok(Did::Idle);
            }
            polled = true;
            let taken_in = ctx.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            ctx.decide(MARK, 1);
            taken(taken_in.map(|_| ())).map(|_| Did::Acted)
        });
        let check: crate::engine::TestCheck = Box::new(move |_, _, ordinal| {
            if fail && ordinal == 2 {
                violation("T.first-change")
            } else {
                Tally::default()
            }
        });
        let hooks = Hooks {
            check: Some(check),
            ..Hooks::default()
        };
        let scenario = calm(scenario(vec![vec![stepper]], one_arrival()));
        execute(scenario, CASE, 0, Oracle::On, hooks).0
    };
    let marks = |report: &Report| {
        let records = report.trace.records();
        records.iter().filter(|d| d.kind == MARK).count()
    };
    let (failed, passing) = (marking(true), marking(false));
    passed(&passing);
    assert!(
        marks(&passing) > 0,
        "the slot's decisions stand in a passing run's trace"
    );
    let id = failed.failure.as_ref().map(|failure| failure.id.clone());
    assert_eq!(id, Some(FailureId::Clause("T.first-change".to_owned())));
    assert_eq!(
        marks(&failed),
        0,
        "the decision behind the failing commit is not recorded"
    );
}

#[test]
fn a_word_that_a_role_step_reports_stands_in_the_report() {
    let mut told = false;
    let teller = script(move |ctx| {
        if told {
            return Ok(Did::Idle);
        }
        told = true;
        ctx.changed(Word::Duplicate);
        Ok(Did::Acted)
    });
    assert_eq!(crate::seed::cohort(0), 0);
    let report = run(
        scenario(vec![vec![teller]], Vec::new()),
        CASE,
        0,
        Oracle::On,
    );
    passed(&report);
    let words: Vec<Word> = report.words.iter().copied().collect();
    assert_eq!(words, [Word::Duplicate]);
}

#[test]
fn the_liveness_clock_skips_the_deadline_of_a_wait_that_left_open() {
    let stored = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&stored);
    let mut stage = 0;
    let role = holder(move |ctx, _, lease| {
        stage += 1;
        match stage {
            1 => {
                let request = super::wait_request(ctx);
                let verb = Verb::RegisterWait(correlation());
                let result = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.register_wait(&lease, request)
                });
                Some(taken(result.map(|_| ())))
            }
            2 => {
                let verb = Verb::CancelTask(lease.task);
                let result = ctx.call(verb, None, |kernel| kernel.cancel_task(lease.task));
                let wait = ctx.world().snapshot().wait(correlation()).cloned();
                *hold(&seen, "stored") = wait.map(|wait| (wait.state, wait.deadline));
                Some(taken(result))
            }
            _ => None,
        }
    });
    let report = run(
        calm(scenario(vec![vec![pump(), role]], one_arrival())),
        CASE,
        0,
        Oracle::On,
    );
    passed(&report);
    let (state, deadline) = hold(&stored, "stored").expect("the wait is stored");
    assert_ne!(
        state,
        tod_core::records::WaitState::Open,
        "the cancel settles the wait"
    );
    assert!(
        deadline > crate::engine::STORE_START,
        "its deadline stands ahead of the store's time"
    );
    assert_eq!(clock_moves(&report), Vec::<u64>::new(), "{}", report.line());
}

fn fired(report: &Report) -> Option<u64> {
    let records = report.trace.records();
    let fired = records.iter().find(|d| d.kind == crate::faults::KIND_FIRED);
    fired.map(|d| d.value)
}

/// Slot 0 registers its wait once, under its lease or, with `stale`, under that lease with the next token.
fn registering_once(stale: bool) -> Scenario {
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        if done {
            return None;
        }
        done = true;
        let token = lease.token.successor().expect("a later token");
        let token = if stale { token } else { lease.token };
        let held = tod_core::verbs::Lease::new(lease.task, token, lease.expires_at);
        let request = super::wait_request(ctx);
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&held), |kernel| {
            kernel.register_wait(&held, request)
        });
        ctx.drop_lease();
        Some(taken(result.map(|_| ())))
    });
    let idle = script(|_| Ok(Did::Idle));
    Scenario {
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[2])
        },
        ..scenario(vec![vec![pump(), role], vec![idle]], one_arrival())
    }
}

#[test]
fn a_holder_whose_token_the_store_does_not_hold_arms_no_episode_2() {
    let current = run(registering_once(false), CASE, 17, Oracle::Off);
    assert_eq!(
        fired(&current),
        Some(2),
        "the same call under the current lease fires the episode"
    );
    let report = run(registering_once(true), CASE, 17, Oracle::On);
    passed(&report);
    assert_eq!(fired(&report), None, "{}", report.line());
    assert_eq!(report.witnesses.get(witness::ROW_13_REGISTER_WAIT), None);
    assert_eq!(
        report.witnesses.get(witness::ROW_10),
        Some(&1),
        "{}",
        report.line()
    );
}

fn claim_answering(error: tod_kernel::KernelError) -> Report {
    let hooks = Hooks {
        ordered_claim: Some(error),
        ..Hooks::default()
    };
    execute(registering(&[2]), CASE, 17, Oracle::On, hooks).0
}

#[test]
fn an_unclassified_error_of_episode_2_s_claim_fails_the_run_and_a_refusal_passes() {
    let failed = claim_answering(tod_kernel::KernelError::IllegalTransition);
    let failure = failed
        .failure
        .as_ref()
        .expect("the claim's error fails the run");
    assert_eq!(
        failure.id,
        FailureId::UnclassifiedError,
        "{}",
        failure.detail
    );
    assert!(
        failure.detail.contains("IllegalTransition"),
        "{}",
        failure.detail
    );
    let refused = claim_answering(tod_kernel::KernelError::LeaseHeld);
    passed(&refused);
    assert_eq!(fired(&refused), Some(2));
    assert_eq!(
        refused.witnesses.get(witness::ROW_13_REGISTER_WAIT),
        None,
        "a claim that did not apply fences no holder: {}",
        refused.line()
    );
}

#[test]
fn episode_2_s_claim_of_a_finished_task_reads_as_moved_and_the_run_passes() {
    let (mut scenario, hooks) = under_the_mark(&[2], Ahead::PutAlone);
    let cell = hooks.run.clone().expect("the run's handle");
    let mut stage = 0;
    let role = holder(move |ctx, event, lease| {
        stage += 1;
        match stage {
            1 => {
                let step = tod_core::verbs::Step::new(
                    vec![event],
                    Vec::new(),
                    Vec::new(),
                    tod_core::verbs::StepEnd::Finish,
                );
                let verb = crate::roles::step_verb(&step);
                let result = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.commit_step(&lease, step)
                });
                Some(taken(result))
            }
            2 => {
                let request = super::wait_request(ctx);
                let ports = super::wrappers(&cell, ctx, SlotId(0));
                let run = hold(&cell, "run").upgrade().unwrap();
                let verb = Verb::RegisterWait(correlation());
                let put = ctx.call(verb, Some(&lease), |_| {
                    use tod_core::ports::record_store::{Expect, Record, Transaction};
                    let task = run.world.task(lease.task).expect("the lease's task");
                    let wait = tod_core::records::Wait::new(
                        request.correlation_id,
                        task.id,
                        request.trigger,
                        request.deadline,
                        request.cancel_rule,
                        task.scope,
                        task.compartment,
                        run.world.store_time(),
                    );
                    let cursor = Key::SourceCursor(source(0));
                    let stored = run.world.read(&cursor).expect("the stored cursor");
                    let planted = Transaction::new()
                        .put(Record::Wait(wait), Expect::Absent)
                        .put(stored, Expect::Absent);
                    let refused = ports.record_store.commit(planted);
                    let held = CommitError::Conflict(cursor);
                    assert_eq!(refused, Err(held), "the store holds the cursor");
                    Ok(())
                });
                Some(taken(put))
            }
            _ => None,
        }
    });
    scenario.slots[0][1] = role;
    let (report, _) = execute(scenario, CASE, 17, Oracle::On, hooks);
    passed(&report);
    assert_eq!(fired(&report), Some(2), "{}", report.line());
    assert_eq!(report.witnesses.get(witness::ROW_13_REGISTER_WAIT), None);
}

#[test]
fn an_acknowledgement_ahead_of_the_stored_position_fails_the_run_with_i1_b() {
    let mut done = false;
    let ahead = script(move |ctx| {
        if done {
            return Ok(Did::Idle);
        }
        done = true;
        let through = tod_core::records::Position::new(1).expect("the first position");
        let intake = ctx.world().host().intake();
        tod_core::ports::intake::Intake::ack(intake, &source(0), through).expect("the host's ack");
        let taken_in = ctx.call(Verb::Intake(source(1)), None, |kernel| {
            kernel.intake(&source(1), 1)
        });
        taken(taken_in.map(|_| ())).map(|_| Did::Acted)
    });
    let arrivals = vec![
        Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(|_| arrival("k0")),
        },
        Push {
            source: 1,
            ready: Box::new(|_| true),
            content: Box::new(|_| arrival("x0")),
        },
    ];
    let report = run(
        calm(scenario(vec![vec![ahead]], arrivals)),
        CASE,
        0,
        Oracle::On,
    );
    let failure = report.failure.as_ref().expect("the next snapshot fails");
    assert_eq!(
        failure.id,
        FailureId::Clause("I1.b".to_owned()),
        "{}",
        failure.detail
    );
}

#[test]
fn a_sought_answer_is_taken_at_each_new_read_and_kept_at_a_repeated_one() {
    use tod_core::ports::record_store::{IndexEntry, Record, Versioned};
    use tod_core::predicates::Snapshot;
    use tod_core::records::{
        CancelRule, CompartmentId, FencingToken, ScopeId, Serves, Task, TaskId, Trigger, Wait,
        WaitState, WorkerId,
    };
    use tod_core::verbs::Lease;

    use crate::engine::Sought;
    use crate::ports::{Asked, Engine, Found, Reading};
    use crate::world::testing::START;
    let scope = ScopeId::mint(START, 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let id = TaskId::mint(START, 2).expect("a time inside the id range");
    let token = FencingToken::INITIAL.successor().expect("a granted token");
    let mut task = Task::new(id, Serves::Goal, scope, home, START);
    (task.lease_holder, task.lease_expires_at) = (WorkerId::mint(START, 3), Some(START));
    task.fencing_token = token;
    let view = |state: Option<WaitState>| {
        let stored = state.map(|state| {
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let mut wait = Wait::new(correlation(), id, trigger, START, rule, scope, home, START);
            wait.state = state;
            Record::Wait(wait)
        });
        let rows = std::iter::once(Record::Task(task.clone())).chain(stored);
        let rows = rows.map(|row| Versioned::new(row, 1));
        Snapshot::new(START, rows, Vec::new(), Vec::new())
    };
    let verb = Verb::RegisterWait(correlation());
    let lease = Lease::new(id, token, START);
    let mut sought = Sought::open(&lease, &verb, &view(None));
    assert_eq!((sought.last, sought.fresh), (None, None));
    let (open, done) = (
        Some(Found::Stored(WaitState::Open)),
        Some(Found::Stored(WaitState::Completed)),
    );
    let opened = Sought::open(&lease, &verb, &view(Some(WaitState::Open)));
    assert_eq!(
        (opened.last, opened.fresh),
        (open, open),
        "an open takes the answer"
    );
    sought.take(&view(Some(WaitState::Open)));
    assert_eq!(
        (sought.last, sought.fresh),
        (open, None),
        "a judged state alone"
    );
    let row = |version| Reading {
        asked: Asked::Row,
        rows: vec![(Key::Wait(correlation()), version)],
    };
    sought.read(row(Some(1)));
    assert_eq!(sought.fresh, open, "a new reading takes the last answer");
    sought.take(&view(Some(WaitState::Completed)));
    sought.read(row(Some(1)));
    assert_eq!(sought.fresh, open, "a repeated reading keeps the cut");
    sought.read(row(Some(2)));
    assert_eq!(sought.fresh, done, "the same key at another version");
    sought.take(&view(Some(WaitState::Open)));
    sought.read(row(Some(1)));
    assert_eq!(sought.fresh, done, "a reading repeated behind another");
    let empty = || Reading {
        asked: Asked::Page(IndexEntry::ChildOf(id), None),
        rows: Vec::new(),
    };
    sought.take(&view(None));
    sought.read(empty());
    assert_eq!(sought.fresh, None, "an empty page asked first");
    sought.take(&view(Some(WaitState::Open)));
    sought.read(empty());
    assert_eq!(sought.fresh, None, "the empty page asked again");
    sought.take(&view(Some(WaitState::Completed)));
    sought.read(Reading {
        asked: Asked::Open(id, None),
        rows: Vec::new(),
    });
    assert_eq!(sought.fresh, done, "an empty page of another ask");
    sought.take(&view(Some(WaitState::Open)));
    let (idle, planted) = (SlotId(7), Mutex::new(Some(sought)));
    let answers = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&answers);
    let hooks = Hooks {
        judgment: Some(Box::new(move |run, _, _| {
            if let Some(sought) = hold(&planted, "planted").take() {
                run.core().sought.insert(idle, sought);
                let first = run.found(idle);
                run.reading(idle, &|| row(Some(3)));
                hold(&sink, "answers").extend([first, run.found(idle)]);
                run.core().sought.remove(&idle);
            }
        })),
        ..Hooks::default()
    };
    let (report, _) = execute(pumps(1), CASE, 0, Oracle::On, hooks);
    passed(&report);
    let cut = vec![Some(done); 2];
    assert_eq!(*hold(&answers, "answers"), cut, "the run answers the cut");
}

type Dispatched = (
    Result<tod_core::records::OperationState, tod_kernel::KernelError>,
    Option<Option<crate::ports::Found>>,
    Result<(), Failure>,
    Option<Option<crate::ports::Found>>,
);

type Send = fn(
    &tod_kernel::Kernel,
    &tod_core::verbs::Lease,
    tod_core::records::OperationId,
) -> Result<tod_core::records::OperationState, tod_kernel::KernelError>;

/// The role takes one action per step under the lease for the first arrival's task. The host grants publish
/// authority for `to` throughout the task's scope chain.
fn dispatched_behind(
    to: tod_core::records::DestinationId,
    edit: fn(&crate::slot::SlotContext, &tod_core::verbs::Lease, tod_core::records::OperationId),
    send: Send,
) -> (Report, Option<Dispatched>) {
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::EffectKind;
    use tod_core::verbs::EffectRequest;

    use crate::ports::Engine;
    use crate::roles::settled;
    let seen: Arc<Mutex<Option<Dispatched>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let engine = Arc::new(Mutex::new(std::sync::Weak::<crate::engine::Run>::new()));
    let hooks = Hooks {
        run: Some(Arc::clone(&engine)),
        ..Hooks::default()
    };
    let mut dispatch = None;
    let (mut acts, mut sent) = (0, None);
    let role = holder(move |ctx, _, lease| {
        acts += 1;
        match acts {
            1 => {
                let mut next = ctx.world().task(lease.task).map(|task| task.scope);
                let mut grant = Transaction::new();
                while let Some(id) = next
                    && let Some(held) = ctx.world().stored(&Key::Scope(id))
                    && let (version, Record::Scope(mut scope)) =
                        (held.version(), held.into_record())
                {
                    next = scope.parent;
                    scope.authority = scope.authority.with_publish(to.clone());
                    grant = grant.put(Record::Scope(scope), Expect::Version(version));
                }
                let store = ctx.world().host().record_store();
                store.commit(grant).expect("the grant commits");
                Some(Ok(None))
            }
            2 => {
                let kind = EffectKind::new("send").expect("a valid label");
                let request = EffectRequest::new(kind, to.clone(), b"hello".to_vec());
                let verb = Verb::RequestEffect(to.clone());
                let stored = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.request_effect(&lease, request)
                });
                sent = Some(stored.expect("the request stores its intent"));
                Some(Ok(None))
            }
            3 => {
                edit(ctx, &lease, sent?);
                Some(Ok(None))
            }
            4 => {
                let id = sent?;
                let answer = ctx.call(Verb::Dispatch(id), Some(&lease), |kernel| {
                    send(kernel, &lease, id)
                });
                let watched = ctx.found();
                let judged = settled(ctx, id, &answer);
                dispatch = Some((answer, watched, judged));
                assert_eq!(
                    ctx.found(),
                    watched,
                    "dispatch is the only verb in this step"
                );
                Some(Ok(None))
            }
            5 => {
                let verb = Verb::CancelTask(lease.task);
                let (answer, watched, judged) =
                    dispatch.take().expect("dispatch precedes cancellation");
                let result = ctx.call(verb, None, |kernel| {
                    let run = hold(&engine, "engine").upgrade().expect("live run");
                    *hold(&sink, "seen") = Some((answer, watched, judged, run.found(SlotId(0))));
                    kernel.cancel_task(lease.task)
                });
                Some(taken(result))
            }
            _ => None,
        }
    });
    let (report, _) = execute(
        calm(scenario(vec![vec![pump(), role]], one_arrival())),
        CASE,
        0,
        Oracle::On,
        hooks,
    );
    let seen = hold(&seen, "seen").take();
    (report, seen)
}

/// `host_put` applies `edit` to the row at `key` and writes it through the unwrapped host handle, using the stored
/// version as the write precondition.
fn host_put(
    ctx: &crate::slot::SlotContext,
    key: &Key,
    edit: impl FnOnce(&mut tod_core::ports::record_store::Record),
) {
    use tod_core::ports::record_store::{Expect, RecordStore, Transaction};
    let held = ctx.world().stored(key).expect("a stored row");
    let version = held.version();
    let mut row = held.into_record();
    edit(&mut row);
    let put = Transaction::new().put(row, Expect::Version(version));
    let store = ctx.world().host().record_store();
    store.commit(put).expect("the host's put commits");
}

#[test]
fn a_send_to_the_owner_that_its_header_alone_denies_is_left_unjudged() {
    use tod_core::message::OWNER;
    use tod_core::ports::record_store::Record;
    use tod_core::records::DestinationId;
    use tod_kernel::{DenialKind, KernelError};
    let owner = DestinationId::new(OWNER).expect("the owner's destination");
    let (report, seen) = dispatched_behind(
        owner,
        |ctx, _, id| {
            let blobs = ctx.world().host().ports().blob_store;
            host_put(ctx, &Key::Operation(id), |row| {
                if let Record::Operation(operation) = row {
                    let swapped = blobs.put(operation.compartment, b"no header");
                    operation.payload_hash = swapped.expect("the blob is stored");
                }
            });
        },
        |kernel, lease, id| kernel.dispatch(lease, id),
    );
    passed(&report);
    let (answer, watched, judged, later) = seen.expect("the role dispatched");
    assert_eq!(answer, Err(KernelError::Denied(DenialKind::Publish)));
    assert_eq!(watched, Some(None));
    assert_eq!(judged, Ok(()));
    assert_eq!(later, None, "a start mark drops the slot's watch");
}

fn readdressed(
    ctx: &crate::slot::SlotContext,
    id: tod_core::records::OperationId,
    to: fn(&mut tod_core::message::Message<'_>),
) {
    use tod_core::message;
    use tod_core::ports::record_store::Record;
    let blobs = ctx.world().host().ports().blob_store;
    host_put(ctx, &Key::Operation(id), |row| {
        let Record::Operation(operation) = row else {
            panic!("an operation under its key: {row:?}");
        };
        let home = operation.compartment;
        let stored = blobs.get(home, &operation.payload_hash).expect("a read");
        let stored = stored.expect("the request's payload");
        let own = message::read(&stored).expect("the kernel's header");
        let mut moved = own.clone();
        to(&mut moved);
        assert_ne!(moved, own, "another task or scope");
        let bytes = message::envelope(moved.task, moved.scope, &moved.label, moved.body);
        operation.payload_hash = blobs.put(home, &bytes).expect("the blob is stored");
    });
}

fn left_unjudged(
    edit: fn(&crate::slot::SlotContext, &tod_core::verbs::Lease, tod_core::records::OperationId),
) {
    use tod_core::{message::OWNER, records::DestinationId};
    use tod_kernel::{DenialKind, KernelError};
    let owner = DestinationId::new(OWNER).expect("the owner's destination");
    let (report, seen) =
        dispatched_behind(owner, edit, |kernel, lease, id| kernel.dispatch(lease, id));
    passed(&report);
    let (answer, watched, judged, later) = seen.expect("the role dispatched");
    assert_eq!(answer, Err(KernelError::Denied(DenialKind::Publish)));
    assert_eq!(watched, Some(None));
    assert_eq!(judged, Ok(()));
    assert_eq!(later, None, "a start mark drops the slot's watch");
}

#[test]
fn a_send_to_the_owner_under_another_task_s_header_is_left_unjudged() {
    left_unjudged(|ctx, _, id| {
        readdressed(ctx, id, |header| {
            let other = tod_core::records::TaskId::mint(crate::engine::STORE_START, 7);
            header.task = other.expect("an id");
        });
    });
}

#[test]
fn a_send_to_the_owner_under_another_scope_s_header_is_left_unjudged() {
    left_unjudged(|ctx, _, id| {
        readdressed(ctx, id, |header| {
            let other = tod_core::records::ScopeId::mint(crate::engine::STORE_START, 7);
            header.scope = other.expect("an id");
        });
    });
}

#[test]
fn a_wrong_denial_of_a_matching_send_to_the_owner_fails() {
    use tod_core::message::OWNER;
    use tod_core::records::DestinationId;
    use tod_kernel::{DenialKind, KernelError};
    let (report, seen) = dispatched_behind(
        DestinationId::new(OWNER).expect("the owner's destination"),
        |_, _, _| (),
        |_, _, _| Err(KernelError::Denied(DenialKind::Publish)),
    );
    passed(&report);
    let (_, watched, judged, _) = seen.expect("the role dispatched");
    assert_eq!(watched, Some(None));
    let unclassified = Failure {
        id: FailureId::UnclassifiedError,
        detail: "Denied(Publish)".to_owned(),
    };
    assert_eq!(judged, Err(unclassified));
}

#[test]
fn a_wrong_denial_of_a_send_to_the_owner_whose_payload_or_task_is_absent_fails() {
    use tod_core::ports::record_store::Record;
    use tod_core::records::{ContentHash, DestinationId};
    use tod_core::{message::OWNER, records::TaskId};
    use tod_kernel::{DenialKind, KernelError};
    type Edit =
        fn(&crate::slot::SlotContext, &tod_core::verbs::Lease, tod_core::records::OperationId);
    let edits: [(&str, Edit); 2] = [
        ("the payload", |ctx, _, id| {
            host_put(ctx, &Key::Operation(id), |row| {
                let Record::Operation(operation) = row else {
                    panic!("an operation under its key: {row:?}");
                };
                operation.payload_hash = ContentHash::of(b"no stored blob");
            });
        }),
        ("the task", |ctx, _, id| {
            host_put(ctx, &Key::Operation(id), |row| {
                let Record::Operation(operation) = row else {
                    panic!("an operation under its key: {row:?}");
                };
                let absent = TaskId::mint(crate::engine::STORE_START, 7);
                operation.task = absent.expect("an id");
            });
        }),
    ];
    for (what, edit) in edits {
        let (_, seen) = dispatched_behind(
            DestinationId::new(OWNER).expect("the owner's destination"),
            edit,
            |_, _, _| Err(KernelError::Denied(DenialKind::Publish)),
        );
        let (_, watched, judged, _) = seen.expect("the role dispatched");
        assert_eq!(watched, Some(None), "{what}");
        let unclassified = Failure {
            id: FailureId::UnclassifiedError,
            detail: "Denied(Publish)".to_owned(),
        };
        assert_eq!(judged, Err(unclassified), "{what}");
    }
}

#[test]
fn a_wrong_denial_of_a_send_whose_operation_the_store_does_not_hold_fails() {
    use tod_core::records::{CompartmentId, EffectKind, OperationId, ScopeId, Serves};
    use tod_kernel::{DenialKind, KernelError};

    use crate::roles::settled;
    let seen = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&seen);
    let mut dispatched = false;
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut dispatched, true) {
            return None;
        }
        let scope = ScopeId::mint(crate::engine::STORE_START, 7).expect("an id");
        let kind = EffectKind::new("send").expect("a valid label");
        let home = CompartmentId::of(scope);
        let id = OperationId::derive(home, lease.task, Serves::Goal, &kind, &to(0));
        let stored = ctx.world().stored(&Key::Operation(id)).is_some();
        let answer = ctx.call(Verb::Dispatch(id), Some(&lease), |_| {
            Err(KernelError::Denied(DenialKind::Publish))
        });
        let watched = ctx.found();
        *hold(&sink, "seen") = Some((stored, watched, settled(ctx, id, &answer)));
        Some(Ok(None))
    });
    let case = calm(scenario(vec![vec![pump(), role]], one_arrival()));
    let _ = execute(case, CASE, 0, Oracle::On, Hooks::default());
    let (stored, watched, judged) = hold(&seen, "seen").take().expect("the role dispatched");
    assert!(!stored, "the store holds no row of the operation");
    assert_eq!(watched, Some(None));
    let unclassified = Failure {
        id: FailureId::UnclassifiedError,
        detail: "Denied(Publish)".to_owned(),
    };
    assert_eq!(judged, Err(unclassified));
}

#[test]
fn a_denied_send_whose_stored_rows_admit_it_fails_as_an_unclassified_error() {
    use tod_kernel::{DenialKind, KernelError};
    let (report, seen) = dispatched_behind(
        to(0),
        |_, _, _| (),
        |_, _, _| Err(KernelError::Denied(DenialKind::Publish)),
    );
    passed(&report);
    let (answer, watched, judged, later) = seen.expect("the role dispatched");
    assert_eq!(answer, Err(KernelError::Denied(DenialKind::Publish)));
    assert_eq!(watched, Some(None));
    let unclassified = Failure {
        id: FailureId::UnclassifiedError,
        detail: "Denied(Publish)".to_owned(),
    };
    assert_eq!(judged, Err(unclassified));
    assert_eq!(later, None, "a start mark drops the slot's watch");
}
