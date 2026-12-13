use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use tod_core::predicates::Tally;

use super::{
    CASE, Did, FailureId, Oracle, Phase, RecordKind, SlotId, execute, hold, one_arrival,
    run_handle, scenario, script, source, violation, wrappers,
};
use crate::liveness::{LOCAL_BOUND, RUN_BOUND};
use crate::ports::Verb;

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
