//! A step over the transaction bound, beside the wait rows and the effect rows of the `tasks` scenario.

use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::I6_CRASH_SHAPE;

pub const I6_BOUND: &str = "sim::i6::a_step_over_the_bound_is_refused_under_its_lease";

pub const I6_BOUND_NAMED: &str = "sim::i6::a_park_over_the_bound_that_names_a_wait_is_refused";

pub const I6_EDGE: &str = "sim::i6::a_step_at_the_bound_s_edge_commits_or_is_refused_by_its_count";

/// Mixed rows on two to three slots, so a settlement can wake a task while its holder plans a step.
pub const I6_BOUND_SHAPE: Shape = Shape {
    slots: (2, 3),
    ..I6_CRASH_SHAPE
};

pub const I6_EDGE_SHAPE: Shape = Shape {
    cancel: true,
    ..I6_BOUND_SHAPE
};

fn edge(seed: u64, oracle: Oracle) -> Report {
    captured(I6_EDGE, seed, || {
        let mut plan = TaskPlan::new(&I6_EDGE_SHAPE, I6_EDGE, seed);
        plan.edge = true;
        run(scenario(&plan, &I6_EDGE_SHAPE), I6_EDGE, seed, oracle)
    })
}

/// The shape's plan with `bulk` set: each slot's run step tries one step over the bound.
fn bound(seed: u64, oracle: Oracle) -> Report {
    captured(I6_BOUND, seed, || {
        let mut plan = TaskPlan::new(&I6_BOUND_SHAPE, I6_BOUND, seed);
        plan.bulk = true;
        run(scenario(&plan, &I6_BOUND_SHAPE), I6_BOUND, seed, oracle)
    })
}

fn named(seed: u64, oracle: Oracle) -> Report {
    captured(I6_BOUND_NAMED, seed, || {
        let mut plan = TaskPlan::new(&I6_BOUND_SHAPE, I6_BOUND_NAMED, seed);
        plan.bulk_named = true;
        run(
            scenario(&plan, &I6_BOUND_SHAPE),
            I6_BOUND_NAMED,
            seed,
            oracle,
        )
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    let bound = Case {
        name: I6_BOUND,
        invariant: 6,
        run: bound,
    };
    let named = Case {
        name: I6_BOUND_NAMED,
        invariant: 6,
        run: named,
    };
    let edge = Case {
        name: I6_EDGE,
        invariant: 6,
        run: edge,
    };
    vec![bound, named, edge]
}
