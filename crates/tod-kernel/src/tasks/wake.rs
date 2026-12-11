use tod_core::ports::record_store::IndexEntry;
use tod_core::records::{
    CompartmentId, Event, EventId, Key, Operation, OperationState, Task, TaskId, Wait, WaitState,
};
use tod_core::verbs::WakeContext;

use crate::{DenialKind, Kernel, KernelError};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

fn pending_id(
    event: &Event,
    granted: CompartmentId,
    readable: impl FnOnce(CompartmentId) -> bool,
) -> Result<EventId, KernelError> {
    if event.compartment == granted || readable(event.compartment) {
        Ok(event.id)
    } else {
        Err(DENIED)
    }
}

/// `wake_context` orders operations by state (`Unknown`, `Dispatched`, `Intended`, `Failed`, `Confirmed`), then
/// by `id`.
const fn rank(state: OperationState) -> u8 {
    match state {
        OperationState::Unknown => 0,
        OperationState::Dispatched => 1,
        OperationState::Intended => 2,
        OperationState::Failed => 3,
        OperationState::Confirmed => 4,
    }
}

impl Kernel {
    /// The task must exist and its scope chain must resolve. Every scope must grant read access to the
    /// compartments of the task and its pending events.
    pub fn wake_context(&self, task: TaskId) -> Result<WakeContext, KernelError> {
        let (task, _) = self.load::<Task>(&Key::Task(task))?.ok_or(DENIED)?;
        let mut rows = Vec::new();
        let chain = self.scope_chain(task.scope, &mut rows)?.ok_or(DENIED)?;
        let readable = |compartment| {
            chain
                .iter()
                .all(|(scope, _)| scope.authority.can_read(compartment))
        };
        if !readable(task.compartment) {
            return Err(DENIED);
        }
        let mut operations: Vec<Operation> =
            self.holding_as(&IndexEntry::OperationTask(task.id), |(row, _)| Ok(row))?;
        operations.sort_unstable_by_key(|operation| (rank(operation.state), operation.id));
        let mut waits: Vec<Wait> =
            self.holding_as(&IndexEntry::WaitTask(task.id), |(row, _)| Ok(row))?;
        waits.sort_unstable_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
        let pending_events = self.holding_as(
            &IndexEntry::PendingEventTask(task.id),
            |(event, _): (Event, u64)| pending_id(&event, task.compartment, readable),
        )?;
        let goal_versions = chain
            .into_iter()
            .map(|(scope, _)| scope.goal_version)
            .collect();
        if !self.unchanged(&rows)? {
            return Err(KernelError::Contended);
        }
        Ok(WakeContext::new(
            task,
            goal_versions,
            operations,
            waits,
            pending_events,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tod_core::records::{
        ContentHash, DeliveryId, DeliveryKey, EventKind, ScopeId, SourceId, Timestamp,
    };

    #[test]
    fn pending_projection_requires_a_grant_for_another_compartment() {
        let at = Timestamp::from_millis(1);
        let scope = ScopeId::mint(at, 1).unwrap();
        let own = CompartmentId::of(scope);
        let other = CompartmentId::of(ScopeId::mint(at, 2).unwrap());
        let id = EventId::mint(at, 3).unwrap();
        let event = Event::new(
            id,
            DeliveryId::new(
                SourceId::new("source").unwrap(),
                DeliveryKey::new("event").unwrap(),
            ),
            EventKind::new("ready").unwrap(),
            ContentHash::of(b""),
            scope,
            other,
            at,
        );
        assert_eq!(pending_id(&event, own, |_| false), Err(DENIED));
        assert_eq!(pending_id(&event, own, |c| c == other), Ok(id));
        assert_eq!(
            pending_id(&event, other, |_| panic!("already checked")),
            Ok(id)
        );
    }
}
