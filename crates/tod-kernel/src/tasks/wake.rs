use tod_core::ports::record_store::IndexEntry;
use tod_core::records::{Event, Key, Operation, OperationState, Task, TaskId, Wait, WaitState};
use tod_core::verbs::WakeContext;

use crate::{DenialKind, Kernel, KernelError};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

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
    pub fn wake_context(&self, task: TaskId) -> Result<WakeContext, KernelError> {
        self.wake_context_with_event_check(task)
            .map(|(wake, _)| wake)
    }

    /// The flag records whether any pending event came from outside the task's compartment.
    pub(crate) fn wake_context_with_event_check(
        &self,
        task: TaskId,
    ) -> Result<(WakeContext, bool), KernelError> {
        let key = Key::Task(task);
        let (task, version) = self.load::<Task>(&key)?.ok_or(DENIED)?;
        let mut rows = vec![(key, Some(version))];
        let chain = self.scope_chain(task.scope, &mut rows)?.ok_or(DENIED)?;
        if !chain
            .iter()
            .all(|(scope, _)| scope.authority.can_read(task.compartment))
        {
            return Err(DENIED);
        }
        let mut operations: Vec<Operation> =
            self.holding_as(&IndexEntry::OperationTask(task.id), |(row, _)| row)?;
        operations.sort_unstable_by_key(|operation| (rank(operation.state), operation.id));
        let mut waits: Vec<Wait> =
            self.holding_as(&IndexEntry::WaitTask(task.id), |(row, _)| row)?;
        waits.sort_unstable_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
        let mut foreign_event = false;
        let pending_events = self.holding_as(
            &IndexEntry::PendingEventTask(task.id),
            |(event, _): (Event, u64)| {
                foreign_event |= event.compartment != task.compartment;
                event.id
            },
        )?;
        let goal_versions = chain
            .into_iter()
            .map(|(scope, _)| scope.goal_version)
            .collect();
        if !self.unchanged(&rows)? {
            return Err(KernelError::Contended);
        }
        Ok((
            WakeContext::new(task, goal_versions, operations, waits, pending_events),
            foreign_event,
        ))
    }
}
