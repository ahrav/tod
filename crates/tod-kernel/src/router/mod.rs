use tod_core::records::{EventId, TaskId};

use crate::{Kernel, KernelError};

#[expect(
    unused_variables,
    reason = "the refusing body reads no parameter; the reference kernel's body reads it"
)]
impl Kernel {
    /// The task `event` is bound to, or `None` for an event that stays unbound.
    pub fn bind(&self, event: EventId) -> Result<Option<TaskId>, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
