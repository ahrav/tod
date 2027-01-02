//! Slot 1 panics during slot 0's `intake` call, so the panic unwinds through a nested step.
//! `src/engine/tests.rs` includes this file by path for the unit test `engine::tests::nested_panic_fixture`,
//! and `tests/replay.rs` includes it to run the case through `cli::run` in process.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::predicates::ExpectedWork;
use tod_core::records::{Cost, SourceId};
use tod_sim::faults::Profile;
use tod_sim::ports::Verb;
use tod_sim::report::{Case, Failure};
use tod_sim::roles::{Did, Role};
use tod_sim::scenarios::Scenario;
use tod_sim::slot::{Phase, SlotContext};
use tod_sim::world::{Fixture, FixtureSource};

pub(crate) const NESTED_PANIC: Case = Case {
    name: "engine::tests::nested_panic_fixture",
    invariant: 0,
    run: |seed, oracle| tod_sim::report::Report {
        replay: tod_sim::report::Replay::IgnoredTest,
        ..tod_sim::engine::run(nested_panic(), NESTED_PANIC.name, seed, oracle)
    },
};

enum PanicRole {
    Poll(SourceId, Arc<AtomicBool>),
    Observe(Arc<AtomicBool>),
}

impl Role for PanicRole {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        match self {
            Self::Poll(..) if ctx.phase() == Phase::Liveness => Ok(Did::Idle),
            Self::Poll(source, inside) => {
                inside.store(true, Ordering::Relaxed);
                let result = ctx.call(Verb::Intake(source.clone()), None, |kernel| {
                    kernel.intake(source, 1)
                });
                inside.store(false, Ordering::Relaxed);
                Ok(if result.is_ok() {
                    Did::Acted
                } else {
                    Did::Idle
                })
            }
            Self::Observe(inside) => {
                if inside.load(Ordering::Relaxed) {
                    std::panic::panic_any(String::from("the nested step's own panic"));
                }
                Ok(Did::Idle)
            }
        }
    }
}

pub(crate) fn nested_panic() -> Scenario {
    let source = SourceId::new("alpha").expect("a valid source");
    let inside = Arc::new(AtomicBool::new(false));
    Scenario {
        slots: vec![
            vec![Box::new(PanicRole::Poll(source.clone(), inside.clone()))],
            vec![Box::new(PanicRole::Observe(inside))],
        ],
        decisions: Vec::new(),
        fixture: Fixture {
            sources: vec![FixtureSource {
                source,
                stale_after_ms: 60_000,
                cap: Cost::from_billionths(0),
            }],
            destinations: vec![],
            subjects: 1,
            ladders: Vec::new(),
            links: 0,
        },
        arrivals: vec![],
        expected: ExpectedWork::new(vec![]),
        profile: Profile {
            episodes: &[],
            drawn_crashes: true,
            all_words: false,
        },
    }
}
