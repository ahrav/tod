//! The scenarios a case runs.

pub mod authority;
pub mod bound;
pub mod burst;
pub mod early;
pub mod refusals;
pub mod repeats;
pub mod replies;
pub mod strays;
pub mod tasks;
pub mod waits;

use tod_core::ports::intake::Arrival;
use tod_core::predicates::ExpectedWork;
use tod_core::records::CorrelationId;

use crate::faults::Profile;
use crate::ports::Verb;
use crate::roles::Role;
use crate::slot::Mark;
use crate::world::{Fixture, World};

pub struct View<'a> {
    pub world: &'a World,
    /// The count of the scenario's arrivals that the engine has pushed.
    pub pushed: usize,
    pub in_flight: &'a [Mark],
}

impl View<'_> {
    pub(crate) fn registering(&self, id: CorrelationId) -> bool {
        self.in_flight.iter().any(|mark| match &mark.verb {
            Verb::RegisterWait(at) => *at == id,
            Verb::CommitStep { waits, .. } => waits.contains(&id),
            _ => false,
        })
    }
}

pub type Read<T> = Box<dyn Fn(&View<'_>) -> T + Send>;

pub struct Push {
    /// The fixture ordinal of the source it goes to.
    pub source: usize,
    pub ready: Read<bool>,
    pub content: Read<Arrival>,
}

pub struct Scenario {
    pub slots: Vec<Vec<Box<dyn Role>>>,
    /// The workload plan's decisions, each a trace kind and its value, which the engine records as decisions of
    /// the whole run ahead of the first fill.
    pub decisions: Vec<(u16, u64)>,
    pub fixture: Fixture,
    pub arrivals: Vec<Push>,
    pub expected: ExpectedWork,
    pub profile: Profile,
}
