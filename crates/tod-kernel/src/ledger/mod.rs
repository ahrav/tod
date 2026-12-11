use tod_core::records::{CorrelationId, OperationId, OperationState, Receipt};
use tod_core::verbs::{EffectRequest, Lease, Question};

use crate::{Kernel, KernelError};

#[expect(
    unused_variables,
    reason = "the refusing bodies read no parameter; the reference kernel's bodies read them"
)]
impl Kernel {
    pub fn request_effect(
        &self,
        lease: &Lease,
        request: EffectRequest,
    ) -> Result<OperationId, KernelError> {
        Err(KernelError::NotBuilt)
    }

    pub fn dispatch(
        &self,
        lease: &Lease,
        operation: OperationId,
    ) -> Result<OperationState, KernelError> {
        Err(KernelError::NotBuilt)
    }

    pub fn record_receipt(
        &self,
        operation: OperationId,
        receipt: Receipt,
    ) -> Result<OperationState, KernelError> {
        Err(KernelError::NotBuilt)
    }

    pub fn reconcile(&self, operation: OperationId) -> Result<OperationState, KernelError> {
        Err(KernelError::NotBuilt)
    }
}

#[expect(
    unused_variables,
    reason = "ask_person stays NotBuilt through the reference kernel and reads no parameter"
)]
impl Kernel {
    pub fn ask_person(
        &self,
        lease: &Lease,
        question: Question,
    ) -> Result<CorrelationId, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
