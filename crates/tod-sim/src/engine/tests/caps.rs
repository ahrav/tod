use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::ports::wiring::Ports;
use tod_core::predicates::Tally;
use tod_core::records::{Authority, EventId, Key, OperationId, OperationState, Scope, TaskId};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::{DenialKind, KernelError, PassKind, WorkerPass};

use super::{
    CASE, Did, FailureId, Hooks, Oracle, Phase, Push, RecordKind, RecordStore, Report, Role,
    SlotContext, SlotId, arrival, execute, hold, one_arrival, run_handle, scenario, script,
    send_request, source, to, violation, wrappers,
};
use crate::liveness::{LOCAL_BOUND, PASS_CREDIT, PER_WAKE, RUN_BOUND};
use crate::ports::{Engine, Stage, Verb};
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

fn rungs(ctx: &SlotContext) -> Vec<Key> {
    let ladders = ctx.world().ladders().iter().flatten();
    ladders.copied().map(Key::Scope).collect()
}

fn read_row(ports: &Ports, key: &Key) {
    let held = ports.record_store.get(key).expect("a read");
    held.expect("a stored row");
}

fn read_rows(ctx: &mut SlotContext, ports: &Ports, keys: &[Key]) {
    let read = ctx.call(Verb::Intake(source(0)), None, |_| {
        keys.iter().for_each(|key| read_row(ports, key));
        Ok(())
    });
    read.expect("the verb returns");
}

fn scan_to_the_cap(ports: &Ports) {
    let mut scans = 0..3 * RUN_BOUND;
    let end = scans.find(|_| ports.record_store.scan(RecordKind::Task).is_err());
    assert!(end.is_some(), "the cap ends the scans");
}

fn on_ladders(slots: Vec<Vec<Box<dyn Role>>>, seed: u64, oracle: Oracle, hooks: Hooks) -> Report {
    let mut setup = scenario(slots, vec![]);
    setup.fixture.ladders = vec![2, 1];
    setup.profile.drawn_crashes = false;
    execute(setup, CASE, seed, oracle, hooks).0
}

fn credit(report: Report) -> u32 {
    let calls = report.fault_calls + report.liveness_calls;
    let detail = report.failure.expect("the cap ends the run").detail;
    let cap = format!("the run reached its cap of {calls} port calls across both phases");
    assert!(detail.starts_with(&cap), "{calls} calls: {detail}");
    assert!(!detail.contains("pass credit"), "{detail}");
    assert!(!detail.contains("the bound holds"), "{detail}");
    calls - RUN_BOUND
}

#[test]
fn a_verb_s_first_read_of_each_rung_raises_the_run_s_cap_by_one_call() {
    let rows: [(&[&[usize]], u32, &str); 5] = [
        (&[&[0, 1, 2]], 3, "each rung once"),
        (&[&[0, 0]], 1, "a rung twice in one verb"),
        (&[&[0, 1, 2, 0, 1, 2]], 3, "the rungs twice in one verb"),
        (&[&[0, 0], &[0]], 2, "the rung in the slot's next verb"),
        (&[&[3, 4, 5]], 0, "the sources' scopes and the root"),
    ];
    for (verbs, credited, row) in rows {
        let (hooks, cell) = run_handle();
        let role = script(move |ctx| {
            let ports = wrappers(&cell, ctx, SlotId(0));
            let mut scopes = rungs(ctx);
            let store = ctx.world().host().record_store();
            let stored = store.scan(RecordKind::Scope).expect("a scan");
            let keys = stored.iter().map(|row| row.record().key());
            let others: Vec<Key> = keys.filter(|key| !scopes.contains(key)).collect();
            assert_eq!(others.len(), 3, "the root and a scope for each source");
            scopes.extend(others);
            for verb in verbs {
                let read: Vec<Key> = verb.iter().map(|at| scopes[*at].clone()).collect();
                read_rows(ctx, &ports, &read);
            }
            scan_to_the_cap(&ports);
            Ok(Did::Acted)
        });
        let report = on_ladders(vec![vec![role]], 0, Oracle::Off, hooks);
        assert_eq!(credit(report), credited, "{row}");
    }
}

#[test]
fn a_rung_read_ahead_of_a_verb_or_behind_its_end_credits_nothing() {
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        let ports = wrappers(&cell, ctx, SlotId(0));
        let rungs = rungs(ctx);
        read_row(&ports, &rungs[0]);
        read_rows(ctx, &ports, &rungs[1..2]);
        read_row(&ports, &rungs[2]);
        scan_to_the_cap(&ports);
        Ok(Did::Acted)
    });
    let report = on_ladders(vec![vec![role]], 0, Oracle::Off, hooks);
    assert_eq!(credit(report), 1);
}

#[test]
fn a_bind_and_a_dispatch_each_raise_the_run_s_cap_by_the_rungs_of_their_chain() {
    for oracle in [Oracle::Off, Oracle::On] {
        let (hooks, cell) = run_handle();
        let role = script(move |ctx| {
            let ports = wrappers(&cell, ctx, SlotId(0));
            let run = hold(&cell, "run").upgrade().expect("a live run");
            let cursor = ctx.world().read(&Key::SourceCursor(source(0)));
            let Some(Record::SourceCursor(cursor)) = cursor else {
                panic!("the source's cursor");
            };
            let store = ctx.world().host().record_store();
            let held = store.get(&Key::Scope(cursor.scope)).expect("a read");
            let held = held.expect("the source's scope");
            let Record::Scope(mut hung) = held.record().clone() else {
                panic!("a scope row");
            };
            hung.parent = Some(ctx.world().ladders()[0][0]);
            let put = Transaction::new().put(Record::Scope(hung), Expect::Version(held.version()));
            store.commit(put).expect("the hang's put");
            ctx.world().push(0, arrival("k0"));
            let taken = ctx.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 1));
            let event = taken.expect("an intake").stored[0];
            let bound = ctx.call(Verb::Bind(event), None, |k| k.bind(event));
            let task = bound.expect("a bind").expect("a new task");
            assert_eq!(ctx.window(Stage::Size).is_some(), oracle == Oracle::On);
            let lease = ctx.call(Verb::Claim(task), None, |k| k.claim(task));
            let lease = lease.expect("a claim");
            let sent = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |k| {
                k.request_effect(&lease, send_request())
            });
            let sent = sent.expect("a request");
            let state = ctx.call(Verb::Dispatch(sent), Some(&lease), |k| {
                assert_eq!(run.found(SlotId(0)).is_some(), oracle == Oracle::On);
                k.dispatch(&lease, sent)
            });
            assert_eq!(state.expect("a dispatch"), OperationState::Confirmed);
            scan_to_the_cap(&ports);
            Ok(Did::Acted)
        });
        let report = on_ladders(vec![vec![role]], 0, oracle, hooks);
        assert_eq!(credit(report), 2 + 2, "{oracle:?}");
    }
}

#[test]
fn the_credits_of_passes_and_of_rungs_add_up_under_a_ceiling_each() {
    const PASSES: u32 = PASS_CREDIT / PER_WAKE;
    const VERBS: u32 = PER_WAKE / 3 + 1;
    const { assert!(PASSES * PER_WAKE + 3 * VERBS > PASS_CREDIT) };
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        let ports = wrappers(&cell, ctx, SlotId(0));
        for _ in 0..PASSES {
            ctx.marked(None, &[], || WorkerPass {
                renewed: false,
                did: PassKind::Started,
            });
        }
        let rungs = rungs(ctx);
        (0..VERBS).for_each(|_| read_rows(ctx, &ports, &rungs));
        scan_to_the_cap(&ports);
        Ok(Did::Acted)
    });
    let report = on_ladders(vec![vec![role]], 0, Oracle::Off, hooks);
    assert_eq!(credit(report), PASSES * PER_WAKE + 3 * VERBS);
}

#[test]
fn a_nested_verb_of_another_slot_leaves_the_outer_verb_s_second_read_of_a_rung_uncredited() {
    const OUTER_READ: u8 = 1;
    const INNER_ENDED: u8 = 2;
    const SECOND_READ: u8 = 3;
    for (seed, inner_reads) in [(1, 0), (1, 1), (1, 2), (6, 0), (6, 1), (6, 2)] {
        let (hooks, cell) = run_handle();
        let stage = Arc::new(AtomicU8::new(0));
        let reached = Arc::clone(&stage);
        let (inner_cell, seen) = (Arc::clone(&cell), Arc::clone(&stage));
        let outer = script(move |ctx| {
            let ports = wrappers(&cell, ctx, SlotId(0));
            let rungs = rungs(ctx);
            let read = ctx.call(Verb::Intake(source(0)), None, |_| {
                ports.record_store.get(&rungs[0]).expect("the first read");
                stage.store(OUTER_READ, Ordering::Relaxed);
                while stage.load(Ordering::Relaxed) != INNER_ENDED {
                    let scanned = ports.record_store.scan(RecordKind::Task);
                    scanned.expect("slot 1 nests ahead of the cap");
                }
                ports.record_store.get(&rungs[0]).expect("the second read");
                ports.record_store.get(&rungs[1]).expect("another rung");
                stage.store(SECOND_READ, Ordering::Relaxed);
                Ok(())
            });
            read.expect("the outer verb returns");
            scan_to_the_cap(&ports);
            Ok(Did::Acted)
        });
        let inner = script(move |ctx| {
            if seen.load(Ordering::Relaxed) != OUTER_READ {
                return Ok(Did::Idle);
            }
            let ports = wrappers(&inner_cell, ctx, SlotId(1));
            let rungs = rungs(ctx);
            read_rows(ctx, &ports, &rungs[..inner_reads]);
            seen.store(INNER_ENDED, Ordering::Relaxed);
            Ok(Did::Acted)
        });
        let report = on_ladders(vec![vec![outer], vec![inner]], seed, Oracle::Off, hooks);
        let row = format!("seed {seed}, {inner_reads} nested reads");
        assert_eq!(reached.load(Ordering::Relaxed), SECOND_READ, "{row}");
        let reads = u32::try_from(inner_reads).expect("a count") + 2;
        assert_eq!(credit(report), reads, "{row}");
    }
}

fn across_the_phases(verbs: u32, fault_calls: u32) -> Report {
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        let run = hold(&cell, "run").upgrade().expect("a live run");
        let ports = wrappers(&cell, ctx, SlotId(0));
        let rungs = rungs(ctx);
        let bound = run.liveness_bound();
        if ctx.phase() == Phase::Fault {
            for _ in 0..verbs {
                read_rows(ctx, &ports, &rungs);
            }
            assert_eq!(run.liveness_bound(), bound, "the fault phase's reads");
            for _ in run.spent()..fault_calls {
                let scanned = ports.record_store.scan(RecordKind::Task);
                scanned.expect("a scan below the cap");
            }
            return Ok(Did::Idle);
        }
        read_rows(ctx, &ports, &rungs[..1]);
        assert_eq!(run.liveness_bound(), bound, "the liveness phase's bound");
        scan_to_the_cap(&ports);
        Ok(Did::Idle)
    });
    let report = on_ladders(vec![vec![role]], 0, Oracle::Off, hooks);
    assert_eq!(report.fault_calls, fault_calls);
    report
}

#[test]
fn a_rung_read_in_the_liveness_phase_raises_the_cap_and_leaves_the_phase_s_bound() {
    assert_eq!(credit(across_the_phases(0, RUN_BOUND - 1)), 1);
}

#[test]
fn a_run_with_a_rung_credit_ends_at_the_liveness_phase_s_own_bound() {
    let report = across_the_phases(0, 0);
    assert_eq!(report.liveness_calls, 28);
    let detail = report.failure.expect("the bound ends the run").detail;
    let bound = "the liveness phase reached its bound of 28 port calls, where a role step that acted with no port call counts one; the round in progress";
    assert!(detail.starts_with(bound), "{detail}");
}

#[test]
fn the_credit_of_a_run_s_rungs_stops_at_the_ceiling_across_both_phases() {
    let verbs = PASS_CREDIT / 3 + 1;
    let below = RUN_BOUND + PASS_CREDIT - 1;
    assert_eq!(credit(across_the_phases(verbs, below)), PASS_CREDIT);
}

fn edit_scopes(ctx: &SlotContext, edit: impl Fn(&mut Scope)) {
    let store = ctx.world().host().record_store();
    for held in store.scan(RecordKind::Scope).expect("a scan") {
        let expect = Expect::Version(held.version());
        let mut row = held.into_record();
        if let Record::Scope(scope) = &mut row {
            edit(scope);
        }
        let put = Transaction::new().put(row, expect);
        store.commit(put).expect("the host's put");
    }
}

fn bind(ctx: &mut SlotContext, event: EventId) -> Result<Option<TaskId>, KernelError> {
    ctx.call(Verb::Bind(event), None, |k| k.bind(event))
}

fn send(ctx: &mut SlotContext, lease: &Lease, id: OperationId) -> Option<KernelError> {
    let sent = ctx.call(Verb::Dispatch(id), Some(lease), |k| k.dispatch(lease, id));
    sent.err()
}

fn open_work(ctx: &mut SlotContext) -> (EventId, Lease, OperationId) {
    ctx.world().push(0, arrival("k0"));
    ctx.world().push(0, arrival("k1"));
    let taken = ctx.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 2));
    let stored = taken.expect("an intake").stored;
    let task = bind(ctx, stored[0]).expect("a bind").expect("a new task");
    let lease = ctx.call(Verb::Claim(task), None, |k| k.claim(task));
    let lease = lease.expect("a claim");
    let sent = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |k| {
        k.request_effect(&lease, send_request())
    });
    (stored[1], lease, sent.expect("a request"))
}

#[test]
fn a_verb_that_a_moved_row_refuses_raises_the_liveness_phase_s_bound_by_its_calls() {
    let (hooks, cell) = run_handle();
    let mut opened = None;
    let role = script(move |ctx| {
        let run = hold(&cell, "run").upgrade().expect("a live run");
        let faulting = ctx.phase() == Phase::Fault;
        let (event, lease, id) = opened.get_or_insert_with(|| open_work(ctx)).clone();
        let start = (run.spent(), run.liveness_bound());
        let rose = || (run.spent() - start.0, run.liveness_bound() - start.1);
        let raised = |calls| if faulting { 0 } else { calls };
        let denied = Some(KernelError::Denied(DenialKind::Publish));
        edit_scopes(ctx, |scope| scope.paused_at = Some(scope.created_at));
        assert_eq!(bind(ctx, event), Ok(None));
        assert_eq!(rose(), (4, raised(4)), "a held bind");
        assert_eq!(send(ctx, &lease, id), denied);
        assert_eq!(rose(), (14, raised(14)), "a denied dispatch");
        edit_scopes(ctx, |scope| scope.paused_at = None);
        if faulting {
            return Ok(Did::Idle);
        }
        let later = lease.token.successor().expect("a later token");
        let lost = Lease::new(lease.task, later, lease.expires_at);
        assert_eq!(send(ctx, &lost, id), Some(KernelError::LeaseLost));
        assert_eq!(rose(), (16, 14), "a lost lease and no moved row");
        edit_scopes(ctx, |scope| scope.authority = Authority::empty());
        assert!(matches!(bind(ctx, event), Ok(Some(_))));
        assert_eq!(rose(), (22, 14), "a bind that commits");
        ctx.marked(None, &[], || WorkerPass {
            renewed: false,
            did: PassKind::Started,
        });
        let ports = wrappers(&cell, ctx, SlotId(0));
        let fill = (run.spent() + 5..run.liveness_bound()).map(|_| Key::Event(event));
        read_rows(ctx, &ports, &fill.collect::<Vec<_>>());
        assert_eq!(send(ctx, &lease, id), denied, "5 calls under the bound");
        let mut store = Scope::store(ctx.world().store_time());
        store.paused_at = Some(store.created_at);
        let put = Transaction::new().put(Record::Scope(store), Expect::Absent);
        let host = ctx.world().host().record_store();
        host.commit(put).expect("the host's put");
        let (spent, task) = (run.spent(), lease.task);
        let claim = ctx.call(Verb::Claim(task), None, |k| k.claim(task));
        assert_eq!((claim, run.spent()), (Err(KernelError::Paused), spent + 1));
        assert_eq!(run.liveness_bound(), 80, "a claim that a pause refuses");
        scan_to_the_cap(&ports);
        Ok(Did::Idle)
    });
    let setup = scenario(vec![vec![role]], vec![]);
    let (report, _) = execute(setup, CASE, 0, Oracle::Off, hooks);
    let detail = report.failure.expect("the bound ends the run").detail;
    let text = "the liveness phase reached its bound of 80 port calls, 28 planned and 28 for the passes of its workers, where a role step that acted with no port call counts one; the bound holds 24 port calls of binds and dispatches that";
    assert!(detail.starts_with(text), "{detail}");
}

fn refused_binds(most: u32) -> Report {
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Liveness {
            let event = open_work(ctx).0;
            edit_scopes(ctx, |s| s.paused_at = s.parent.map(|_| s.created_at));
            let _ = (0..most).take_while(|_| bind(ctx, event).is_ok()).count();
            scan_to_the_cap(&wrappers(&cell, ctx, SlotId(0)));
        }
        Ok(Did::Idle)
    });
    let setup = scenario(vec![vec![role]], vec![]);
    execute(setup, CASE, 0, Oracle::Off, hooks).0
}

#[test]
fn a_run_of_binds_that_a_pause_refuses_ends_at_the_run_s_cap() {
    assert_eq!(credit(refused_binds(RUN_BOUND)), 0);
}

#[test]
fn a_bound_that_a_refused_bind_alone_raises_names_the_plan_s_figure() {
    let failure = refused_binds(1).failure.expect("the bound ends the run");
    let text = "the liveness phase reached its bound of 32 port calls, 28 planned, where a role step that acted with no port call counts one; the bound holds 4 port calls of";
    assert!(failure.detail.starts_with(text), "{}", failure.detail);
}

#[test]
fn a_step_over_the_bound_raises_the_run_s_cap_by_its_first_read_of_each_intent_s_row() {
    const OPENED: u32 = 36;
    for (oracle, intents, then, replans, calls, credited) in [
        (Oracle::Off, 62, StepEnd::Continue, false, 128, 62),
        (Oracle::On, 62, StepEnd::Continue, false, 128, 62),
        (Oracle::Off, 62, StepEnd::Continue, true, 255, 62),
        (Oracle::Off, 61, StepEnd::Continue, false, 185, 0),
        (Oracle::Off, 63, StepEnd::Finish, false, 5, 1),
        (Oracle::Off, 62, StepEnd::Finish, false, 5, 0),
    ] {
        let (mut hooks, cell) = run_handle();
        let seen = Arc::clone(&cell);
        hooks.watch = Some(Box::new(move |_, _, _, _| {
            let run = hold(&seen, "run").upgrade().expect("a live run");
            if replans && run.spent() == OPENED + 1 + 62 {
                let tasks = run.scan(RecordKind::Task);
                crate::world::testing::put_again(run.world(), &tasks[0].key());
            }
        }));
        let role = script(move |ctx| {
            let run = hold(&cell, "run").upgrade().expect("a live run");
            let (_, lease, id) = open_work(ctx);
            assert_eq!(send(ctx, &lease, id), None);
            let effects = (0..intents).map(crate::plan_tasks::bulk_request).collect();
            let step = Step::new(Vec::new(), Vec::new(), effects, then);
            let verb = crate::roles::step_verb(&step);
            let _ = ctx.call(verb, Some(&lease), |k| k.commit_step(&lease, step));
            let end = (run.spent(), run.liveness_bound());
            assert_eq!(end, (OPENED + calls, 28), "{calls} calls, {oracle:?}");
            scan_to_the_cap(&wrappers(&cell, ctx, SlotId(0)));
            Ok(Did::Acted)
        });
        let (report, _) = execute(scenario(vec![vec![role]], vec![]), CASE, 0, oracle, hooks);
        assert_eq!(credit(report), credited, "{calls} calls, {oracle:?}");
    }
}

#[test]
fn the_ceiling_the_start_mark_and_a_commit_each_hold_a_term_back() {
    let (hooks, cell) = run_handle();
    let mut opened = None;
    let role = script(move |ctx| {
        let (event, lease, id) = opened.get_or_insert_with(|| open_work(ctx)).clone();
        let run = hold(&cell, "run").upgrade().expect("a live run");
        let ports = wrappers(&cell, ctx, SlotId(0));
        if ctx.phase() == Phase::Fault {
            let effects = (0..63).map(crate::plan_tasks::bulk_request).collect();
            let step = Step::new(Vec::new(), Vec::new(), effects, StepEnd::Continue);
            let mut read = |key: Key| {
                let verb = crate::roles::step_verb(&step);
                let _ = ctx.call(verb, Some(&lease), |_| Ok(ports.record_store.get(&key)));
            };
            let others = [Key::Event(event), Key::Wait(super::correlation())];
            others.into_iter().for_each(&mut read);
            assert_eq!(run.core().rung_credit, 0, "no intent's row");
            (run.spent()..PASS_CREDIT + 50).for_each(|_| read(Key::Operation(id)));
            assert_eq!(run.core().rung_credit, PASS_CREDIT, "a read in each step");
            return Ok(Did::Idle);
        }
        let added = |verb: Verb, paused: bool, commits: &[Expect]| {
            let bound = run.liveness_bound();
            edit_scopes(ctx, |s| s.paused_at = paused.then_some(s.created_at));
            run.start(SlotId(0), &verb, Some(&lease));
            edit_scopes(ctx, |s| s.paused_at = (!paused).then_some(s.created_at));
            for expect in commits {
                let check = Transaction::new().check(Key::Event(event), *expect);
                let _ = ports.record_store.commit(check);
            }
            run.end(SlotId(0), &verb, None);
            run.liveness_bound() - bound
        };
        let (refused, applied) = (Expect::Absent, Expect::Version(1));
        let sent = || Verb::Dispatch(id);
        assert_eq!(added(Verb::Bind(event), false, &[refused]), 0, "a bind");
        assert_eq!(added(sent(), false, &[refused]), 0, "a later pause");
        assert_eq!(
            added(sent(), true, &[refused]),
            1,
            "a pause lifted behind it"
        );
        assert_eq!(
            added(sent(), true, &[refused, applied, refused]),
            0,
            "a commit"
        );
        Ok(Did::Idle)
    });
    let setup = scenario(vec![vec![role]], vec![]);
    assert_eq!(execute(setup, CASE, 0, Oracle::Off, hooks).0.failure, None);
}
