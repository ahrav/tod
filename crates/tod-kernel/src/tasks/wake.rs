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
    /// `Denied(Read)` answers an absent task, an unresolved scope chain, and a chain with a scope whose read set
    /// lacks the task's compartment.
    pub fn wake_context(&self, task: TaskId) -> Result<WakeContext, KernelError> {
        let (task, _) = self.load::<Task>(&Key::Task(task))?.ok_or(DENIED)?;
        let chain = self
            .scope_chain(task.scope, &mut Vec::new())?
            .ok_or(DENIED)?;
        if !chain
            .iter()
            .all(|(scope, _)| scope.authority.can_read(task.compartment))
        {
            return Err(DENIED);
        }
        let goal_versions = chain.iter().map(|(scope, _)| scope.goal_version).collect();
        let mut operations: Vec<Operation> = self
            .records_holding::<Operation>(&IndexEntry::OperationTask(task.id))?
            .into_iter()
            .map(|(operation, _)| operation)
            .collect();
        operations.sort_by_key(|operation| (rank(operation.state), operation.id));
        let mut waits: Vec<Wait> = self
            .records_holding::<Wait>(&IndexEntry::WaitTask(task.id))?
            .into_iter()
            .map(|(wait, _)| wait)
            .collect();
        waits.sort_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
        let pending_events = self
            .records_holding::<Event>(&IndexEntry::PendingEventTask(task.id))?
            .into_iter()
            .map(|(event, _)| event.id)
            .collect();
        Ok(WakeContext::new(
            task,
            goal_versions,
            operations,
            waits,
            pending_events,
        ))
    }
}
