use tod_core::ports::record_store::Record;
use tod_core::records::{Key, TaskId};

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
