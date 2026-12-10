//! `Router` names the task an inbox event's keys lead to, or answers that none of them leads to a task.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it. In M0's design the kernel's own verb
//! `bind`, over the record store, is the router, so the step that marks an event handled commits once (I1).

use crate::port_error::PortError;
use crate::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, ScopeId,
    SourceId, SubjectId, TaskId, Timestamp,
};

/// Where an event's keys lead: to an existing task, or to no task the router knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Task(TaskId),
    New,
}

pub trait Router: Send + Sync {
    /// `route` answers `Task` with the task an event names in its `task` field; for any other event, `Task`
    /// with the task that a key the router reads from the event leads to, and `New` where none of the keys it
    /// reads leads to a task. `New` records a miss and creates nothing.
    fn route(&self, event: &Event) -> Result<Route, PortError>;
}

/// Reads the event's `task` field alone: an event that names its task routes to it, and every other event routes
/// to `New`.
#[derive(Debug, Default)]
pub struct InMemoryRouter;

impl Router for InMemoryRouter {
    fn route(&self, event: &Event) -> Result<Route, PortError> {
        Ok(event.task.map_or(Route::New, Route::Task))
    }
}

/// The suite panics at the first broken rule. It routes an event whose every key (id, source, delivery key,
/// kind, payload hash, subject, scope and compartment) it mints from `run`, so a caller passes a `run` whose keys
/// the router has not seen. It then names a task minted from `run` on the same event.
pub fn conformance(router: &dyn Router, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let scope = ScopeId::mint(at, draw | 1).expect(mint);
    let label = format!("conformance-{run:x}");
    let delivery = DeliveryId::new(
        SourceId::new(&label).expect("a valid source"),
        DeliveryKey::new(&label).expect("a valid key"),
    );
    let mut event = Event::new(
        EventId::mint(at, draw | 2).expect(mint),
        delivery,
        EventKind::new(&label).expect("a valid label"),
        ContentHash::of(label.as_bytes()),
        scope,
        CompartmentId::of(scope),
        at,
    );
    event
        .subjects
        .push(SubjectId::mint(at, draw | 3).expect(mint));
    for _ in 0..2 {
        assert_eq!(
            router.route(&event),
            Ok(Route::New),
            "an event with no known key routes to New, and the same way twice"
        );
    }
    let task = TaskId::mint(at, draw | 4).expect(mint);
    event.task = Some(task);
    assert_eq!(
        router.route(&event),
        Ok(Route::Task(task)),
        "an event that names its task routes to that task"
    );
}
