//! The fault phase's idle marks: a step that acted and a crash grant each leave every mark taken before stale.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{CASE, one_arrival, passed, run, scenario, script, witness};
use crate::engine::KIND_PICK;
use crate::faults::{KIND_FIRED, KIND_REFILL, KIND_STEP_CLOCK, KIND_STOP, Profile};
use crate::ports::Verb;
use crate::report::Oracle;
use crate::roles::Did;
use crate::roles::intake::{PUMP, Pump};
use crate::scenarios::Scenario;

/// Slot 0's pump rests until `released` is set, and slot 1 sets it in its first step, which makes no port call.
fn released_by_a_silent_step() -> Scenario {
    let released = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&released);
    let held = Pump {
        batch: 1..=3,
        hold: Box::new(move |_| !flag.load(Ordering::Relaxed)),
    };
    let releaser = script(move |_| {
        if released.swap(true, Ordering::Relaxed) {
            Ok(Did::Idle)
        } else {
            Ok(Did::Acted)
        }
    });
    scenario(vec![vec![Box::new(held)], vec![releaser]], one_arrival())
}

/// Slot 1's step acts and makes no port call, so no commit, acknowledgement or delivery follows it. The pick
/// order of seed 56 steps the resting pump, then slot 1 twice: slot 1 releases the pump and then idles. The
/// pump's mark dates from before the release, so the phase goes on, and the pump stores and acknowledges the
/// arrival ahead of the faults' stop.
#[test]
fn a_step_that_acts_with_no_port_call_leaves_no_idle_mark_current() {
    let seed = 56;
    assert_eq!(crate::seed::cohort(seed), 0, "the seed draws no fault");
    for oracle in [Oracle::On, Oracle::Off] {
        let report = run(released_by_a_silent_step(), CASE, seed, oracle);
        passed(&report);
        let records = report.trace.records();
        let picks: Vec<u64> = records
            .iter()
            .filter(|decision| decision.kind == KIND_PICK)
            .map(|decision| decision.value & 0xffff_ffff)
            .collect();
        assert_eq!(
            picks.get(..3),
            Some([0, 1, 1].as_slice()),
            "{oracle:?}: the resting pump idles, then slot 1 releases it and idles: {picks:?}"
        );
        let pumped = records
            .iter()
            .position(|decision| decision.kind == PUMP && decision.slot == 0);
        let pumped = pumped.unwrap_or_else(|| {
            panic!(
                "{oracle:?}: the released pump takes a step: {}",
                report.line()
            )
        });
        let stop = records
            .iter()
            .position(|decision| decision.kind == KIND_STOP);
        assert!(
            stop.is_none_or(|stop| pumped < stop),
            "{oracle:?}: the pump runs ahead of the faults' stop"
        );
        assert_eq!(
            (
                report.witnesses.get(witness::ROW_1_STORED),
                report.witnesses.get(witness::ROW_1_ACKED),
            ),
            (Some(&1), Some(&1)),
            "{oracle:?}: {}",
            report.line()
        );
        assert!(
            report.fault_calls > 0 && report.liveness_calls == 0,
            "{oracle:?}: the fault phase holds the pump's calls: {}",
            report.line()
        );
    }
}

/// Slot 0 pumps, binds and claims the first event's task. Under its lease it sets `enabled` and then registers
/// a wait, so episode 3 crashes slot 0 at the first port call of that registration, behind the flag. Slot 1
/// idles until `enabled` is set and then acts once with no port call, which sets `stepped`.
fn enabled_by_the_crashed_holder() -> (Scenario, Arc<AtomicBool>) {
    let enabled = Arc::new(AtomicBool::new(false));
    let stepped = Arc::new(AtomicBool::new(false));
    let (flag, done) = (Arc::clone(&enabled), Arc::clone(&stepped));
    let mut registered = false;
    let first = super::holder(move |ctx, _, lease| {
        if std::mem::replace(&mut registered, true) {
            return None;
        }
        flag.store(true, Ordering::Relaxed);
        let request = super::wait_request(ctx);
        let verb = Verb::RegisterWait(super::correlation());
        let result = ctx.call(verb, Some(&lease), |kernel| {
            kernel.register_wait(&lease, request)
        });
        Some(super::taken(result.map(|_| ())))
    });
    let second = script(move |_| {
        let ready = enabled.load(Ordering::Relaxed) && !done.swap(true, Ordering::Relaxed);
        Ok(if ready { Did::Acted } else { Did::Idle })
    });
    let mut scenario = scenario(
        vec![vec![super::pump(), first], vec![second]],
        one_arrival(),
    );
    scenario.profile = Profile {
        drawn_crashes: false,
        ..super::profile(&[3])
    };
    (scenario, stepped)
}

/// Seed 105 picks slot 1, which idles, and then slot 0 for the step that sets the flag, so slot 1's idle mark
/// is current when episode 3 crashes slot 0. The crash grant starts a new generation of the marks. Slot 1
/// therefore takes its enabled step ahead of slot 0's refill and of the clock step past the stored expiry.
#[test]
fn a_crash_grant_leaves_no_idle_mark_current() {
    let seed = 105;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 5)
    );
    for oracle in [Oracle::On, Oracle::Off] {
        let (scenario, stepped) = enabled_by_the_crashed_holder();
        let report = run(scenario, CASE, seed, oracle);
        passed(&report);
        let records = report.trace.records();
        let fired = records
            .iter()
            .position(|decision| decision.kind == KIND_FIRED && decision.value == 3);
        let fired =
            fired.unwrap_or_else(|| panic!("{oracle:?}: episode 3 fires: {}", report.line()));
        let behind = &records[fired..];
        let first = |kind: u16| behind.iter().position(|decision| decision.kind == kind);
        let pick = first(KIND_PICK).expect("a pick behind the crash");
        assert_eq!(
            behind[pick].value & 0xffff_ffff,
            1,
            "{oracle:?}: the first pick behind the crash is slot 1"
        );
        let refill = first(KIND_REFILL).expect("the refill of slot 0");
        let clock = first(KIND_STEP_CLOCK).expect("the clock step");
        assert_eq!(behind[refill].slot, 0, "{oracle:?}");
        assert!(
            pick < refill && pick < clock,
            "{oracle:?}: slot 1 steps ahead of the refill and the clock step: {pick} {refill} {clock}"
        );
        assert!(
            stepped.load(Ordering::Relaxed),
            "{oracle:?}: slot 1 took its enabled step"
        );
        assert_eq!(
            report.witnesses.get(witness::EPISODE_3),
            Some(&1),
            "{oracle:?}: {}",
            report.line()
        );
    }
}
