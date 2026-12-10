use tod_core::records::{CorrelationId, TaskId, WaitState};
use tod_core::verbs::{
    AuditOutcome, Lease, SettleOutcome, Settlement, Step, ToolRequest, WaitRequest,
};

use crate::{Kernel, KernelError};

#[expect(
    unused_variables,
    reason = "the refusing bodies read no parameter; the reference kernel's bodies read them"
)]
impl Kernel {
    pub fn commit_step(&self, lease: &Lease, step: Step) -> Result<(), KernelError> {
        Err(KernelError::NotBuilt)
    }

    pub fn register_wait(
        &self,
        lease: &Lease,
        wait: WaitRequest,
    ) -> Result<WaitState, KernelError> {
        Err(KernelError::NotBuilt)
    }

    pub fn settle_wait(
        &self,
        correlation_id: CorrelationId,
        settlement: Settlement,
    ) -> Result<SettleOutcome, KernelError> {
        Err(KernelError::NotBuilt)
    }

    pub fn cancel_task(&self, task: TaskId) -> Result<(), KernelError> {
        Err(KernelError::NotBuilt)
    }
}

#[expect(
    unused_variables,
    reason = "run_tool stays NotBuilt through the reference kernel and reads no parameter"
)]
impl Kernel {
    pub fn run_tool(
        &self,
        lease: &Lease,
        request: ToolRequest,
    ) -> Result<CorrelationId, KernelError> {
        Err(KernelError::NotBuilt)
    }
}

#[expect(
    unused_variables,
    reason = "audit stays NotBuilt through the reference kernel and reads no parameter"
)]
impl Kernel {
    /// `Kernel::audit` reads the `audits` link of the `Done` task's finding and preserves the task record and
    /// store version. The caller's loop selects the tasks to audit.
    pub fn audit(&self, task: TaskId) -> Result<AuditOutcome, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
