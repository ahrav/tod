//! These tests check the run's `World` after each port call in the graded shapes of the `tasks` scenario.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{ContentHash, Key, OperationState, TaskState, WaitState};

use super::{I2, I2_SHAPE, scenario};
use crate::engine::{Hooks, execute};
use crate::plan_tasks::{Shape, TaskPlan};
use crate::ports::hold;
use crate::report::{Oracle, Report};
use crate::scenarios::waits::{I3, I3_SHAPE, I6_CRASH, I6_CRASH_SHAPE, I6_STALE, I6_STALE_SHAPE};
use crate::world::World;

const NOTES: &str = "the claim's notes";

/// `Claim` checks the run's `World`; `claimed` attaches the call number, slot and method to the first error.
type Claim = Box<dyn Fn(&World) -> Result<(), String> + Send + Sync>;

/// `claimed` runs `shape` at `seed` with the oracle off and calls `claim` after each port call. It returns the
/// report, the number of calls checked, and the first claim error with its call number, slot and method.
fn claimed(
    shape: &Shape,
    case: &'static str,
    seed: u64,
    claim: Claim,
) -> (Report, u32, Option<String>) {
    let plan = TaskPlan::new(shape, case, seed);
    let engine = Arc::new(Mutex::new(Weak::new()));
    let judged = Arc::new(Mutex::new((0_u32, None::<String>)));
    let mut hooks = Hooks::default();
    hooks.run = Some(Arc::clone(&engine));
    let notes = Arc::clone(&judged);
    hooks.watch = Some(Box::new(move |slot, call, _, _| {
        let engine = hold(&engine, NOTES).upgrade().expect("the run");
        let verdict = claim(engine.world());
        let mut notes = hold(&notes, NOTES);
        notes.0 += 1;
        if let (Err(text), None) = (verdict, &notes.1) {
            let (nth, slot, method) = (notes.0, slot.0, call.method);
            notes.1 = Some(format!(
                "call {nth} of the run, slot {slot}'s {method:?}: {text}"
            ));
        }
    }));
    let (report, _) = execute(scenario(&plan, shape), case, seed, Oracle::Off, hooks);
    let (calls, broken) = hold(&judged, NOTES).clone();
    (report, calls, broken)
}

const GRADED: [(&Shape, &str); 4] = [
    (&I2_SHAPE, I2),
    (&I3_SHAPE, I3),
    (&I6_CRASH_SHAPE, I6_CRASH),
    (&I6_STALE_SHAPE, I6_STALE),
];

/// The claim's counter records how often a run's world holds the claim's subject. `met_in` names the cases
/// that require a positive counter total across seeds 0 through 63.
fn holds_in_the_graded_shapes(claim: fn(Arc<Mutex<u64>>) -> Claim, subject: &str, met_in: &[&str]) {
    for (shape, case) in GRADED {
        let mut met = 0;
        for seed in 0..64 {
            let count = Arc::new(Mutex::new(0_u64));
            let (report, calls, broken) = claimed(shape, case, seed, claim(Arc::clone(&count)));
            assert_eq!(report.failure, None, "{case}, seed {seed}");
            assert!(
                calls > 0,
                "{case}, seed {seed}: the watch checks each port call"
            );
            assert_eq!(broken, None, "{case}, seed {seed}");
            met += *hold(&count, NOTES);
        }
        if met_in.contains(&case) {
            assert!(met > 0, "{case}: the 64 runs hold {subject}");
        }
    }
}

/// A destination's held write carries the bytes that its operation's row names by `payload_hash`.
#[test]
fn a_held_write_carries_the_bytes_its_operation_names() {
    fn claim(writes: Arc<Mutex<u64>>) -> Claim {
        Box::new(move |world| {
            let mut held = 0;
            for to in &world.fixture().destinations {
                for write in world.host().destination().writes(to) {
                    let id = write.operation_id();
                    let Some(Record::Operation(operation)) = world.read(&Key::Operation(id)) else {
                        return Err(format!("the write of {id:?} has an operation row"));
                    };
                    if ContentHash::of(write.payload()) != operation.payload_hash {
                        return Err(format!("the write of {id:?} holds the bytes its row names"));
                    }
                    held += 1;
                }
            }
            *hold(&writes, NOTES) = held;
            Ok(())
        })
    }
    holds_in_the_graded_shapes(claim, "a held write", &[I2, I6_CRASH, I6_STALE]);
}

#[test]
fn a_done_task_holds_confirmed_operations_alone() {
    fn claim(operations: Arc<Mutex<u64>>) -> Claim {
        Box::new(move |world| {
            let store = world.host().record_store();
            let rows = |kind| {
                store
                    .scan(kind)
                    .expect("the in-memory store answers a scan")
            };
            let mut done = BTreeMap::new();
            for row in rows(RecordKind::Task) {
                if let Record::Task(task) = row.record()
                    && task.state == TaskState::Done
                {
                    done.insert(task.id, task.compartment);
                }
            }
            let mut counted = 0;
            for row in rows(RecordKind::Operation) {
                let Record::Operation(operation) = row.record() else {
                    continue;
                };
                let Some(compartment) = done.get(&operation.task) else {
                    continue;
                };
                let (id, state) = (operation.id, operation.state);
                if state != OperationState::Confirmed {
                    return Err(format!("the done task's operation {id:?} is {state:?}"));
                }
                if operation.compartment != *compartment {
                    return Err(format!(
                        "the done task's operation {id:?} lies in its compartment"
                    ));
                }
                counted += 1;
            }
            *hold(&operations, NOTES) = counted;
            Ok(())
        })
    }
    holds_in_the_graded_shapes(
        claim,
        "an operation of a done task",
        &[I2, I6_CRASH, I6_STALE],
    );
}

/// A change of lease holder requires the store time to exceed the expiry observed for the previous holder.
#[test]
fn a_lease_passes_to_another_worker_after_its_expiry() {
    fn claim(passes: Arc<Mutex<u64>>) -> Claim {
        let seen = Mutex::new(BTreeMap::new());
        Box::new(move |world| {
            let store = world.host().record_store();
            let now = world.store_time();
            let rows = store.scan(RecordKind::Task);
            let mut seen = hold(&seen, NOTES);
            let mut leases = BTreeMap::new();
            let mut verdict = Ok(());
            for row in rows.expect("the in-memory store answers a scan") {
                let Record::Task(task) = row.record() else {
                    continue;
                };
                let (Some(holder), Some(expiry)) = (task.lease_holder, task.lease_expires_at)
                else {
                    continue;
                };
                leases.insert(task.id, (holder, expiry));
                let Some((before, ran_to)) = seen.get(&task.id).copied() else {
                    continue;
                };
                if before == holder {
                    continue;
                }
                *hold(&passes, NOTES) += 1;
                if now <= ran_to && verdict.is_ok() {
                    let id = task.id;
                    verdict = Err(format!(
                        "{holder:?} took the lease of {id:?} at {now:?}, and {before:?} held it to {ran_to:?}"
                    ));
                }
            }
            *seen = leases;
            verdict
        })
    }
    holds_in_the_graded_shapes(claim, "a lease that passed to another worker", &[I6_CRASH]);
}

/// If a wait leaves `Open` between consecutive observations and its task is `Running` at both, the later
/// observation must show `woken == true`.
#[test]
fn a_wait_settled_under_a_running_task_leaves_the_task_woken() {
    fn claim(settled: Arc<Mutex<u64>>) -> Claim {
        let seen = Mutex::new((BTreeMap::new(), BTreeMap::new()));
        Box::new(move |world| {
            let store = world.host().record_store();
            let rows = |kind| {
                store
                    .scan(kind)
                    .expect("the in-memory store answers a scan")
            };
            let mut tasks = BTreeMap::new();
            for row in rows(RecordKind::Task) {
                if let Record::Task(task) = row.record() {
                    tasks.insert(task.id, (task.state, task.woken));
                }
            }
            let mut seen = hold(&seen, NOTES);
            let mut waits = BTreeMap::new();
            let mut verdict = Ok(());
            for row in rows(RecordKind::Wait) {
                let Record::Wait(wait) = row.record() else {
                    continue;
                };
                let id = wait.correlation_id;
                waits.insert(id, wait.state);
                let was_open = seen.0.get(&id) == Some(&WaitState::Open);
                let ran = seen.1.get(&wait.task) == Some(&(TaskState::Running, false))
                    || seen.1.get(&wait.task) == Some(&(TaskState::Running, true));
                if !was_open || !ran || wait.state == WaitState::Open {
                    continue;
                }
                let Some((TaskState::Running, woken)) = tasks.get(&wait.task).copied() else {
                    continue;
                };
                *hold(&settled, NOTES) += 1;
                if !woken && verdict.is_ok() {
                    let (task, state) = (wait.task, wait.state);
                    verdict = Err(format!(
                        "the wait {id:?} became {state:?} and {task:?} runs on unwoken"
                    ));
                }
            }
            *seen = (waits, tasks);
            verdict
        })
    }
    let cases = [I3, I6_CRASH, I6_STALE];
    holds_in_the_graded_shapes(claim, "a wait settled under a running task", &cases);
}
