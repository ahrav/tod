//! The `tasks` scenario: two to three slots that loop the pump, host and run steps, in an order each step
//! draws, over one to four tasks.

use std::sync::Arc;

use crate::engine::run;
use crate::faults::Profile;
use crate::plan_tasks::{DESTINATIONS, Shape, TaskPlan, destination, source};
use crate::plan_waits::EFFECTS_ONLY;
use crate::report::{Case, Oracle, Report};
use crate::roles::Role;
use crate::roles::intake::{Probe, Pump};
use crate::roles::tasks::{Host, Run, Sending, Slot};
use crate::scenarios::Scenario;
use crate::world::{Fixture, FixtureSource};

pub const I2: &str = "sim::i2::one_action_one_write_across_workers";

/// Effect rows at two destinations, the pair of goal-serving tasks, a cancel set of one, receipts late and
/// twice, a request repeated with new bytes, and episodes 1, 3 and 4.
pub const I2_SHAPE: Shape = Shape {
    slots: (2, 3),
    tasks: (1, 2),
    goal_pair: true,
    cancel: true,
    probe: false,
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
fn scenario(plan: &TaskPlan, shape: &Shape) -> Scenario {
    let plan = Arc::new(plan.clone());
    let sending = Sending::default();
    let slot = |_| -> Vec<Box<dyn Role>> {
        let pump = Pump {
            batch: 1..=3,
            hold: Box::new(|_| false),
        };
        let host = Host::new(Arc::clone(&plan));
        let run = Run::new(Arc::clone(&plan), Arc::clone(&sending));
        vec![Box::new(Slot::new(pump, host, run))]
    };
    let source = FixtureSource {
        source: source(),
        stale_after_ms: 60_000,
    };
    let probe = || -> Vec<Box<dyn Role>> { vec![Box::new(Probe::new(vec![0]))] };
    Scenario {
        slots: (0..plan.slots)
            .map(slot)
            .chain(shape.probe.then(probe))
            .collect(),
        decisions: plan.decisions(),
        fixture: Fixture {
            sources: vec![source],
            destinations: (0..DESTINATIONS.len()).map(destination).collect(),
            subjects: plan.findings,
        },
        arrivals: plan.arrivals(),
        expected: plan.expected.clone(),
        profile: shape.profile,
    }
}

/// Runs case `case` at `seed` over the plan that `shape` draws.
pub fn run_shape(shape: &Shape, case: &'static str, seed: u64, oracle: Oracle) -> Report {
    let plan = TaskPlan::new(shape, case, seed);
    run(scenario(&plan, shape), case, seed, oracle)
}

fn i2(seed: u64, oracle: Oracle) -> Report {
    run_shape(&I2_SHAPE, I2, seed, oracle)
}

/// The cases of the `tasks` scenario.
#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I2,
        invariant: 2,
        run: i2,
    }]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};

    use super::{I2, I2_SHAPE, run_shape, scenario};
    use crate::engine::run;
    use crate::plan_tasks::{TaskPlan, delivery};
    use crate::ports::hold;
    use crate::report::{Decision, Failure, Oracle, Report};
    use crate::roles::intake::PUMP;
    use crate::roles::tasks::{
        KIND_BIND, KIND_CANCEL, KIND_HOST_ORDER, KIND_RECEIPT, KIND_ROLE_ORDER, KIND_RUN_ORDER,
        event_at, lehmer,
    };
    use crate::roles::{Did, Role};
    use crate::slot::{Attempt, SlotContext};

    const NOTES: &str = "the watch's notes";

    /// A slot's role under watch. Ahead of each step it notes whether the host's `bind` is enabled: a first
    /// row's event stands unbound and the slot's memory does not hold the attempt.
    struct Watched {
        role: Box<dyn Role>,
        tasks: usize,
        bindable: Arc<Mutex<Vec<bool>>>,
    }

    impl Role for Watched {
        fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
            let snapshot = ctx.world().snapshot();
            let open = |at: usize| {
                let event = event_at(&snapshot, &delivery(at, 0));
                event.is_some_and(|event| event.task.is_none())
                    && !ctx.tried(Attempt("bind", at, 0))
            };
            hold(&self.bindable, NOTES).push((0..self.tasks).any(open));
            self.role.step(ctx)
        }
    }

    /// Case `sim::i2::` at `seed` with each slot's role under watch: the report and, for each slot, the note
    /// of each of its steps.
    fn watched(seed: u64) -> (Report, Vec<Vec<bool>>) {
        let plan = TaskPlan::new(&I2_SHAPE, I2, seed);
        let mut scenario = scenario(&plan, &I2_SHAPE);
        let mut notes = Vec::new();
        for roles in &mut scenario.slots {
            let bindable = Arc::new(Mutex::new(Vec::new()));
            let watch = |role| -> Box<dyn Role> {
                Box::new(Watched {
                    role,
                    tasks: plan.tasks.len(),
                    bindable: Arc::clone(&bindable),
                })
            };
            *roles = std::mem::take(roles).into_iter().map(watch).collect();
            notes.push(bindable);
        }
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
                    if notes[n] && step.order[0] == 1 {
                        assert!(step.host_acted, "{at}: a bind was enabled");
                    }
                }
                let pumped = |n: usize| steps[n].seen.contains(&0);
                let twice = |n: &usize| pumped(*n - 1) && pumped(*n) && notes[*n];
                pumped_twice.extend((1..steps.len()).filter(twice).map(|n| (seed, slot, n)));
            }
        }
        assert_eq!(codes, (0..6).collect(), "the orders drawn");
        assert!(
            !pumped_twice.is_empty(),
            "no pump acted in two steps running while its host step was enabled"
        );
    }
}
