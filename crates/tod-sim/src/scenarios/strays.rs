use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::roles::knots::Knot;
use crate::roles::strays::Stray;
use crate::scenarios::Scenario;
use crate::scenarios::authority::LINKS;
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::{I3_SHAPE, I6_CRASH_SHAPE, I11_SHAPE};

pub const I3_CROSSED: &str = "sim::i3::a_completion_that_names_another_task_settles_no_wait";

pub const I3_PAGED: &str = "sim::i3::a_wait_finds_its_completion_behind_a_page_of_others";

pub const I3_PAGED_SHAPE: Shape = Shape {
    slots: (2, 2),
    tasks: (1, 1),
    ..I3_SHAPE
};

pub const CROWD: usize = tod_core::ports::record_store::PAGE_BOUND;

fn paged(seed: u64, oracle: Oracle) -> Report {
    captured(I3_PAGED, seed, || {
        let mut plan = TaskPlan::new(&I3_PAGED_SHAPE, I3_PAGED, seed);
        let crowd = plan.crowded().map(|id| (id, CROWD));
        let mut scenario = scenario(&plan, &I3_PAGED_SHAPE);
        scenario.fixture.crowd = crowd;
        run(scenario, I3_PAGED, seed, oracle)
    })
}

pub const I3_TWIN: &str = "sim::i3::a_wait_takes_the_first_of_two_completions";

fn twinned(seed: u64, oracle: Oracle) -> Report {
    captured(I3_TWIN, seed, || {
        let mut plan = TaskPlan::new(&I3_PAGED_SHAPE, I3_TWIN, seed);
        let twin = plan.crowded().map(TaskPlan::twin);
        let mut scenario = scenario(&plan, &I3_PAGED_SHAPE);
        scenario.arrivals.extend(twin);
        run(scenario, I3_TWIN, seed, oracle)
    })
}

pub const I4_KNOT: &str = "sim::i4::a_chain_tied_under_itself_blocks_a_send_and_a_finish";

fn knotted(seed: u64, oracle: Oracle) -> Report {
    captured(I4_KNOT, seed, || {
        let plan = TaskPlan::new(&I6_CRASH_SHAPE, I4_KNOT, seed);
        let mut scenario = scenario(&plan, &I6_CRASH_SHAPE);
        scenario.fixture.links = LINKS;
        scenario.slots.insert(0, vec![Box::new(Knot::default())]);
        run(scenario, I4_KNOT, seed, oracle)
    })
}

pub const I1_STRAY_SHAPE: Shape = Shape {
    cancel: true,
    ..I11_SHAPE
};

pub(crate) fn strayed(
    case: &'static str,
    edit: fn(&mut Scenario),
    seed: u64,
    oracle: Oracle,
) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(&I1_STRAY_SHAPE, case, seed);
        let mut scenario = scenario(&plan, &I1_STRAY_SHAPE);
        for slot in scenario.slots.iter_mut().take(plan.slots) {
            slot.push(Box::new(Stray::default()));
        }
        edit(&mut scenario);
        run(scenario, case, seed, oracle)
    })
}

fn crossed(seed: u64, oracle: Oracle) -> Report {
    captured(I3_CROSSED, seed, || {
        let plan = TaskPlan::new(&I1_STRAY_SHAPE, I3_CROSSED, seed);
        let mut scenario = scenario(&plan, &I1_STRAY_SHAPE);
        for slot in scenario.slots.iter_mut().take(plan.slots) {
            slot.push(Box::new(Stray::naming()));
        }
        scenario.arrivals.extend(plan.crossed());
        run(scenario, I3_CROSSED, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I3_CROSSED,
            invariant: 3,
            run: crossed,
        },
        Case {
            name: I3_PAGED,
            invariant: 3,
            run: paged,
        },
        Case {
            name: I3_TWIN,
            invariant: 3,
            run: twinned,
        },
        Case {
            name: I4_KNOT,
            invariant: 4,
            run: knotted,
        },
    ]
}
