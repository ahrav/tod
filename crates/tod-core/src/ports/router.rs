//! `Router` names the task an inbox event's keys lead to, or answers that none of them leads to a task.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it. In M0's design the kernel's own verb
//! `bind`, over the record store, is the router, so the step that marks an event handled commits once (I1).

use crate::port_error::PortError;
use crate::records::{CorrelationId, Event, TaskId};

/// A routing result: `Task` carries the task the event names or one of its keys leads to, with no claim that a
/// store holds that task; `New` reports that the router found no task for the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Task(TaskId),
    New,
}

pub trait Router: Send + Sync {
    /// `route` answers `Task` with the task an event names in its `task` field, whatever else the event
    /// carries; for any other event, `Task` with the task that a key the router reads from the event leads to,
    /// and `New` where none of the keys it reads leads to a task. `New` reports a miss and creates nothing.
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

/// The suite panics at the first broken rule. `unbound` is an event that names no task and none of whose keys
/// leads the router to a task, by the router's own rules; `task` and `correlation` are values the suite sets on
/// a copy of it. Where the router reads correlation ids, the caller passes a `correlation` that leads to a task
/// other than `task`, so that the last probe shows the named task winning; for a router that reads none, any id
/// serves. The suite only reads, and it compares the replies of `route` alone. It leaves unchecked an event
/// that names no task and carries a key that leads to one, that a `New` reply creates nothing, and the named
/// task's precedence over keys other than the correlation id.
pub fn conformance(router: &dyn Router, unbound: &Event, task: TaskId, correlation: CorrelationId) {
    assert_eq!(
        unbound.task, None,
        "the caller's unbound event names no task"
    );
    for _ in 0..2 {
        assert_eq!(
            router.route(unbound),
            Ok(Route::New),
            "an event with no known key routes to New, and the same way twice"
        );
    }
    let mut bound = unbound.clone();
    bound.task = Some(task);
    assert_eq!(
        router.route(&bound),
        Ok(Route::Task(task)),
        "an event that names its task routes to that task"
    );
    bound.correlation_id = Some(correlation);
    assert_eq!(
        router.route(&bound),
        Ok(Route::Task(task)),
        "the task an event names wins over its correlation id"
    );
}
