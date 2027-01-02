use std::fmt::Debug;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tod_core::ports::record_store::PageLimit;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{DeliveryId, DeliveryKey, Event, EventId, Key, Timestamp, WorkerId};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd};
use tod_kernel::{EndCause, Kernel, KernelError, PassKind, RunLimits, WorkerPass};

use super::{
    CASE, Hooks, arrival, correlation, execute, held_pump, one_arrival, passed, pump, run,
    run_handle, scenario, script, source, to, wait_request, witness,
};
use crate::engine::{Run, after};
use crate::liveness::PASS_CREDIT;
use crate::plan_tasks::TaskPlan;
use crate::plan_waits;
use crate::ports::{
    Asked, Call, Engine, Grant, Keys, Leased, Method, PassMark, Slack, SlotId, Verb, hold,
};
use crate::report::{FailureId, Oracle, Report};
use crate::roles::worker::Stepper;
use crate::roles::{Did, Role};
use crate::scenarios::waits::{I6_CRASH_SHAPE, I6_WORKER};
use crate::scenarios::{Push, Scenario, tasks};
use crate::slot::{Phase, SlotContext};

const MOST_CALLS: u32 = 8_000;
const FAULT_STOP: &str =
    "; the pass credit of the fault phase stopped at its ceiling of 1200 port calls";
const LIVENESS_STOP: &str =
    "; the pass credit of the liveness phase stopped at its ceiling of 1200 port calls";

const fn answers(did: PassKind) -> WorkerPass {
    WorkerPass {
        renewed: false,
        did,
    }
}

fn with_a_stopped_plan(mut act: impl FnMut(&mut SlotContext, &Kernel, &Run) + Send + 'static) {
    let (hooks, handle) = run_handle();
    let done = Arc::new(Mutex::new(false));
    let acted = Arc::clone(&done);
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Fault || *hold(&acted, "acted") {
            return Ok(Did::Idle);
        }
        let run = hold(&handle, "run").upgrade().expect("a live run");
        let stored = ctx.world().pending_events(&source(0));
        assert_eq!(stored.len(), 1, "one stored event");
        let worker = WorkerId::mint(crate::engine::STORE_START, 98).expect("an id");
        let kernel = Kernel::new(ctx.ports(), worker);
        act(ctx, &kernel, &run);
        *hold(&acted, "acted") = true;
        Ok(Did::Acted)
    });
    let case = scenario(vec![vec![pump()], vec![role]], one_arrival());
    let (report, _) = execute(case, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    assert!(*hold(&done, "acted"), "the role acted");
}

fn credit(run: &Run) -> u32 {
    run.core().credit[1]
}

fn read(kernel: &Kernel) {
    let taken = kernel.intake(&source(0), 1).expect("an intake");
    assert_eq!(taken.stored, []);
}

#[test]
fn a_swept_pass_s_seeking_round_counts_until_two_sweeps_are_spent() {
    for did in [PassKind::Quiet, PassKind::Idle] {
        with_a_stopped_plan(move |ctx, kernel, run| {
            ctx.scans(&source(0), PageLimit::new(1).expect("a page of one row"));
            let credits = [(); 8].map(|()| {
                ctx.marked(None, &[], || {
                    read(kernel);
                    answers(did.clone())
                });
                credit(run)
            });
            assert_eq!(credits, [16, 32, 48, 64, 80, 80, 80, 80], "{did:?}");
        });
    }
}

#[test]
fn a_rested_slot_gains_credit_again_behind_a_pass_that_is_not_slack() {
    with_a_stopped_plan(|ctx, kernel, run| {
        let pass = |reads: usize, did| {
            ctx.marked(None, &[], || {
                (0..reads).for_each(|_| read(kernel));
                answers(did)
            });
            credit(run)
        };
        assert_eq!(pass(1, PassKind::Quiet), 16);
        assert_eq!(pass(1, PassKind::Quiet), 16, "a rested slot");
        assert_eq!(pass(0, PassKind::Ended(EndCause::PeerGone)), 16);
        assert_eq!(pass(1, PassKind::Quiet), 32, "the rest was lifted");
        assert_eq!(pass(0, PassKind::Started), 60, "a run's start");
        assert_eq!(pass(0, PassKind::Ended(EndCause::PeerGone)), 60);
        read(kernel);
        assert_eq!(credit(run), 60, "a read outside the marks");
    });
}

#[test]
fn a_rested_slot_gains_credit_again_behind_a_change_from_outside_its_passes() {
    with_a_stopped_plan(|ctx, kernel, run| {
        let pass = || {
            ctx.marked(None, &[], || {
                read(kernel);
                answers(PassKind::Quiet)
            });
            credit(run)
        };
        assert_eq!([pass(), pass()], [16, 16], "a rested slot");
        run.move_store(crate::roles::fixture::past(ctx.world().store_time()));
        assert_eq!(credit(run), 16, "the move of the clock");
        assert_eq!([pass(), pass()], [32, 32], "behind the move");
        read(kernel);
        assert_eq!(credit(run), 32, "the slot's commit outside the marks");
        assert_eq!([pass(), pass()], [48, 48], "behind the commit");
    });
}

#[test]
fn a_call_that_is_no_intake_read_gains_no_credit() {
    with_a_stopped_plan(|ctx, kernel, run| {
        ctx.marked(None, &[], || {
            ctx.store().now().expect("a clock read");
            assert_eq!(credit(run), 0, "ahead of the intake read");
            read(kernel);
            assert_eq!(credit(run), 16);
            answers(PassKind::Ended(EndCause::PeerGone))
        });
        ctx.marked(None, &[], || {
            ctx.store().now().expect("a clock read");
            answers(PassKind::Quiet)
        });
        assert_eq!(credit(run), 16, "a pass with no intake read");
    });
}

#[test]
fn a_pass_s_second_intake_read_gains_no_credit() {
    with_a_stopped_plan(|ctx, kernel, run| {
        ctx.marked(None, &[], || {
            read(kernel);
            assert_eq!(credit(run), 16);
            read(kernel);
            answers(PassKind::Quiet)
        });
        assert_eq!(credit(run), 16);
    });
}

fn spun(
    slots: usize,
    seed: u64,
    most: u32,
    step: impl Fn(&mut SlotContext) -> Did + Clone + Send + 'static,
) -> String {
    let passes = Arc::new(AtomicU32::new(0));
    let role = |_| {
        let (made, step) = (Arc::clone(&passes), step.clone());
        vec![script(move |ctx| {
            if made.fetch_add(1, Ordering::Relaxed) >= most {
                return Ok(Did::Idle);
            }
            Ok(step(ctx))
        })]
    };
    let case = scenario((0..slots).map(role).collect(), Vec::new());
    let report = run(case, CASE, seed, Oracle::Off);
    let failure = report.failure.expect("the spin ends the run");
    let made = passes.load(Ordering::Relaxed);
    assert!(made < most, "seed {seed}: {made} passes");
    assert_eq!(failure.id, FailureId::LivenessBound, "seed {seed}");
    let text = "the liveness phase reached its bound of ";
    assert!(failure.detail.starts_with(text), "{}", failure.detail);
    failure.detail
}

fn idle_pass(ctx: &mut SlotContext) {
    let page = PageLimit::new(4).expect("a page of four rows");
    if !ctx.is_hired() {
        let limits = RunLimits::new(u32::MAX, u64::MAX, page);
        ctx.hire(InMemoryRunner::default(), source(0), limits);
    }
    let pass = ctx.pass(None, &[]).expect("the slot's worker");
    assert!(matches!(pass.did, PassKind::Idle | PassKind::Quiet));
}

#[test]
fn a_slot_that_passes_an_idle_worker_at_every_step_ends_at_the_liveness_bound() {
    for seed in 0..8 {
        let detail = spun(1, seed, 256, |ctx| {
            idle_pass(ctx);
            Did::Acted
        });
        let text = "of 44 port calls, 28 planned and 16 for the passes of its workers";
        assert!(detail.contains(text), "seed {seed}: {detail}");
        assert!(!detail.contains("ceiling"), "seed {seed}: {detail}");
    }
}

#[test]
fn two_slots_that_each_pass_an_idle_worker_end_at_the_liveness_bound() {
    for seed in 0..8 {
        let detail = spun(2, seed, 256, |ctx| {
            ctx.world()
                .move_store(after(ctx.world().store_time(), 1_000));
            idle_pass(ctx);
            Did::Idle
        });
        let text = format!("{PASS_CREDIT} for the passes of its workers");
        assert!(detail.contains(&text), "seed {seed}: {detail}");
        assert!(detail.contains(LIVENESS_STOP), "seed {seed}: {detail}");
    }
}

#[test]
fn two_slots_that_each_pass_an_idle_worker_inside_the_bound_end_with_no_failure() {
    for seed in 0..8 {
        let live = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let role = |_| {
            let live = Arc::clone(&live);
            vec![script(move |ctx| {
                live.store(ctx.phase() == Phase::Liveness, Ordering::Relaxed);
                idle_pass(ctx);
                Ok(Did::Idle)
            })]
        };
        let case = scenario((0..2).map(role).collect(), Vec::new());
        let (log, noted) = (Arc::clone(&calls), Arc::clone(&live));
        let hooks = Hooks {
            watch: Some(Box::new(move |slot, call, _, _| {
                let kept = matches!(call.method, Method::Commit | Method::Ack);
                if kept && noted.load(Ordering::Relaxed) {
                    hold(&log, "calls").push((slot, call.method));
                }
            })),
            ..Hooks::default()
        };
        let (report, _) = execute(case, CASE, seed, Oracle::Off, hooks);
        passed(&report);
        let calls = hold(&calls, "calls");
        let commit = |(_, method): &(SlotId, Method)| *method == Method::Commit;
        let commits = calls.iter().filter(|call| commit(call)).count();
        assert!(commits <= 1, "seed {seed}: {calls:?}");
        let rest = calls.iter().rposition(commit).map_or(0, |at| at + 1);
        for slot in [SlotId(0), SlotId(1)] {
            let acked = calls[rest..].contains(&(slot, Method::Ack));
            assert!(acked, "seed {seed}: {slot:?} in {calls:?}");
        }
    }
}

#[test]
fn a_slot_whose_every_pass_is_cheap_and_not_slack_ends_at_the_liveness_bound() {
    for seed in 0..8 {
        let detail = spun(1, seed, 512, |ctx| {
            let kernel = Kernel::new(ctx.ports(), ctx.worker());
            ctx.marked(None, &[], || {
                let _ = kernel.intake(&source(0), 1);
                answers(PassKind::Claimed)
            });
            Did::Acted
        });
        let text = format!("{PASS_CREDIT} for the passes of its workers");
        assert!(detail.contains(&text), "seed {seed}: {detail}");
        assert!(detail.contains(LIVENESS_STOP), "seed {seed}: {detail}");
    }
}

#[test]
fn each_phase_s_credit_stops_at_the_ceiling_and_the_failure_names_a_phase_that_lost_credit() {
    let cap = "the run reached its cap of";
    let bound = "the liveness phase reached its bound of";
    let rows = [
        ([75, 0], MOST_CALLS, [2_400, 0], (cap, 2_400), [false; 2]),
        ([76, 0], MOST_CALLS, [2_400, 0], (cap, 2_400), [true, false]),
        ([76, 76], 2_390, [2_390, 1_210], (cap, 3_600), [true; 2]),
        ([76, 0], 600, [600, 28], (bound, 28), [false; 2]),
        ([0, 75], 0, [0, 1_228], (bound, 1_228), [false; 2]),
        ([0, 76], 0, [0, 1_228], (bound, 1_228), [false, true]),
    ];
    for (passes, faults, calls, (text, figure), named) in rows {
        let mut entered = None;
        let role = script(move |ctx| {
            let phase = ctx.phase();
            if entered == Some(phase) {
                return Ok(Did::Idle);
            }
            entered = Some(phase);
            let (at, most) = match phase {
                Phase::Fault => (0, faults),
                Phase::Liveness => (1, MOST_CALLS),
            };
            let kernel = Kernel::new(ctx.ports(), ctx.worker());
            for _ in 0..passes[at] {
                ctx.marked(None, &[], || {
                    read(&kernel);
                    answers(PassKind::Claimed)
                });
            }
            let _ = (6 * passes[at]..most).find(|_| ctx.store().now().is_err());
            Ok(Did::Acted)
        });
        let hooks = Hooks {
            forced: Some(Box::new(|_, _| Some(Grant::Proceed))),
            ..Hooks::default()
        };
        let case = scenario(vec![vec![role]], Vec::new());
        let (report, _) = execute(case, CASE, 0, Oracle::Off, hooks);
        let at = format!("{passes:?} passes and {faults} calls");
        assert_eq!([report.fault_calls, report.liveness_calls], calls, "{at}");
        let failure = report.failure.expect("the loop reaches the bound");
        assert_eq!(failure.id, FailureId::LivenessBound, "{at}");
        let text = format!("{text} {figure} port calls");
        assert!(failure.detail.starts_with(&text), "{}", failure.detail);
        let stops = [FAULT_STOP, LIVENESS_STOP].map(|stop| failure.detail.contains(stop));
        assert_eq!(stops, named, "{}", failure.detail);
    }
}

#[test]
fn an_end_mark_that_holds_both_flags_credits_the_start_and_rests_the_slot() {
    with_a_stopped_plan(|ctx, kernel, run| {
        let slot = SlotId(1);
        let lease = None;
        run.pass(slot, PassMark::Start { lease, kept: &[] });
        let (started, slack) = (true, true);
        let mark = PassMark::End {
            started,
            slack,
            renewed: false,
            ended: false,
        };
        run.pass(slot, mark);
        assert_eq!(credit(run), 28);
        ctx.marked(None, &[], || {
            read(kernel);
            answers(PassKind::Quiet)
        });
        assert_eq!(credit(run), 28, "a rested slot");
    });
}

#[test]
fn a_pass_s_commit_starts_a_task_from_the_one_event_it_binds_to_it() {
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{
        CompartmentId, ContentHash, Event, EventId, EventKind, Key, ScopeId, Serves, Task, TaskId,
    };
    with_a_stopped_plan(|ctx, _, run| {
        let at = crate::engine::STORE_START;
        let scope = ScopeId::mint(at, 1).expect("an id");
        let home = CompartmentId::of(scope);
        let task = |n| TaskId::mint(at, n).expect("an id");
        let event = |n| EventId::mint(at, n).expect("an id");
        let commit = |put: Option<u128>, events: &[(u128, u128)]| {
            let rows = put.map(|n| Record::Task(Task::new(task(n), Serves::Goal, scope, home, at)));
            let bound = events.iter().map(|&(n, of)| {
                let key = DeliveryKey::new(&format!("e{n}")).expect("a valid key");
                let kind = EventKind::new("reply").expect("a valid label");
                let hash = ContentHash::of(b"payload");
                let delivery = DeliveryId::new(source(0), key);
                let mut row = Event::new(event(n), delivery, kind, hash, scope, home, at);
                row.task = Some(task(of));
                Record::Event(row)
            });
            let held = |key: &Key| ctx.world().stored(key).map(|row| row.version());
            let puts = rows.into_iter().chain(bound);
            let puts = puts.fold(Transaction::new(), |puts, row| {
                let expect = held(&row.key()).map_or(Expect::Absent, Expect::Version);
                puts.put(row, expect)
            });
            ctx.store().commit(puts).expect("the commit applies");
        };
        let start = |n| run.core().paths.starts.get(&task(n)).copied();
        ctx.marked(None, &[], || {
            commit(Some(20), &[(30, 20), (31, 20)]);
            assert_eq!(start(20), None, "two events of one task");
            commit(Some(21), &[(32, 20)]);
            assert_eq!(start(21), None, "no event of the task");
            commit(None, &[(33, 21)]);
            assert_eq!(start(21), None, "an event without its task");
            commit(Some(22), &[(34, 22), (35, 20)]);
            assert_eq!(start(22), Some(event(34)), "one event of the task");
            commit(Some(22), &[(36, 22)]);
            assert_eq!(start(22), Some(event(34)), "a later event");
            answers(PassKind::Claimed)
        });
    });
}

fn worker_s_case(seed: u64) -> (Scenario, SlotId, Stepper) {
    let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_WORKER, seed);
    plan.worker = true;
    let case = tasks::scenario(&plan, &I6_CRASH_SHAPE);
    let slot = u16::try_from(case.slots.len()).expect("a small count");
    (case, SlotId(slot), Stepper::new(Arc::new(plan)))
}

#[test]
fn no_pass_of_the_stepper_starts_while_the_engine_holds_its_slot_at_rest() {
    use crate::roles::worker::witness;
    let rested_starts = Arc::new(AtomicU32::new(0));
    let mut swept = 0;
    for seed in 0..32 {
        let (hooks, handle) = run_handle();
        let (mut case, slot, mut stepper) = worker_s_case(seed);
        let count = Arc::clone(&rested_starts);
        case.slots.push(vec![script(move |ctx| {
            let run = hold(&handle, "run").upgrade().expect("a live run");
            let rests = {
                let core = run.core();
                core.passes.get(&slot).is_some_and(|passes| {
                    let pair = (core.changes.wrapping_sub(passes.own), core.phase);
                    passes.slack == Some((pair, Slack::Rested))
                })
            };
            let counters = ctx.counters();
            let did = stepper.step(ctx);
            if rests && ctx.counters() != counters {
                count.fetch_add(1, Ordering::Relaxed);
            }
            did
        })]);
        let (report, _) = execute(case, I6_WORKER, seed, Oracle::On, hooks);
        passed(&report);
        swept += report.witnesses.get(witness::SWEPT).copied().unwrap_or(0);
    }
    assert!(swept > 0, "a seed of the range sweeps");
    assert_eq!(rested_starts.load(Ordering::Relaxed), 0);
}

#[test]
fn the_listed_case_leaves_the_pump_the_bind_the_settlement_and_the_run_to_its_worker() {
    use crate::roles::intake::{BATCH, PUMP};
    use crate::roles::tasks::{KIND_BIND, KIND_ROLE_ORDER, KIND_RUN_ORDER};
    use crate::roles::waits::KIND_SETTLE;
    let cases = crate::scenarios::waits::cases();
    let case = cases.iter().find(|case| case.name == I6_WORKER);
    let case = case.expect("the listed case");
    for seed in 0..8 {
        let report = (case.run)(seed, Oracle::On);
        passed(&report);
        let drawn = |kind| {
            let records = report.trace.records();
            records.iter().any(|record| record.kind == kind)
        };
        assert!(drawn(KIND_ROLE_ORDER), "seed {seed}: a plan's slot steps");
        for kind in [PUMP, BATCH, KIND_BIND, KIND_SETTLE, KIND_RUN_ORDER] {
            assert!(!drawn(kind), "seed {seed}: a decision of kind {kind:#06x}");
        }
    }
}

#[test]
fn a_taskless_run_s_failure_names_the_intake_cost_that_carries_its_bound() {
    let waves = (0..2).map(|at| Push {
        source: 0,
        ready: Box::new(move |view| view.world.host().intake().acked(&source(0)).get() == at),
        content: Box::new(move |_| arrival(&format!("k{at}"))),
    });
    let role = script(|ctx| {
        let acked = ctx.world().host().intake().acked(&source(0)).get();
        if ctx.phase() == Phase::Fault || acked < 2 {
            return Ok(Did::Idle);
        }
        ctx.marked(None, &[], || answers(PassKind::Started));
        let _ = (0..MOST_CALLS).find(|_| ctx.store().now().is_err());
        Ok(Did::Acted)
    });
    let case = scenario(vec![vec![held_pump(2..=2)], vec![role]], waves.collect());
    let report = run(case, CASE, 0, Oracle::Off);
    assert_eq!((report.fault_calls, report.liveness_calls), (0, 57));
    let detail = report.failure.expect("the loop reaches the bound").detail;
    let text = "the liveness phase reached its bound of 57 port calls, 29 for the intake of its arrivals with one call of headroom and 28 for the passes of its workers, where";
    assert!(detail.starts_with(text), "{detail}");
}

#[test]
fn a_panic_frees_the_run_and_the_world_of_a_stepper_s_worker() {
    use crate::roles::worker::witness;
    for (runs, inside) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut case, slot, stepper) = worker_s_case(0);
        if !runs {
            case.arrivals.clear();
            case.expected = ExpectedWork::new(Vec::new());
        }
        let (hooks, handle) = run_handle();
        let world = Arc::new(Mutex::new(Weak::new()));
        let sink = Arc::clone(&world);
        let fall_where = move |reached: bool| {
            let run = hold(&handle, "run").upgrade().expect("a live run");
            let evidence = Arc::clone(&run.core().evidence[usize::from(slot.0)]);
            let count = |name| hold(&evidence, "evidence").counters.get(name).copied();
            let holds_a_run = count(witness::STARTED) > count(witness::ENDED);
            if reached && holds_a_run == runs {
                *hold(&sink, "world") = Arc::downgrade(&run.world);
                panic!("a planned panic");
            }
        };
        let step = fall_where.clone();
        let beside = script(move |ctx| {
            step(!inside && (runs || ctx.phase() == Phase::Liveness));
            Ok(Did::Idle)
        });
        let method = if runs { Method::Deliver } else { Method::Read };
        let hooks = Hooks {
            watch: Some(Box::new(move |of, call, _, _| {
                fall_where(inside && of == slot && call.method == method);
            })),
            forced: Some(Box::new(|_, _| Some(Grant::Proceed))),
            ..hooks
        };
        case.slots.push(vec![Box::new(stepper)]);
        case.slots.push(vec![beside]);
        let (report, run) = execute(case, CASE, 0, Oracle::Off, hooks);
        let at = format!("a held run {runs}, inside a pass {inside}");
        let failure = report.failure.expect("the panic is reported");
        let failure = (failure.id, failure.detail.as_str());
        assert_eq!(failure, (FailureId::Panic, "a planned panic"), "{at}");
        assert!(run.upgrade().is_none(), "{at}: the run");
        let world = hold(&world, "world").upgrade();
        assert!(world.is_none(), "{at}: the world");
    }
}

#[test]
fn a_started_pass_raises_the_bound_of_its_phase_and_the_run_s_cap() {
    let rows = [
        (
            false,
            MOST_CALLS,
            [1_228, 0],
            "the run reached its cap of 1228 port calls across both phases",
        ),
        (
            false,
            1_210,
            [1_210, 46],
            "the run reached its cap of 1256 port calls across both phases",
        ),
        (
            false,
            0,
            [0, 56],
            "the liveness phase reached its bound of 56 port calls, 28 planned and 28 for the passes of its workers, where",
        ),
        (
            true,
            0,
            [0, 98],
            "the liveness phase reached its bound of 98 port calls, 56 planned, 14 for the intake of its arrivals and 28 for the passes of its workers, where",
        ),
    ];
    for (tasked, faults, calls, text) in rows {
        let mut entered = None;
        let role = script(move |ctx| {
            let phase = ctx.phase();
            if entered == Some(phase) {
                return Ok(Did::Idle);
            }
            entered = Some(phase);
            ctx.marked(None, &[], || answers(PassKind::Started));
            let most = if phase == Phase::Fault {
                faults
            } else {
                MOST_CALLS
            };
            let _ = (0..most).find(|_| ctx.store().now().is_err());
            Ok(Did::Acted)
        });
        let key = DeliveryKey::new("k0").expect("a valid key");
        let row = Row::new(DeliveryId::new(source(0), key), RowKind::Effect(to(0)));
        let planned = tasked.then(|| PlannedTask::new(vec![row], false));
        let arrivals = if tasked { one_arrival() } else { Vec::new() };
        let case = Scenario {
            expected: ExpectedWork::new(planned.into_iter().collect()),
            ..scenario(vec![vec![role]], arrivals)
        };
        let report = run(case, CASE, 0, Oracle::Off);
        assert_eq!([report.fault_calls, report.liveness_calls], calls, "{text}");
        let failure = report.failure.expect("the loop reaches the bound");
        assert!(failure.detail.starts_with(text), "{}", failure.detail);
    }
}

#[test]
fn a_stepper_tells_the_engine_the_source_and_the_page_of_its_worker() {
    let (hooks, handle) = run_handle();
    let told = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&told);
    let plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_WORKER, 0);
    let stepper = Box::new(Stepper::new(Arc::new(plan)));
    let reader = script(move |_| {
        let run = hold(&handle, "run").upgrade().expect("a live run");
        *hold(&sink, "told") = run.core().passes[&SlotId(0)].scans.clone();
        Ok(Did::Idle)
    });
    let case = scenario(vec![vec![stepper, reader]], Vec::new());
    let (report, _) = execute(case, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    let page = PageLimit::new(4).expect("a page of four rows");
    assert_eq!(*hold(&told, "told"), Some((source(0), page)));
}

type Fault = Box<dyn FnMut(&Call) -> Option<Grant> + Send>;

struct Stage<'a> {
    ctx: &'a mut SlotContext,
    kernel: Kernel,
    run: Arc<Run>,
    fault: Arc<Mutex<Fault>>,
}

impl Stage<'_> {
    fn take_in(&self) -> EventId {
        let taken = self.kernel.intake(&source(0), 1).expect("an intake");
        let [event] = taken.stored[..] else {
            panic!("one stored event: {taken:?}");
        };
        event
    }

    fn claim(&self) -> (EventId, Lease) {
        let event = self.take_in();
        let task = self.kernel.bind(event).expect("a bind");
        let lease = self.kernel.claim(task.expect("a new task"));
        (event, lease.expect("a claim"))
    }

    fn claimed(&self) -> Lease {
        let mut lease = None;
        self.pass(None, &[], |_| lease = Some(self.claim().1));
        lease.expect("a lease")
    }

    fn bare(&self, record: Record) {
        let held = self.ctx.world().stored(&record.key());
        let expect = held.map_or(Expect::Absent, |held| Expect::Version(held.version()));
        let put = Transaction::new().put(record, expect);
        self.pass(None, &[], |_| {
            self.ctx.store().commit(put).expect("the commit applies");
        });
    }

    fn renew(&self, lease: &Lease) {
        self.tick(1);
        self.pass(None, &[], |kernel| {
            kernel.renew(lease).expect("a renewal");
        });
    }

    fn arrive(&self, key: &str) {
        self.ctx.world().push(0, arrival(key));
        self.take_in();
    }

    fn park(&self, nth: usize) -> Leased {
        let (event, lease) = self.claim();
        let mut wait = wait_request(self.ctx);
        wait.correlation_id = plan_waits::correlation(0, nth);
        wait.deadline = after(self.run.world.store_time(), 1);
        let step = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park);
        assert_eq!(self.kernel.commit_step(&lease, step), Ok(()));
        (lease.task, lease.token)
    }

    fn wake(&self, nth: usize) {
        let wait = plan_waits::correlation(0, nth);
        let settled = self.kernel.settle_wait(wait, Settlement::Timeout);
        assert_eq!(settled, Ok(SettleOutcome::Settled));
    }

    fn fail_a_call(&self) {
        self.fault_once(Method::Now, Grant::FailBefore);
        assert!(self.ctx.store().now().is_err());
    }

    fn tick(&self, ms: u64) {
        self.run.move_store(after(self.run.world.store_time(), ms));
    }

    fn fault(&self, fault: impl FnMut(&Call) -> Option<Grant> + Send + 'static) {
        *hold(&self.fault, "the fault") = Box::new(fault);
    }

    fn fault_once(&self, method: Method, grant: Grant) {
        let mut left = Some(grant);
        self.fault(move |call| left.take_if(|_| call.method == method));
    }

    fn scans(&self, page: usize) {
        let page = PageLimit::new(page).expect("a page of rows");
        self.ctx.scans(&source(0), page);
    }

    fn pass(&self, lease: Option<&Lease>, kept: &[Leased], act: impl FnOnce(&Kernel)) {
        let lease = lease.map(|lease| (lease.task, lease.token));
        self.ctx.marked(lease, kept, || {
            act(&self.kernel);
            answers(PassKind::Quiet)
        });
    }
}

fn judged(act: impl Fn(Stage<'_>) + Send + 'static) -> Report {
    judged_at(0, act)
}

fn judged_at(seed: u64, act: impl Fn(Stage<'_>) + Send + 'static) -> Report {
    let (hooks, handle) = run_handle();
    let none: Fault = Box::new(|_| None);
    let fault = Arc::new(Mutex::new(none));
    let drawn = Arc::clone(&fault);
    let forced = move |_, call: &Call| (*hold(&drawn, "the fault"))(call);
    let hooks = Hooks {
        forced: Some(Box::new(forced)),
        ..hooks
    };
    let mut acted = false;
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Fault || std::mem::replace(&mut acted, true) {
            return Ok(Did::Idle);
        }
        let worker = WorkerId::mint(crate::engine::STORE_START, 98).expect("an id");
        let run = hold(&handle, "run").upgrade().expect("a live run");
        run.core().credited(PASS_CREDIT);
        act(Stage {
            kernel: Kernel::new(ctx.ports(), worker),
            fault: Arc::clone(&fault),
            ctx,
            run,
        });
        Ok(Did::Acted)
    });
    let case = scenario(vec![vec![role]], one_arrival());
    let (report, _) = execute(case, CASE, seed, Oracle::On, hooks);
    report
}

fn ends(report: &Report, row: &impl Debug, rule: Option<&str>, counts: &[(&str, u64)]) {
    let id = rule.map(|rule| FailureId::Clause(rule.to_owned()));
    let text = report.failure_text();
    assert_eq!(
        report.failure.as_ref().map(|f| &f.id),
        id.as_ref(),
        "{row:?}: {text:?}"
    );
    for (name, count) in counts {
        let counted = report.witnesses.get(name).copied().unwrap_or(0);
        assert_eq!(counted, *count, "{row:?}: {name} under {rule:?}");
    }
}

fn passed_behind(ms: u64, within: u64, renews: Option<Grant>) -> Report {
    judged(move |stage| {
        let (_, lease) = stage.claim();
        stage.tick(ms);
        stage.pass(Some(&lease), &[], |kernel| {
            stage.tick(within);
            let Some(grant) = renews else { return };
            stage.fault_once(Method::Commit, grant);
            assert_eq!(kernel.renew(&lease).is_ok(), grant == Grant::Proceed);
        });
    })
}

#[test]
fn a_pass_in_the_last_half_of_its_lease_s_term_owes_a_renewal() {
    let rows = [
        (15_000, None, Some("renewal.late"), 1),
        (15_000, Some(Grant::Proceed), None, 1),
        (14_999, None, None, 0),
    ];
    for row @ (ms, renews, rule, owed) in rows {
        let counts = [(witness::RENEWAL_OWED, owed), (witness::RENEWAL_SPARED, 0)];
        ends(&passed_behind(ms, 0, renews), &row, rule, &counts);
    }
    let report = judged(|stage| {
        let (_, lease) = stage.claim();
        stage.tick(15_000);
        stage.pass(Some(&lease), &[], |_| stage.fail_a_call());
        stage.pass(Some(&lease), &[], |_| ());
    });
    let counts = [(witness::RENEWAL_OWED, 1), (witness::RENEWAL_SPARED, 0)];
    let row = "a faulted pass, then one that renews nothing";
    ends(&report, &row, Some("renewal.late"), &counts);
}

#[test]
fn a_worker_that_holds_a_run_meets_the_renewal_and_take_in_rules_at_each_half_second() {
    let report = judged(|stage| {
        let page = PageLimit::new(1).expect("a page of one row");
        let limits = RunLimits::new(u32::MAX, u64::MAX, page);
        stage.ctx.hire(InMemoryRunner::default(), source(0), limits);
        let mut lease = None;
        for did in [PassKind::Claimed, PassKind::Started] {
            let pass = stage.ctx.pass(lease, &[]).expect("the slot's worker");
            assert_eq!(pass.did, did);
            let bound = stage.run.world.pending_events(&source(0));
            let task = bound[0].task.and_then(|task| stage.run.world.task(task));
            lease = task.map(|task| (task.id, task.fencing_token));
        }
        for nth in 1..=32 {
            stage.tick(500);
            let pass = stage.ctx.pass(lease, &[]).expect("the slot's worker");
            assert_eq!(pass.did, PassKind::Quiet, "pass {nth}");
        }
    });
    passed(&report);
    assert!(report.witnesses.contains_key(witness::RENEWAL_SPARED));
}

#[test]
fn a_fault_under_one_token_of_a_task_excuses_no_early_renewal_under_its_next() {
    let report = judged(|stage| {
        let parked = stage.park(0);
        stage.tick(1);
        stage.wake(0);
        let lease = stage.kernel.claim(parked.0).expect("a second claim");
        stage.tick(1);
        stage.ctx.marked(Some(parked), &[], || {
            stage.fail_a_call();
            answers(PassKind::Quiet)
        });
        stage.pass(Some(&lease), &[], |kernel| {
            kernel.renew(&lease).expect("a renewal");
        });
    });
    let counts = [(witness::RENEWAL_SPARED, 1)];
    let row = "a fault under the parked token, then a renewal under the next";
    ends(&report, &row, Some("renewal.early"), &counts);
}

#[test]
fn a_pass_in_the_first_quarter_of_its_lease_s_term_keeps_the_expiry() {
    use Grant::{ApplyAndFail, Proceed};
    let rows = [
        (7_499, 0, Some(Proceed), Some("renewal.early"), 1),
        (7_499, 0, None, None, 1),
        (7_500, 0, Some(Proceed), None, 0),
        (7_499, 0, Some(ApplyAndFail), Some("renewal.early"), 1),
        (7_499, 1, Some(Proceed), None, 0),
    ];
    for row @ (ms, within, renews, rule, spared) in rows {
        let lost = u64::from(renews == Some(ApplyAndFail));
        let counts = [
            (witness::APPLIED_UNAVAILABLE, lost),
            (witness::RENEWAL_OWED, 0),
            (witness::RENEWAL_SPARED, spared),
        ];
        ends(&passed_behind(ms, within, renews), &row, rule, &counts);
    }
}

#[test]
fn a_renewal_made_again_behind_a_lost_answer_is_no_early_renewal() {
    let rows = [
        (0, 1, None, 0),
        (0, 2, Some("renewal.early"), 1),
        (1, 1, None, 0),
    ];
    for row @ (faulted, passes, rule, spared) in rows {
        let report = judged(move |stage| {
            let (_, lease) = stage.claim();
            stage.tick(15_000);
            stage.fault_once(Method::Commit, Grant::ApplyAndFail);
            stage.pass(Some(&lease), &[], |kernel| {
                assert_eq!(kernel.renew(&lease), Err(KernelError::Unavailable));
            });
            for _ in 0..faulted {
                stage.tick(2);
                stage.pass(Some(&lease), &[], |_| stage.fail_a_call());
            }
            for nth in 1..=passes {
                stage.tick(2);
                stage.pass(Some(&lease), &[], |kernel| {
                    let again = kernel.renew(&lease);
                    assert!(again.is_ok(), "renewal {nth} made again: {again:?}");
                });
            }
        });
        let counts = [
            (witness::APPLIED_UNAVAILABLE, 1),
            (witness::RENEWAL_OWED, 0),
            (witness::RENEWAL_SPARED, spared),
        ];
        ends(&report, &row, rule, &counts);
    }
}

#[test]
fn a_seeking_pass_owes_the_claim_of_a_woken_task_its_worker_parked() {
    use Act::{Cancel, Claim, Fail, Nothing, Tick, Wake};
    #[derive(Debug, Clone, Copy)]
    enum Act {
        Nothing,
        Claim,
        Fail,
        Tick,
        Wake,
        Cancel,
    }
    let rows = [
        (1, Nothing, Some("resume.late"), 1),
        (1, Claim, None, 1),
        (1, Fail, None, 0),
        (30_000, Nothing, Some("resume.late"), 1),
        (30_001, Nothing, None, 0),
        (30_000, Tick, None, 0),
        (1, Wake, None, 0),
        (1, Cancel, None, 0),
    ];
    for row @ (ms, act, rule, owed) in rows {
        let report = judged(move |stage| {
            let parked = stage.park(0);
            stage.tick(ms);
            if !matches!(act, Wake) {
                stage.wake(0);
            }
            stage.pass(None, &[parked], |kernel| match act {
                Nothing => {}
                Claim => assert!(kernel.claim(parked.0).is_ok()),
                Fail => stage.fail_a_call(),
                Tick => stage.tick(1),
                Wake => stage.wake(0),
                Cancel => assert_eq!(kernel.cancel_task(parked.0), Ok(())),
            });
        });
        ends(&report, &row, rule, &[(witness::RESUME_OWED, owed)]);
    }
}

#[test]
fn a_seeking_pass_owes_a_claim_for_the_last_page_of_its_kept_list_and_any_kept_task_meets_it() {
    let rows = [
        (1, false, false, None, 0),
        (2, false, false, Some("resume.late"), 1),
        (1, true, false, Some("resume.late"), 1),
        (1, true, true, None, 1),
    ];
    for row @ (page, wakes_both, claims_older, rule, owed) in rows {
        let report = judged(move |stage| {
            stage.scans(page);
            let older = stage.park(0);
            stage.ctx.world().push(0, arrival("k1"));
            let newer = stage.park(1);
            stage.tick(1);
            stage.wake(0);
            if wakes_both {
                stage.wake(1);
            }
            stage.pass(None, &[older, newer], |kernel| {
                if claims_older {
                    kernel.claim(older.0).expect("a claim");
                }
            });
            if !wakes_both && rule.is_none() {
                stage.wake(1);
            }
        });
        ends(&report, &row, rule, &[(witness::RESUME_OWED, owed)]);
    }
}

#[test]
fn an_end_mark_that_breaks_several_rules_keeps_the_first_of_them() {
    let rows = [
        (15_000, true, true, "bind.late"),
        (15_000, false, true, "resume.late"),
        (15_000, false, false, "renewal.late"),
        (1_000, true, true, "bind.late"),
        (1_000, false, true, "resume.late"),
        (1_000, false, false, "renewal.early"),
    ];
    for row @ (ms, reads, woken, rule) in rows {
        let early = ms == 1_000;
        let report = judged(move |stage| {
            let parked = [stage.park(0)];
            stage.tick(1);
            stage.wake(0);
            stage.ctx.world().push(0, arrival("k1"));
            let (_, lease) = stage.claim();
            stage.arrive("k2");
            stage.scans(4);
            stage.pass(None, &[], read);
            stage.ctx.marked(None, &[], || answers(PassKind::Started));
            stage.tick(ms);
            let kept = &parked[..usize::from(woken)];
            stage.pass(Some(&lease), kept, |kernel| {
                stage.ctx.store().now().expect("a clock read");
                if reads {
                    read(kernel);
                }
                if early {
                    kernel.renew(&lease).expect("a renewal");
                }
            });
        });
        let counts = [
            (witness::BIND_OWED, 1 + u64::from(reads)),
            (witness::RESUME_OWED, u64::from(woken)),
            (witness::RENEWAL_OWED, u64::from(!early)),
            (witness::RENEWAL_SPARED, u64::from(early)),
            (witness::TAKE_IN_OWED, 1),
        ];
        ends(&report, &row, Some(rule), &counts);
    }
}

#[test]
fn two_seeking_passes_over_one_page_owe_the_bind_of_its_pending_event() {
    use Act::{Answer, Bind, Fail, FailUnread, Finish, Hire, Outside, Read, Rest, Store};
    #[derive(Debug)]
    enum Act {
        Read,
        Rest,
        Fail,
        FailUnread,
        Store,
        Bind,
        Outside,
        Hire,
        Answer,
        Finish,
    }
    const LATE: Option<&str> = Some("bind.late");
    let rows: [(usize, usize, &[Act], _, u64); 17] = [
        (1, 1, &[Read, Read], LATE, 2),
        (1, 1, &[Read, Bind], None, 2),
        (1, 1, &[Read, Fail, Read, Bind], None, 3),
        (1, 1, &[Read, Rest, Read], LATE, 2),
        (1, 1, &[Read, Rest, Bind], None, 2),
        (1, 1, &[Read, Store, Read, Read, Read], None, 4),
        (1, 1, &[Read, Store, Read, Read, Read, Read], LATE, 5),
        (1, 1, &[Read, Outside, Read], None, 2),
        (1, 1, &[Read, Hire, Read], None, 2),
        (2, 2, &[Read, Read], LATE, 2),
        (3, 2, &[Read, Read, Read], None, 3),
        (1, 1, &[Bind, Answer, Read, Read, Read, Read], None, 1),
        (1, 1, &[Store, Read, Read, Read], None, 3),
        (1, 1, &[Read, FailUnread, Read], None, 2),
        (1, 1, &[Read, Answer, Read, Read, Read, Read, Read], LATE, 6),
        (1, 1, &[Read, Store, Finish, Read, Read], LATE, 3),
        (2, 1, &[Read, Finish, Fail, Read, Read], None, 3),
    ];
    for (events, page, acts, rule, owed) in rows {
        let report = judged(move |stage| {
            stage.scans(page);
            let event = stage.take_in();
            (1..events).for_each(|nth| stage.arrive(&format!("k{nth}")));
            let pass = |run: &dyn Fn(&Kernel)| stage.pass(None, &[], run);
            for act in acts {
                match act {
                    Read => pass(&read),
                    Rest => pass(&|_| ()),
                    Fail => pass(&|kernel| {
                        read(kernel);
                        stage.fail_a_call();
                    }),
                    FailUnread => pass(&|_| stage.fail_a_call()),
                    Store => pass(&|_| stage.arrive("k9")),
                    Bind => pass(&|kernel| {
                        read(kernel);
                        assert!(matches!(kernel.bind(event), Ok(Some(_))));
                    }),
                    Outside => stage.arrive("k9"),
                    Answer => {
                        let answer = arrival("k8").with_correlation_id(correlation());
                        stage.ctx.world().push(0, answer);
                        stage.take_in();
                    }
                    Hire => stage.scans(page),
                    Finish => {
                        let task = stage.kernel.bind(event).expect("a bind");
                        let lease = stage.kernel.claim(task.expect("a new task"));
                        let step = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
                        assert_eq!(
                            stage.kernel.commit_step(&lease.expect("a claim"), step),
                            Ok(())
                        );
                    }
                }
            }
        });
        let row = (events, page, acts);
        ends(&report, &row, rule, &[(witness::BIND_OWED, owed)]);
    }
}

#[test]
fn a_worker_whose_bind_fails_once_a_sweep_owes_no_bind() {
    let report = judged(|stage| {
        for next in ["k1", "k2"] {
            stage.claim();
            stage.ctx.world().push(0, arrival(next));
        }
        stage.take_in();
        let page = PageLimit::new(1).expect("a page of one row");
        let limits = RunLimits::new(u32::MAX, u64::MAX, page);
        stage.ctx.hire(InMemoryRunner::default(), source(0), limits);
        stage.fault(|call| {
            let puts_a_task = matches!(&call.keys, Keys::Puts(puts)
                if puts.iter().any(|key| matches!(key, Key::Task(_))));
            puts_a_task.then_some(Grant::FailBefore)
        });
        for nth in 1..=9 {
            let pass = stage.ctx.pass(None, &[]).expect("the slot's worker");
            assert_eq!(pass.did, PassKind::Idle, "pass {nth}");
        }
    });
    ends(&report, &"nine passes", None, &[(witness::BIND_OWED, 4)]);
}

#[test]
fn a_pass_of_a_held_run_owes_a_take_in_a_second_after_the_last_one() {
    let rows = [
        (0, 1_000, false, false, Some("take_in.late"), 1),
        (0, 1_000, true, false, None, 1),
        (0, 1_000, false, true, None, 0),
        (0, 999, false, false, None, 0),
        (1, 998, false, false, Some("take_in.late"), 1),
    ];
    for row @ (within, between, takes_in, renews, rule, owed) in rows {
        let report = judged(move |stage| {
            let (_, lease) = stage.claim();
            let lease = Some((lease.task, lease.token));
            let pass = |reads: bool, renewed, did| {
                stage.ctx.marked(lease, &[], || {
                    stage.ctx.store().now().expect("a clock read");
                    stage.tick(within);
                    if reads {
                        read(&stage.kernel);
                    }
                    WorkerPass { renewed, did }
                });
            };
            pass(true, false, PassKind::Idle);
            pass(false, false, PassKind::Started);
            stage.tick(between);
            pass(takes_in, renews, PassKind::Quiet);
        });
        ends(&report, &row, rule, &[(witness::TAKE_IN_OWED, owed)]);
    }
}

#[test]
fn a_new_worker_a_faulted_pass_and_the_end_of_a_run_owe_no_take_in() {
    use Act::{Blind, End, Fail, FailThenTick, Hire, Quiet, Read, Renew, Start, Tick};
    #[derive(Debug)]
    enum Act {
        Read,
        Start,
        Quiet,
        End,
        Fail,
        FailThenTick,
        Blind,
        Hire,
        Tick(u64),
        Renew,
    }
    const LATE: Option<&str> = Some("take_in.late");
    let rows: [(&[Act], _, u64); 10] = [
        (&[Read, Start, Tick(1_000), Renew, Quiet], LATE, 1),
        (&[Read, Start, Tick(1_000), Quiet], LATE, 1),
        (&[Read, Start, Hire, Read, Tick(1_000), Quiet], None, 0),
        (&[Read, Hire, Start, Tick(1_000), Quiet], None, 0),
        (&[Read, Start, Tick(1_000), End], None, 0),
        (&[Read, Start, End, Tick(1_000), Quiet], None, 0),
        (&[Read, Start, Tick(1_000), Fail, Tick(999), Quiet], None, 0),
        (
            &[Read, Start, Tick(1_000), Fail, Tick(1_000), Quiet],
            LATE,
            1,
        ),
        (&[Read, Start, Tick(1_000), Blind], None, 0),
        (
            &[Read, Start, Tick(1_000), FailThenTick, Tick(999), Quiet],
            None,
            0,
        ),
    ];
    for (acts, rule, owed) in rows {
        let report = judged(move |stage| {
            let (_, lease) = stage.claim();
            let lease = Some((lease.task, lease.token));
            let pass = |run: &dyn Fn(), did| {
                stage.ctx.marked(lease, &[], || {
                    stage.ctx.store().now().expect("a clock read");
                    run();
                    answers(did)
                });
            };
            for act in acts {
                match act {
                    Read => pass(&|| read(&stage.kernel), PassKind::Quiet),
                    Start => pass(&|| (), PassKind::Started),
                    Quiet => pass(&|| (), PassKind::Quiet),
                    End => pass(&|| (), PassKind::Ended(EndCause::PeerGone)),
                    Fail => pass(&|| stage.fail_a_call(), PassKind::Quiet),
                    FailThenTick => {
                        let run = || {
                            stage.fail_a_call();
                            stage.tick(1);
                        };
                        pass(&run, PassKind::Quiet);
                    }
                    Blind => {
                        stage.ctx.marked(lease, &[], || answers(PassKind::Quiet));
                    }
                    Hire => stage.scans(1),
                    Renew => {
                        stage.ctx.marked(lease, &[], || {
                            stage.ctx.store().now().expect("a clock read");
                            WorkerPass {
                                renewed: true,
                                did: PassKind::Quiet,
                            }
                        });
                    }
                    Tick(ms) => stage.tick(*ms),
                }
            }
        });
        ends(&report, &acts, rule, &[(witness::TAKE_IN_OWED, owed)]);
    }
}

#[test]
fn take_in_at_the_last_timestamp_requires_a_full_second_to_have_elapsed() {
    use tod_core::records::Timestamp;
    for (elapsed, rule, owed) in [(500, None, 0), (1_000, Some("take_in.late"), 1)] {
        let report = judged(move |stage| {
            stage.take_in();
            let store = stage.run.world.host().record_store();
            store.set(Timestamp::from_millis(u64::MAX - elapsed));
            stage.ctx.marked(None, &[], || {
                stage.ctx.store().now().expect("a clock read");
                read(&stage.kernel);
                answers(PassKind::Started)
            });
            store.set(Timestamp::from_millis(u64::MAX));
            stage.pass(None, &[], |_| {
                stage.ctx.store().now().expect("a clock read");
            });
        });
        ends(&report, &elapsed, rule, &[(witness::TAKE_IN_OWED, owed)]);
    }
}

#[test]
fn a_pass_s_commit_is_judged_against_the_lease_its_pass_runs_under() {
    use tod_core::records::{OperationState, Wait};

    use crate::roles::fixture::send_request;
    use Act::{BehindAClaim, Expiry, NewWait, PrivateRead, Renew, Sent, Settle};
    #[derive(Debug, Clone, Copy)]
    enum Act {
        Renew,
        BehindAClaim,
        Expiry,
        NewWait,
        Sent,
        PrivateRead,
        Settle,
    }
    const OWED: Option<&str> = Some("fence.owed");
    let rows = [
        (Renew, None, "red where a grant is read by the worker's id"),
        (
            BehindAClaim,
            Some("fence.other"),
            "red without `fence.other`, and where a later grant leaves the held lease",
        ),
        (Expiry, OWED, "red without the arm on the held row"),
        (
            NewWait,
            OWED,
            "red without the arm on a new wait, and where one commit ends the held lease",
        ),
        (Sent, OWED, "red without the arm on a dispatch's mark"),
        (
            PrivateRead,
            None,
            "red without the exception for a read's fact",
        ),
        (Settle, None, "red without the exception for a wake"),
    ];
    for row @ (act, rule, _) in rows {
        let report = judged(move |stage| {
            let lease = stage.claimed();
            let mut task = stage.run.world.task(lease.task).expect("the held task");
            let mut request = wait_request(stage.ctx);
            match act {
                Renew => stage.renew(&lease),
                BehindAClaim => {
                    stage.ctx.world().push(0, arrival("k1"));
                    assert_ne!(stage.claimed().task, lease.task);
                    stage.renew(&lease);
                }
                Expiry => {
                    // `lease.long` accepts an expiry up to `REST_LEASE_MS` after the store's time. The tick moves that
                    // time by the 1 ms added to the expiry.
                    stage.tick(1);
                    task.lease_expires_at = task.lease_expires_at.map(|at| after(at, 1));
                    stage.bare(Record::Task(task));
                }
                NewWait => {
                    stage.renew(&lease);
                    let wait = Wait::new(
                        request.correlation_id,
                        task.id,
                        request.trigger,
                        request.deadline,
                        request.cancel_rule,
                        task.scope,
                        task.compartment,
                        stage.run.world.store_time(),
                    );
                    stage.bare(Record::Wait(wait));
                }
                Sent => {
                    let intent = stage.kernel.request_effect(&lease, send_request());
                    intent.expect("an intent");
                    let mut held = stage.run.world.task_operations(lease.task);
                    let mut sent = held.pop().expect("the stored intent");
                    sent.state = OperationState::Dispatched;
                    stage.bare(Record::Operation(sent));
                }
                PrivateRead => {
                    task.read_private = true;
                    stage.bare(Record::Task(task));
                }
                Settle => {
                    request.correlation_id = plan_waits::correlation(0, 0);
                    request.deadline = after(stage.run.world.store_time(), 1);
                    let wait = stage.kernel.register_wait(&lease, request);
                    wait.expect("an open wait");
                    stage.tick(1);
                    stage.pass(None, &[], |_| stage.wake(0));
                }
            }
        });
        ends(&report, &row, rule, &[]);
        if rule.is_none() {
            assert_eq!(report.premises.get("pass_fence"), Some(&1), "{row:?}");
        }
    }
}

#[test]
fn a_grant_inside_the_rest_or_off_the_count_fails_the_run_outside_a_pass() {
    let rows = [
        (300_000, 1, Some("rest.early"), 1),
        (300_001, 1, None, 1),
        (300_001, 0, Some("rest.count"), 0),
    ];
    for row @ (behind, adds, rule, premises) in rows {
        let report = judged(move |stage| {
            let (_, mut lease) = stage.claim();
            for _ in 1..8 {
                lease = stage.kernel.claim(lease.task).expect("a claim");
            }
            stage.run.move_store(after(lease.expires_at, behind));
            let mut task = stage.run.world.task(lease.task).expect("the held task");
            assert_eq!(task.grants_since_step, 8);
            task.grants_since_step += adds;
            task.fencing_token = lease.token.successor().expect("a later token");
            task.lease_expires_at = Some(after(stage.run.world.store_time(), 30_000));
            let held = stage.ctx.world().stored(&Key::Task(task.id));
            let expect = Expect::Version(held.expect("the task").version());
            let put = Transaction::new().put(Record::Task(task), expect);
            stage.ctx.store().commit(put).expect("the commit applies");
        });
        ends(&report, &row, rule, &[]);
        assert_eq!(report.premises.get("rests"), Some(&premises), "{row:?}");
    }
}

#[test]
fn a_grant_under_its_floor_or_a_lease_past_one_term_fails_the_run() {
    let floors = [(0, None), (1, Some("grant.short"))];
    for row @ (less, rule) in floors {
        let report = judged(move |stage| {
            let (_, lease) = stage.claim();
            let mut task = stage.run.world.task(lease.task).expect("the held task");
            task.grants_since_step += 1;
            task.fencing_token = lease.token.successor().expect("a later token");
            let ends = lease.expires_at.as_millis() - less;
            task.lease_expires_at = Some(Timestamp::from_millis(ends));
            let held = stage.ctx.world().stored(&Key::Task(task.id));
            let expect = Expect::Version(held.expect("the task").version());
            let put = Transaction::new().put(Record::Task(task), expect);
            stage.ctx.store().commit(put).expect("the commit applies");
        });
        ends(&report, &row, rule, &[]);
    }
    let report = judged(|stage| {
        let lease = stage.claimed();
        let mut task = stage.run.world.task(lease.task).expect("the held task");
        task.lease_expires_at = Some(after(lease.expires_at, 1));
        stage.bare(Record::Task(task));
    });
    let row = "a lease 1 ms past one term, put in a pass with no guard";
    ends(&report, &row, Some("lease.long"), &[]);
    let detail = report.failure.expect("the failure").detail;
    assert!(detail.contains("fence.owed"), "{row}: {detail}");
}

#[test]
fn a_written_lease_under_one_term_from_its_start_mark_fails_the_run() {
    use Road::{BehindAPass, Cancel, Claim, PassGrant, PassRenewal};
    #[derive(Debug, Clone, Copy)]
    enum Road {
        Claim,
        Cancel,
        PassGrant,
        PassRenewal,
        BehindAPass,
    }
    const SEED: u64 = 5;
    const FLOOR: Option<&str> = Some("lease.floor");
    let rows = [
        (Claim, 0, None),
        (Claim, 1, FLOOR),
        (Claim, 10_001, Some("grant.short")),
        (PassGrant, 0, None),
        (PassGrant, 1, FLOOR),
        (PassRenewal, 0, None),
        (PassRenewal, 1, FLOOR),
        (Cancel, 1, None),
        (BehindAPass, 1, None),
    ];
    for row @ (road, less, rule) in rows {
        let report = judged_at(SEED, move |stage| {
            let (_, lease) = stage.claim();
            stage.tick(10_000);
            let opened = stage.run.world.store_time();
            assert_ne!(stage.ctx.clock(), opened, "two clocks");
            let mut task = stage.run.world.task(lease.task).expect("the held task");
            if !matches!(road, PassRenewal) {
                task.grants_since_step += 1;
                task.fencing_token = lease.token.successor().expect("a later token");
            }
            let ends = opened.as_millis() + 30_000 - less;
            task.lease_expires_at = Some(Timestamp::from_millis(ends));
            let held = stage.ctx.world().stored(&Key::Task(task.id));
            let expect = Expect::Version(held.expect("the task").version());
            let put = Transaction::new().put(Record::Task(task), expect);
            let (run, store) = (Arc::clone(&stage.run), Arc::clone(stage.ctx.store()));
            let write = |_: &Kernel| {
                run.move_store(after(opened, 5));
                store.commit(put).expect("the commit applies");
            };
            let verb = match road {
                Claim => Verb::Claim(lease.task),
                Cancel => Verb::CancelTask(lease.task),
                PassGrant => return stage.pass(None, &[], write),
                PassRenewal => return stage.pass(Some(&lease), &[], write),
                BehindAPass => {
                    stage.pass(None, &[], |_| {});
                    return write(&stage.kernel);
                }
            };
            let made = stage.ctx.call(verb, None, |kernel| {
                write(kernel);
                Ok(())
            });
            made.expect("the verb returns");
        });
        ends(&report, &row, rule, &[]);
    }
    let report = judged_at(SEED, |stage| {
        let lease = stage.claimed();
        stage.tick(10_000);
        let mut task = stage.run.world.task(lease.task).expect("the held task");
        task.lease_expires_at = Some(after(stage.run.world.store_time(), 29_999));
        stage.bare(Record::Task(task));
    });
    let row = "a renewal 1 ms short in a pass with no guard";
    ends(&report, &row, FLOOR, &[]);
    let detail = report.failure.expect("the failure").detail;
    assert!(detail.contains("fence.owed"), "{row}: {detail}");
}

#[test]
fn a_held_lease_ends_with_its_token_or_its_worker_and_a_lost_claim_takes_its_place() {
    use Act::{Cancel, ClaimOutside, Hire, LostClaim};
    #[derive(Debug, Clone, Copy)]
    enum Act {
        ClaimOutside,
        Hire,
        LostClaim,
        Cancel,
    }
    const OTHER: Option<&str> = Some("fence.other");
    let rows = [
        (
            ClaimOutside,
            None,
            0,
            "red where a lease that stands no longer is judged",
        ),
        (Hire, None, 0, "red where a hire keeps the held lease"),
        (
            LostClaim,
            OTHER,
            2,
            "red where a claim that lost its answer is no grant",
        ),
        (Cancel, None, 1, "red where a cancel is read as a grant"),
    ];
    for row @ (act, rule, premises, _) in rows {
        let report = judged(move |stage| {
            let lease = stage.claimed();
            match act {
                ClaimOutside => {
                    let next = stage.kernel.claim(lease.task).expect("a second claim");
                    assert_ne!(next.token, lease.token);
                    stage.renew(&next);
                }
                Hire => {
                    stage.scans(1);
                    // `lease.long` accepts an expiry up to `REST_LEASE_MS` after the store's time. The tick moves that
                    // time by the 1 ms added to the expiry.
                    stage.tick(1);
                    let mut task = stage.run.world.task(lease.task).expect("the held task");
                    task.lease_expires_at = task.lease_expires_at.map(|at| after(at, 1));
                    stage.bare(Record::Task(task));
                }
                LostClaim => {
                    stage.ctx.world().push(0, arrival("k1"));
                    let bound = stage.kernel.bind(stage.take_in()).expect("a bind");
                    let other = bound.expect("a new task");
                    stage.fault_once(Method::Commit, Grant::ApplyAndFail);
                    stage.pass(None, &[], |kernel| {
                        assert_eq!(kernel.claim(other), Err(KernelError::Unavailable));
                    });
                    stage.renew(&lease);
                }
                Cancel => {
                    stage.pass(None, &[], |kernel| {
                        assert_eq!(kernel.cancel_task(lease.task), Ok(()));
                    });
                    stage.pass(None, &[], |_| stage.arrive("k1"));
                }
            }
        });
        let lost = u64::from(rule.is_some());
        ends(&report, &row, rule, &[(witness::APPLIED_UNAVAILABLE, lost)]);
        let judged = report.premises.get("pass_fence").copied().unwrap_or(0);
        assert_eq!(judged, premises, "{row:?}");
    }
}

#[test]
fn the_pass_rule_meets_the_kernel_s_read_a_renewal_outside_a_grant_and_a_second_guard() {
    use Act::{Read, RenewedOutside, SecondGuard};
    #[derive(Debug, Clone, Copy)]
    enum Act {
        Read,
        RenewedOutside,
        SecondGuard,
    }
    let rows = [
        (
            Read,
            None,
            1,
            "red where the kernel's read puts more than the fact it owes",
        ),
        (
            RenewedOutside,
            None,
            0,
            "red where a renewal is read as a grant",
        ),
        (
            SecondGuard,
            Some("fence.other"),
            1,
            "red where the rule is handed the first guard alone",
        ),
    ];
    for row @ (act, rule, premises, _) in rows {
        let report = judged(move |stage| {
            let lease = stage.claimed();
            let mut task = stage.run.world.task(lease.task).expect("the held task");
            match act {
                Read => {
                    let scope = stage.run.world.read(&Key::Scope(task.scope));
                    let Some(Record::Scope(scope)) = scope else {
                        panic!("the task's scope: {scope:?}");
                    };
                    let above = Key::Scope(scope.parent.expect("a scope above the task's"));
                    stage.pass(None, &[], |kernel| {
                        kernel.read(lease.task, &above).expect("a read");
                    });
                    let read = stage.run.world.task(lease.task).expect("the held task");
                    assert!(read.read_private && !task.read_private, "{read:?}");
                }
                RenewedOutside => {
                    let next = stage.kernel.claim(lease.task).expect("a second claim");
                    stage.renew(&next);
                    stage.renew(&next);
                }
                SecondGuard => {
                    stage.ctx.world().push(0, arrival("k1"));
                    let bound = stage.kernel.bind(stage.take_in()).expect("a bind");
                    let other = bound.expect("a new task");
                    let theirs = stage.run.world.task(other).expect("the second task");
                    let held = stage.ctx.world().stored(&Key::Task(task.id));
                    let version = held.expect("the held row").version();
                    // `lease.long` accepts an expiry up to `REST_LEASE_MS` after the store's time. The tick moves that
                    // time by the 1 ms added to the expiry.
                    stage.tick(1);
                    task.lease_expires_at = task.lease_expires_at.map(|at| after(at, 1));
                    let put = Transaction::new()
                        .fence(lease.task, lease.token)
                        .fence(other, theirs.fencing_token)
                        .put(Record::Task(task), Expect::Version(version));
                    stage.pass(None, &[], |_| {
                        stage.ctx.store().commit(put).expect("the commit applies");
                    });
                }
            }
        });
        ends(&report, &row, rule, &[]);
        let judged = report.premises.get("pass_fence").copied().unwrap_or(0);
        assert_eq!(judged, premises, "{row:?}");
    }
}

/// The search targets the timeout that seed 3043 exercises in `sim/seeds.txt`.
#[test]
fn no_pass_times_out_a_due_wait_beside_its_unread_answer_at_a_searched_seed() {
    const SEARCH_BOUND: u64 = 8_192;
    let premise = "a pass whose source read failed looks in vain for a due wait's unread answer";
    let played = |seed, oracle, masks| {
        let (mut case, slot, stepper) = worker_s_case(seed);
        case.slots.push(vec![Box::new(stepper)]);
        // `read` holds `Some(None)` from a refused read to the grant of the commit that stores its failure.
        let read: Arc<Mutex<Option<Option<Vec<Key>>>>> = Arc::default();
        let [granted, forced, shown] = [(); 3].map(|()| Arc::clone(&read));
        let met = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&met);
        let mut hooks = Hooks {
            fault_phase_only: oracle == Oracle::Off,
            ..Hooks::default()
        };
        hooks.grant = Some(Box::new(move |of, call, grant| {
            let (mut read, fails) = (hold(&granted, "read"), grant != Grant::Proceed);
            let (reads, commits) = (call.method == Method::Read, call.method == Method::Commit);
            let stores = *read == Some(None) && (fails || commits);
            if of == slot && (reads || stores) {
                *read = (fails == reads).then(|| (!reads).then(Vec::new));
            }
        }));
        hooks.forced = Some(Box::new(move |of, call| {
            let looks = of == slot && call.method == Method::PendingByCorrelation;
            let held = hold(&forced, "read").iter().flatten().flatten().count() > 0;
            (masks && looks && held).then_some(Grant::FailBefore)
        }));
        hooks.reading = Some(Box::new(move |run, of, reading| {
            let mut read = hold(&shown, "read");
            let Some(Some(listed)) = read.as_mut().filter(|_| of == slot) else {
                return;
            };
            let now = run.world.store_time();
            let unread = |key: &Key| {
                let Some(Record::Wait(wait)) = run.world.read(key) else {
                    return false;
                };
                let id = wait.correlation_id;
                let named = |event: &Event| event.correlation_id == Some(id);
                (wait.deadline..after(wait.deadline, 30_000)).contains(&now)
                    && (run.world.answered(id, None)).is_some_and(|at| at < wait.deadline)
                    && !run.world.snapshot().events().any(named)
            };
            match &reading.asked {
                Asked::Due(_, through, _) => {
                    let due = *through <= now && run.core().passes[&slot].current.read_intake;
                    let keys = reading.rows.iter().map(|(key, _)| key.clone());
                    *listed = keys.filter(|key| due && unread(key)).collect();
                }
                Asked::Pending(id, _) if listed.contains(&Key::Wait(*id)) => {
                    seen.fetch_or(unread(&Key::Wait(*id)), Ordering::Relaxed);
                }
                _ => {}
            }
        }));
        let (report, _) = execute(case, I6_WORKER, seed, oracle, hooks);
        (report, met.load(Ordering::Relaxed))
    };
    let delays = crate::search::with_words(&[crate::report::Word::Delay], SEARCH_BOUND);
    let reached = |seed| played(seed, Oracle::Off, false).1.then_some(());
    let (seed, ()) = crate::search::first_seed(delays, premise, reached);
    let (_, met) = played(seed, Oracle::Off, true);
    assert!(!met, "seed {seed}: each such look fails");
    let (report, met) = played(seed, Oracle::On, false);
    assert!(met, "seed {seed}: {premise}");
    passed(&report);
    let mut listed = crate::scenarios::waits::cases().into_iter();
    let listed = listed.find(|case| case.name == I6_WORKER);
    let listed = (listed.expect("the listed case").run)(seed, Oracle::On);
    assert_eq!(report, listed, "seed {seed}: the listed run");
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Move {
    Scans(usize),
    Park(usize),
    Push(usize, usize),
    Tick,
    Pass,
    Lost,
    Role,
    Take,
    Swap,
}

/// `Pass`, `Lost` and `Role` settle wait 0, and `Push(at, nth)` pushes an arrival that names wait `nth` to source `at`.
/// `Swap` exchanges the stage's kernel with one over the host's own ports.
#[test]
fn a_run_judges_each_timeout_of_a_pass_s_own_commit_by_the_answers_that_its_worker_reads() {
    use Move::{Lost, Park, Pass, Push, Role, Scans, Swap, Take, Tick};
    let fails: [&[Move]; 8] = [
        &[Park(0), Push(0, 0), Tick, Push(0, 0), Pass],
        &[Park(0), Push(0, 0), Tick, Push(0, 0), Lost],
        &[Park(0), Push(1, 0), Tick, Push(1, 1), Pass],
        &[Push(0, 0), Park(0), Tick, Push(0, 1), Pass],
        &[Push(0, 1), Park(0), Push(0, 0), Tick, Pass],
        &[Scans(1), Park(0), Push(1, 0), Tick, Pass],
        &[Scans(0), Park(0), Push(1, 0), Push(0, 0), Tick, Pass],
        &[Swap, Park(0), Swap, Push(0, 0), Tick, Pass],
    ];
    let passes: [(&[Move], _); 4] = [
        (&[Park(0), Push(0, 0), Tick, Push(0, 0), Role], None),
        (&[Park(0), Tick, Push(0, 0), Pass], Some(1)),
        (&[Scans(0), Park(0), Push(1, 0), Tick, Pass], Some(1)),
        (
            &[Park(0), Push(0, 0), Tick, Swap, Role, Swap, Take],
            Some(0),
        ),
    ];
    let fails = fails.map(|moves| (moves, true, Some(1))).into_iter();
    let passes = passes.map(|(moves, count)| (moves, false, count));
    for (moves, fails, count) in fails.chain(passes) {
        let returned = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&returned);
        let report = judged(move |mut stage| {
            let (world, wait) = (stage.ctx.world(), |nth| plan_waits::correlation(0, nth));
            let mut host = Kernel::new(world.host().ports(), stage.ctx.worker());
            let settle = |kernel: &Kernel| {
                let settled = kernel.settle_wait(wait(0), Settlement::Timeout);
                *hold(&sink, "returned") = Some(settled);
            };
            for each in moves {
                match *each {
                    Scans(at) => stage.ctx.scans(&source(at), PageLimit::MAX),
                    Park(nth) => drop(stage.park(nth)),
                    Push(at, nth) => {
                        let time = || world.answered(wait(nth), Some(&source(at)));
                        let first = time().unwrap_or(world.store_time());
                        let answer = arrival(&format!("w{nth}")).with_correlation_id(wait(nth));
                        world.push(at, answer);
                        assert_eq!(time(), Some(first));
                    }
                    Tick => stage.tick(1),
                    Pass => stage.pass(None, &[], settle),
                    Lost => {
                        stage.fault_once(Method::Commit, Grant::ApplyAndFail);
                        stage.pass(None, &[], settle);
                    }
                    Role => settle(&stage.kernel),
                    Take => stage.pass(None, &[], |own| drop(own.intake(&source(1), 1))),
                    Swap => std::mem::swap(&mut stage.kernel, &mut host),
                }
            }
            for at in (0..2).filter(|_| !fails) {
                stage.kernel.intake(&source(at), 3).expect("an intake");
            }
        });
        ends(&report, &moves, fails.then_some("timeout.unread"), &[]);
        assert_eq!(report.premises.get("timeouts").copied(), count, "{moves:?}");
        let settled = (!moves.contains(&Lost)).then_some(SettleOutcome::Settled);
        let settled = Some(settled.ok_or(KernelError::Unavailable));
        assert_eq!(*hold(&returned, "returned"), settled, "{moves:?}");
    }
}
