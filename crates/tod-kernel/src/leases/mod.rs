use tod_core::records::TaskId;
use tod_core::verbs::Lease;

use crate::{Kernel, KernelError};

#[expect(
    unused_variables,
    reason = "the refusing body reads no parameter; the reference kernel's body reads it"
)]
impl Kernel {
    pub fn claim(&self, task: TaskId) -> Result<Lease, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
