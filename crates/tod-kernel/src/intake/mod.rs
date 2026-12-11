use tod_core::records::SourceId;
use tod_core::verbs::{IntakeHealth, IntakeOutcome};

use crate::{Kernel, KernelError};

#[expect(
    unused_variables,
    reason = "the refusing bodies read no parameter; the reference kernel's bodies read them"
)]
impl Kernel {
    pub fn intake(&self, source: &SourceId, max: usize) -> Result<IntakeOutcome, KernelError> {
        Err(KernelError::NotBuilt)
    }

    pub fn intake_health(&self, source: &SourceId) -> Result<IntakeHealth, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
