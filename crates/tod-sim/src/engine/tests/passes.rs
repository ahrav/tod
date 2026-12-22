use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::records::{CancelRule, FencingToken, Key, TaskId, Timestamp, Trigger};
use tod_core::verbs::{LEASE_TERM_MS, Settlement, Step, StepEnd, WaitRequest};
use tod_kernel::{Kernel, KernelError, PassKind, WorkerPass};

use super::{
    CASE, Did, FailureId, Oracle, Verb, correlation, execute, hold, one_arrival, run_handle,
    scenario, script, source, witness,
};
use crate::engine::{RENEW_BY_MS, RENEW_FROM_MS, TAKE_IN_BY_MS};
use crate::ports::{Call, Grant, Method};
use crate::report::Report;
use crate::slot::SlotContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leg {
    Unrenewed,
    Renewed,
    RenewedEarly,
    RenewedAgain,
    Unresumed,
    Resumed,
}

const QUIET: WorkerPass = WorkerPass {
    renewed: false,
    did: PassKind::Quiet,
};

fn marked(leg: Leg) -> Report {
    let (mut hooks, cell) = run_handle();
    let armed = Arc::new(AtomicBool::new(false));
    let lost = Arc::clone(&armed);
    hooks.forced = Some(Box::new(move |_, call: &Call| {
        let fails = call.method == Method::Commit && lost.swap(false, Ordering::Relaxed);
        fails.then_some(Grant::ApplyAndFail)
    }));
    let mut done = false;
    let role = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        run.core().plan.stop();
        let later = |ms: u64| {
            let at = run.world.store_time().as_millis() + ms;
            run.move_store(Timestamp::from_millis(at));
        };
        let taken = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let event = taken.expect("an intake").stored[0];
        let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let task = bound.expect("a bind").expect("a new task");
        let claimed = ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
        let lease = claimed.expect("a claim");
        let held: (TaskId, FencingToken) = (task, lease.token);
        let unmarked = Kernel::new(ctx.ports(), ctx.worker());
        let finish = |handled, lease: &tod_core::verbs::Lease| {
            let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
            unmarked.commit_step(lease, step).expect("the finish");
        };
        match leg {
            Leg::Unrenewed => {
                later(LEASE_TERM_MS - RENEW_BY_MS);
                ctx.marked(Vec::new(), Some(held), Vec::new(), |_| QUIET);
            }
            Leg::Renewed | Leg::RenewedEarly => {
                let early = LEASE_TERM_MS - RENEW_FROM_MS - 1;
                later(if leg == Leg::Renewed {
                    LEASE_TERM_MS - RENEW_BY_MS
                } else {
                    early
                });
                let mut renewed = lease.clone();
                ctx.marked(Vec::new(), Some(held), Vec::new(), |_| {
                    renewed = unmarked.renew(&lease).expect("a renewal");
                    QUIET
                });
                finish(vec![event], &renewed);
            }
            Leg::RenewedAgain => {
                later(LEASE_TERM_MS - RENEW_BY_MS);
                armed.store(true, Ordering::Relaxed);
                ctx.marked(Vec::new(), Some(held), Vec::new(), |_| {
                    assert_eq!(unmarked.renew(&lease), Err(KernelError::Unavailable));
                    QUIET
                });
                later(2);
                let mut renewed = lease.clone();
                ctx.marked(Vec::new(), Some(held), Vec::new(), |_| {
                    renewed = unmarked.renew(&lease).expect("the renewal again");
                    QUIET
                });
                finish(vec![event], &renewed);
            }
            Leg::Unresumed | Leg::Resumed => {
                let deadline = Timestamp::from_millis(run.world.store_time().as_millis() + 1);
                let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let wait = WaitRequest::new(correlation(), trigger, deadline, rule);
                let park = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park);
                unmarked.commit_step(&lease, park).expect("the park");
                later(1);
                let settled = unmarked.settle_wait(correlation(), Settlement::Timeout);
                settled.expect("the timeout");
                let mut again = None;
                ctx.marked(Vec::new(), None, vec![held], |_| {
                    if leg == Leg::Resumed {
                        again = Some(unmarked.claim(task).expect("the worker's own claim"));
                    }
                    QUIET
                });
                if let Some(lease) = again {
                    finish(Vec::new(), &lease);
                }
            }
        }
        assert!(run.world.read(&Key::Task(task)).is_some());
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![role]], one_arrival());
    execute(scenario, CASE, 0, Oracle::On, hooks).0
}

fn clause(report: &Report) -> Option<String> {
    match &report.failure.as_ref()?.id {
        FailureId::Clause(clause) => Some(clause.clone()),
        other => Some(other.to_string()),
    }
}

fn scanned(binds: bool) -> Report {
    let (hooks, cell) = run_handle();
    let mut done = false;
    let role = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        run.core().plan.stop();
        ctx.scans(source(0), 1);
        let taken = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let event = taken.expect("an intake").stored[0];
        let unmarked = Kernel::new(ctx.ports(), ctx.worker());
        for pass in 0..2 {
            ctx.marked(Vec::new(), None, Vec::new(), |_| {
                unmarked.intake(&source(0), 1).expect("an empty chunk");
                if binds && pass == 1 {
                    unmarked.bind(event).expect("a bind");
                }
                QUIET
            });
        }
        if binds {
            let task = run
                .world
                .read(&Key::Event(event))
                .and_then(|row| match row {
                    tod_core::ports::record_store::Record::Event(event) => event.task,
                    _ => None,
                });
            let lease = unmarked
                .claim(task.expect("a bound event"))
                .expect("a claim");
            let step = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
            unmarked.commit_step(&lease, step).expect("the finish");
        }
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![role]], one_arrival());
    execute(scenario, CASE, 0, Oracle::On, hooks).0
}

#[test]
fn two_seeking_passes_over_one_page_owe_the_bind_of_its_pending_event() {
    let unbound = scanned(false);
    assert_eq!(clause(&unbound).as_deref(), Some("bind.late"));
    let bound = scanned(true);
    assert_eq!(clause(&bound), None, "{:?}", bound.failure);
    assert_eq!(bound.witnesses.get(witness::BIND), Some(&2));
}

/// With one stored event and a page size of one, the engine credits the seeking rounds of five slack passes
/// in a row and leaves the sixth uncredited.
#[test]
fn a_swept_pass_s_seeking_round_counts_until_two_sweeps_are_spent() {
    let (hooks, cell) = run_handle();
    let credited = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&credited);
    let mut done = false;
    let role = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        run.core().plan.stop();
        ctx.scans(source(0), 1);
        let taken = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.expect("an intake").stored.len(), 1);
        let unmarked = Kernel::new(ctx.ports(), ctx.worker());
        for _ in 0..6 {
            ctx.marked(Vec::new(), None, Vec::new(), |_| {
                unmarked.intake(&source(0), 1).expect("an empty chunk");
                QUIET
            });
            let core = run.core();
            hold(&seen, "credits").push(core.pass_calls[0] + core.pass_calls[1]);
        }
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![role]], one_arrival());
    let report = execute(scenario, CASE, 0, Oracle::Off, hooks).0;
    assert_eq!(clause(&report), None, "{:?}", report.failure);
    let per = crate::liveness::PER_SEEK;
    let credits = hold(&credited, "credits").clone();
    assert_eq!(credits, [per, 2 * per, 3 * per, 4 * per, 5 * per, 5 * per]);
}

#[test]
fn a_pass_in_the_last_half_of_its_lease_s_term_owes_a_renewal() {
    let unrenewed = marked(Leg::Unrenewed);
    assert_eq!(clause(&unrenewed).as_deref(), Some("renewal.late"));
    let renewed = marked(Leg::Renewed);
    assert_eq!(clause(&renewed), None, "{:?}", renewed.failure);
    assert_eq!(renewed.witnesses.get(witness::RENEWAL), Some(&1));
    assert_eq!(renewed.witnesses.get(witness::SPARED), None);
}

#[test]
fn a_pass_in_the_first_quarter_of_its_lease_s_term_keeps_the_expiry() {
    let early = marked(Leg::RenewedEarly);
    assert_eq!(clause(&early).as_deref(), Some("renewal.early"));
}

/// A renewal that applied and answered `Unavailable` leaves its caller the old lease value, so the caller's
/// next pass renews again while most of the stored term remains.
#[test]
fn a_renewal_made_again_behind_a_lost_answer_is_no_early_renewal() {
    let again = marked(Leg::RenewedAgain);
    assert_eq!(clause(&again), None, "{:?}", again.failure);
    assert_eq!(again.witnesses.get(witness::APPLIED_UNAVAILABLE), Some(&1));
}

#[test]
fn a_seeking_pass_owes_the_claim_of_a_woken_task_its_worker_parked() {
    let unresumed = marked(Leg::Unresumed);
    assert_eq!(clause(&unresumed).as_deref(), Some("resume.late"));
    let resumed = marked(Leg::Resumed);
    assert_eq!(clause(&resumed), None, "{:?}", resumed.failure);
    assert_eq!(resumed.witnesses.get(witness::RESUME), Some(&1));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Untaken,
    Taken,
    Renewing,
    Soon,
}

fn held(leg: Held) -> Report {
    let (hooks, cell) = run_handle();
    let mut done = false;
    let role = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        run.core().plan.stop();
        ctx.scans(source(0), 1);
        let taken = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let event = taken.expect("an intake").stored[0];
        let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let task = bound.expect("a bind").expect("a new task");
        let claimed = ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
        let lease = claimed.expect("a claim");
        let store = ctx.ports().record_store;
        let unmarked = Kernel::new(ctx.ports(), ctx.worker());
        let pass = |ctx: &mut SlotContext, takes: bool, renewed: bool, did: PassKind| {
            ctx.marked(Vec::new(), None, Vec::new(), |_| {
                store.now().expect("the store's clock");
                if takes {
                    unmarked.intake(&source(0), 1).expect("an empty chunk");
                }
                WorkerPass { renewed, did }
            });
        };
        pass(ctx, true, false, PassKind::Idle);
        pass(ctx, false, false, PassKind::Started);
        let rest = TAKE_IN_BY_MS - u64::from(leg == Held::Soon);
        let at = run.world.store_time().as_millis() + rest;
        run.move_store(Timestamp::from_millis(at));
        pass(
            ctx,
            leg == Held::Taken,
            leg == Held::Renewing,
            PassKind::Quiet,
        );
        let step = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
        unmarked.commit_step(&lease, step).expect("the finish");
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![role]], one_arrival());
    execute(scenario, CASE, 0, Oracle::On, hooks).0
}

#[test]
fn a_pass_of_a_held_run_owes_a_take_in_a_second_after_the_last_one() {
    let untaken = held(Held::Untaken);
    assert_eq!(clause(&untaken).as_deref(), Some("take_in.late"));
    let taken = held(Held::Taken);
    assert_eq!(clause(&taken), None, "{:?}", taken.failure);
    assert_eq!(taken.witnesses.get(witness::TAKE_IN), Some(&1));
    for spared in [Held::Renewing, Held::Soon] {
        let report = held(spared);
        assert_eq!(clause(&report), None, "{spared:?}: {:?}", report.failure);
        assert_eq!(report.witnesses.get(witness::TAKE_IN), None, "{spared:?}");
    }
}
