use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{IntakeFailure, Key};
use tod_kernel::KernelError;

use super::{
    CASE, Did, Oracle, Phase, Push, SlotId, arrival, execute, held_pump, hold, passed, run,
    run_handle, scenario, script, source, wrappers,
};
use crate::ports::Verb;

/// `waves` single arrivals on source 0, each ready once the one before it is acknowledged.
fn singleton_waves(waves: u64) -> Vec<Push> {
    (0..waves)
        .map(|at| Push {
            source: 0,
            ready: Box::new(move |view| {
                view.in_flight.is_empty()
                    && view.world.host().intake().acked(&source(0)).get() == at
            }),
            content: Box::new(move |_| arrival(&format!("k{at}"))),
        })
        .collect()
}

#[test]
fn successive_single_arrival_waves_on_one_source_finish_in_liveness() {
    for waves in [2, 45] {
        let report = run(
            scenario(vec![vec![held_pump(2..=2)]], singleton_waves(waves)),
            CASE,
            0,
            Oracle::On,
        );
        passed(&report);
        assert_eq!(report.fault_calls, 0);
        assert_eq!(u64::from(report.liveness_calls), 14 * waves);
        assert_eq!(report.premises.get("end_intake"), Some(&waves));
    }
}

#[test]
fn a_fifty_arrival_burst_with_grouped_ready_pushes_keeps_its_planned_bound() {
    let pushes = (0..50)
        .map(|at| Push {
            source: 0,
            ready: Box::new(move |view| {
                let after = if (1..=25).contains(&at) { 1 } else { at };
                view.in_flight.is_empty()
                    && view.world.host().intake().acked(&source(0)).get() >= after
            }),
            content: Box::new(move |_| arrival(&format!("k{at}"))),
        })
        .collect();
    let (hooks, cell) = run_handle();
    let steps = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&steps);
    let observe = script(move |ctx| {
        let bound = hold(&cell, "run").upgrade().unwrap().liveness_bound();
        hold(&seen, "steps").push((ctx.phase(), ctx.world().pushed(), bound));
        assert_eq!(bound, 600);
        Ok(Did::Idle)
    });
    let slots = vec![vec![held_pump(2..=2)], vec![observe]];
    let (report, _) = execute(scenario(slots, pushes), CASE, 0, Oracle::On, hooks);
    passed(&report);
    assert_eq!(report.premises.get("end_intake"), Some(&50));
    assert_eq!(
        hold(&steps, "steps").last(),
        Some(&(Phase::Liveness, 50, 600)),
        "the observer's last step: its phase, the arrivals pushed and the bound"
    );
}

#[test]
fn a_caught_up_source_with_a_stored_failure_takes_its_empty_chunk_inside_the_bound() {
    let waves = 45;
    let (hooks, cell) = run_handle();
    let seen = Arc::new(Mutex::new(None));
    let last = Arc::clone(&seen);
    let mut stored = false;
    let failing = script(move |ctx| {
        let key = Key::SourceCursor(source(1));
        let row = ctx
            .world()
            .host()
            .record_store()
            .get(&key)
            .unwrap()
            .unwrap();
        let Record::SourceCursor(mut cursor) = row.record().clone() else {
            panic!("a cursor under the cursor's key");
        };
        let run = hold(&cell, "run").upgrade().unwrap();
        if ctx.phase() == Phase::Liveness {
            let cleared = cursor.last_failure.is_none();
            *hold(&last, "seen") = Some((cleared, run.liveness_bound()));
            return Ok(Did::Idle);
        }
        if std::mem::replace(&mut stored, true) {
            return Ok(Did::Idle);
        }
        let error = PortError::new(PortErrorKind::Unavailable, "a failed read");
        cursor.last_failure = Some(IntakeFailure::new(ctx.world().store_time(), error));
        let put =
            Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(row.version()));
        let ports = wrappers(&cell, ctx, SlotId(1));
        ctx.call(Verb::Intake(source(1)), None, |_| {
            ports
                .record_store
                .commit(put)
                .map(|_| ())
                .map_err(|_| KernelError::Unavailable)
        })
        .unwrap();
        Ok(Did::Acted)
    });
    let slots = vec![vec![held_pump(2..=2)], vec![failing]];
    let (report, _) = execute(
        scenario(slots, singleton_waves(waves)),
        CASE,
        0,
        Oracle::On,
        hooks,
    );
    passed(&report);
    assert_eq!(u64::from(report.liveness_calls), 14 * waves + 6);
    assert_eq!(report.premises.get("end_intake"), Some(&waves));
    let bound = u32::try_from(14 * waves + 6 + 1).unwrap();
    assert_eq!(
        *hold(&seen, "seen"),
        Some((true, bound)),
        "the empty chunk clears the stored failure and the bound charges it"
    );
}
