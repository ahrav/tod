//! The fault phase's idle marks: a step that acted leaves every mark taken before it stale.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{CASE, one_arrival, passed, run, scenario, script, witness};
use crate::engine::KIND_PICK;
use crate::faults::KIND_STOP;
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
