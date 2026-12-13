//! The wait rows of the `tasks` scenario: the cases of invariants 3 and 6.

use crate::faults::Profile;
use crate::plan_tasks::{Rows, Shape};
use crate::report::{Case, Oracle, Report};
use crate::scenarios::tasks::run_shape;

pub const I3: &str = "sim::i3::waits_settle_once_under_racing_settlers";
pub const I6_CRASH: &str = "sim::i6::two_workers_crash_one_other_finishes";
pub const I6_STALE: &str = "sim::i6::stale_holder_is_fenced_inside_a_verb";

/// Wait rows with completions before, during and after registration and never, a repeated registration,
/// timeout attempts before and at deadlines, and slot clocks skewed.
pub const I3_SHAPE: Shape = Shape {
    slots: (2, 3),
    tasks: (1, 4),
    rows: Rows::Waits,
    goal_pair: false,
    cancel: false,
    both: false,
    ahead: false,
    profile: Profile {
        episodes: &[],
        drawn_crashes: true,
        all_words: false,
    },
};

/// Exactly two slots with mixed rows, up to three crashes with refill, and episode 3.
pub const I6_CRASH_SHAPE: Shape = Shape {
    slots: (2, 2),
    tasks: (1, 3),
    rows: Rows::Mixed,
    goal_pair: false,
    cancel: false,
    both: false,
    ahead: false,
    profile: Profile {
        episodes: &[3],
        drawn_crashes: true,
        all_words: false,
    },
};

/// Exactly two slots, one wait row and one effect row at least, every continuation ahead of its step, no drawn
/// crash, a cancel set of one, and episode 2.
pub const I6_STALE_SHAPE: Shape = Shape {
    slots: (2, 2),
    tasks: (2, 3),
    rows: Rows::Mixed,
    goal_pair: false,
    cancel: true,
    both: true,
    ahead: true,
    profile: Profile {
        episodes: &[2],
        drawn_crashes: false,
        all_words: false,
    },
};

fn i3(seed: u64, oracle: Oracle) -> Report {
    run_shape(&I3_SHAPE, I3, seed, oracle)
}

fn i6_crash(seed: u64, oracle: Oracle) -> Report {
    run_shape(&I6_CRASH_SHAPE, I6_CRASH, seed, oracle)
}

fn i6_stale(seed: u64, oracle: Oracle) -> Report {
    run_shape(&I6_STALE_SHAPE, I6_STALE, seed, oracle)
}

/// The cases of the wait rows.
#[must_use]
pub fn cases() -> Vec<Case> {
    let case = |name, invariant, run| Case {
        name,
        invariant,
        run,
    };
    vec![
        case(I3, 3, i3 as fn(u64, Oracle) -> Report),
        case(I6_CRASH, 6, i6_crash),
        case(I6_STALE, 6, i6_stale),
    ]
}
