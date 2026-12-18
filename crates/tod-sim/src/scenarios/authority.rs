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

pub const I4_LADDER: &str = "sim::i4::a_walk_across_two_moved_rows_plans_again";

/// The lengths of the two ladders of `I4_LADDER`. The source's scope under the first ladder is a chain of
/// 58 scopes, which a bind, a mark and a finish hold with room. A walk that reads the source's scope under
/// the first ladder and then, after the two moves of the operator, the first ladder's last rung under the
/// second reads 64 scopes, more than any one state of the store held and more than a transaction holds.
pub const LADDERS: [usize; 2] = [56, 6];

pub const I4_DENIAL: &str = "sim::i4::a_denied_send_rests_on_one_state_of_the_authority";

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

pub const I4_RESULTS: &str = "sim::i4::a_finish_commits_under_the_stored_results_and_read_grants";

pub const I4_ROOM: &str =
    "sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for";

pub const LINKS: usize = 2;

pub const LINKS_PAST_ROOM: usize = 32;

pub const I4_LINKS: &str =
    "sim::i4::a_finish_counts_one_blob_and_one_verified_result_for_each_link";

pub const I4_PAGE: &str = "sim::i4::a_finish_walks_a_page_of_links_and_of_results_twice";

/// `I4_PAGE` pairs `FILLER` with `LINKS` to exercise full-page reads of links and results.
pub const FILLER: usize = PAGE_BOUND - LINKS;

pub const I4_SWING: &str = "sim::i4::a_finish_beside_two_results_disputed_in_turn";

pub const SWAY: u32 = 16;

pub const I4_ORIGIN: &str = "sim::i4::a_finish_beside_two_owner_links_in_turn";

pub const I4_KIND: &str = "sim::i4::a_finish_beside_two_judges_links_in_turn";

pub const I4_NONE_ORIGIN: &str =
    "sim::i4::a_finish_that_counts_no_link_beside_two_owner_links_in_turn";

pub const I4_NONE_KIND: &str =
    "sim::i4::a_finish_that_counts_no_link_beside_two_judges_links_in_turn";

fn swayed(case: &'static str, links: usize, pair: Pair, seed: u64, oracle: Oracle) -> Report {
    let reviewer = Reviewer::swaying(pair, SWAY);
    judged(case, (links, PAGE_BOUND - links), reviewer, seed, oracle)
}

fn judged(
    case: &'static str,
    links: (usize, usize),
    reviewer: Reviewer,
    seed: u64,
    oracle: Oracle,
) -> Report {
    captured(case, seed, || {
        let plan = TaskPlan::new(&I6_CRASH_SHAPE, case, seed);
        let mut scenario = scenario(&plan, &I6_CRASH_SHAPE);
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
            name: I4_LADDER,
            invariant: 4,
            run: |seed, oracle| laddered(I4_LADDER, &LADDERS, Operator::on_ladders(), seed, oracle),
        },
        Case {
            name: I4_DENIAL,
            invariant: 4,
            run: |seed, oracle| laddered(I4_DENIAL, &[1], Operator::on_detour(), seed, oracle),
        },
        Case {
            name: I4_SPAN,
            invariant: 4,
            run: |seed, oracle| laddered(I4_SPAN, &LADDERS, Operator::on_span(), seed, oracle),
        },
        Case {
            name: I4_RESULTS,
            invariant: 4,
            run: |seed, oracle| judged(I4_RESULTS, (LINKS, 0), Reviewer::default(), seed, oracle),
        },
        Case {
            name: I4_ROOM,
            invariant: 4,
            run: |seed, oracle| {
                judged(
                    I4_ROOM,
                    (LINKS_PAST_ROOM, 0),
                    Reviewer::default(),
                    seed,
                    oracle,
                )
            },
        },
        Case {
            name: I4_LINKS,
            invariant: 4,
            run: |seed, oracle| judged(I4_LINKS, (LINKS, 0), Reviewer::on_links(), seed, oracle),
        },
        Case {
            name: I4_PAGE,
            invariant: 4,
            run: |seed, oracle| {
                judged(I4_PAGE, (LINKS, FILLER), Reviewer::on_links(), seed, oracle)
            },
        },
        Case {
            name: I4_SWING,
            invariant: 4,
            run: |seed, oracle| {
                let reviewer = Reviewer::swinging(SWAY);
                judged(I4_SWING, (LINKS, FILLER), reviewer, seed, oracle)
            },
        },
        Case {
            name: I4_ORIGIN,
            invariant: 4,
            run: |seed, oracle| swayed(I4_ORIGIN, LINKS, Pair::Origin, seed, oracle),
        },
        Case {
            name: I4_KIND,
            invariant: 4,
            run: |seed, oracle| swayed(I4_KIND, LINKS, Pair::Kind, seed, oracle),
        },
        Case {
            name: I4_NONE_ORIGIN,
            invariant: 4,
            run: |seed, oracle| swayed(I4_NONE_ORIGIN, 0, Pair::Origin, seed, oracle),
        },
        Case {
            name: I4_NONE_KIND,
            invariant: 4,
            run: |seed, oracle| swayed(I4_NONE_KIND, 0, Pair::Kind, seed, oracle),
        },
    ]
}
