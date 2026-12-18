use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::roles::strays::Stray;
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::I11_SHAPE;

pub const I1_STRAY: &str = "sim::i1::a_call_on_an_absent_or_another_task_s_record_is_refused";

pub const I1_STRAY_SHAPE: Shape = Shape {
    cancel: true,
    ..I11_SHAPE
};

fn strayed(seed: u64, oracle: Oracle) -> Report {
    captured(I1_STRAY, seed, || {
        let plan = TaskPlan::new(&I1_STRAY_SHAPE, I1_STRAY, seed);
        let mut scenario = scenario(&plan, &I1_STRAY_SHAPE);
        for slot in scenario.slots.iter_mut().take(plan.slots) {
            slot.push(Box::new(Stray::default()));
        }
        run(scenario, I1_STRAY, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I1_STRAY,
        invariant: 1,
        run: strayed,
    }]
}
