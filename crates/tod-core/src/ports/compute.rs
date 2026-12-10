//! `Compute` provisions instances that a task owns until a stated time, and releases them.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::sync::{Mutex, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{TaskId, Timestamp};

/// The handle of one provisioned instance.
#[must_use = "an instance runs until it is released or its time ends"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instance(u64);

impl Instance {
    /// The instance whose handle is `handle`.
    pub const fn new(handle: u64) -> Self {
        Self(handle)
    }
}

pub trait Compute: Send + Sync {
    /// `provision` starts an instance that `owner` holds until `until` and returns its handle. The handle names
    /// no other instance the adapter has provisioned, live or ended, so a late release never ends another one.
    ///
    /// Each call starts a new instance. After `OutcomeUnknown` an instance may stand whose handle the caller
    /// lacks; a repeat of the call starts a second one.
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError>;

    /// `release` ends `instance`. Releasing an instance that has ended answers `Ok(())` and changes nothing.
    fn release(&self, instance: Instance) -> Result<(), PortError>;
}

/// Numbers its instances from 1 in the order of provisioning and reuses no handle; once every `u64` handle is
/// used, `provision` refuses with `Refused`. It keeps no live set: `release` answers `Ok(())` for every handle,
/// one it never provisioned included.
#[derive(Debug, Default)]
pub struct InMemoryCompute {
    last_handle: Mutex<u64>,
}

impl Compute for InMemoryCompute {
    fn provision(&self, _owner: TaskId, _until: Timestamp) -> Result<Instance, PortError> {
        let mut last_handle = self
            .last_handle
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *last_handle = last_handle.checked_add(1).ok_or_else(|| {
            PortError::new(PortErrorKind::Refused, "every instance handle is used")
        })?;
        Ok(Instance(*last_handle))
    }

    fn release(&self, _instance: Instance) -> Result<(), PortError> {
        Ok(())
    }
}

/// The instances the suite holds; dropping it, on a broken rule too, releases each one still held.
struct Held<'a> {
    compute: &'a dyn Compute,
    live: Vec<Instance>,
}

impl Held<'_> {
    fn provision(&mut self, owner: TaskId, until: Timestamp) -> Instance {
        let instance = self
            .compute
            .provision(owner, until)
            .expect("provision answers");
        self.live.push(instance);
        instance
    }

    fn release(&mut self, instance: Instance) {
        self.live.retain(|held| *held != instance);
        assert_eq!(self.compute.release(instance), Ok(()), "release answers");
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        for instance in self.live.drain(..) {
            let _ = self.compute.release(instance);
        }
    }
}

/// The suite panics at the first broken rule, and releases every instance it provisioned first. `owners` are two
/// distinct tasks and `until` a time the adapter accepts. It holds at most two instances at once: two for the
/// first owner, then, after one is released, one for the second owner.
pub fn conformance(compute: &dyn Compute, owners: [TaskId; 2], until: Timestamp) {
    assert_ne!(
        owners[0], owners[1],
        "the caller passes two distinct owners"
    );
    let mut held = Held {
        compute,
        live: Vec::new(),
    };
    let first = held.provision(owners[0], until);
    let second = held.provision(owners[0], until);
    assert_ne!(first, second, "two live instances have distinct handles");
    held.release(first);
    assert_eq!(
        compute.release(first),
        Ok(()),
        "releasing an instance that has ended answers Ok"
    );
    let third = held.provision(owners[1], until);
    assert!(
        third != first && third != second,
        "a new instance of another owner takes the handle of no live or ended instance"
    );
    held.release(second);
    held.release(third);
}
