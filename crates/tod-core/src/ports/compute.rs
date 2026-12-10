//! `Compute` provisions instances that a task owns until a stated time, and releases them.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::sync::{Mutex, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{TaskId, Timestamp};

/// The handle of one provisioned instance.
#[must_use = "a provisioned instance stays held until it is released"]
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
    /// no other instance provisioned through the same backend, live or ended, across adapter values and restarts
    /// that accept its handles, so a late release never ends another instance.
    ///
    /// Each call starts a new instance. After `OutcomeUnknown` an instance may or may not stand, and the caller
    /// lacks its handle; a repeat of the call may start a second one, so the caller reconciles outside the port
    /// before it provisions for the same purpose again.
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError>;

    /// `release` ends `instance`. Releasing an instance that has ended answers `Ok(())` and changes nothing.
    fn release(&self, instance: Instance) -> Result<(), PortError>;
}

/// Numbers its instances from 1 in the order of provisioning and reuses no handle; once every `u64` handle is
/// used, `provision` refuses with `Refused`. Each value is its own backend and numbers independently. It keeps no
/// live set: `release` answers `Ok(())` for every handle, one it never provisioned included.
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

/// The instances the suite holds and every handle it was given. Dropping it, on a broken rule too, attempts once
/// to release each instance still held; a release that panics there is contained, so the rest are attempted and
/// the broken rule stays the reported failure.
struct Held<'a> {
    compute: &'a dyn Compute,
    live: Vec<Instance>,
    issued: Vec<Instance>,
}

impl Held<'_> {
    /// Provisions an instance and checks that its handle names no instance issued earlier in this run.
    fn provision(&mut self, owner: TaskId, until: Timestamp) -> Instance {
        let instance = self
            .compute
            .provision(owner, until)
            .expect("provision answers");
        self.live.push(instance);
        assert!(
            !self.issued.contains(&instance),
            "two live instances have distinct handles, and a new instance takes no ended instance's handle"
        );
        self.issued.push(instance);
        instance
    }

    /// Releases a held instance; on an error the instance stays held, so the drop attempts it again.
    fn release(&mut self, instance: Instance) {
        self.live.retain(|held| *held != instance);
        let released = self.compute.release(instance);
        if released.is_err() {
            self.live.push(instance);
        }
        assert_eq!(released, Ok(()), "release answers");
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        for instance in self.live.drain(..) {
            let release = || self.compute.release(instance);
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(release));
        }
    }
}

/// The suite panics at the first broken rule, and first attempts to release every instance it holds. `owners`
/// are two distinct tasks and `until` a time the adapter accepts that stays ahead of the backend's clock while
/// the suite runs. It holds at most two instances at once. The first owner gets two live instances; after one is
/// released, twice, the first owner gets a third while the second lives, then the second owner gets a fourth;
/// after every instance is released, a fifth. Each new handle must differ from every handle of the run. The
/// suite checks handles and release answers; it observes no instance's liveness.
pub fn conformance(compute: &dyn Compute, owners: [TaskId; 2], until: Timestamp) {
    assert_ne!(
        owners[0], owners[1],
        "the caller passes two distinct owners"
    );
    let mut held = Held {
        compute,
        live: Vec::new(),
        issued: Vec::new(),
    };
    let first = held.provision(owners[0], until);
    let second = held.provision(owners[0], until);
    held.release(first);
    assert_eq!(
        compute.release(first),
        Ok(()),
        "releasing an instance that has ended answers Ok"
    );
    let third = held.provision(owners[0], until);
    held.release(second);
    let fourth = held.provision(owners[1], until);
    held.release(third);
    held.release(fourth);
    let fifth = held.provision(owners[1], until);
    held.release(fifth);
}
