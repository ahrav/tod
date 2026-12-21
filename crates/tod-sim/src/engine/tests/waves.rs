use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{IntakeFailure, Key};
use tod_kernel::KernelError;

use super::{
    CASE, Did, FailureId, Hooks, KIND_PUSH, KIND_STOP, Oracle, Phase, Push, Scenario, SlotId,
    arrival, execute, held_pump, hold, lost_claim_worker, passed, run, run_handle, scenario,
    script, source, to, wrappers,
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

const REPEATS: usize = 8;
const PLANNED: u32 = 2 * (crate::liveness::PER_TASK + crate::liveness::PER_EFFECT_ROW);
const INTAKE: u32 = 8 * 8 + 6;

/// `calls[slot]` counts `hooks.watch` invocations for that slot. `bound` records the value of
/// `Run::liveness_bound` at slot 2's last liveness step.
#[derive(Default)]
struct Repeated {
    calls: [u32; 3],
    bound: Option<u32>,
}

/// The `REPEATS` scenario arrivals all target the same planned effect row. Slot 2 pushes `stray` additional
/// `k0` arrivals through `World::push` on its first liveness step. With `held`, the scenario arrivals are ready
/// from that step on.
fn repeated_deliveries(held: bool, stray: usize) -> (Scenario, Hooks, Arc<Mutex<Repeated>>) {
    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{DeliveryId, DeliveryKey};
    let key = DeliveryKey::new("k0").expect("a valid key");
    let row = Row::new(DeliveryId::new(source(0), key), RowKind::Effect(to(0)));
    let work = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
    let (mut hooks, cell) = run_handle();
    let seen = Arc::new(Mutex::new(Repeated::default()));
    let counted = Arc::clone(&seen);
    hooks.watch = Some(Box::new(move |slot, _, _, _| {
        hold(&counted, "seen").calls[usize::from(slot.0)] += 1;
    }));
    let observed = Arc::clone(&seen);
    let released = Arc::new(AtomicBool::new(!held));
    let release = Arc::clone(&released);
    let mut strayed = false;
    let observer = script(move |ctx| {
        if ctx.phase() == Phase::Fault {
            return Ok(Did::Idle);
        }
        if !std::mem::replace(&mut strayed, true) {
            release.store(true, Ordering::Relaxed);
            for _ in 0..stray {
                ctx.world().push(0, arrival("k0"));
            }
        }
        let run = hold(&cell, "run").upgrade().expect("the run stands");
        hold(&observed, "seen").bound = Some(run.liveness_bound());
        Ok(Did::Idle)
    });
    let worker = lost_claim_worker(1, true, work.clone(), Arc::default());
    let pushes = (0..REPEATS).map(|_| {
        let released = Arc::clone(&released);
        Push {
            source: 0,
            ready: Box::new(move |_| released.load(Ordering::Relaxed)),
            content: Box::new(|_| arrival("k0")),
        }
    });
    let scenario = Scenario {
        expected: work,
        ..scenario(
            vec![vec![held_pump(1..=1)], vec![worker], vec![observer]],
            pushes.collect(),
        )
    };
    (scenario, hooks, seen)
}

#[test]
fn eight_deliveries_of_one_planned_key_finish_inside_the_bound_with_its_intake_term() {
    for (held, oracle) in [
        (false, Oracle::On),
        (false, Oracle::Off),
        (true, Oracle::On),
        (true, Oracle::Off),
    ] {
        let at = format!("held {held}, {oracle:?}");
        let (scenario, hooks, seen) = repeated_deliveries(held, 0);
        let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
        passed(&report);
        assert_eq!(report.fault_calls, 0, "{at}");
        let records = report.trace.records();
        let stop = records.iter().position(|d| d.kind == KIND_STOP);
        let stop = stop.expect("the fault phase stops");
        let pushes = records
            .iter()
            .enumerate()
            .filter(|(_, d)| d.kind == KIND_PUSH);
        let behind = pushes.filter(|(ordinal, _)| *ordinal > stop).count();
        assert_eq!(
            behind,
            if held { REPEATS } else { 0 },
            "{at}: the engine pushes the held arrivals in the liveness phase and the others ahead of the stop"
        );
        let seen = hold(&seen, "seen");
        assert_eq!(
            seen.calls,
            [64, 32, 0],
            "{at}: the pump's eight calls for the first delivery and eight for each of the seven repeats, and \
             the worker's bind, claim, step with its payload read, dispatch and finish"
        );
        assert_eq!(report.liveness_calls, 96, "{at}");
        assert_eq!(PLANNED, 56);
        assert!(
            report.liveness_calls > PLANNED,
            "{at}: the run passes the planned figure"
        );
        assert_eq!(
            seen.bound,
            Some(PLANNED + INTAKE),
            "{at}: eight calls for each arrival and six for the backlog, beside the planned figure"
        );
        let ended = report.premises.get("end_work").copied();
        assert_eq!(ended, (oracle == Oracle::On).then_some(1), "{at}");
    }
}

#[test]
fn a_delivery_past_the_bound_with_its_intake_term_fails_with_liveness_bound() {
    for oracle in [Oracle::On, Oracle::Off] {
        let (scenario, hooks, seen) = repeated_deliveries(false, 3);
        let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
        passed(&report);
        assert_eq!(report.liveness_calls, PLANNED + INTAKE - 6, "{oracle:?}");
        assert_eq!(hold(&seen, "seen").bound, Some(PLANNED + INTAKE));

        let (scenario, hooks, seen) = repeated_deliveries(false, 4);
        let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
        let failure = report.failure.as_ref().expect("the bound fails the run");
        assert_eq!(failure.id, FailureId::LivenessBound, "{}", failure.detail);
        assert!(
            failure.detail.starts_with(
                "the liveness phase reached its bound of 126 port calls, 56 planned and 70 for the intake \
                 of its arrivals, where a role step that acted with no port call counts one"
            ),
            "{oracle:?}: {}",
            failure.detail
        );
        assert_eq!(report.liveness_calls, PLANNED + INTAKE, "{oracle:?}");
        assert_eq!(hold(&seen, "seen").bound, Some(PLANNED + INTAKE));
        let ends = failure.detail.contains("end conditions: end_intake(I1.e)");
        assert_eq!(ends, oracle == Oracle::On, "{}", failure.detail);
    }
}

#[test]
fn a_probe_behind_a_step_of_another_role_of_its_slot_adds_its_calls_to_the_liveness_bound() {
    use crate::liveness::PER_PROBE;
    use crate::roles::intake::{PROBE, Probe};

    let measured = |shared: bool, waves: u64| {
        let (hooks, cell) = run_handle();
        let seen = Arc::new(Mutex::new(0));
        let last = Arc::clone(&seen);
        let observe = script(move |ctx| {
            if ctx.phase() == Phase::Liveness {
                *hold(&last, "seen") = hold(&cell, "run").upgrade().unwrap().probe_cost();
            }
            Ok(Did::Idle)
        });
        let mut slots = vec![vec![held_pump(2..=2)]];
        if shared {
            slots[0].push(Box::new(Probe::new(vec![0])));
        } else {
            let idles = script(|_| Ok(Did::Idle));
            slots.push(vec![idles, Box::new(Probe::new(vec![0]))]);
        }
        slots.push(vec![observe]);
        let scenario = scenario(slots, singleton_waves(waves));
        let (report, _) = execute(scenario, CASE, 0, Oracle::On, hooks);
        passed(&report);
        let records = report.trace.records();
        let stop = records.iter().position(|d| d.kind == KIND_STOP);
        let behind = &records[stop.expect("the fault phase's end")..];
        let probes = behind.iter().filter(|d| d.kind == PROBE).count();
        let probes = u32::try_from(probes).expect("a count of steps");
        (probes, *hold(&seen, "seen"), report.liveness_calls)
    };
    let (probes, cost, spent) = measured(true, 4);
    assert_eq!(probes, 4, "one probe behind each wave's pump step");
    assert_eq!(cost, PER_PROBE * probes);
    assert_eq!(
        spent,
        14 * 4 + PER_PROBE * probes,
        "one probe step makes five port calls: the cursor, the store's clock, the pending summary, the \
         clock again and the cursor again"
    );
    let (probes, cost, _) = measured(false, 1);
    assert!(probes > 0, "the probe follows the other slot's commit");
    assert_eq!(cost, 0, "no other role of the probe's slot acted");
}
