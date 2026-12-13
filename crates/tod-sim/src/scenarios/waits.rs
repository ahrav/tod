//! The wait rows of the `tasks` scenario.

use crate::faults::Profile;
use crate::plan_tasks::Shape;
use crate::plan_waits::{Rows, Waits};
use crate::report::{Case, Oracle, Report};
use crate::scenarios::tasks::run_shape;

pub const I3: &str = "sim::i3::waits_settle_once_under_racing_settlers";
pub const I6_CRASH: &str = "sim::i6::two_workers_crash_one_other_finishes";
pub const I6_STALE: &str = "sim::i6::stale_holder_is_fenced_inside_a_verb";

pub const I3_SHAPE: Shape = Shape {
    slots: (2, 3),
    tasks: (1, 4),
    goal_pair: false,
    cancel: false,
    probe: false,
    waits: Waits {
        rows: Rows::Waits,
        ahead: false,
        early_first: false,
    },
    profile: Profile {
        episodes: &[],
        drawn_crashes: true,
        all_words: false,
    },
};

pub const I6_CRASH_SHAPE: Shape = Shape {
    slots: (2, 2),
    tasks: (1, 4),
    goal_pair: false,
    cancel: false,
    probe: false,
    waits: Waits {
        rows: Rows::Mixed,
        ahead: false,
        early_first: false,
    },
    profile: Profile {
        episodes: &[3],
        drawn_crashes: true,
        all_words: false,
    },
};

pub const I6_STALE_SHAPE: Shape = Shape {
    slots: (2, 2),
    tasks: (1, 4),
    goal_pair: false,
    cancel: true,
    probe: false,
    waits: Waits {
        rows: Rows::Mixed,
        ahead: true,
        early_first: false,
    },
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

#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I3,
            invariant: 3,
            run: i3,
        },
        Case {
            name: I6_CRASH,
            invariant: 6,
            run: i6_crash,
        },
        Case {
            name: I6_STALE,
            invariant: 6,
            run: i6_stale,
        },
    ]
}
