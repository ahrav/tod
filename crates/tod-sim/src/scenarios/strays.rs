use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::roles::knots::Knot;
use crate::roles::strays::Stray;
use crate::scenarios::Scenario;
use crate::scenarios::authority::LINKS;
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::{I6_CRASH_SHAPE, I11_SHAPE};

pub const I1_STRAY: &str = "sim::i1::a_call_on_an_absent_or_another_task_s_record_is_refused";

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

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I1_STRAY,
            invariant: 1,
            run: |seed, oracle| strayed(I1_STRAY, |_| (), seed, oracle),
        },
        Case {
            name: I4_KNOT,
            invariant: 4,
            run: knotted,
        },
    ]
}
