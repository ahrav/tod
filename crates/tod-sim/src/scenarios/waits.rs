//! The wait rows of the `tasks` scenario.

use std::sync::Arc;

use crate::engine::run;
use crate::faults::Profile;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::plan_waits::{Rows, Waits};
use crate::report::{Case, Oracle, Report};
use crate::roles::worker::{SHORT_PAGE, Stepper};
use crate::scenarios::tasks::{captured, run_shape, scenario};

pub const I3: &str = "sim::i3::waits_settle_once_under_racing_settlers";
pub const I6_CRASH: &str = "sim::i6::two_workers_crash_one_other_finishes";
pub const I6_STALE: &str = "sim::i6::stale_holder_is_fenced_inside_a_verb";
pub const I6_BOUND: &str = "sim::i6::a_step_over_the_bound_is_refused_under_its_lease";
pub const I6_WORKER: &str = "sim::i6::a_worker_runs_the_plan_s_rows";
pub const I6_PAGED: &str = "sim::i6::a_worker_runs_the_plan_s_rows_by_pages_of_two";
pub const I6_TURN: &str = "sim::i6::a_worker_takes_a_row_released_by_the_row_before_it";
pub const I11: &str = "sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task";

/// I3 exercises wait rows with two to three slots and drawn crashes.
pub const I3_SHAPE: Shape = Shape {
    slots: (2, 3),
    tasks: (1, 4),
    goal_pair: false,
    cancel: false,
    probe: false,
    operator: false,
    waits: Waits {
        rows: Rows::Waits,
        ahead: false,
        early_first: false,
    },
    profile: Profile {
        episodes: &[],
        drawn_crashes: true,
        all_words: false,
    },
};

pub const I6_CRASH_SHAPE: Shape = Shape {
    slots: (2, 2),
    waits: Waits {
        rows: Rows::Mixed,
        ..I3_SHAPE.waits
    },
    profile: Profile {
        episodes: &[3],
        ..I3_SHAPE.profile
    },
    ..I3_SHAPE
};

pub const I6_STALE_SHAPE: Shape = Shape {
    cancel: true,
    waits: Waits {
        ahead: true,
        ..I6_CRASH_SHAPE.waits
    },
    profile: Profile {
        episodes: &[2],
        drawn_crashes: false,
        all_words: false,
    },
    ..I6_CRASH_SHAPE
};

pub const I6_BOUND_SHAPE: Shape = Shape {
    slots: (2, 3),
    cancel: true,
    ..I6_CRASH_SHAPE
};

fn bounded(seed: u64, oracle: Oracle) -> Report {
    captured(I6_BOUND, seed, || {
        let mut plan = TaskPlan::new(&I6_BOUND_SHAPE, I6_BOUND, seed);
        plan.bulk = true;
        run(scenario(&plan, &I6_BOUND_SHAPE), I6_BOUND, seed, oracle)
    })
}

pub const I11_SHAPE: Shape = Shape {
    tasks: (2, 4),
    ..I6_CRASH_SHAPE
};

fn stepped(
    name: &'static str,
    page: Option<usize>,
    in_turn: bool,
    seed: u64,
    oracle: Oracle,
) -> Report {
    captured(name, seed, || {
        let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, name, seed);
        plan.worker = true;
        let mut scenario = scenario(&plan, &I6_CRASH_SHAPE);
        if in_turn {
            scenario.arrivals = plan.arrivals_in_turn();
        }
        let plan = Arc::new(plan);
        let stepper = page.map_or_else(
            || Stepper::new(Arc::clone(&plan)),
            |page| Stepper::paged(Arc::clone(&plan), page),
        );
        scenario.slots.push(vec![Box::new(stepper)]);
        run(scenario, name, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I3,
            invariant: 3,
            run: |seed, oracle| run_shape(&I3_SHAPE, I3, seed, oracle),
        },
        Case {
            name: I6_CRASH,
            invariant: 6,
            run: |seed, oracle| run_shape(&I6_CRASH_SHAPE, I6_CRASH, seed, oracle),
        },
        Case {
            name: I6_STALE,
            invariant: 6,
            run: |seed, oracle| run_shape(&I6_STALE_SHAPE, I6_STALE, seed, oracle),
        },
        Case {
            name: I6_BOUND,
            invariant: 6,
            run: bounded,
        },
        Case {
            name: I6_WORKER,
            invariant: 6,
            run: |seed, oracle| stepped(I6_WORKER, None, false, seed, oracle),
        },
        Case {
            name: I6_PAGED,
            invariant: 6,
            run: |seed, oracle| stepped(I6_PAGED, Some(SHORT_PAGE), false, seed, oracle),
        },
        Case {
            name: I6_TURN,
            invariant: 6,
            run: |seed, oracle| stepped(I6_TURN, None, true, seed, oracle),
        },
        Case {
            name: I11,
            invariant: 11,
            run: |seed, oracle| run_shape(&I11_SHAPE, I11, seed, oracle),
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{I6_BOUND, I6_BOUND_SHAPE, I6_CRASH_SHAPE, cases};
    use crate::plan_tasks::{RowPlan, TaskPlan};
    use crate::plan_waits::{KIND_PLAN, KIND_PLAN_DEADLINE};
    use crate::report::Oracle;

    #[test]
    fn the_bound_case_runs_a_plan_of_mixed_rows_on_two_to_three_slots_with_a_cancel_set_of_one() {
        let cases = cases();
        let case = cases.iter().find(|case| case.name == I6_BOUND);
        let case = case.expect("the case is listed");
        assert_eq!(I6_BOUND_SHAPE.profile, I6_CRASH_SHAPE.profile);
        let (mut slots, mut kinds) = (BTreeSet::new(), BTreeSet::new());
        for seed in 0..64 {
            let plan = TaskPlan::new(&I6_BOUND_SHAPE, I6_BOUND, seed);
            let cancelled = plan.tasks.iter().filter(|task| task.cancelled).count();
            assert_eq!(cancelled, 1, "seed {seed}");
            slots.insert(plan.slots);
            let rows = plan.tasks.iter().flat_map(|task| &task.rows);
            kinds.extend(rows.map(|row| matches!(row, RowPlan::Wait(_))));
            let report = (case.run)(seed, Oracle::Off);
            let records = report.trace.records().iter();
            let plans = records.filter(|d| (KIND_PLAN..=KIND_PLAN_DEADLINE).contains(&d.kind));
            let recorded: Vec<(u16, u64)> = plans.map(|d| (d.kind, d.value)).collect();
            assert_eq!(recorded, plan.decisions(), "seed {seed}");
        }
        assert_eq!(slots.into_iter().collect::<Vec<_>>(), [2, 3]);
        assert_eq!(kinds.into_iter().collect::<Vec<_>>(), [false, true]);
    }
}
