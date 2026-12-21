//! The `tasks` scenario: two to three slots that loop the pump, host and run steps, in an order each step
//! draws, over one to four tasks.

use std::sync::Arc;

use crate::engine::{panic_text, run};
use crate::faults::Profile;
use crate::plan_tasks::{DESTINATIONS, Shape, TaskPlan, destination, source};
use crate::plan_waits::EFFECTS_ONLY;
use crate::report::{Case, Failure, FailureId, Oracle, Report};
use crate::roles::Role;
use crate::roles::intake::Probe;
use crate::roles::operator::Operator;
use crate::roles::tasks::Slot;
use crate::scenarios::Scenario;
use crate::world::{Fixture, FixtureSource};

pub const I2: &str = "sim::i2::one_action_one_write_across_workers";
pub const I5_STEPS: &str = "sim::i5::a_slot_that_steps_asks_its_source_s_health";

/// Effect rows at two destinations, the pair of goal-serving tasks, a cancel set of one, receipts late and
/// twice, a request repeated with new bytes, and episodes 1, 3 and 4.
pub const I2_SHAPE: Shape = Shape {
    slots: (2, 3),
    tasks: (1, 2),
    goal_pair: true,
    cancel: true,
    probe: false,
    operator: false,
    waits: EFFECTS_ONLY,
    profile: Profile {
        episodes: &[1, 3, 4],
        drawn_crashes: true,
        all_words: false,
    },
};

/// The scenario of `plan`: each slot holds one role, which at each step draws the order of its pump, host and
/// run steps over one source and two destinations. Where `shape.probe` holds, one more slot behind the plan's
/// slots probes the source's intake health, as the `burst` scenario's probe slot does.
/// When `shape.operator` is true, the last slot holds an `Operator`.
pub(crate) fn scenario(plan: &TaskPlan, shape: &Shape) -> Scenario {
    let plan = Arc::new(plan.clone());
    let slot = |slot: Slot| -> Vec<Box<dyn Role>> { vec![Box::new(slot)] };
    let source = FixtureSource {
        source: source(),
        stale_after_ms: 60_000,
    };
    let probe = || -> Vec<Box<dyn Role>> { vec![Box::new(Probe::new(vec![0]))] };
    let operator = || -> Vec<Box<dyn Role>> { vec![Box::new(Operator::default())] };
    Scenario {
        slots: Slot::all(&plan)
            .into_iter()
            .map(slot)
            .chain(shape.probe.then(probe))
            .chain(shape.operator.then(operator))
            .collect(),
        decisions: plan.decisions(),
        fixture: Fixture {
            sources: vec![source],
            destinations: (0..DESTINATIONS.len()).map(destination).collect(),
            subjects: plan.findings,
            links: 0,
        },
        arrivals: plan.arrivals(),
        expected: plan.expected.clone(),
        profile: shape.profile,
    }
}

/// `run_shape` reports panics during plan construction, scenario construction, or engine execution as
/// `FailureId::Panic` for `case` at `seed`.
pub fn run_shape(shape: &Shape, case: &'static str, seed: u64, oracle: Oracle) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(shape, case, seed);
        run(scenario(&plan, shape), case, seed, oracle)
    })
}

/// `run_shape` with a unit test's hooks on the engine.
#[cfg(test)]
pub(crate) fn run_shape_with(
    shape: &Shape,
    case: &'static str,
    seed: u64,
    oracle: Oracle,
    hooks: crate::engine::Hooks,
) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(shape, case, seed);
        crate::engine::execute(scenario(&plan, shape), case, seed, oracle, hooks).0
    })
}

pub(crate) fn captured(case: &'static str, seed: u64, body: impl FnOnce() -> Report) -> Report {
    let payload = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(report) => return report,
        Err(payload) => payload,
    };
    let mut report = Report::new(case, seed);
    report.failure = Some(Failure {
        id: FailureId::Panic,
        detail: panic_text(payload),
    });
    report
}

fn i2(seed: u64, oracle: Oracle) -> Report {
    run_shape(&I2_SHAPE, I2, seed, oracle)
}

fn i5_steps(seed: u64, oracle: Oracle) -> Report {
    captured(I5_STEPS, seed, || {
        let plan = TaskPlan::new(&I2_SHAPE, I5_STEPS, seed);
        let mut scenario = scenario(&plan, &I2_SHAPE);
        for slot in &mut scenario.slots {
            slot.push(Box::new(Probe::new(vec![0])));
        }
        run(scenario, I5_STEPS, seed, oracle)
    })
}

/// The cases of the `tasks` scenario.
#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I2,
            invariant: 2,
            run: i2,
        },
        Case {
            name: I5_STEPS,
            invariant: 5,
            run: i5_steps,
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex, Weak};

    use super::{I2, I2_SHAPE, run_shape, scenario};
    use crate::engine::{Hooks, execute, run, witness};
    use crate::faults::KIND_FIRED;
    use crate::plan_tasks::{TaskPlan, delivery};
    use crate::ports::{Grant, Keys, Method, Outcome, hold};
    use crate::report::{Decision, Failure, Oracle, Report};
    use crate::roles::intake::PUMP;
    use crate::roles::tasks::{
        KIND_BIND, KIND_CANCEL, KIND_HOST_ORDER, KIND_RECEIPT, KIND_ROLE_ORDER, KIND_RUN_ORDER,
        Slot, event_at, lehmer,
    };
    use crate::roles::{Did, Role};
    use crate::slot::{Attempt, SlotContext};

    const NOTES: &str = "the watch's notes";

    /// `tried` lists the roles in the order tried, each as its index (pump 0, host 1, run 2) with what it did.
    /// `bindable[k]` tells whether the host's `bind` was enabled when the role at `tried[k]` began: a first
    /// row's event stands unbound and the slot's memory does not hold the attempt.
    #[derive(Debug, Clone, Default)]
    struct Noted {
        tried: Vec<(usize, Did)>,
        bindable: Vec<bool>,
        dead: bool,
    }

    struct Watched {
        slot: Slot,
        tasks: usize,
        notes: Arc<Mutex<Vec<Noted>>>,
    }

    impl Role for Watched {
        fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
            let tasks = self.tasks;
            let enabled = |ctx: &SlotContext| {
                let snapshot = ctx.world().snapshot();
                let open = |at: usize| {
                    let event = event_at(&snapshot, &delivery(at, 0));
                    event.is_some_and(|event| event.task.is_none())
                        && !ctx.tried(Attempt("bind", at, 0))
                };
                (0..tasks).any(open)
            };
            let mut note = Noted {
                bindable: vec![enabled(ctx)],
                ..Noted::default()
            };
            let did = self.slot.step_noting(ctx, |ctx, role, did| {
                note.tried.push((role, did));
                note.bindable.push(enabled(ctx));
            });
            note.dead = ctx.is_dead();
            hold(&self.notes, NOTES).push(note);
            did
        }
    }

    /// The second return value groups `Noted` records by slot, then by step in execution order.
    fn watched(seed: u64) -> (Report, Vec<Vec<Noted>>) {
        let plan = Arc::new(TaskPlan::new(&I2_SHAPE, I2, seed));
        let mut scenario = scenario(&plan, &I2_SHAPE);
        let mut notes = Vec::new();
        let watch = |slot| -> Vec<Box<dyn Role>> {
            let noted = Arc::new(Mutex::new(Vec::new()));
            notes.push(Arc::clone(&noted));
            vec![Box::new(Watched {
                slot,
                tasks: plan.tasks.len(),
                notes: noted,
            })]
        };
        scenario.slots = Slot::all(&plan).into_iter().map(watch).collect();
        let report = run(scenario, I2, seed, Oracle::Off);
        let notes = notes.iter().map(|notes| hold(notes, NOTES).clone());
        (report, notes.collect())
    }

    /// One step of a slot as the trace holds it: the drawn order over pump (0), host (1) and run (2), the
    /// roles whose records follow the draw, in record order, and whether a host action was picked. The pump
    /// leaves a record only where it acts; the host and the run step leave their order record whenever they
    /// are tried.
    struct Stepped {
        order: Vec<usize>,
        seen: Vec<usize>,
        host_acted: bool,
    }

    fn steps(records: &[Decision], slot: usize) -> Vec<Stepped> {
        let mut steps: Vec<Stepped> = Vec::new();
        let own = |record: &&Decision| usize::from(record.slot) == slot;
        for record in records.iter().filter(own) {
            if record.kind == KIND_ROLE_ORDER {
                steps.push(Stepped {
                    order: lehmer(record.value, 3),
                    seen: Vec::new(),
                    host_acted: false,
                });
                continue;
            }
            let Some(step) = steps.last_mut() else {
                continue;
            };
            match record.kind {
                PUMP => step.seen.push(0),
                KIND_HOST_ORDER => step.seen.push(1),
                KIND_RUN_ORDER => step.seen.push(2),
                KIND_BIND | KIND_RECEIPT | KIND_CANCEL => step.host_acted = true,
                _ => {}
            }
        }
        steps
    }

    /// The roles a step shows in the trace when it tries `order` up to the first role that acts, as far as the
    /// trace shows an act: the pump's and the host's.
    fn shown(step: &Stepped) -> Vec<usize> {
        let mut shown = Vec::new();
        for &role in &step.order {
            let pumped = step.seen.contains(&0);
            if role != 0 || pumped {
                shown.push(role);
            }
            if (role == 0 && pumped) || (role == 1 && step.host_acted) {
                break;
            }
        }
        shown
    }

    /// `note.tried` follows `step.order` until a role acts, the slot dies, or the order ends. The trace shows
    /// each tried role except an idle pump, and a host pick exactly where the host acted. A host step that
    /// began with a `bind` enabled acted.
    fn check(step: &Stepped, note: &Noted) -> Result<(), String> {
        let roles: Vec<usize> = note.tried.iter().map(|(role, _)| *role).collect();
        if !step.order.starts_with(&roles) {
            return Err(format!("tried {roles:?}"));
        }
        let acted = note.tried.iter().position(|(_, did)| *did == Did::Acted);
        let whole = roles.len() == step.order.len() || note.dead;
        if !acted.map_or(whole, |first| first + 1 == roles.len()) {
            return Err(format!("the step ended at {:?}", note.tried));
        }
        let traced = note
            .tried
            .iter()
            .filter(|(role, did)| *role != 0 || *did == Did::Acted);
        let traced: Vec<usize> = traced.map(|(role, _)| *role).collect();
        let host = note.tried.iter().position(|(role, _)| *role == 1);
        let host_acted = host.is_some_and(|k| note.tried[k].1 == Did::Acted);
        if step.seen != traced || step.host_acted != host_acted {
            return Err(format!(
                "the trace shows {:?} of {:?}",
                step.seen, note.tried
            ));
        }
        if host.is_some_and(|k| note.bindable[k]) && !host_acted {
            return Err(format!(
                "the host idled with a bind enabled: {:?}",
                note.tried
            ));
        }
        Ok(())
    }

    #[test]
    fn a_note_that_departs_from_its_draw_fails_the_check() {
        let step = |seen: &[usize], host_acted| Stepped {
            order: vec![2, 1, 0],
            seen: seen.to_vec(),
            host_acted,
        };
        let note = |tried: &[(usize, Did)], bindable: bool| Noted {
            tried: tried.to_vec(),
            bindable: vec![bindable; tried.len() + 1],
            dead: false,
        };
        let (idle, acted) = (Did::Idle, Did::Acted);
        let held = [
            (step(&[2], false), note(&[(2, acted)], true)),
            (step(&[2, 1], true), note(&[(2, idle), (1, acted)], true)),
            (
                step(&[2, 1], false),
                note(&[(2, idle), (1, idle), (0, idle)], false),
            ),
        ];
        for (step, note) in &held {
            assert_eq!(check(step, note), Ok(()), "{note:?}");
        }
        let dead = Noted {
            dead: true,
            ..note(&[(2, idle)], false)
        };
        assert_eq!(check(&step(&[2], false), &dead), Ok(()));
        let departs = [
            (step(&[2], false), note(&[(2, idle)], true)),
            (step(&[2, 1], false), note(&[(2, idle), (1, idle)], false)),
            (step(&[2, 1], true), note(&[(2, acted), (1, acted)], true)),
            (step(&[2, 1], false), note(&[(2, acted), (1, idle)], false)),
            (step(&[1], true), note(&[(1, acted)], true)),
            (step(&[2, 1], false), note(&[(2, idle), (1, acted)], true)),
            (step(&[2], false), note(&[(2, idle), (1, acted)], true)),
            (
                step(&[2, 1], false),
                note(&[(2, idle), (1, idle), (0, idle)], true),
            ),
        ];
        for (step, note) in &departs {
            assert!(check(step, note).is_err(), "{note:?}");
        }
    }

    /// Over the seeds 0 to 63 each of the six orders is drawn, every step tries its roles in the order it
    /// drew, and some slot's pump acts in two steps running while its host step was enabled at the second.
    /// A slot that tries its roles in rotation behind the role that acted last gives the host that second
    /// step.
    #[test]
    fn each_step_of_a_slot_draws_the_order_of_its_three_roles() {
        let mut codes = BTreeSet::new();
        let mut pumped_twice = Vec::new();
        for seed in 0..64 {
            let (report, notes) = watched(seed);
            assert_eq!(report.failure, None, "seed {seed}");
            let plain = run_shape(&I2_SHAPE, I2, seed, Oracle::Off);
            assert_eq!(report.digest(), plain.digest(), "seed {seed}: the watch");
            let records = report.trace.records();
            let drawn = records.iter().filter(|d| d.kind == KIND_ROLE_ORDER);
            codes.extend(drawn.map(|d| d.value));
            for (slot, notes) in notes.iter().enumerate() {
                let at = format!("seed {seed}, slot {slot}");
                let steps = steps(records, slot);
                assert_eq!(steps.len(), notes.len(), "{at}: one draw a step");
                for (n, step) in steps.iter().enumerate() {
                    let at = format!("{at}, step {n}, order {:?}", step.order);
                    assert!(shown(step).starts_with(&step.seen), "{at}: {:?}", step.seen);
                    if notes[n].bindable[0] && step.order[0] == 1 {
                        assert!(step.host_acted, "{at}: a bind was enabled");
                    }
                    assert_eq!(check(step, &notes[n]), Ok(()), "{at}");
                }
                let pumped = |n: usize| steps[n].seen.contains(&0);
                let twice = |n: &usize| pumped(*n - 1) && pumped(*n) && notes[*n].bindable[0];
                pumped_twice.extend((1..steps.len()).filter(twice).map(|n| (seed, slot, n)));
            }
        }
        assert_eq!(codes, (0..6).collect(), "the orders drawn");
        assert!(
            !pumped_twice.is_empty(),
            "no pump acted in two steps running while its host step was enabled"
        );
    }

    /// `call` is the one-based index of the `deliver` among all port calls for `slot`. After `deliver` returns,
    /// `failed` indicates whether the call returned `Outcome::Failed`, and `held` indicates whether the
    /// destination holds the operation's write.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Delivered {
        slot: u16,
        call: u32,
        grant: Grant,
        failed: bool,
        held: bool,
    }

    /// `force` names a slot's port call by its count and the grant that call receives in place of the fault
    /// plan's.
    fn delivered(seed: u64, force: Option<(u16, u32, Grant)>) -> (Report, Vec<Delivered>) {
        let plan = TaskPlan::new(&I2_SHAPE, I2, seed);
        let calls = Arc::new(Mutex::new(vec![0_u32; plan.slots]));
        let seen = Arc::new(Mutex::new(Vec::<Delivered>::new()));
        let engine = Arc::new(Mutex::new(Weak::new()));
        let mut hooks = Hooks::default();
        hooks.run = Some(Arc::clone(&engine));
        let counted = Arc::clone(&calls);
        hooks.forced = Some(Box::new(move |slot, _| {
            let mut calls = hold(&counted, NOTES);
            let call = &mut calls[usize::from(slot.0)];
            *call += 1;
            let forced = force.filter(|(aimed, at, _)| (*aimed, *at) == (slot.0, *call));
            forced.map(|(_, _, grant)| grant)
        }));
        let log = Arc::clone(&seen);
        hooks.grant = Some(Box::new(move |slot, call, grant| {
            if call.method == Method::Deliver {
                let call = hold(&calls, NOTES)[usize::from(slot.0)];
                hold(&log, NOTES).push(Delivered {
                    slot: slot.0,
                    call,
                    grant,
                    failed: false,
                    held: false,
                });
            }
        }));
        let log = Arc::clone(&seen);
        hooks.watch = Some(Box::new(move |slot, call, outcome, _| {
            let Keys::Operation(id, to) = &call.keys else {
                return;
            };
            if call.method != Method::Deliver {
                return;
            }
            let engine = hold(&engine, NOTES).upgrade().expect("the run");
            let writes = engine.world().host().destination().writes(to);
            let mut log = hold(&log, NOTES);
            let own = log.iter_mut().rev().find(|seen| seen.slot == slot.0);
            let own = own.expect("the grant of this deliver");
            own.failed = matches!(outcome, Outcome::Failed(_));
            own.held = writes.iter().any(|write| write.operation_id() == *id);
        }));
        let (report, _) = execute(scenario(&plan, &I2_SHAPE), I2, seed, Oracle::Off, hooks);
        let seen = hold(&seen, NOTES).clone();
        (report, seen)
    }

    fn firings(report: &Report) -> Vec<(u16, u32)> {
        let fired = |d: &&Decision| d.kind == KIND_FIRED && d.value == 4;
        let records = report.trace.records().iter().filter(fired);
        records.map(|d| (d.slot, d.call)).collect()
    }

    /// At each seed of 0 to 63 where episode 4 fires, the `deliver` it fires at was granted `ApplyAndFail`,
    /// answered a failure and left its write at the destination, and `episode4` counts 1. The forced runs
    /// target the original firing's `(slot, call)`: `Proceed` keeps the write and its answer, and
    /// `FailBefore` returns a failure before applying the write. Only the original run records the
    /// `episode4` witness.
    #[test]
    fn episode_4_counts_a_held_write_whose_answer_was_lost() {
        let counted = |report: &Report| report.witnesses.get(witness::EPISODE_4).copied();
        let mut fired = Vec::new();
        for seed in 0..64 {
            let (report, seen) = delivered(seed, None);
            assert_eq!(report.failure, None, "seed {seed}");
            let plain = run_shape(&I2_SHAPE, I2, seed, Oracle::Off);
            assert_eq!(report.digest(), plain.digest(), "seed {seed}: the hooks");
            let Some(&(slot, call)) = firings(&report).first() else {
                assert_eq!(counted(&report), None, "seed {seed}: no firing");
                continue;
            };
            assert_eq!(firings(&report).len(), 1, "seed {seed}");
            let at = |seen: &[Delivered]| {
                let aimed = |d: &&Delivered| (d.slot, d.call) == (slot, call);
                seen.iter().find(aimed).copied()
            };
            let lost = Delivered {
                slot,
                call,
                grant: Grant::ApplyAndFail,
                failed: true,
                held: true,
            };
            assert_eq!(at(&seen), Some(lost), "seed {seed}");
            assert_eq!(counted(&report), Some(1), "seed {seed}");
            for (grant, failed, held) in [
                (Grant::Proceed, false, true),
                (Grant::FailBefore, true, false),
            ] {
                let (report, seen) = delivered(seed, Some((slot, call, grant)));
                let name = format!("seed {seed}, {grant:?}");
                assert_eq!(firings(&report), [(slot, call)], "{name}");
                let forced = Delivered {
                    grant,
                    failed,
                    held,
                    ..lost
                };
                assert_eq!(at(&seen), Some(forced), "{name}");
                assert_eq!(counted(&report), None, "{name}");
            }
            fired.push(seed);
        }
        assert!(!fired.is_empty(), "episode 4 fired at no seed");
    }
}
