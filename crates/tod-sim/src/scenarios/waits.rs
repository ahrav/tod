//! The wait rows of the `tasks` scenario.

use std::sync::Arc;

use tod_core::ports::record_store::PageLimit;
use tod_core::records::Cost;

use crate::engine::run;
use crate::faults::Profile;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::plan_waits::{Rows, Waits};
use crate::report::{Case, Oracle, Report};
use crate::roles::restarts::Restarts;
use crate::roles::worker::Stepper;
use crate::scenarios::Scenario;
use crate::scenarios::tasks::{captured, run_shape, scenario};
use crate::seed::{Stream, below, index, stream};

pub const I3: &str = "sim::i3::waits_settle_once_under_racing_settlers";
pub const I6_CRASH: &str = "sim::i6::two_workers_crash_one_other_finishes";
pub const I6_STALE: &str = "sim::i6::stale_holder_is_fenced_inside_a_verb";
pub const I6_BOUND: &str = "sim::i6::a_step_over_the_bound_is_refused_under_its_lease";
pub const I6_WORKER: &str = "sim::i6::a_worker_runs_the_plan_s_rows";
pub const I6_PAGED: &str = "sim::i6::a_worker_runs_the_plan_s_rows_by_pages_of_two";
pub const I6_RESTED: &str = "sim::i6::a_worker_runs_a_task_at_the_restart_bound_behind_its_rest";
pub const I6_PAID: &str = "sim::i6::a_worker_s_provider_calls_are_paid_for_what_they_cost";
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

const TWO: PageLimit = PageLimit::new(2).expect("the bound admits a page of 2");

fn worked(
    name: &'static str,
    seed: u64,
    oracle: Oracle,
    stepper: fn(Arc<TaskPlan>) -> Stepper,
) -> Report {
    captured(name, seed, || {
        let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, name, seed);
        plan.worker = true;
        run(staffed(plan, stepper), name, seed, oracle)
    })
}

fn staffed(plan: TaskPlan, stepper: fn(Arc<TaskPlan>) -> Stepper) -> Scenario {
    let mut scenario = scenario(&plan, &I6_CRASH_SHAPE);
    scenario.slots.push(vec![Box::new(stepper(Arc::new(plan)))]);
    scenario
}

/// A wide cap, and one under which each call fits alone and the second call does not fit behind the first bill.
pub(crate) const CAPS: [u64; 2] = [1_000_000_000, 400_000];

fn paying(seed: u64) -> TaskPlan {
    let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_PAID, seed);
    let cap = CAPS[index(below(&stream(I6_PAID, seed, Stream::Cap), 2))];
    (plan.worker, plan.calls) = (true, Some(Cost::from_billionths(cap)));
    plan
}

fn paid(seed: u64, oracle: Oracle) -> Report {
    captured(I6_PAID, seed, || {
        run(staffed(paying(seed), Stepper::new), I6_PAID, seed, oracle)
    })
}

fn rested(seed: u64, oracle: Oracle, stepper: fn(Arc<TaskPlan>) -> Stepper) -> Report {
    captured(I6_RESTED, seed, || {
        let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_RESTED, seed);
        plan.worker = true;
        let mut scenario = scenario(&plan, &I6_CRASH_SHAPE);
        let plan = Arc::new(plan);
        scenario.slots[0].push(Box::new(Restarts::new(Arc::clone(&plan))));
        scenario.slots.push(vec![Box::new(stepper(plan))]);
        run(scenario, I6_RESTED, seed, oracle)
    })
}

pub const I11_SHAPE: Shape = Shape {
    tasks: (2, 4),
    ..I6_CRASH_SHAPE
};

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
            run: |seed, oracle| worked(I6_WORKER, seed, oracle, Stepper::new),
        },
        Case {
            name: I6_PAGED,
            invariant: 6,
            run: |seed, oracle| worked(I6_PAGED, seed, oracle, |plan| Stepper::paged(plan, TWO)),
        },
        Case {
            name: I6_RESTED,
            invariant: 6,
            run: |seed, oracle| rested(seed, oracle, Stepper::new),
        },
        Case {
            name: I6_PAID,
            invariant: 6,
            run: paid,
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
    fn each_worker_case_steps_its_worker_at_its_own_page() {
        use super::{Arc, I6_PAGED, I6_WORKER, PageLimit, Stepper, worked};
        type Make = fn(Arc<TaskPlan>) -> Stepper;
        fn at<const ROWS: usize>(plan: Arc<TaskPlan>) -> Stepper {
            Stepper::paged(plan, PageLimit::new(ROWS).expect("a page of rows"))
        }
        let pages: [(_, Make, Make); 2] =
            [(I6_WORKER, at::<4>, at::<2>), (I6_PAGED, at::<2>, at::<4>)];
        for (name, own, other) in pages {
            let case = cases().into_iter().find(|case| case.name == name);
            let case = case.expect("a listed case");
            let listed = [0, 1, 2, 3, 4, 5, 6, 7].map(|seed| (case.run)(seed, Oracle::Off));
            let differs = |stepper| {
                let at = |seed| worked(name, seed, Oracle::Off, stepper).digest();
                let mut seeds = listed.iter().map(|report| (report.seed, report.digest()));
                seeds.find(|(seed, digest)| at(*seed) != *digest)
            };
            assert_eq!(differs(own), None, "{name}: a seed off its page");
            assert!(differs(other).is_some(), "{name}: a control");
        }
    }

    #[test]
    fn each_worker_case_records_the_plan_drawn_under_its_own_name() {
        use super::{I6_PAGED, I6_WORKER};
        use crate::plan_waits::KIND_PLAN_TASK;
        let wide = |value: usize| u64::try_from(value).expect("small");
        let drawn = |under, seed| {
            let plan = TaskPlan::new(&I6_CRASH_SHAPE, under, seed);
            let tasks = plan.tasks.iter().map(|task| {
                let finding = task.finding.map_or(0, |finding| wide(finding) + 1);
                (finding << 32) | (u64::from(task.cancelled) << 16) | wide(task.rows.len())
            });
            tasks.collect::<Vec<_>>()
        };
        for (name, other) in [(I6_WORKER, I6_PAGED), (I6_PAGED, I6_WORKER)] {
            let case = cases().into_iter().find(|case| case.name == name);
            let case = case.expect("a listed case");
            let mut differs = false;
            for seed in 0..8 {
                let report = (case.run)(seed, Oracle::Off);
                let records = report.trace.records().iter();
                let tasks = records.filter(|d| d.kind == KIND_PLAN_TASK);
                let recorded: Vec<u64> = tasks.map(|d| d.value).collect();
                assert_eq!(recorded, drawn(name, seed), "{name} seed {seed}");
                differs |= recorded != drawn(other, seed);
            }
            assert!(differs, "{name}: a control");
        }
    }

    #[test]
    fn the_paid_case_draws_its_cap_under_its_own_name_and_records_and_installs_it() {
        use super::{Cost, Stepper, paid, paying, staffed};
        use crate::engine::STORE_START;
        use crate::plan_waits::KIND_PLAN_CAP;
        use crate::world::World;
        use tod_core::ports::record_store::Record;
        use tod_core::records::Key;
        let drawn = (0..16).map(|seed| {
            let report = paid(seed, Oracle::Off);
            let records = report.trace.records().iter();
            let recorded = records.filter(|d| d.kind == KIND_PLAN_CAP).map(|d| d.value);
            let fixture = staffed(paying(seed), Stepper::new).fixture;
            let world = World::new(seed, STORE_START, fixture);
            let installed = world.caps().into_iter().flat_map(|(scope, cap)| {
                let stored = world.read(&Key::Scope(scope));
                let Some(Record::Scope(stored)) = stored else {
                    panic!("a stored scope");
                };
                [stored.budget.cap(), cap].map(Cost::billionths)
            });
            recorded.chain(installed).collect::<Vec<_>>()
        });
        let (wide, narrow) = (1_000_000_000, 400_000);
        let caps = (0..16).map(|seed| match seed {
            4 | 12..=15 => vec![narrow; 3],
            _ => vec![wide; 3],
        });
        assert_eq!(drawn.collect::<Vec<_>>(), caps.collect::<Vec<_>>());
    }

    #[test]
    fn the_rested_case_draws_its_plan_under_its_own_name_and_leaves_it_to_a_worker_at_a_page_of_4()
    {
        use super::{Arc, I6_RESTED, I6_WORKER, PageLimit, Stepper, rested};
        use crate::roles::intake::{BATCH, PUMP};
        use crate::roles::tasks::{KIND_BIND, KIND_ROLE_ORDER, KIND_RUN_ORDER};
        use crate::roles::waits::KIND_SETTLE;
        fn at<const ROWS: usize>(plan: Arc<TaskPlan>) -> Stepper {
            Stepper::paged(plan, PageLimit::new(ROWS).expect("a page of rows"))
        }
        let case = cases().into_iter().find(|case| case.name == I6_RESTED);
        let case = case.expect("a listed case");
        let (mut page_differs, mut name_differs) = (false, false);
        for seed in 0..8 {
            let listed = (case.run)(seed, Oracle::Off);
            let digest = |stepper| rested(seed, Oracle::Off, stepper).digest();
            assert_eq!(listed.digest(), digest(at::<4>), "seed {seed}");
            page_differs |= listed.digest() != digest(at::<2>);
            let records = listed.trace.records();
            let plans = |d: &&_| {
                let d: &crate::report::Decision = d;
                (KIND_PLAN..=KIND_PLAN_DEADLINE).contains(&d.kind)
            };
            let recorded: Vec<(u16, u64)> = records
                .iter()
                .filter(plans)
                .map(|d| (d.kind, d.value))
                .collect();
            let drawn = |under| TaskPlan::new(&I6_CRASH_SHAPE, under, seed).decisions();
            assert_eq!(recorded, drawn(I6_RESTED), "seed {seed}");
            name_differs |= recorded != drawn(I6_WORKER);
            let made = |kind| records.iter().any(|record| record.kind == kind);
            assert!(made(KIND_ROLE_ORDER), "seed {seed}: a plan's slot steps");
            let left = [PUMP, BATCH, KIND_BIND, KIND_SETTLE, KIND_RUN_ORDER];
            assert_eq!(left.map(made), [false; 5], "seed {seed}");
        }
        assert!(page_differs, "a control of the page");
        assert!(name_differs, "a control of the name");
    }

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
