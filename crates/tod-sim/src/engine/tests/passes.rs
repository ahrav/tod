use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::PageLimit;
use tod_core::ports::runner::InMemoryRunner;
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{DeliveryId, DeliveryKey, WorkerId};
use tod_kernel::{EndCause, Kernel, PassKind, RunLimits, Worker, WorkerPass};

use super::{
    CASE, execute, one_arrival, passed, pump, run, run_handle, scenario, script, source, to,
};
use crate::ports::{SlotId, hold};
use crate::report::{FailureId, Oracle};
use crate::roles::Did;
use crate::roles::worker::Stepper;
use crate::scenarios::Scenario;
use crate::slot::{Phase, SlotContext};

const fn answers(did: PassKind) -> WorkerPass {
    WorkerPass {
        renewed: false,
        did,
    }
}

fn with_a_stopped_plan(
    mut act: impl FnMut(&mut SlotContext, &Kernel, &dyn Fn() -> u32) + Send + 'static,
) {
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
        act(ctx, &kernel, &|| run.core().credit[1]);
        *hold(&acted, "acted") = true;
        Ok(Did::Acted)
    });
    let case = scenario(vec![vec![pump()], vec![role]], one_arrival());
    let (report, _) = execute(case, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    assert!(*hold(&done, "acted"), "the role acted");
}

fn read(kernel: &Kernel) {
    let taken = kernel.intake(&source(0), 1).expect("an intake");
    assert_eq!(taken.stored, []);
}

#[test]
fn a_swept_pass_s_seeking_round_counts_until_two_sweeps_are_spent() {
    for did in [PassKind::Quiet, PassKind::Idle] {
        with_a_stopped_plan(move |ctx, kernel, credit| {
            ctx.scans(&source(0), PageLimit::new(1).expect("a page of one row"));
            let credits = [(); 6].map(|()| {
                ctx.marked(|| {
                    read(kernel);
                    answers(did.clone())
                });
                credit()
            });
            assert_eq!(credits, [16, 32, 48, 64, 80, 80], "{did:?}");
        });
    }
}

#[test]
fn a_rested_slot_gains_credit_again_behind_a_pass_that_is_not_slack() {
    with_a_stopped_plan(|ctx, kernel, credit| {
        let pass = |reads: usize, did| {
            ctx.marked(|| {
                (0..reads).for_each(|_| read(kernel));
                answers(did)
            });
            credit()
        };
        assert_eq!(pass(1, PassKind::Quiet), 16);
        assert_eq!(pass(1, PassKind::Quiet), 16, "a rested slot");
        assert_eq!(pass(0, PassKind::Ended(EndCause::PeerGone)), 16);
        assert_eq!(pass(1, PassKind::Quiet), 32, "the rest was lifted");
        assert_eq!(pass(0, PassKind::Started), 58, "a run's start");
        assert_eq!(pass(0, PassKind::Ended(EndCause::PeerGone)), 58);
        read(kernel);
        assert_eq!(credit(), 58, "a read outside the marks");
    });
}

#[test]
fn a_pass_s_second_intake_read_gains_no_credit() {
    with_a_stopped_plan(|ctx, kernel, credit| {
        ctx.marked(|| {
            read(kernel);
            assert_eq!(credit(), 16);
            read(kernel);
            answers(PassKind::Quiet)
        });
        assert_eq!(credit(), 16);
    });
}

#[test]
fn a_slot_that_passes_an_idle_worker_at_every_step_ends_at_the_liveness_bound() {
    const MOST: u32 = 256;
    let page = PageLimit::new(4).expect("a page of four rows");
    for seed in 0..8 {
        let passes = Arc::new(AtomicU32::new(0));
        let made = Arc::clone(&passes);
        let mut held: Option<(WorkerId, Worker)> = None;
        let role = script(move |ctx| {
            if made.fetch_add(1, Ordering::Relaxed) >= MOST {
                return Ok(Did::Idle);
            }
            if held.as_ref().is_none_or(|(id, _)| *id != ctx.worker()) {
                ctx.scans(&source(0), page);
                let runner = Arc::new(InMemoryRunner::default());
                let limits = RunLimits::new(u32::MAX, u64::MAX, page);
                let worker = Worker::new(ctx.ports(), runner, vec![source(0)], limits);
                held = Some((ctx.worker(), worker.expect("a worker")));
            }
            let (_, worker) = held.as_mut().expect("the slot's worker");
            let pass = ctx.pass(worker);
            assert!(matches!(pass.did, PassKind::Idle | PassKind::Quiet));
            Ok(Did::Acted)
        });
        let case = scenario(vec![vec![role]], Vec::new());
        let report = run(case, CASE, seed, Oracle::Off);
        let passes = passes.load(Ordering::Relaxed);
        assert!(passes < MOST, "seed {seed}: {passes} passes");
        let failure = report.failure.expect("the spin ends the run");
        assert_eq!(failure.id, FailureId::LivenessBound, "seed {seed}");
        let text = "the liveness phase reached its bound of ";
        assert!(failure.detail.starts_with(text), "{}", failure.detail);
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
            ctx.marked(|| answers(PassKind::Started));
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
    use crate::plan_tasks::TaskPlan;
    use crate::scenarios::waits::{I6_CRASH_SHAPE, I6_WORKER};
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
