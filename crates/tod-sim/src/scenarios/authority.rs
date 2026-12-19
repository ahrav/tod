use tod_core::ports::record_store::PAGE_BOUND;

use crate::engine::run;
use crate::plan_tasks::{Shape, TaskPlan};
use crate::report::{Case, Oracle, Report};
use crate::roles::operator::Operator;
use crate::roles::reviewer::{Pair, Reviewer};
use crate::scenarios::tasks::{I2_SHAPE, captured, run_shape, scenario};
use crate::scenarios::waits::I6_CRASH_SHAPE;

pub const I4: &str = "sim::i4::a_bind_and_a_send_commit_under_the_stored_authority";

pub const I4_SHAPE: Shape = Shape {
    operator: true,
    ..I2_SHAPE
};

pub const LADDERS: [usize; 2] = [56, 6];

pub const I4_SPAN: &str = "sim::i4::a_size_refusal_rests_on_one_state_of_the_chain";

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
        // The operator holds the first slot, so the liveness phase restores a hung row ahead of every other
        // slot's step and plans no walk of a ladder.
        scenario.slots.pop();
        scenario.slots.insert(0, vec![Box::new(operator)]);
        run(scenario, case, seed, oracle)
    })
}

pub const I4_ROOM: &str =
    "sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for";

pub const LINKS: usize = 2;

pub const LINKS_PAST_ROOM: usize = 32;

pub const I4_LINKS: &str =
    "sim::i4::a_finish_counts_one_blob_and_one_verified_result_for_each_link";

pub const FILLER: usize = PAGE_BOUND - LINKS;

pub const I4_SWING: &str = "sim::i4::a_finish_beside_two_results_disputed_in_turn";

pub const SWAY: u32 = 16;

pub const I4_ONE_TASK_SHAPE: Shape = Shape {
    tasks: (1, 1),
    ..I6_CRASH_SHAPE
};

pub const I4_NONE_ORIGIN: &str =
    "sim::i4::a_finish_that_counts_no_link_beside_two_owner_links_in_turn";

pub const I4_NONE_KIND: &str =
    "sim::i4::a_finish_that_counts_no_link_beside_two_judges_links_in_turn";

fn swayed(case: &'static str, pair: Pair, seed: u64, oracle: Oracle) -> Report {
    let reviewer = Reviewer::swaying(pair, SWAY);
    let links = (0, PAGE_BOUND);
    judged(case, &I4_ONE_TASK_SHAPE, links, reviewer, seed, oracle)
}

fn judged(
    case: &'static str,
    shape: &Shape,
    links: (usize, usize),
    reviewer: Reviewer,
    seed: u64,
    oracle: Oracle,
) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(shape, case, seed);
        let mut scenario = scenario(&plan, shape);
        (scenario.fixture.links, scenario.fixture.filler) = links;
        scenario.slots.insert(0, vec![Box::new(reviewer)]);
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
            run: |seed, oracle| {
                let links = (LINKS_PAST_ROOM, 0);
                let reviewer = Reviewer::default();
                judged(I4_ROOM, &I4_ONE_TASK_SHAPE, links, reviewer, seed, oracle)
            },
        },
        Case {
            name: I4_LINKS,
            invariant: 4,
            run: |seed, oracle| {
                let reviewer = Reviewer::on_links();
                judged(
                    I4_LINKS,
                    &I6_CRASH_SHAPE,
                    (LINKS, 0),
                    reviewer,
                    seed,
                    oracle,
                )
            },
        },
        Case {
            name: I4_SWING,
            invariant: 4,
            run: |seed, oracle| {
                let reviewer = Reviewer::swinging(SWAY);
                let links = (LINKS, FILLER);
                judged(I4_SWING, &I4_ONE_TASK_SHAPE, links, reviewer, seed, oracle)
            },
        },
        Case {
            name: I4_NONE_ORIGIN,
            invariant: 4,
            run: |seed, oracle| swayed(I4_NONE_ORIGIN, Pair::Origin, seed, oracle),
        },
        Case {
            name: I4_NONE_KIND,
            invariant: 4,
            run: |seed, oracle| swayed(I4_NONE_KIND, Pair::Kind, seed, oracle),
        },
    ]
}
