use crate::engine::run;
use crate::plan_tasks::TaskPlan;
use crate::report::{Case, Oracle, Report};
use crate::scenarios::tasks::{I2_SHAPE, captured, scenario};

pub const I1_REPEAT: &str = "sim::i1::a_repeat_beside_binders_stores_no_second_event";

fn repeated(seed: u64, oracle: Oracle) -> Report {
    captured(I1_REPEAT, seed, || {
        let plan = TaskPlan::new(&I2_SHAPE, I1_REPEAT, seed);
        let mut scenario = scenario(&plan, &I2_SHAPE);
        scenario.arrivals.extend(plan.repeats());
        run(scenario, I1_REPEAT, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I1_REPEAT,
        invariant: 1,
        run: repeated,
    }]
}
