use tod_core::ports::record_store::IndexEntry;
use tod_core::records::{
    Event, Key, Operation, OperationState, Scope, Task, TaskId, Wait, WaitState,
};
use tod_core::verbs::WakeContext;

use crate::gate::chain_reads;
use crate::{DenialKind, Kernel, KernelError, unpack};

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
    pub(crate) fn readable_wake_task(
        &self,
        task: TaskId,
        rows: &mut Vec<(Key, Option<u64>)>,
    ) -> Result<(Task, Vec<(Scope, u64)>), KernelError> {
        let key = Key::Task(task);
        let (task, version) = self.load::<Task>(&key)?.ok_or(DENIED)?;
        rows.push((key, Some(version)));
        let chain = self.scope_chain(task.scope, rows)?.ok_or(DENIED)?;
        if !chain_reads(&chain, task.compartment) {
            return Err(DENIED);
        }
        Ok((task, chain))
    }

    pub fn wake_context(&self, task: TaskId) -> Result<WakeContext, KernelError> {
        let mut rows = Vec::new();
        let (task, chain) = self.readable_wake_task(task, &mut rows)?;
        let mut operations = self.select_indexed(&IndexEntry::OperationTask(task.id), |row| {
            let (op, _) = unpack::<Operation>(row)?;
            Ok((op.compartment == task.compartment).then_some(op))
        })?;
        operations.sort_unstable_by_key(|operation| (rank(operation.state), operation.id));
        let mut waits = self.select_indexed(&IndexEntry::WaitTask(task.id), |row| {
            let (wait, _) = unpack::<Wait>(row)?;
            Ok((wait.compartment == task.compartment).then_some(wait))
        })?;
        waits.sort_unstable_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
        let pending_events = self.holding_as(
            &IndexEntry::PendingEventTask(task.id),
            |(event, _): (Event, u64)| event.id,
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
