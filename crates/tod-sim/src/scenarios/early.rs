use crate::engine::run;
use crate::plan_tasks::TaskPlan;
use crate::report::{Case, Oracle, Report};
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::I6_STALE_SHAPE;

pub const I3_PARK: &str = "sim::i3::a_park_beside_a_pending_completion_is_refused";

fn parked(seed: u64, oracle: Oracle) -> Report {
    captured(I3_PARK, seed, || {
        let mut plan = TaskPlan::new(&I6_STALE_SHAPE, I3_PARK, seed);
        plan.park_early = true;
        run(scenario(&plan, &I6_STALE_SHAPE), I3_PARK, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I3_PARK,
        invariant: 3,
        run: parked,
    }]
}
