//! The scenarios a case runs.

pub mod burst;
pub mod tasks;
pub mod waits;

use tod_core::ports::intake::Arrival;
use tod_core::predicates::ExpectedWork;

use crate::faults::Profile;
use crate::roles::Role;
use crate::slot::Mark;
use crate::world::{Fixture, World};

pub struct View<'a> {
    pub world: &'a World,
    /// The count of the scenario's arrivals that the engine has pushed.
    pub pushed: usize,
    pub in_flight: &'a [Mark],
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
