//! An operator slot pauses, narrows and restores the fixture's scope rows while the slots of the `tasks`
//! scenario bind, dispatch and finish.

use tod_core::ports::record_store::TRANSACTION_BOUND;

use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::roles::operator::Operator;
use crate::roles::reviewer::Reviewer;
use crate::scenarios::tasks::{I2_SHAPE, captured, run_shape, scenario};
use crate::scenarios::waits::I6_CRASH_SHAPE;

pub const I4: &str = "sim::i4::a_bind_and_a_send_commit_under_the_stored_authority";

pub const I4_SHAPE: Shape = Shape {
    operator: true,
    ..I2_SHAPE
};

/// `LADDERS` counts the rungs of two ladders. With the source scope under the first ladder, the chain from
/// the source scope to `root` contains 58 scopes; extending that chain through all 6 rungs of the second
/// ladder brings the count to 64.
pub const LADDERS: [usize; 2] = [56, 6];

pub const I4_SPAN: &str = "sim::i4::a_size_refusal_rests_on_one_state_of_the_chain";

const _: () = assert!(I4_SHAPE.operator && !I4_SHAPE.probe);

fn laddered(
    case: &'static str,
    ladders: &[usize],
    operator: Operator,
    seed: u64,
    oracle: Oracle,
) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(&I4_SHAPE, case, seed);
        let mut scenario = scenario(&plan, &I4_SHAPE);
        scenario.fixture.ladders = ladders.to_vec();
        scenario.slots.pop();
        scenario.slots.insert(0, vec![Box::new(operator)]);
        run(scenario, case, seed, oracle)
    })
}

pub const I4_ROOM: &str =
    "sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for";

pub const LINKS_PAST_ROOM: usize = 32;

const _: () = assert!(2 * LINKS_PAST_ROOM + 2 > TRANSACTION_BOUND);

pub const I4_ONE_TASK_SHAPE: Shape = Shape {
    tasks: (1, 1),
    ..I6_CRASH_SHAPE
};

fn judged(case: &'static str, links: usize, seed: u64, oracle: Oracle) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(&I4_ONE_TASK_SHAPE, case, seed);
        let mut scenario = scenario(&plan, &I4_ONE_TASK_SHAPE);
        scenario.fixture.links = links;
        scenario
            .slots
            .insert(0, vec![Box::new(Reviewer::default())]);
        run(scenario, case, seed, oracle)
    })
}

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I4,
            invariant: 4,
            run: |seed, oracle| run_shape(&I4_SHAPE, I4, seed, oracle),
        },
        Case {
            name: I4_SPAN,
            invariant: 4,
            run: |seed, oracle| laddered(I4_SPAN, &LADDERS, Operator::on_span(), seed, oracle),
        },
        Case {
            name: I4_ROOM,
            invariant: 4,
            run: |seed, oracle| judged(I4_ROOM, LINKS_PAST_ROOM, seed, oracle),
        },
    ]
}
