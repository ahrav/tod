use super::*;
use crate::roles::step_verb;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Position, Timestamp, Wait, WaitState};
use tod_core::verbs::{HealthState, IntakeHealth};

#[test]
fn failed_probe_reports_source_answer_and_cursor() {
    let world = crate::world::World::new(1, super::super::STORE_START, fixture());
    let snapshot = world.snapshot();
    let answer = IntakeHealth::new(HealthState::Busy, Position::START, 12);
    for source in [
        source(0),
        tod_core::records::SourceId::new("missing").unwrap(),
    ] {
        let mut report = Report::new(CASE, 0);
        let point = Point::Probe {
            at: &snapshot,
            source: &source,
            answer: &answer,
        };
        assert!(evaluate(&mut report, 9, &point));
        let detail = report.failure.unwrap().detail;
        let cursor = snapshot.cursor(source.clone());
        for expected in [
            format!("{source:?}"),
            format!("{answer:?}"),
            format!("cursor: {cursor:?}"),
        ] {
            assert!(detail.contains(&expected), "missing {expected} in {detail}");
        }
    }
}

fn late_completion(step: bool) -> Report {
    let (mut hooks, cell) = run_handle();
    let ingest = Arc::new(AtomicBool::new(false));
    let ready = Arc::clone(&ingest);
    let peer = script(move |ctx| {
        if !ready.swap(false, Ordering::Relaxed) {
            return Ok(Did::Idle);
        }
        ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        })
        .unwrap();
        Ok(Did::Acted)
    });
    let mut attempted = false;
    let state = Mutex::new(0);
    hooks.watch = Some(Box::new(move |slot, call, _, _| {
        if slot != SlotId(0) || call.method != Method::PendingByCorrelation {
            return;
        }
        let run = hold(&cell, "run").upgrade().unwrap();
        let mark = run.core().flights[&slot].mark.clone();
        let Some(lease) = mark.lease else {
            return;
        };
        let mut phase = hold(&state, "phase");
        match *phase {
            0 => {
                *phase = 1;
                run.world
                    .push(0, arrival("completion").with_correlation_id(correlation()));
                ingest.store(true, Ordering::Relaxed);
                assert_eq!(run.step(SlotId(1)), Did::Acted);
            }
            1 if run.world.snapshot().wait(correlation()).is_some() => {
                *phase = 2;
                run.move_store(Timestamp::from_millis(lease.expires_at.as_millis() + 1));
                run.claim_for(slot, None, SlotId(1), lease.task);
                assert_ne!(
                    run.world.task(lease.task).unwrap().fencing_token,
                    lease.token
                );
            }
            _ => {}
        }
    }));
    let completed = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&completed);
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut attempted, true) {
            return None;
        }
        let wait = wait_request(ctx);
        let result = if step {
            let step = Step::new(vec![], vec![wait], vec![], StepEnd::Continue);
            ctx.call(step_verb(&step), Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            })
        } else {
            ctx.call(Verb::RegisterWait(correlation()), Some(&lease), |kernel| {
                kernel.register_wait(&lease, wait)
            })
            .map(|_| ())
        };
        seen.store(
            ctx.world().snapshot().wait(correlation()).unwrap().state == WaitState::Completed,
            Ordering::Relaxed,
        );
        Some(taken(result))
    });
    let setup = scenario(vec![vec![pump(), role], vec![peer]], one_arrival());
    let (report, _) = execute(setup, CASE, 0, Oracle::On, hooks);
    assert!(completed.load(Ordering::Relaxed), "{}", report.line());
    report
}

#[test]
fn register_wait_allows_post_creation_settlement_after_takeover() {
    passed(&late_completion(false));
}

#[test]
fn commit_step_allows_post_creation_settlement_after_takeover() {
    passed(&late_completion(true));
}

#[test]
fn stale_unchecked_creation_still_fails_the_fence_oracle() {
    stale_unchecked_write(false);
}

#[test]
fn stale_follow_up_cannot_rewrite_the_wait_deadline() {
    stale_unchecked_write(true);
}

fn stale_unchecked_write(rewrite: bool) {
    for step in [false, true] {
        let (hooks, cell) = run_handle();
        let mut attempted = false;
        let role = holder(move |ctx, _, lease| {
            if std::mem::replace(&mut attempted, true) {
                return None;
            }
            let run = hold(&cell, "run").upgrade().unwrap();
            let ports = wrappers(&cell, ctx, SlotId(0));
            let request = wait_request(ctx);
            let verb = if step {
                step_verb(&Step::new(
                    vec![],
                    vec![request.clone()],
                    vec![],
                    StepEnd::Continue,
                ))
            } else {
                Verb::RegisterWait(correlation())
            };
            let result = ctx.call(verb, Some(&lease), |kernel| {
                let expect = if rewrite {
                    if step {
                        kernel.commit_step(
                            &lease,
                            Step::new(vec![], vec![request.clone()], vec![], StepEnd::Continue),
                        )?;
                    } else {
                        kernel.register_wait(&lease, request.clone())?;
                    }
                    let key = tod_core::records::Key::Wait(correlation());
                    Expect::Version(
                        run.world
                            .host()
                            .record_store()
                            .get(&key)
                            .unwrap()
                            .unwrap()
                            .version(),
                    )
                } else {
                    Expect::Absent
                };
                run.move_store(Timestamp::from_millis(lease.expires_at.as_millis() + 1));
                run.claim_for(SlotId(0), None, SlotId(1), lease.task);
                let task = run.world.task(lease.task).unwrap();
                assert_ne!(task.fencing_token, lease.token);
                let mut wait = run
                    .world
                    .snapshot()
                    .wait(correlation())
                    .cloned()
                    .unwrap_or_else(|| {
                        Wait::new(
                            correlation(),
                            task.id,
                            request.trigger,
                            request.deadline,
                            request.cancel_rule,
                            task.scope,
                            task.compartment,
                            run.world.store_time(),
                        )
                    });
                let mut txn = Transaction::new();
                if rewrite {
                    run.world
                        .push(0, arrival("late").with_correlation_id(correlation()));
                    assert_eq!(run.step(SlotId(1)), Did::Acted);
                    let snapshot = run.world.snapshot();
                    let mut event = snapshot
                        .events()
                        .find(|e| e.correlation_id == Some(correlation()))
                        .unwrap()
                        .clone();
                    let row = &snapshot.records()[&tod_core::records::Key::Event(event.id)];
                    event.status = tod_core::records::EventStatus::Handled;
                    event.task = Some(task.id);
                    txn = txn.put(Record::Event(event), Expect::Version(row.version()));
                    wait.state = WaitState::Completed;
                    wait.deadline = Timestamp::from_millis(request.deadline.as_millis() + 1);
                }
                ports
                    .record_store
                    .commit(txn.put(Record::Wait(wait), expect))
                    .unwrap();
                Ok(())
            });
            Some(taken(result))
        });
        let setup = scenario(vec![vec![pump(), role], vec![pump()]], one_arrival());
        let (report, _) = execute(setup, CASE, 0, Oracle::On, hooks);
        assert_eq!(
            report.failure.unwrap().id,
            FailureId::Clause("I6.c, I6.d".into())
        );
    }
}

/// A scratch `register_wait` of slot 0 commits a guard-only transaction under its lease's fence, then creates the
/// wait `Open` in a second commit through the slot's wrapped record store, once the store holds the completion
/// where `completion` is set. Each scratch commit is refused or applied whole; the role settles the wait by its
/// timeout once the store's time reaches the deadline.
fn guarded_registration(completion: bool) -> Report {
    let (hooks, cell) = run_handle();
    let mut attempted = false;
    let role = holder(move |ctx, _, lease| {
        let key = tod_core::records::Key::Wait(correlation());
        if attempted {
            let Some(Record::Wait(wait)) = ctx.world().read(&key) else {
                return None;
            };
            if wait.state != WaitState::Open || ctx.world().store_time() < wait.deadline {
                return None;
            }
            let settle = tod_core::verbs::Settlement::Timeout;
            let verb = Verb::SettleWait(correlation(), settle);
            let result = ctx.call(verb, None, |kernel| {
                kernel.settle_wait(correlation(), settle)
            });
            return Some(taken(result.map(|_| ())));
        }
        let stored = ctx
            .world()
            .snapshot()
            .events()
            .any(|event| event.correlation_id == Some(correlation()));
        if completion && !stored {
            return None;
        }
        attempted = true;
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let request = wait_request(ctx);
        let result = ctx.call(Verb::RegisterWait(correlation()), Some(&lease), |_| {
            let guard = Transaction::new().fence(lease.task, lease.token);
            ports
                .record_store
                .commit(guard)
                .map_err(|_| KernelError::Unavailable)?;
            let task = run.world.task(lease.task).unwrap();
            let wait = Wait::new(
                correlation(),
                task.id,
                request.trigger,
                request.deadline,
                request.cancel_rule,
                task.scope,
                task.compartment,
                run.world.store_time(),
            );
            let put = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Wait(wait), Expect::Absent);
            ports
                .record_store
                .commit(put)
                .map_err(|_| KernelError::Unavailable)
                .map(|_| ())
        });
        Some(taken(result))
    });
    let mut arrivals = one_arrival();
    if completion {
        arrivals.push(Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(|_| arrival("completion").with_correlation_id(correlation())),
        });
    }
    let mut setup = scenario(vec![vec![pump(), role], vec![pump()]], arrivals);
    setup.profile.drawn_crashes = false;
    assert_eq!(crate::seed::cohort(0), 0, "seed 0 draws no fault");
    execute(setup, CASE, 0, Oracle::On, hooks).0
}

/// A guard-only commit ahead of the commit that creates the wait leaves the registration rule on the creating
/// commit: over an unbound `Pending` completion at the verb's start the `Open` wait fails I3.b, with the premise
/// counted once; with no completion the run passes and no premise holds.
#[test]
fn a_guard_only_commit_ahead_of_the_wait_keeps_the_registration_rule_on_the_creating_commit() {
    let report = guarded_registration(true);
    let failure = report
        .failure
        .as_ref()
        .expect("the creating commit fails I3.b");
    assert_eq!(
        failure.id,
        FailureId::Clause("I3.b".to_owned()),
        "{}",
        failure.detail
    );
    assert_eq!(
        report.premises.get("registration"),
        Some(&1),
        "{}",
        report.line()
    );
    let control = guarded_registration(false);
    passed(&control);
    assert_eq!(
        control.premises.get("registration").copied().unwrap_or(0),
        0
    );
}

/// What a run of `step_wait` hands back: its report and each mark the engine handed the registration rule.
type StepWait = (Report, Vec<crate::slot::Mark>);

/// A scratch `commit_step` of slot 0 names one wait and stores it `Open` under its lease's task in one commit
/// under the lease's fence, through the slot's wrapped record store: in the task's compartment, or with
/// `elsewhere` in another one. The role settles the wait by its timeout once the store's time reaches the
/// deadline. The test's rule reads the registration rule's input and fails a wait that the mark names, that
/// the start snapshot holds absent and that the new snapshot holds under the lease's task in a compartment
/// other than that of the task's row.
fn step_wait(elsewhere: bool, oracle: Oracle) -> StepWait {
    use tod_core::records::{CompartmentId, Key, ScopeId};
    let (mut hooks, cell) = run_handle();
    let handed = Arc::new(Mutex::new(Vec::new()));
    let marks = Arc::clone(&handed);
    hooks.rule = Some(Box::new(move |mark, start, after| {
        hold(&marks, "the handed marks").push(mark.clone());
        let mut tally = Tally::default();
        let (Verb::CommitStep { waits, .. }, Some(lease)) = (&mark.verb, &mark.lease) else {
            return tally;
        };
        let row = after.task(lease.task).map(|task| task.compartment);
        for &id in waits {
            let stored = after.wait(id).filter(|wait| wait.task == lease.task);
            if start.wait(id).is_none() && stored.is_some_and(|wait| Some(wait.compartment) != row)
            {
                let concern = Concern::Key(Key::Wait(id));
                let found = Violation::new("registration", "registration", concern);
                tally.violations.push(found);
            }
        }
        tally
    }));
    let mut attempted = false;
    let role = holder(move |ctx, _, lease| {
        if attempted {
            let Some(Record::Wait(wait)) = ctx.world().read(&Key::Wait(correlation())) else {
                return None;
            };
            if wait.state != WaitState::Open || ctx.world().store_time() < wait.deadline {
                return None;
            }
            let settle = tod_core::verbs::Settlement::Timeout;
            let verb = Verb::SettleWait(correlation(), settle);
            let result = ctx.call(verb, None, |kernel| {
                kernel.settle_wait(correlation(), settle)
            });
            return Some(taken(result.map(|_| ())));
        }
        attempted = true;
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let request = wait_request(ctx);
        let step = Step::new(vec![], vec![request.clone()], vec![], StepEnd::Continue);
        let result = ctx.call(step_verb(&step), Some(&lease), |_| {
            let task = run.world.task(lease.task).unwrap();
            let compartment = if elsewhere {
                let scope = ScopeId::mint(run.world.store_time(), 2).expect("an id");
                CompartmentId::of(scope)
            } else {
                task.compartment
            };
            assert_eq!(compartment != task.compartment, elsewhere);
            let wait = Wait::new(
                correlation(),
                task.id,
                request.trigger,
                request.deadline,
                request.cancel_rule,
                task.scope,
                compartment,
                run.world.store_time(),
            );
            let put = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Wait(wait), Expect::Absent);
            ports
                .record_store
                .commit(put)
                .map_err(|_| KernelError::Unavailable)
                .map(|_| ())
        });
        Some(taken(result))
    });
    let mut setup = scenario(vec![vec![pump(), role], vec![pump()]], one_arrival());
    setup.profile.drawn_crashes = false;
    assert_eq!(crate::seed::cohort(0), 0, "seed 0 draws no fault");
    let (report, _) = execute(setup, CASE, 0, oracle, hooks);
    let handed = hold(&handed, "the handed marks").clone();
    (report, handed)
}

/// The engine hands the registration rule the `commit_step` mark at the applied commit that creates a wait the
/// step names, with the snapshot at the mark's start: a step's wait in a compartment other than its task's
/// fails the run under the rule at the wait's key, and a step's wait in the task's compartment passes. The
/// step form counts no premise, the step rule still judges the first applied commit, and the oracle switch
/// moves neither the digest nor the witness counts.
#[test]
fn a_step_that_stores_its_wait_is_handed_to_the_registration_rule() {
    let (report, handed) = step_wait(true, Oracle::On);
    let failure = report
        .failure
        .as_ref()
        .expect("the wait outside the task's compartment fails the run");
    assert_eq!(
        failure.id,
        FailureId::Clause("registration".to_owned()),
        "{}",
        failure.detail
    );
    assert!(
        failure.detail.starts_with("1 violation(s)")
            && failure.detail.contains("\n  registration registration: ")
            && failure.detail.contains(&format!("{:?}", correlation())),
        "the failure's state is the wait under its key: {}",
        failure.detail
    );
    let step = |handed: &[crate::slot::Mark]| {
        let [mark] = handed else {
            panic!("one mark is handed: {handed:?}");
        };
        let Verb::CommitStep { waits, .. } = &mark.verb else {
            panic!("the mark of a step: {mark:?}");
        };
        assert_eq!(waits, &[correlation()]);
        assert_eq!(mark.slot, SlotId(0));
    };
    step(&handed);
    assert_eq!(report.premises["commit_step"], 1, "{}", report.line());
    assert_eq!(report.witnesses[witness::ROW_2], 1, "{}", report.line());

    let (control, handed) = step_wait(false, Oracle::On);
    passed(&control);
    step(&handed);
    assert_eq!(control.premises["commit_step"], 1, "{}", control.line());
    assert_eq!(
        control.premises.get("registration").copied().unwrap_or(0),
        0,
        "the step form counts no premise: {}",
        control.line()
    );
    assert_eq!(control.witnesses[witness::ROW_2], 1, "{}", control.line());

    for elsewhere in [false, true] {
        let (off, handed) = step_wait(elsewhere, Oracle::Off);
        passed(&off);
        assert_eq!(handed, [], "the oracle off judges nothing");
        assert_eq!(off.digest(), control.digest(), "elsewhere: {elsewhere}");
        assert_eq!(off.witnesses, control.witnesses, "elsewhere: {elsewhere}");
    }
}
