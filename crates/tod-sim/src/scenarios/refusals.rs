use crate::engine::run;
use crate::plan_tasks::TaskPlan;
use crate::report::{Case, Oracle, Report};
use crate::roles::refusals::Refuser;
use crate::scenarios::tasks::{I2_SHAPE, captured, scenario};

pub const I2_REFUSED: &str = "sim::i2::a_refused_send_is_final_only_under_its_own_mark";

pub fn refused(case: &'static str, every: bool, seed: u64, oracle: Oracle) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(&I2_SHAPE, case, seed);
        let mut scenario = scenario(&plan, &I2_SHAPE);
        let refuser = Refuser::new(plan.expected.clone(), every);
        scenario.slots.push(vec![Box::new(refuser)]);
        run(scenario, case, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I2_REFUSED,
        invariant: 2,
        run: |seed, oracle| refused(I2_REFUSED, false, seed, oracle),
    }]
}
