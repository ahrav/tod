use super::*;
use crate::roles::step_verb;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Position, Timestamp, Wait, WaitState};
use tod_core::verbs::{HealthState, IntakeHealth, SettleOutcome, Settlement};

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

struct Late {
    report: Report,
    ended: Option<WaitState>,
    settled_at: Option<u64>,
}

fn late_completion(step: bool, settles: bool) -> Late {
    let (mut hooks, cell) = run_handle();
    let handle = Arc::clone(&cell);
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
    let state = Arc::new(Mutex::new(0));
    let reached = Arc::clone(&state);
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
    let settled_at = Arc::new(Mutex::new(None));
    let first = Arc::clone(&settled_at);
    hooks.check = Some(Box::new(move |before, after, ordinal| {
        let state = |held: &tod_core::predicates::Snapshot| {
            let wait = held.wait(correlation());
            wait.map(|wait| wait.state)
        };
        let open = before.and_then(state) == Some(WaitState::Open);
        if open && state(after) == Some(WaitState::Completed) {
            hold(&first, "the ordinal").get_or_insert(ordinal);
        }
        Tally::default()
    }));
    let ended = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&ended);
    let mut created = false;
    let role = holder(move |ctx, _, lease| {
        let completion = || {
            let run = hold(&handle, "run").upgrade().unwrap();
            let held = run.world.snapshot();
            let mut stored = held.events();
            let completion = stored.find(|event| event.correlation_id == Some(correlation()));
            Settlement::Completion(completion.expect("the completion that slot 1 stored").id)
        };
        if std::mem::replace(&mut created, true) {
            let open = |wait: &Wait| wait.state == WaitState::Open;
            if !ctx.world().snapshot().wait(correlation()).is_some_and(open) {
                return None;
            }
            let offer = completion();
            let verb = Verb::SettleWait(correlation(), offer);
            let result = ctx.call(verb, None, |kernel| {
                kernel.settle_wait(correlation(), offer)
            });
            assert_eq!(
                result,
                Ok(SettleOutcome::Settled),
                "a host's offer settles the wait that the creating verb left Open"
            );
            return Some(taken(result.map(|_| ())));
        }
        let wait = wait_request(ctx);
        let continued = Step::new(vec![], vec![wait.clone()], vec![], StepEnd::Continue);
        let verb = if step {
            step_verb(&continued)
        } else {
            Verb::RegisterWait(correlation())
        };
        let result = ctx.call(verb, Some(&lease), |kernel| {
            if step {
                kernel.commit_step(&lease, continued)?;
            } else {
                let stored = kernel.register_wait(&lease, wait)?;
                assert_eq!(stored, WaitState::Open, "the look behind the claim");
            }
            if settles {
                let settled = kernel.settle_wait(correlation(), completion())?;
                assert_eq!(settled, SettleOutcome::Settled, "the call's own offer");
            }
            Ok(())
        });
        let stored = ctx.world().snapshot().wait(correlation()).cloned();
        *hold(&seen, "the wait's state") = stored.map(|wait| wait.state);
        Some(taken(result))
    });
    let setup = scenario(vec![vec![pump(), role], vec![peer]], one_arrival());
    let (report, _) = execute(setup, CASE, 0, Oracle::On, hooks);
    assert_eq!(
        *hold(&reached, "phase"),
        2,
        "the watch pushed the completion and, with the wait stored, moved the task to another holder"
    );
    let ended = *hold(&ended, "the wait's state");
    let settled_at = *hold(&settled_at, "the ordinal");
    Late {
        report,
        ended,
        settled_at,
    }
}

fn settles_behind_a_takeover(step: bool) {
    let stale = late_completion(step, true);
    let failure = stale.report.failure.as_ref();
    let failure = failure.expect("the settlement behind the claim fails the run");
    assert_eq!(
        failure.id,
        FailureId::Clause("I6.c, I6.d".to_owned()),
        "{}",
        failure.detail
    );
    let at = stale.settled_at.expect("the settlement applied");
    assert!(
        failure
            .detail
            .starts_with(&format!("1 violation(s) at snapshot {at},")),
        "the run fails at the settlement's commit, snapshot {at}: {}",
        failure.detail
    );
    assert_eq!(stale.ended, Some(WaitState::Completed));

    let fenced = late_completion(step, false);
    passed(&fenced.report);
    assert_eq!(
        fenced.ended,
        Some(WaitState::Open),
        "the look's commit meets the fence, and the wait stays Open to the creating verb's end"
    );
    assert!(
        fenced.settled_at.is_some(),
        "a host's offer settles the wait behind the creating verb: {}",
        fenced.report.line()
    );
}

#[test]
fn register_wait_behind_a_takeover_fails_i6_c_with_a_settlement_and_passes_with_the_fenced_look() {
    settles_behind_a_takeover(false);
}

#[test]
fn commit_step_behind_a_takeover_fails_i6_c_with_a_settlement_and_passes_with_the_fenced_look() {
    settles_behind_a_takeover(true);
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
        control.premises.get("registration"),
        Some(&0),
        "the rule reads the creating commit and counts no premise: {}",
        control.line()
    );
}

/// `Handed` records a call's mark and two event counts.
type Handed = (crate::slot::Mark, [usize; 2]);

type StepWait = (Report, Vec<Handed>);

/// The commits of the scratch step of `step_wait`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Commits {
    /// One commit, which creates the wait.
    Lone,
    /// A commit that the store refuses, then the commit that creates the wait.
    BehindARefusal,
    /// Inside the step slot 1 stores a second arrival in a nested step, then the commit that creates the wait.
    BehindANestedChange,
    /// The commit that creates the wait, then a commit that puts the stored wait again at its version.
    ThenAgain,
}

fn step_wait(commits: Commits, elsewhere: bool, oracle: Oracle) -> StepWait {
    use tod_core::records::{CompartmentId, Key, ScopeId};
    let (mut hooks, cell) = run_handle();
    let handed = Arc::new(Mutex::new(Vec::new()));
    let marks = Arc::clone(&handed);
    hooks.handed = Some(Box::new(move |mark, start, after| {
        let events = [start.events().count(), after.events().count()];
        hold(&marks, "the handed marks").push((mark.clone(), events));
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
            let fenced = || Transaction::new().fence(lease.task, lease.token);
            let key = Key::Wait(correlation());
            match commits {
                Commits::Lone | Commits::ThenAgain => {}
                Commits::BehindARefusal => {
                    let put = fenced().put(Record::Wait(wait.clone()), Expect::Version(1));
                    let refused = ports.record_store.commit(put);
                    assert_eq!(refused, Err(CommitError::Conflict(key.clone())));
                }
                Commits::BehindANestedChange => {
                    run.world.push(0, arrival("k1"));
                    assert_eq!(run.step(SlotId(1)), Did::Acted, "slot 1 stores the arrival");
                }
            }
            let put = fenced().put(Record::Wait(wait.clone()), Expect::Absent);
            let created = ports.record_store.commit(put);
            created.map_err(|_| KernelError::Unavailable)?;
            if commits == Commits::ThenAgain {
                let version = run.world.stored(&key).expect("the stored wait").version();
                let put = fenced().put(Record::Wait(wait), Expect::Version(version));
                let again = ports.record_store.commit(put);
                again.map_err(|_| KernelError::Unavailable)?;
                let stored = run.world.stored(&key).expect("the stored wait");
                assert_eq!(stored.version(), version + 1, "the second commit applies");
            }
            Ok(())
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

/// Asserts one recorded registration-rule call, with the mark of slot 0's step that names the wait, and returns
/// the recorded call's event counts.
fn one_step_mark(handed: &[Handed]) -> [usize; 2] {
    let [(mark, events)] = handed else {
        panic!("one mark is handed: {handed:?}");
    };
    let Verb::CommitStep { waits, .. } = &mark.verb else {
        panic!("the mark of a step: {mark:?}");
    };
    assert_eq!(waits, &[correlation()]);
    assert_eq!(mark.slot, SlotId(0));
    *events
}

/// The engine hands the registration rule the `commit_step` mark at the applied commit that creates a wait the
/// step names, with the snapshot at the mark's start: a step's wait in a compartment other than its task's
/// fails the run under the rule at the wait's key, and a step's wait in the task's compartment passes. The
/// step form counts no premise, the step rule still judges the first applied commit, and the oracle switch
/// moves neither the digest nor the witness counts.
#[test]
fn a_step_that_stores_its_wait_is_handed_to_the_registration_rule() {
    let (report, handed) = step_wait(Commits::Lone, true, Oracle::On);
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
    one_step_mark(&handed);
    assert_eq!(report.premises["commit_step"], 1, "{}", report.line());
    assert_eq!(
        report.premises.get("registration"),
        Some(&0),
        "the engine's own point carries the step's mark: {}",
        report.line()
    );
    assert_eq!(report.witnesses[witness::ROW_2], 1, "{}", report.line());

    let (control, handed) = step_wait(Commits::Lone, false, Oracle::On);
    passed(&control);
    one_step_mark(&handed);
    assert_eq!(control.premises["commit_step"], 1, "{}", control.line());
    assert_eq!(
        control.premises.get("registration"),
        Some(&0),
        "the engine's own point carries the step's mark, and the step form counts no premise: {}",
        control.line()
    );
    assert_eq!(control.witnesses[witness::ROW_2], 1, "{}", control.line());

    for elsewhere in [false, true] {
        let (off, handed) = step_wait(Commits::Lone, elsewhere, Oracle::Off);
        passed(&off);
        assert_eq!(handed, [], "the oracle off judges nothing");
        assert_eq!(off.digest(), control.digest(), "elsewhere: {elsewhere}");
        assert_eq!(off.witnesses, control.witnesses, "elsewhere: {elsewhere}");
    }
}

/// The rule's input follows the commit that creates the step's wait. Behind a refused commit and behind a
/// nested change the engine hands the step's mark once, at the creating commit, with the snapshot at the
/// mark's start: it holds the one event of the start, while the run's last snapshot ahead of the creating
/// commit holds the nested step's second. A later commit of the step that puts the stored wait again hands
/// nothing more. In each form the wait outside its task's compartment fails the run under the rule.
#[test]
fn the_registration_rule_reads_a_step_at_the_commit_that_creates_its_wait() {
    for commits in [
        Commits::BehindARefusal,
        Commits::BehindANestedChange,
        Commits::ThenAgain,
    ] {
        let nested = usize::from(commits == Commits::BehindANestedChange);
        let (control, handed) = step_wait(commits, false, Oracle::On);
        passed(&control);
        assert_eq!(
            one_step_mark(&handed),
            [1, 1 + nested],
            "{commits:?}: the start snapshot is the one at the step's mark"
        );
        assert_eq!(
            (
                control.premises["commit_step"],
                control.premises.get("registration")
            ),
            (1, Some(&0)),
            "{commits:?}: {}",
            control.line()
        );
        let (report, handed) = step_wait(commits, true, Oracle::On);
        let failure = report.failure.as_ref();
        let failure = failure.unwrap_or_else(|| panic!("{commits:?}: the run fails"));
        let id = FailureId::Clause("registration".to_owned());
        assert_eq!(failure.id, id, "{commits:?}: {}", failure.detail);
        one_step_mark(&handed);
        for elsewhere in [false, true] {
            let (off, handed) = step_wait(commits, elsewhere, Oracle::Off);
            passed(&off);
            assert_eq!(handed, [], "{commits:?}: the oracle off judges nothing");
            assert_eq!(off.digest(), control.digest(), "{commits:?}, {elsewhere}");
            assert_eq!(off.witnesses, control.witnesses, "{commits:?}, {elsewhere}");
        }
    }
}
