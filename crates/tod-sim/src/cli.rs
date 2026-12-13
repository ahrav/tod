use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::predicates::ExpectedWork;
use tod_core::records::SourceId;

use crate::faults::Profile;
use crate::ports::Verb;
use crate::report::{Case, Failure};
use crate::roles::{Did, Role};
use crate::scenarios::Scenario;
use crate::slot::{Phase, SlotContext};
use crate::world::{Fixture, FixtureSource};

pub const NESTED_PANIC: Case = Case {
    name: "engine::tests::nested_panic_fixture",
    invariant: 0,
    run: |seed, oracle| crate::engine::run(nested_panic(), NESTED_PANIC.name, seed, oracle),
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
        fixture: Fixture {
            sources: vec![FixtureSource {
                source,
                stale_after_ms: 60_000,
            }],
            destinations: vec![],
            subjects: 1,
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
