//! `Router` names the task an inbox event belongs to, or says that the event starts a new one.

use crate::port_error::PortError;
use crate::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, ScopeId,
    SourceId, SubjectId, TaskId, Timestamp,
};

/// Where an event goes: to an existing task, or to a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Task(TaskId),
    New,
}

pub trait Router: Send + Sync {
    /// `route` answers `Task` with the task that a key the router reads from the event leads to, and `New` for
    /// an event none of whose keys the router knows.
    fn route(&self, event: &Event) -> Result<Route, PortError>;
}

/// Holds no key, so every event routes to `New`.
#[derive(Debug, Default)]
pub struct InMemoryRouter;

impl Router for InMemoryRouter {
    fn route(&self, _event: &Event) -> Result<Route, PortError> {
        Ok(Route::New)
    }
}

/// The suite panics at the first broken rule. It routes an event whose subject, scope and delivery it mints from
/// `run`, so a caller passes a `run` whose keys the router has not seen.
pub fn conformance(router: &dyn Router, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let scope = ScopeId::mint(at, draw).expect(mint);
    let delivery = DeliveryId::new(
        SourceId::new("conformance").expect("a valid source"),
        DeliveryKey::new(&format!("router-{run:x}")).expect("a valid key"),
    );
    let mut event = Event::new(
        EventId::mint(at, draw).expect(mint),
        delivery,
        EventKind::new("conformance").expect("a valid label"),
        ContentHash::of(b""),
        scope,
        CompartmentId::of(scope),
        at,
    );
    event.subjects.push(SubjectId::mint(at, draw).expect(mint));
    for _ in 0..2 {
        assert_eq!(
            router.route(&event),
            Ok(Route::New),
            "an event with no known key routes to New, and the same way twice"
        );
    }
}
