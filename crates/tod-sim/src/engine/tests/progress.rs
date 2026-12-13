use super::*;
use crate::engine::STORE_START;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Key, Timestamp, WaitState};
use tod_core::verbs::Settlement;

fn wait_at(deadline: u64) -> Scenario {
    scenario(
        vec![vec![pump(), keeper(deadline - STORE_START.as_millis())]],
        one_arrival(),
    )
}

#[test]
fn aligned_liveness_clock_reaches_the_last_mintable_millisecond() {
    let deadline = (1 << 48) - 2;
    let report = run(wait_at(deadline), CASE, 0, Oracle::Off);
    passed(&report);
    assert_eq!(clock_moves(&report).last(), Some(&(deadline + 1)));
}

#[test]
fn unreachable_open_wait_fails_with_its_deadline() {
    for oracle in [Oracle::On, Oracle::Off] {
        let report = run(wait_at(u64::MAX), CASE, 0, oracle);
        let failure = report
            .failure
            .expect("an unreachable open wait held work back");
        assert_eq!(failure.id, FailureId::NotLive);
        assert!(failure.detail.contains(&format!("{} ms", u64::MAX)));
        assert_eq!(failure.detail.contains("end_waits"), oracle == Oracle::On);
    }
}

/// The role leaves one wait `Open` at the deadline `u64::MAX`, which the store clock cannot pass.
fn keeper_at_the_end_of_time(registered: Arc<Mutex<Option<bool>>>) -> Box<dyn Role> {
    holder(move |ctx, _, lease| {
        if hold(&registered, "registered").is_some() {
            return None;
        }
        let mut request = wait_request(ctx);
        request.deadline = tod_core::records::Timestamp::from_millis(u64::MAX);
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&lease), |kernel| {
            kernel.register_wait(&lease, request)
        });
        *hold(&registered, "registered") = Some(result.is_ok());
        Some(taken(result.map(|_| ())))
    })
}

fn alone(role: Box<dyn Role>) -> Scenario {
    Scenario {
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(vec![vec![pump(), role]], one_arrival())
    }
}

/// An `Open` wait at `u64::MAX` ends the liveness phase with `not-live` and its deadline, with the oracle off
/// and on. With `Oracle::On`, the failure detail also includes `end_waits`.
#[test]
fn a_wait_whose_deadline_no_clock_can_reach_ends_the_liveness_phase_as_not_live() {
    for oracle in [Oracle::Off, Oracle::On] {
        let registered = Arc::new(Mutex::new(None));
        let role = keeper_at_the_end_of_time(Arc::clone(&registered));
        let report = run(alone(role), CASE, 0, oracle);
        assert_eq!(
            *hold(&registered, "registered"),
            Some(true),
            "{oracle:?}: the kernel stores the wait"
        );
        let at = format!("{oracle:?}: {}", report.line());
        let failure = report.failure.as_ref().expect(&at);
        assert_eq!(failure.id, FailureId::NotLive, "{at}: {}", failure.detail);
        assert!(
            failure.detail.contains(&format!("{} ms", u64::MAX)),
            "{at}: {}",
            failure.detail
        );
        let expiry = STORE_START.as_millis() + tod_core::verbs::LEASE_TERM_MS;
        assert_eq!(clock_moves(&report), [expiry + 1], "{at}");
        if oracle == Oracle::On {
            assert!(
                failure.detail.contains("end_waits"),
                "{at}: {}",
                failure.detail
            );
        }
    }
}

fn stretcher_to_the_end_of_time(stretched: Arc<Mutex<bool>>) -> Box<dyn Role> {
    holder(move |ctx, _, lease| {
        if *hold(&stretched, "stretched") {
            return None;
        }
        let store = ctx.world().host().record_store();
        let row = store.get(&Key::Task(lease.task)).expect("a read");
        let row = row.expect("the claimed task");
        let tod_core::ports::record_store::Record::Task(task) = row.record() else {
            panic!("a task record: {:?}", row.record());
        };
        let far = tod_core::records::Task {
            lease_expires_at: Some(tod_core::records::Timestamp::from_millis(u64::MAX)),
            ..task.clone()
        };
        let put = Transaction::new().put(
            tod_core::ports::record_store::Record::Task(far),
            Expect::Version(row.version()),
        );
        store.commit(put).expect("the host handle's put applies");
        *hold(&stretched, "stretched") = true;
        None
    })
}

/// In both oracle modes, the liveness phase treats a lone `u64::MAX` lease expiry as quiet: the clock makes no
/// move and the run passes.
#[test]
fn a_lease_expiry_that_no_clock_can_reach_alone_ends_the_liveness_phase_as_quiet() {
    for oracle in [Oracle::Off, Oracle::On] {
        let stretched = Arc::new(Mutex::new(false));
        let role = stretcher_to_the_end_of_time(Arc::clone(&stretched));
        let report = run(alone(role), CASE, 0, oracle);
        assert!(
            *hold(&stretched, "stretched"),
            "{oracle:?}: the store holds the far expiry"
        );
        passed(&report);
        assert_eq!(
            clock_moves(&report),
            Vec::<u64>::new(),
            "{oracle:?}: {}",
            report.line()
        );
    }
}

fn guard_only_rounds(did: Did) -> Report {
    let (hooks, cell) = run_handle();
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        let key = Key::SourceCursor(source(0));
        let row = ctx
            .world()
            .host()
            .record_store()
            .get(&key)
            .unwrap()
            .unwrap();
        let txn = Transaction::new().check(key, Expect::Version(row.version()));
        let ports = wrappers(&cell, ctx, SlotId(0));
        ports.record_store.commit(txn).unwrap();
        Ok(did)
    });
    execute(
        scenario(vec![vec![role]], vec![]),
        CASE,
        0,
        Oracle::Off,
        hooks,
    )
    .0
}

#[test]
fn successful_guard_only_commit_does_not_start_another_round() {
    let report = guard_only_rounds(Did::Idle);
    passed(&report);
    assert_eq!(report.liveness_calls, 1);
}

#[test]
fn successful_guard_only_commits_do_not_report_version_progress_at_bound() {
    let report = guard_only_rounds(Did::Acted);
    let failure = report.failure.expect("the role never idles");
    assert_eq!(failure.id, FailureId::LivenessBound);
    assert!(
        failure
            .detail
            .contains("round in progress changed a record version: no"),
        "{}",
        failure.detail
    );
}

/// In the liveness phase, one guard-only commit of slot `committer` through its wrapped record store, then idle.
fn guard_once(
    cell: Arc<Mutex<std::sync::Weak<crate::engine::Run>>>,
    committer: SlotId,
) -> Box<dyn Role> {
    let mut done = false;
    script(move |ctx| {
        if ctx.phase() == Phase::Fault || std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let key = Key::SourceCursor(source(0));
        let row = ctx
            .world()
            .host()
            .record_store()
            .get(&key)
            .unwrap()
            .unwrap();
        let txn = Transaction::new().check(key, Expect::Version(row.version()));
        let ports = wrappers(&cell, ctx, committer);
        ports.record_store.commit(txn).unwrap();
        Ok(Did::Acted)
    })
}

/// A held `Contended` attempt stays held across another slot's guard-only commit in the liveness phase, so the
/// run ends `not-live` and names the attempt whichever slot comes first, with the oracle on and off.
#[test]
fn a_guard_only_commit_of_another_slot_releases_no_contended_attempt_in_either_slot_order() {
    for contender_first in [true, false] {
        for oracle in [Oracle::On, Oracle::Off] {
            let (hooks, cell) = run_handle();
            let (contending, committing) = if contender_first { (0, 1) } else { (1, 0) };
            let mut slots: Vec<Vec<Box<dyn Role>>> = vec![Vec::new(), Vec::new()];
            slots[contending].push(contender(|| true));
            slots[committing].push(guard_once(cell, crate::faults::slot_id(committing)));
            let (report, _) = execute(scenario(slots, Vec::new()), CASE, 0, oracle, hooks);
            let at = format!("contender first {contender_first}, {oracle:?}");
            let failure = report.failure.as_ref().expect(&at);
            assert_eq!(failure.id, FailureId::NotLive, "{at}: {}", failure.detail);
            let named = format!("slot {contending}: the attempt contend 0 0");
            assert!(failure.detail.contains(&named), "{at}: {}", failure.detail);
            assert!(
                report.liveness_calls >= 1,
                "{at}: the guard-only commit is a liveness call"
            );
        }
    }
}

/// An attempt whose own commit in the liveness phase is guard-only changes no record version, so the slot's
/// memory holds it and the slot idles: the run passes with that one commit.
#[test]
fn an_attempt_whose_own_commit_is_guard_only_is_held_in_the_liveness_phase() {
    for oracle in [Oracle::On, Oracle::Off] {
        let (hooks, cell) = run_handle();
        let role = script(move |ctx| {
            if ctx.phase() == Phase::Fault {
                return Ok(Did::Idle);
            }
            let ports = wrappers(&cell, ctx, SlotId(0));
            attempt(ctx, Attempt("guard", 0, 0), |ctx| {
                let key = Key::SourceCursor(source(0));
                let row = ctx
                    .world()
                    .host()
                    .record_store()
                    .get(&key)
                    .unwrap()
                    .unwrap();
                let txn = Transaction::new().check(key, Expect::Version(row.version()));
                ports.record_store.commit(txn).unwrap();
                Ok(None)
            })
        });
        let (report, _) = execute(
            scenario(vec![vec![role]], Vec::new()),
            CASE,
            0,
            oracle,
            hooks,
        );
        passed(&report);
        assert_eq!(report.liveness_calls, 1, "{oracle:?}: {}", report.line());
    }
}

/// The two slots' clock offsets at `seed`, as the engine fills them before the first port call, under a profile
/// with no drawn crash, so no slot is refilled.
fn fill_offsets(seed: u64) -> [i64; 2] {
    let streams = crate::seed::Streams::new(CASE, seed, 2);
    let quiet = Profile {
        drawn_crashes: false,
        ..profile(&[])
    };
    let mut plan = crate::faults::FaultPlan::new(seed, 2, &quiet, streams.fault, streams.clock);
    [plan.fill_offset(SlotId(0)), plan.fill_offset(SlotId(1))]
}

/// Slot 0 keeps a wait `Open` at `deadline`; slot 1 records both slots' clock offsets from the store's time at
/// its first step of the liveness phase.
fn skewed_keeper(deadline: u64, seen: Arc<Mutex<Option<[i64; 2]>>>) -> Scenario {
    skewed(keeper(deadline - STORE_START.as_millis()), seen)
}

/// Slot 0 pumps and runs `role`; slot 1 records both slots' clock offsets from the store's time at its first
/// step of the liveness phase.
fn skewed(role: Box<dyn Role>, seen: Arc<Mutex<Option<[i64; 2]>>>) -> Scenario {
    let observe = script(move |ctx| {
        let mut held = hold(&seen, "offsets");
        if ctx.phase() == Phase::Liveness && held.is_none() {
            let now = i128::from(ctx.world().store_time().as_millis());
            let offset = |at| {
                let clock = ctx.world().slot_time(crate::faults::slot_id(at));
                i64::try_from(i128::from(clock.as_millis()) - now).expect("an offset fits")
            };
            *held = Some([offset(0), offset(1)]);
        }
        Ok(Did::Idle)
    });
    Scenario {
        profile: Profile {
            drawn_crashes: false,
            ..profile(&[])
        },
        ..scenario(vec![vec![pump(), role], vec![observe]], one_arrival())
    }
}

/// The skew cohort's first seed with one slot clock ahead of the store beside one less far ahead, and its first
/// with both slot clocks behind the store.
fn skewed_seeds() -> [u64; 2] {
    let skewed: Vec<u64> = (0..512).filter(|seed| seed % 8 == 4).collect();
    let ahead = skewed.iter().copied().find(|&seed| {
        let [a, b] = fill_offsets(seed);
        a.max(b) > 0 && a != b
    });
    let behind = skewed.iter().copied().find(|&seed| {
        let [a, b] = fill_offsets(seed);
        a.max(b) < 0
    });
    [ahead, behind].map(|seed| seed.expect("a seed of the skew cohort"))
}

/// After the final refill the liveness clock moves as far as the furthest-ahead slot's clock allows: for a
/// slot ahead of the store by `A` beside one less far ahead, and for two slots behind the store by at least
/// `B`, a wait one millisecond inside the reach is passed. One at the reach gets a move onto its deadline, and
/// one a millisecond later gets no move; the keeper settles neither, so each ends the phase `not-live` with
/// its deadline, with the oracle off.
#[test]
fn the_liveness_clock_reaches_as_far_as_the_furthest_ahead_slot_clock_allows() {
    let last = (1_u64 << 48) - 1;
    for seed in skewed_seeds() {
        let offsets = fill_offsets(seed);
        let furthest = i128::from(offsets[0].max(offsets[1]));
        let reach = u64::try_from(i128::from(last) - furthest - 1).expect("a deadline in range");
        for (deadline, refused) in [(reach, false), (reach + 1, true), (reach + 2, true)] {
            let seen = Arc::new(Mutex::new(None));
            let case = skewed_keeper(deadline, Arc::clone(&seen));
            let report = run(case, CASE, seed, Oracle::Off);
            let at = format!("seed {seed}, offsets {offsets:?}, deadline {deadline}");
            assert_eq!(*hold(&seen, "offsets"), Some(offsets), "{at}");
            let moves = clock_moves(&report);
            if refused {
                let failure = report.failure.as_ref().expect(&at);
                assert_eq!(failure.id, FailureId::NotLive, "{at}: {}", failure.detail);
                assert!(
                    failure.detail.contains(&format!("{deadline} ms")),
                    "{at}: {}",
                    failure.detail
                );
                assert!(!moves.contains(&(deadline + 1)), "{at}: {moves:?}");
                let onto = deadline == reach + 1;
                assert_eq!(moves.last() == Some(&deadline), onto, "{at}: {moves:?}");
                assert!(moves.iter().all(|at| *at <= reach + 1), "{at}: {moves:?}");
            } else {
                passed(&report);
                assert_eq!(moves.last(), Some(&(deadline + 1)), "{at}: {moves:?}");
            }
        }
    }
}

/// What the settling role saw: the store's time at its `settle_wait` call and the stored state behind it.
type Settled = Arc<Mutex<Vec<(u64, Option<WaitState>)>>>;

/// Registers one wait due at the time `deadline` and settles it by its timeout once the store's time stands at
/// or past that deadline.
fn settler(deadline: u64, settled: Settled) -> Box<dyn Role> {
    let mut registered = false;
    holder(move |ctx, _, lease| {
        let key = Key::Wait(correlation());
        match ctx.world().read(&key) {
            None if !registered => {
                registered = true;
                let mut request = wait_request(ctx);
                request.deadline = Timestamp::from_millis(deadline);
                let verb = Verb::RegisterWait(correlation());
                let result = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.register_wait(&lease, request)
                });
                Some(taken(result.map(|_| ())))
            }
            Some(Record::Wait(wait))
                if wait.state == WaitState::Open && ctx.world().store_time() >= wait.deadline =>
            {
                let at = ctx.world().store_time().as_millis();
                let verb = Verb::SettleWait(correlation(), Settlement::Timeout);
                let result = ctx.call(verb, None, |kernel| {
                    kernel.settle_wait(correlation(), Settlement::Timeout)
                });
                let state = match ctx.world().read(&key) {
                    Some(Record::Wait(wait)) => Some(wait.state),
                    _ => None,
                };
                hold(&settled, "settled").push((at, state));
                Some(taken(result.map(|_| ())))
            }
            _ => None,
        }
    })
}

/// A wait due at the last millisecond the furthest-ahead slot clock can reach, with no skew, with one slot
/// ahead of the store and with both behind it: the liveness clock moves onto the deadline itself, a role settles
/// the wait by its timeout with the store's time on the deadline, and the run passes, with the oracle on and
/// off. One millisecond earlier the clock moves past the deadline, as for every other wait.
#[test]
fn a_wait_due_at_the_clock_s_reach_is_settled_by_its_timeout_at_the_deadline() {
    let last = (1_u64 << 48) - 1;
    let [ahead, behind] = skewed_seeds();
    for seed in [0, ahead, behind] {
        let offsets = fill_offsets(seed);
        let furthest = i128::from(offsets[0].max(offsets[1]));
        let reach = u64::try_from(i128::from(last) - furthest).expect("a deadline in range");
        for (deadline, target) in [(reach, reach), (reach - 1, reach)] {
            for oracle in [Oracle::On, Oracle::Off] {
                let at =
                    format!("seed {seed}, offsets {offsets:?}, deadline {deadline}, {oracle:?}");
                let seen = Arc::new(Mutex::new(None));
                let settled = Settled::default();
                let role = settler(deadline, Arc::clone(&settled));
                let report = run(skewed(role, Arc::clone(&seen)), CASE, seed, oracle);
                assert_eq!(*hold(&seen, "offsets"), Some(offsets), "{at}");
                assert_eq!(report.failure, None, "{at}: {}", report.line());
                let moves = clock_moves(&report);
                let reached: Vec<&u64> = moves.iter().filter(|to| **to >= deadline).collect();
                assert_eq!(reached, [&target], "{at}: one move, to {target}: {moves:?}");
                assert_eq!(
                    *hold(&settled, "settled"),
                    [(target, Some(WaitState::TimedOut))],
                    "{at}: the role settles the wait once, with the store's time at {target}"
                );
            }
        }
    }
}

/// One slot's pump rests until a flag is set; the other slot's role sets the flag at its first step of the
/// liveness phase, with no port call, and reports that it acted. The engine observes no record version, push or
/// clock move in that round. With the pump in the earlier slot the round's own steps leave it runnable, and the
/// next round, which the acting step starts, drains the arrival. Both slot orders end with the delivery stored
/// and acknowledged and the run passed, with the oracle on and off.
#[test]
fn a_round_in_which_a_role_acted_starts_another_in_either_slot_order() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for pump_first in [true, false] {
        for oracle in [Oracle::On, Oracle::Off] {
            let at = format!("pump first {pump_first}, {oracle:?}");
            let (hooks, cell) = run_handle();
            let released = Arc::new(AtomicBool::new(false));
            let (flag, held) = (Arc::clone(&released), Arc::clone(&released));
            let pump: Box<dyn Role> = Box::new(Pump {
                batch: 1..=1,
                hold: Box::new(move |_| !held.load(Ordering::Relaxed)),
            });
            let ends: Arc<Mutex<Option<(usize, u64, u64)>>> = Arc::default();
            let seen = Arc::clone(&ends);
            let release = script(move |ctx| {
                if ctx.phase() == Phase::Fault {
                    return Ok(Did::Idle);
                }
                let run = hold(&cell, "run").upgrade().unwrap();
                let stored = match run.world.read(&Key::SourceCursor(source(0))) {
                    Some(Record::SourceCursor(cursor)) => cursor.position.get(),
                    _ => 0,
                };
                let acked = run.world.host().intake().acked(&source(0)).get();
                let events = run.world.host().record_store().scan(RecordKind::Event);
                *hold(&seen, "ends") = Some((events.expect("a read").len(), stored, acked));
                Ok(if flag.swap(true, Ordering::Relaxed) {
                    Did::Idle
                } else {
                    Did::Acted
                })
            });
            let (pumping, releasing) = if pump_first { (0, 1) } else { (1, 0) };
            let mut slots: Vec<Vec<Box<dyn Role>>> = vec![Vec::new(), Vec::new()];
            slots[pumping].push(pump);
            slots[releasing].push(release);
            let (report, _) = execute(scenario(slots, one_arrival()), CASE, 0, oracle, hooks);
            assert_eq!(report.failure, None, "{at}: {}", report.line());
            assert_eq!(
                report.fault_calls, 0,
                "{at}: the pump rests through the fault phase"
            );
            assert_eq!(
                *hold(&ends, "ends"),
                Some((1, 1, 1)),
                "{at}: the releasing slot's last step reads the event, the stored position and the \
                 acknowledgement"
            );
            assert_eq!(clock_moves(&report), Vec::<u64>::new(), "{at}");
        }
    }
}
