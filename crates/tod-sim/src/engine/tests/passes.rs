use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tod_core::ports::record_store::PageLimit;
use tod_core::ports::runner::InMemoryRunner;
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{DeliveryId, DeliveryKey, EventId, Key, WorkerId};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd};
use tod_kernel::{EndCause, Kernel, KernelError, PassKind, RunLimits, Worker, WorkerPass};

use super::{
    CASE, Hooks, arrival, correlation, execute, held_pump, one_arrival, passed, pump, run,
    run_handle, scenario, script, source, to, wait_request, witness,
};
use crate::engine::{Run, after};
use crate::liveness::PASS_CREDIT;
use crate::plan_tasks::TaskPlan;
use crate::ports::{Call, Grant, Keys, Leased, Method, SlotId, hold};
use crate::report::{FailureId, Oracle, Report};
use crate::roles::Did;
use crate::roles::worker::Stepper;
use crate::scenarios::waits::{I6_CRASH_SHAPE, I6_WORKER};
use crate::scenarios::{Push, Scenario};
use crate::slot::{Phase, SlotContext};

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
        assert_eq!(pass(0, PassKind::Started), 58, "a run's start");
        assert_eq!(pass(0, PassKind::Ended(EndCause::PeerGone)), 58);
        read(kernel);
        assert_eq!(credit(run), 58, "a read outside the marks");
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
        let runner = Arc::new(InMemoryRunner::default());
        let limits = RunLimits::new(u32::MAX, u64::MAX, page);
        let worker = Worker::new(ctx.ports(), runner, vec![source(0)], limits);
        ctx.hire(worker.expect("a worker"), &source(0), page);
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
    }
}

#[test]
fn two_slots_that_each_pass_an_idle_worker_end_at_the_liveness_bound() {
    for seed in 0..8 {
        let detail = spun(2, seed, 256, |ctx| {
            idle_pass(ctx);
            Did::Idle
        });
        let text = format!("{PASS_CREDIT} for the passes of its workers");
        assert!(detail.contains(&text), "seed {seed}: {detail}");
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
        while ctx.store().now().is_ok() {}
        Ok(Did::Acted)
    });
    let case = scenario(vec![vec![held_pump(2..=2)], vec![role]], waves.collect());
    let report = run(case, CASE, 0, Oracle::Off);
    assert_eq!((report.fault_calls, report.liveness_calls), (0, 55));
    let detail = report.failure.expect("the loop reaches the bound").detail;
    let text = "the liveness phase reached its bound of 55 port calls, 29 for the intake of its arrivals with one call of headroom and 26 for the passes of its workers, where";
    assert!(detail.starts_with(text), "{detail}");
}

#[test]
fn a_panic_frees_the_run_and_the_world_of_a_stepper_s_worker() {
    for inside in [false, true] {
        let (hooks, handle) = run_handle();
        let world = Arc::new(Mutex::new(Weak::new()));
        let sink = Arc::clone(&world);
        let fall = move || {
            let run = hold(&handle, "run").upgrade().expect("a live run");
            *hold(&sink, "world") = Arc::downgrade(&run.world);
            panic!("a planned panic");
        };
        let plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_WORKER, 0);
        let stepper = Box::new(Stepper::new(Arc::new(plan)));
        let step = fall.clone();
        let beside = script(move |ctx| {
            if !inside && ctx.phase() == Phase::Liveness {
                step();
            }
            Ok(Did::Idle)
        });
        let hooks = Hooks {
            watch: Some(Box::new(move |_, call, _, _| {
                if inside && call.method == Method::Read {
                    fall();
                }
            })),
            ..hooks
        };
        let case = scenario(vec![vec![stepper], vec![beside]], Vec::new());
        let (report, run) = execute(case, CASE, 0, Oracle::Off, hooks);
        let failure = report.failure.expect("the panic is reported");
        assert_eq!(failure.id, FailureId::Panic, "{}", failure.detail);
        assert!(run.upgrade().is_none(), "inside {inside}: the run");
        let world = hold(&world, "world").upgrade();
        assert!(world.is_none(), "inside {inside}: the world");
    }
}

#[test]
fn a_started_pass_raises_the_bound_of_its_phase_and_the_run_s_cap() {
    let rows = [
        (
            false,
            u32::MAX,
            [1_226, 0],
            "the run reached its cap of 1226 port calls across both phases",
        ),
        (
            false,
            1_210,
            [1_210, 42],
            "the run reached its cap of 1252 port calls across both phases",
        ),
        (
            false,
            0,
            [0, 54],
            "the liveness phase reached its bound of 54 port calls, 28 planned and 26 for the passes of its workers, where",
        ),
        (
            true,
            0,
            [0, 96],
            "the liveness phase reached its bound of 96 port calls, 56 planned, 14 for the intake of its arrivals and 26 for the passes of its workers, where",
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
                u32::MAX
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

    fn arrive(&self, key: &str) {
        self.ctx.world().push(0, arrival(key));
        self.take_in();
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
        run.core().credit[1] = PASS_CREDIT;
        act(Stage {
            kernel: Kernel::new(ctx.ports(), worker),
            fault: Arc::clone(&fault),
            ctx,
            run,
        });
        Ok(Did::Acted)
    });
    let case = scenario(vec![vec![role]], one_arrival());
    let (report, _) = execute(case, CASE, 0, Oracle::On, hooks);
    report
}

fn ends(report: &Report, rule: Option<&str>, counts: &[(&str, u64)]) {
    let id = rule.map(|rule| FailureId::Clause(rule.to_owned()));
    let text = report.failure_text();
    assert_eq!(
        report.failure.as_ref().map(|f| &f.id),
        id.as_ref(),
        "{text:?}"
    );
    for (name, count) in counts {
        let counted = report.witnesses.get(name).copied().unwrap_or(0);
        assert_eq!(counted, *count, "{name} under {rule:?}");
    }
}

fn passed_behind(ms: u64, renews: bool) -> Report {
    judged(move |stage| {
        let (_, lease) = stage.claim();
        stage.tick(ms);
        stage.pass(Some(&lease), &[], |kernel| {
            if renews {
                kernel.renew(&lease).expect("a renewal");
            }
        });
    })
}

#[test]
fn a_pass_in_the_last_half_of_its_lease_s_term_owes_a_renewal() {
    let rows = [
        (15_000, false, Some("renewal.late"), 1),
        (15_000, true, None, 1),
        (14_999, false, None, 0),
    ];
    for (ms, renews, rule, owed) in rows {
        let counts = [(witness::RENEWAL_OWED, owed), (witness::RENEWAL_SPARED, 0)];
        ends(&passed_behind(ms, renews), rule, &counts);
    }
}

#[test]
fn a_pass_in_the_first_quarter_of_its_lease_s_term_keeps_the_expiry() {
    let rows = [
        (7_499, true, Some("renewal.early"), 1),
        (7_499, false, None, 1),
        (7_500, true, None, 0),
    ];
    for (ms, renews, rule, spared) in rows {
        let spared = (witness::RENEWAL_SPARED, spared);
        let counts = [(witness::RENEWAL_OWED, 0), spared];
        ends(&passed_behind(ms, renews), rule, &counts);
    }
}

#[test]
fn a_renewal_made_again_behind_a_lost_answer_is_no_early_renewal() {
    for (passes, rule, spared) in [(1, None, 0), (2, Some("renewal.early"), 1)] {
        let report = judged(move |stage| {
            let (_, lease) = stage.claim();
            stage.tick(15_000);
            stage.fault_once(Method::Commit, Grant::ApplyAndFail);
            stage.pass(Some(&lease), &[], |kernel| {
                assert_eq!(kernel.renew(&lease), Err(KernelError::Unavailable));
            });
            for _ in 0..passes {
                stage.tick(2);
                stage.pass(Some(&lease), &[], |kernel| {
                    kernel.renew(&lease).expect("a renewal made again");
                });
            }
        });
        let counts = [
            (witness::APPLIED_UNAVAILABLE, 1),
            (witness::RENEWAL_OWED, 0),
            (witness::RENEWAL_SPARED, spared),
        ];
        ends(&report, rule, &counts);
    }
}

#[test]
fn a_seeking_pass_owes_the_claim_of_a_woken_task_its_worker_parked() {
    let rows = [
        (1, false, Some("resume.late"), 1),
        (1, true, None, 1),
        (30_000, false, Some("resume.late"), 1),
        (30_001, false, None, 0),
    ];
    for (ms, claims, rule, owed) in rows {
        let report = judged(move |stage| {
            let (event, lease) = stage.claim();
            let mut wait = wait_request(stage.ctx);
            wait.deadline = after(stage.run.world.store_time(), 1);
            let step = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park);
            assert_eq!(stage.kernel.commit_step(&lease, step), Ok(()));
            stage.tick(ms);
            let settled = stage.kernel.settle_wait(correlation(), Settlement::Timeout);
            assert_eq!(settled, Ok(SettleOutcome::Settled));
            stage.pass(None, &[(lease.task, lease.token)], |kernel| {
                if claims {
                    kernel.claim(lease.task).expect("a claim");
                }
            });
        });
        ends(&report, rule, &[(witness::RESUME_OWED, owed)]);
    }
}

#[test]
fn two_seeking_passes_over_one_page_owe_the_bind_of_its_pending_event() {
    use Act::{Answer, Bind, Fail, Hire, Outside, Read, Rest, Store};
    #[derive(Clone, Copy, Debug)]
    enum Act {
        Read,
        Rest,
        Fail,
        Store,
        Bind,
        Outside,
        Hire,
        Answer,
    }
    const LATE: Option<&str> = Some("bind.late");
    let rows: [(usize, usize, &[Act], _, u64); 12] = [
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
    ];
    for (events, page, acts, rule, owed) in rows {
        let report = judged(move |stage| {
            stage.scans(page);
            let event = stage.take_in();
            (1..events).for_each(|nth| stage.arrive(&format!("k{nth}")));
            let pass = |act: &dyn Fn(&Kernel)| stage.pass(None, &[], act);
            for act in acts {
                match act {
                    Read => pass(&read),
                    Rest => pass(&|_| ()),
                    Fail => pass(&|kernel| {
                        read(kernel);
                        stage.fault_once(Method::Now, Grant::FailBefore);
                        assert!(stage.ctx.store().now().is_err());
                    }),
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
                }
            }
        });
        ends(&report, rule, &[(witness::BIND_OWED, owed)]);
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
        let runner = Arc::new(InMemoryRunner::default());
        let limits = RunLimits::new(u32::MAX, u64::MAX, page);
        let worker = Worker::new(stage.ctx.ports(), runner, vec![source(0)], limits);
        let worker = worker.expect("a worker");
        stage.ctx.hire(worker, &source(0), page);
        stage.fault(|call| {
            let puts_a_task = matches!(&call.keys, Keys::Puts(puts)
                if puts.iter().any(|key| matches!(key, Key::Task(_))));
            puts_a_task.then_some(Grant::FailBefore)
        });
        for _ in 0..9 {
            let pass = stage.ctx.pass(None, &[]).expect("the slot's worker");
            assert_eq!(pass.did, PassKind::Idle);
        }
    });
    ends(&report, None, &[(witness::BIND_OWED, 6)]);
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
    for (within, between, reads, renewed, rule, owed) in rows {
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
            pass(reads, renewed, PassKind::Quiet);
        });
        ends(&report, rule, &[(witness::TAKE_IN_OWED, owed)]);
    }
}
