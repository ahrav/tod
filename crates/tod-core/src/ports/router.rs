//! `Router` names the task an inbox event belongs to, or says that the event starts a new one.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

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
    /// `route` answers `Task` with the task that the event's key leads to, and `New` for an event whose key the
    /// router does not know.
    fn route(&self, event: &Event) -> Result<Route, PortError>;
}

/// Routes an event by its subjects: to the task assigned to the first of them that has one, else `New`.
#[derive(Debug, Default)]
pub struct InMemoryRouter {
    tasks: Mutex<BTreeMap<SubjectId, TaskId>>,
}

impl InMemoryRouter {
    /// `assign` routes each later event that names `subject` to `task`, replacing an earlier assignment.
    pub fn assign(&self, subject: SubjectId, task: TaskId) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.insert(subject, task);
    }
}

impl Router for InMemoryRouter {
    fn route(&self, event: &Event) -> Result<Route, PortError> {
        let tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        let task = event.subjects.iter().find_map(|subject| tasks.get(subject));
        Ok(task.map_or(Route::New, |task| Route::Task(*task)))
    }
}

/// The suite panics at the first broken rule. It routes an event whose subject, scope and delivery it mints from
/// `run`, so a caller passes a `run` whose keys the router has not seen.
pub fn conformance(router: &dyn Router, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let scope = ScopeId::mint(at, draw).expect("time 0 lies inside the id range");
    let delivery = DeliveryId::new(
        SourceId::new("conformance").expect("a valid source"),
        DeliveryKey::new(&format!("router-{run:x}")).expect("a valid key"),
    );
    let mut event = Event::new(
        EventId::mint(at, draw).expect("time 0 lies inside the id range"),
        delivery,
        EventKind::new("conformance").expect("a valid label"),
        ContentHash::of(b""),
        scope,
        CompartmentId::of(scope),
        at,
    );
    event
        .subjects
        .push(SubjectId::mint(at, draw).expect("time 0 lies inside the id range"));
    for _ in 0..2 {
        assert_eq!(
            router.route(&event),
            Ok(Route::New),
            "an event with no known key routes to New, and the same way twice"
        );
    }
}
