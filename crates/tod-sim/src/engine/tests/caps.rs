use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::predicates::Tally;

use super::{
    CASE, Did, FailureId, Oracle, Phase, Push, RecordKind, RecordStore, SlotId, arrival, execute,
    hold, one_arrival, run, run_handle, scenario, script, source, violation, wrappers,
};
use crate::liveness::{LOCAL_BOUND, RUN_BOUND};
use crate::ports::Verb;
use crate::report::Failure;

#[test]
fn clock_and_entropy_refuse_the_first_call_after_an_oracle_failure() {
    for entropy in [false, true] {
        let (mut hooks, cell) = run_handle();
        hooks.check = Some(Box::new(|_, _, ordinal| {
            if ordinal == 2 {
                violation("T.stop")
            } else {
                Tally::default()
            }
        }));
        let stage = Arc::new(AtomicU8::new(0));
        let seen = Arc::clone(&stage);
        let role = script(move |ctx| {
            let ports = wrappers(&cell, ctx, SlotId(0));
            let run = hold(&cell, "run").upgrade().unwrap();
            let _ = ctx.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 1));
            assert!(run.failed());
            seen.store(1, Ordering::Relaxed);
            if entropy {
                let _ = ports.entropy.next_u128();
            } else {
                let _ = ports.clock.now();
            }
            seen.store(2, Ordering::Relaxed);
            Ok(Did::Idle)
        });
        let (report, _) = execute(
            scenario(vec![vec![role]], one_arrival()),
            CASE,
            0,
            Oracle::On,
            hooks,
        );
        assert_eq!(
            report.failure.unwrap().id,
            FailureId::Clause("T.stop".into())
        );
        assert_eq!(stage.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn the_version_query_refuses_the_first_call_after_an_oracle_failure() {
    let (mut hooks, cell) = run_handle();
    hooks.check = Some(Box::new(|_, _, ordinal| {
        if ordinal == 2 {
            violation("T.stop")
        } else {
            Tally::default()
        }
    }));
    let stage = Arc::new(AtomicU8::new(0));
    let seen = Arc::clone(&stage);
    let role = script(move |ctx| {
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let bound = ctx.world().host().record_store().max_version();
        assert_eq!(ports.record_store.max_version(), bound);
        seen.store(1, Ordering::Relaxed);
        let _ = ctx.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 1));
        assert!(run.failed());
        seen.store(2, Ordering::Relaxed);
        let _ = ports.record_store.max_version();
        seen.store(3, Ordering::Relaxed);
        Ok(Did::Idle)
    });
    let (report, _) = execute(
        scenario(vec![vec![role]], one_arrival()),
        CASE,
        0,
        Oracle::On,
        hooks,
    );
    assert_eq!(
        report.failure.unwrap().id,
        FailureId::Clause("T.stop".into())
    );
    assert_eq!(stage.load(Ordering::Relaxed), 2);
}

#[test]
fn the_shared_port_cap_reports_round_progress_in_liveness() {
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        let ports = wrappers(&cell, ctx, SlotId(0));
        let calls = if ctx.phase() == Phase::Fault {
            RUN_BOUND - 1
        } else {
            1
        };
        for _ in 0..calls {
            ports.record_store.scan(RecordKind::Task).unwrap();
        }
        Ok(Did::Idle)
    });
    let (report, _) = execute(
        scenario(vec![vec![role]], vec![]),
        CASE,
        0,
        Oracle::On,
        hooks,
    );
    assert_eq!(
        (report.fault_calls, report.liveness_calls),
        (RUN_BOUND - 1, 1)
    );
    let failure = report.failure.unwrap();
    assert_eq!(failure.id, FailureId::LivenessBound);
    assert!(
        failure.detail.contains("cap of 1200 port calls"),
        "{}",
        failure.detail
    );
    assert!(
        failure.detail.contains(
            "round in progress changed a record version: no; the last completed round changed a \
         record version: none"
        ),
        "{}",
        failure.detail
    );
}

#[test]
fn the_local_cap_reports_round_progress_in_liveness() {
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Liveness {
            let ports = wrappers(&cell, ctx, SlotId(0));
            ctx.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 1))
                .unwrap();
            for _ in 0..=LOCAL_BOUND {
                let _ = ports.clock.now();
            }
        }
        Ok(Did::Idle)
    });
    let (report, _) = execute(
        scenario(vec![vec![role]], one_arrival()),
        CASE,
        0,
        Oracle::Off,
        hooks,
    );
    let failure = report.failure.unwrap();
    assert_eq!(failure.id, FailureId::LivenessBound);
    assert!(
        failure
            .detail
            .contains("bound of 1200 clock and entropy calls"),
        "{}",
        failure.detail
    );
    assert!(
        failure.detail.contains(
            "round in progress changed a record version: yes; the last completed round changed a \
         record version: none"
        ),
        "{}",
        failure.detail
    );
}

#[test]
fn a_fault_step_that_ends_at_the_run_cap_starts_no_arrival_and_no_liveness_role() {
    for (oracle, errs) in [
        (Oracle::On, false),
        (Oracle::Off, false),
        (Oracle::On, true),
        (Oracle::Off, true),
    ] {
        let (hooks, cell) = run_handle();
        let returned = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(AtomicBool::new(false));
        let pushed = Arc::new(AtomicBool::new(false));
        let (done, seen) = (Arc::clone(&returned), Arc::clone(&entered));
        let role = script(move |ctx| {
            if ctx.phase() == Phase::Liveness {
                seen.store(true, Ordering::Relaxed);
                return Err(Failure {
                    id: FailureId::Clause("T.liveness-role".into()),
                    detail: String::new(),
                });
            }
            if done.load(Ordering::Relaxed) {
                return Ok(Did::Idle);
            }
            let ports = wrappers(&cell, ctx, SlotId(0));
            for _ in 0..RUN_BOUND {
                ports.record_store.scan(RecordKind::Task).unwrap();
            }
            done.store(true, Ordering::Relaxed);
            if errs {
                return Err(Failure {
                    id: FailureId::Clause("T.behind-the-cap".into()),
                    detail: String::new(),
                });
            }
            Ok(Did::Acted)
        });
        let (ready, content) = (Arc::clone(&returned), Arc::clone(&pushed));
        let late = Push {
            source: 0,
            ready: Box::new(move |_| ready.load(Ordering::Relaxed)),
            content: Box::new(move |_| {
                content.store(true, Ordering::Relaxed);
                arrival("late")
            }),
        };
        let (report, _) = execute(
            scenario(vec![vec![role]], vec![late]),
            CASE,
            0,
            oracle,
            hooks,
        );
        assert_eq!(
            (report.fault_calls, report.liveness_calls),
            (RUN_BOUND, 0),
            "{oracle:?}"
        );
        let failure = report.failure.unwrap();
        assert_eq!(
            failure.id,
            FailureId::LivenessBound,
            "{oracle:?}, errs {errs}: {}",
            failure.detail
        );
        assert!(
            failure.detail.contains("cap of 1200 port calls"),
            "{}",
            failure.detail
        );
        assert_eq!(
            failure.detail.contains("end conditions:"),
            oracle == Oracle::On,
            "{}",
            failure.detail
        );
        assert!(
            !entered.load(Ordering::Relaxed),
            "{oracle:?}: a liveness role ran"
        );
        assert!(
            !pushed.load(Ordering::Relaxed),
            "{oracle:?}: an arrival's content ran"
        );
    }
}

/// The cursor's version where slot 1's nested step returned, and the run's world.
struct Nested {
    version: Arc<Mutex<Option<u64>>>,
    world: Arc<Mutex<Option<Arc<crate::world::World>>>>,
}

/// Slot 0 commits source 1's stored cursor again and again through its wrapped store, inside an `intake` mark,
/// until the run fails. Slot 1's step, nested in one of those commits, scans the store until the run's count of
/// port calls stands at the cap, reads the cursor's version and returns `Acted`. Each of the two loops takes at
/// most `RUN_BOUND` turns and then asserts the state it was to reach, so a run whose count stops advancing
/// fails the case. With the oracle on, a check of the test's own fails each snapshot taken once that step
/// returned.
fn nested_at_the_cap() -> (crate::scenarios::Scenario, super::Hooks, Nested) {
    use tod_core::ports::record_store::{Expect, RecordStore, Transaction};
    let (mut hooks, cell) = run_handle();
    let version = Arc::new(Mutex::new(None));
    let world = Arc::new(Mutex::new(None));
    let checked = Arc::clone(&version);
    hooks.check = Some(Box::new(move |_, _, _| {
        if hold(&checked, "version").is_some() {
            violation("T.outer")
        } else {
            Tally::default()
        }
    }));
    let inside = Arc::new(AtomicBool::new(false));
    let (flag, mark) = (Arc::clone(&inside), inside);
    let (outer_cell, kept) = (Arc::clone(&cell), Arc::clone(&world));
    let outer = script(move |ctx| {
        if ctx.phase() == Phase::Liveness {
            return Ok(Did::Idle);
        }
        let run = hold(&outer_cell, "the run's handle").upgrade();
        let run = run.expect("the run stands while its step runs");
        *hold(&kept, "world") = Some(Arc::clone(&run.world));
        let ports = wrappers(&outer_cell, ctx, SlotId(0));
        mark.store(true, Ordering::Relaxed);
        let _ = ctx.call(Verb::Intake(source(1)), None, |_| {
            for _ in 0..RUN_BOUND {
                if run.failed() {
                    break;
                }
                let store = run.world().host().record_store();
                let row = store
                    .get(&cursor_key())
                    .expect("a read")
                    .expect("the cursor");
                let put =
                    Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
                let _ = ports.record_store.commit(put);
            }
            assert!(
                run.failed(),
                "slot 0's commits end at the run's failure inside {RUN_BOUND} commits"
            );
            Ok(())
        });
        mark.store(false, Ordering::Relaxed);
        Ok(Did::Acted)
    });
    let (inner_cell, seen) = (cell, Arc::clone(&version));
    let inner = script(move |ctx| {
        if !flag.load(Ordering::Relaxed) || hold(&seen, "version").is_some() {
            return Ok(Did::Idle);
        }
        let run = hold(&inner_cell, "the run's handle").upgrade();
        let run = run.expect("the run stands while its step runs");
        let ports = wrappers(&inner_cell, ctx, SlotId(1));
        for _ in 0..RUN_BOUND {
            if run.spent() >= RUN_BOUND {
                break;
            }
            let _ = ports.record_store.scan(RecordKind::Task);
        }
        assert!(
            run.spent() >= RUN_BOUND,
            "slot 1's scans bring the run's count of port calls to the cap: {}",
            run.spent()
        );
        let row = ctx.world().host().record_store().get(&cursor_key());
        let stored = row.expect("a read").expect("the cursor").version();
        *hold(&seen, "version") = Some(stored);
        Ok(Did::Acted)
    });
    let mut setup = scenario(vec![vec![outer], vec![inner]], vec![]);
    setup.profile.drawn_crashes = false;
    (setup, hooks, Nested { version, world })
}

fn cursor_key() -> tod_core::records::Key {
    tod_core::records::Key::SourceCursor(source(1))
}

/// Seeds 1, 3, 6 and 7 cover the four cohorts in which slot 1 nests inside slot 0's commit. The nested step
/// returns `Acted` on the run's 1,200th port call.
#[test]
fn a_nested_step_that_ends_at_the_run_cap_leaves_the_outer_commit_unapplied() {
    use tod_core::ports::record_store::RecordStore;
    for seed in [1, 3, 6, 7] {
        for oracle in [Oracle::On, Oracle::Off] {
            let (setup, hooks, nested) = nested_at_the_cap();
            let (report, _) = execute(setup, CASE, seed, oracle, hooks);
            let version = hold(&nested.version, "version").expect("slot 1's step nests");
            let world = hold(&nested.world, "world")
                .take()
                .expect("slot 0's step ran");
            let row = world.host().record_store().get(&cursor_key());
            assert_eq!(
                row.expect("a read").map(|row| row.version()),
                Some(version),
                "seed {seed}, {oracle:?}: the outer commit applied behind the nested step"
            );
            let failure = report.failure.as_ref().expect("the cap fails the run");
            assert_eq!(
                failure.id,
                FailureId::LivenessBound,
                "seed {seed}, {oracle:?}: {}",
                failure.detail
            );
            assert!(
                failure.detail.contains("cap of 1200 port calls"),
                "{}",
                failure.detail
            );
            assert_eq!(
                failure.detail.matches("end conditions:").count(),
                usize::from(oracle == Oracle::On),
                "{}",
                failure.detail
            );
            assert_eq!(
                (report.fault_calls, report.liveness_calls),
                (RUN_BOUND, 0),
                "seed {seed}, {oracle:?}"
            );
        }
    }
}

/// Reporting `Did::Acted` after every idle pass still leads to `FailureId::LivenessBound`.
#[test]
fn a_slot_that_passes_an_idle_worker_at_every_step_ends_at_a_bound() {
    use tod_core::ports::record_store::PageLimit;
    use tod_core::ports::runner::{InMemoryRunner, Runner};
    use tod_kernel::{RunLimits, Worker};

    const PASSES: u32 = 256;
    for seed in 0..8 {
        let mut held = None;
        let made = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&made);
        let role = script(move |ctx| {
            if count.load(Ordering::Relaxed) == PASSES {
                return Ok(Did::Idle);
            }
            let seat = ctx.worker();
            if held.as_ref().is_none_or(|(of, _)| *of != seat) {
                let runner: Arc<dyn Runner> = Arc::new(InMemoryRunner::default());
                let page = PageLimit::new(4).expect("a page inside the store's limit");
                let limits = RunLimits::new(1, 1, page);
                let made = Worker::new(ctx.ports(), runner, vec![source(0)], limits);
                held = Some((seat, made.expect("a worker id inside its range")));
            }
            if let Some((_, worker)) = held.as_mut() {
                ctx.pass(Vec::new(), None, Vec::new(), worker);
            }
            count.fetch_add(1, Ordering::Relaxed);
            Ok(Did::Acted)
        });
        let report = run(
            scenario(vec![vec![role]], Vec::new()),
            CASE,
            seed,
            Oracle::On,
        );
        let made = made.load(Ordering::Relaxed);
        assert!(made < PASSES, "seed {seed}: no bound in {PASSES} passes");
        let failure = report.failure.as_ref().expect("a bound ends the run");
        assert_eq!(
            failure.id,
            FailureId::LivenessBound,
            "seed {seed}: {}",
            failure.detail
        );
    }
}
