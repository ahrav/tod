use std::sync::Arc;

use tod_core::records::{Task, TaskState};

use crate::plan_tasks::TaskPlan;
use crate::ports::Verb;
use crate::report::Failure;
use crate::roles::worker::first_task;
use crate::roles::{Did, Role, claim_class};
use crate::slot::{Phase, REST_BOUND, SlotContext};

const CLAIMS: u32 = 2 * REST_BOUND;

pub mod witness {
    pub const GRANTED: &str = "restart.granted";
    pub const BOUND: &str = "restart.bound";
    pub const REFUSED: &str = "restart.refused";
}

pub(crate) struct Restarts {
    plan: Arc<TaskPlan>,
    claims: Vec<u32>,
}

impl Restarts {
    #[must_use]
    pub(crate) fn new(plan: Arc<TaskPlan>) -> Self {
        let claims = vec![0; plan.expected.tasks.len()];
        Self { plan, claims }
    }
}

fn is_open(ctx: &SlotContext, task: &Task) -> bool {
    let own = task.lease_holder == Some(ctx.worker());
    let now = ctx.world().store_time();
    let live = task.lease_expires_at.is_some_and(|expiry| now <= expiry);
    let free = task.lease_holder.is_none() || !live;
    let takes = match task.state {
        TaskState::Pending => own || free,
        TaskState::Running => own,
        _ => false,
    };
    takes && task.grants_since_step < REST_BOUND
}

impl Role for Restarts {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if ctx.is_dead() || ctx.phase() != Phase::Fault {
            return Ok(Did::Idle);
        }
        let mut planned = self.plan.expected.tasks.iter().zip(&mut self.claims);
        let open = planned.find_map(|(planned, made)| {
            let (_, task) = first_task(planned, ctx.world())?;
            (*made < CLAIMS && is_open(ctx, &task)).then_some((task, made))
        });
        let Some((task, made)) = open else {
            return Ok(Did::Idle);
        };
        *made += 1;
        match ctx.call(Verb::Claim(task.id), None, |kernel| kernel.claim(task.id)) {
            Ok(_) => {
                ctx.count(witness::GRANTED);
                if task.grants_since_step + 1 == REST_BOUND {
                    ctx.count(witness::BOUND);
                }
            }
            Err(error) => {
                claim_class(&error, || ctx.world().task(task.id).map(|held| held.state))?;
                ctx.count(witness::REFUSED);
            }
        }
        Ok(Did::Acted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::Grant;
    use crate::roles::claim;
    use crate::roles::fixture::{before_calls, claims, past, planned, starts};
    use crate::scenarios::waits::{I6_CRASH_SHAPE, I6_RESTED};
    use crate::world::testing::{A, B, Rig, rig};
    use tod_core::records::TaskId;

    fn staged(rig: &Rig) -> (SlotContext, Restarts, TaskId) {
        let mut slot = rig.slot(A, 0);
        let (expected, task) = planned(rig, &mut slot);
        let plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_RESTED, 0);
        let role = Restarts::new(Arc::new(TaskPlan { expected, ..plan }));
        (slot, role, task)
    }

    fn counts(slot: &SlotContext) -> [u64; 3] {
        let counters = slot.counters();
        let names = [witness::GRANTED, witness::BOUND, witness::REFUSED];
        names.map(|name| counters.get(name).copied().unwrap_or(0))
    }

    #[test]
    fn the_role_claims_a_pending_task_up_to_the_bound_in_the_fault_phase_alone() {
        let rig = rig();
        let (mut slot, mut role, task) = staged(&rig);
        slot.set_phase(Phase::Liveness);
        assert_eq!(role.step(&mut slot), Ok(Did::Idle), "the liveness phase");
        assert_eq!(starts(&rig, A, claims), 0);
        slot.set_phase(Phase::Fault);
        for nth in 1..=8 {
            assert_eq!(role.step(&mut slot), Ok(Did::Acted), "claim {nth}");
        }
        assert_eq!(counts(&slot), [8, 1, 0]);
        let row = rig.shared.world.task(task).expect("the task");
        assert_eq!(row.grants_since_step, 8);
        assert_eq!(role.step(&mut slot), Ok(Did::Idle), "at the bound");
        assert_eq!(starts(&rig, A, claims), 8);
    }

    #[test]
    fn another_worker_s_task_is_open_only_where_it_is_pending_under_a_run_out_lease() {
        let rig = rig();
        let (mut slot, mut role, task) = staged(&rig);
        let mut other = rig.slot(B, 0);
        let work = &role.plan.expected;
        assert_eq!(claim(&mut other, work), Ok(Did::Acted));
        let expiry = other.lease().expect("a lease").expires_at;
        let mut woken = rig.shared.world.task(task).expect("the task");
        woken.state = TaskState::Pending;
        for (at, live) in [(expiry, true), (past(expiry), false)] {
            rig.shared.world.move_store(at);
            assert_eq!(role.step(&mut slot), Ok(Did::Idle), "live: {live}");
            assert_eq!(is_open(&slot, &woken), !live, "pending, live: {live}");
        }
        assert_eq!(starts(&rig, A, claims), 0);
    }

    #[test]
    fn the_role_stops_behind_sixteen_claims_of_one_task_that_each_fail() {
        let rig = rig();
        let (mut slot, mut role, task) = staged(&rig);
        let first = before_calls(&rig, A);
        for nth in first..first + 16 {
            rig.engine.grant(A, nth, Grant::FailBefore);
            assert_eq!(role.step(&mut slot), Ok(Did::Acted), "call {nth}");
        }
        assert_eq!(counts(&slot), [0, 0, 16]);
        let row = rig.shared.world.task(task).expect("the task");
        assert_eq!(row.grants_since_step, 0);
        assert_eq!(role.step(&mut slot), Ok(Did::Idle), "behind 16 claims");
        assert_eq!(before_calls(&rig, A), first + 16, "one call a claim");
    }
}
