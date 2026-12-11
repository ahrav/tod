use tod_core::ports::record_store::Record;
use tod_core::records::{CorrelationId, Key, TaskId};
use tod_core::verbs::{ChangeRequest, Lease};

use crate::{Kernel, KernelError};

#[expect(
    unused_variables,
    reason = "the refusing body reads no parameter; the reference kernel's body reads it"
)]
impl Kernel {
    pub fn read(&self, actor: TaskId, key: &Key) -> Result<Record, KernelError> {
        Err(KernelError::NotBuilt)
    }
}

#[expect(
    unused_variables,
    reason = "propose_change stays NotBuilt through the reference kernel and reads no parameter"
)]
impl Kernel {
    /// A run's one path to ask for a change to a scope or a judge record.
    pub fn propose_change(
        &self,
        lease: &Lease,
        request: ChangeRequest,
    ) -> Result<CorrelationId, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
