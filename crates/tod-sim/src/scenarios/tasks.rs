//! The `tasks` scenario: two to three slots that loop the pump, host and run steps over one to four tasks.

use std::sync::Arc;

use crate::engine::run;
use crate::faults::Profile;
use crate::plan_tasks::{DESTINATIONS, Rows, Shape, TaskPlan, destination, source};
use crate::report::{Case, Oracle, Report};
use crate::roles::Role;
use crate::roles::intake::Pump;
use crate::roles::tasks::{Host, Run};
use crate::scenarios::Scenario;
use crate::world::{Fixture, FixtureSource};

/// The staleness bound of the fixture's source.
pub const STALE_AFTER_MS: u64 = 60_000;

pub const I2: &str = "sim::i2::one_action_one_write_across_workers";

/// Effect rows at two destinations, the pair of goal-serving tasks, a cancel set of one, receipts late and
/// twice, a request repeated with new bytes, and episodes 1, 3 and 4.
pub const I2_SHAPE: Shape = Shape {
    slots: (2, 3),
    tasks: (1, 2),
    rows: Rows::Effects,
    goal_pair: true,
    cancel: true,
    both: false,
    ahead: false,
    profile: Profile {
        episodes: &[1, 3, 4],
        drawn_crashes: true,
        all_words: false,
    },
};

/// The scenario of `plan`: each slot loops the pump, host and run steps over one source and two destinations.
#[must_use]
pub fn scenario(plan: &TaskPlan, profile: Profile) -> Scenario {
    let plan = Arc::new(plan.clone());
    let slot = |_| -> Vec<Box<dyn Role>> {
        let pump = Pump {
            batch: 1..=3,
            hold: Box::new(|_| false),
        };
        let (host, run) = (Host::new(Arc::clone(&plan)), Run::new(Arc::clone(&plan)));
        vec![Box::new(pump), Box::new(host), Box::new(run)]
    };
    let source = FixtureSource {
        source: source(),
        stale_after_ms: STALE_AFTER_MS,
    };
    Scenario {
        slots: (0..plan.slots).map(slot).collect(),
        fixture: Fixture {
            sources: vec![source],
            destinations: (0..DESTINATIONS.len()).map(destination).collect(),
            subjects: plan.findings,
        },
        arrivals: plan.arrivals(),
        expected: plan.expected.clone(),
        profile,
    }
}

/// Runs case `case` at `seed` over the plan that `shape` draws.
#[must_use]
pub fn run_shape(shape: &Shape, case: &'static str, seed: u64, oracle: Oracle) -> Report {
    let plan = TaskPlan::new(shape, case, seed);
    run(scenario(&plan, shape.profile), case, seed, oracle)
}

fn i2(seed: u64, oracle: Oracle) -> Report {
    run_shape(&I2_SHAPE, I2, seed, oracle)
}

/// The cases of the `tasks` scenario.
#[must_use]
pub fn cases() -> Vec<Case> {
    vec![Case {
        name: I2,
        invariant: 2,
        run: i2,
    }]
}
