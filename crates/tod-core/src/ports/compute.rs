//! `Compute` provisions instances that a task owns until a stated time, and releases them.

use std::sync::{Mutex, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{TaskId, Timestamp};

/// The handle of one provisioned instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instance(u64);

impl Instance {
    /// The instance whose handle is `handle`.
    #[must_use]
    pub const fn new(handle: u64) -> Self {
        Self(handle)
    }
}

pub trait Compute: Send + Sync {
    /// `provision` starts an instance that `owner` holds until `until` and returns its handle, distinct from the
    /// handle of every live instance.
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError>;

    /// `release` ends `instance`; releasing an instance that has ended changes nothing.
    fn release(&self, instance: Instance) -> Result<(), PortError>;
}

/// Numbers its instances from 1 in the order of provisioning and reuses no handle.
#[derive(Debug, Default)]
pub struct InMemoryCompute {
    provisioned: Mutex<u64>,
}

impl Compute for InMemoryCompute {
    fn provision(&self, _owner: TaskId, _until: Timestamp) -> Result<Instance, PortError> {
        let mut provisioned = self
            .provisioned
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *provisioned = provisioned.checked_add(1).ok_or_else(|| {
            PortError::new(PortErrorKind::Refused, "every instance handle is used")
        })?;
        Ok(Instance(*provisioned))
    }

    fn release(&self, _instance: Instance) -> Result<(), PortError> {
        Ok(())
    }
}

/// The suite panics at the first broken rule. It provisions two instances, held until `until`, a time the
/// adapter accepts, for a task it mints from `run`, and releases both.
pub fn conformance(compute: &dyn Compute, until: Timestamp, run: u64) {
    let at = Timestamp::from_millis(0);
    let owner = TaskId::mint(at, u128::from(run) << 16).expect("time 0 lies inside the id range");
    let first = compute.provision(owner, until).expect("provision answers");
    let second = compute.provision(owner, until).expect("provision answers");
    assert_ne!(first, second, "two live instances have distinct handles");
    for instance in [first, second] {
        assert_eq!(
            compute.release(instance),
            Ok(()),
            "a live instance is released"
        );
    }
}
