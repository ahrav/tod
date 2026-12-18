//! A step over the transaction bound, beside the wait rows and the effect rows of the `tasks` scenario.

use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::I6_CRASH_SHAPE;

pub const I6_BOUND: &str = "sim::i6::a_step_over_the_bound_is_refused_under_its_lease";

/// Mixed rows on two to three slots, so a settlement can wake a task while its holder plans a step.
pub const I6_BOUND_SHAPE: Shape = Shape {
    slots: (2, 3),
    ..I6_CRASH_SHAPE
};

/// The shape's plan with `bulk` set: each slot's run step tries one step over the bound.
fn bound(seed: u64, oracle: Oracle) -> Report {
    captured(I6_BOUND, seed, || {
        let mut plan = TaskPlan::new(&I6_BOUND_SHAPE, I6_BOUND, seed);
        plan.bulk = true;
        run(scenario(&plan, &I6_BOUND_SHAPE), I6_BOUND, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I6_BOUND,
        invariant: 6,
        run: bound,
    }]
}
