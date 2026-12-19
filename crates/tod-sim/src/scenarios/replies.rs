use crate::engine::run;
use crate::plan_tasks::{RowPlan, Shape, TaskPlan, expected};
use crate::plan_waits::{Class, WaitRow, correlation};
use crate::report::{Case, Oracle, Report};
use crate::scenarios::tasks::{captured, scenario};
use crate::scenarios::waits::I3_SHAPE;

pub const I6_REPLY: &str = "sim::i6::a_task_parked_beside_a_settled_wait_runs_again";

pub const I6_REPLY_SHAPE: Shape = Shape {
    tasks: (1, 2),
    ..I3_SHAPE
};

fn replied(seed: u64, oracle: Oracle) -> Report {
    captured(I6_REPLY, seed, || {
        let mut plan = TaskPlan::new(&I6_REPLY_SHAPE, I6_REPLY, seed);
        for (at, task) in plan.tasks.iter_mut().enumerate() {
            let RowPlan::Wait(first) = task.rows[0] else {
                panic!("a shape of wait rows");
            };
            let reply = WaitRow {
                correlation: correlation(at, 1),
                class: Class::Reply,
                deadline_ms: u64::MAX,
                ahead: false,
            };
            let last = WaitRow {
                correlation: correlation(at, 2),
                class: Class::Late,
                ..first
            };
            task.rows = [first, reply, last].map(RowPlan::Wait).to_vec();
        }
        plan.expected = expected(&plan.tasks);
        run(scenario(&plan, &I6_REPLY_SHAPE), I6_REPLY, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I6_REPLY,
        invariant: 6,
        run: replied,
    }]
}
