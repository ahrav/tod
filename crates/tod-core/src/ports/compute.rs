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
/// to release each instance still held, and the broken rule stays the reported failure. When a release unwinds,
/// the guard leaks the panic payload to skip its destructor and continues with the next held instance. If
/// `release` aborts, cleanup stops at that instance.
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

    /// Releases a held instance. The instance leaves the live list only behind a release call that returned
    /// `Ok(())`, so after an error or a release that unwinds it stays held and the drop attempts it again.
    fn release(&mut self, instance: Instance) {
        assert_eq!(self.compute.release(instance), Ok(()), "release answers");
        self.live.retain(|held| *held != instance);
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        for instance in self.live.drain(..) {
            let release = || self.compute.release(instance);
            if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(release)) {
                std::mem::forget(payload);
            }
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

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{Compute, Held, Instance, conformance};
    use crate::port_error::{PortError, PortErrorKind};
    use crate::records::{TaskId, Timestamp};

    /// A panic payload that counts its drops. A payload of this kind whose destructor panicked would abort the
    /// process if the guard dropped it while the suite unwinds, so the count shows whether the guard drops it.
    struct CountsDrops(Arc<AtomicUsize>);

    impl Drop for CountsDrops {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Issues handles 1, 2, then the retired 1 again, records every release, and panics with a `CountsDrops`
    /// payload on the first release after the third provision.
    #[derive(Default)]
    struct Recycling {
        provisions: Mutex<u64>,
        releases: Mutex<Vec<Instance>>,
        payload_drops: Arc<AtomicUsize>,
    }

    impl Compute for Recycling {
        fn provision(&self, _owner: TaskId, _until: Timestamp) -> Result<Instance, PortError> {
            let mut provisions = self.provisions.lock().expect("no panic holds the lock");
            *provisions += 1;
            Ok(Instance::new(if *provisions == 2 { 2 } else { 1 }))
        }

        fn release(&self, instance: Instance) -> Result<(), PortError> {
            let after_reuse = *self.provisions.lock().expect("no panic holds the lock") >= 3;
            let mut releases = self.releases.lock().expect("no panic holds the lock");
            releases.push(instance);
            let first_cleanup = after_reuse && releases.len() == 3;
            drop(releases);
            if first_cleanup {
                panic::panic_any(CountsDrops(Arc::clone(&self.payload_drops)));
            }
            Ok(())
        }
    }

    #[test]
    fn cleanup_runs_no_destructor_of_a_caught_release_panic() {
        let compute = Recycling::default();
        let owners = [1, 2].map(|draw| {
            TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
        });
        let until = Timestamp::from_millis(60_000);
        let caught = panic::catch_unwind(AssertUnwindSafe(|| conformance(&compute, owners, until)))
            .expect_err("the reused handle breaks the suite");
        assert_eq!(
            compute.payload_drops.load(Ordering::SeqCst),
            0,
            "the guard drops no payload of a release that panics in cleanup"
        );
        let message = caught
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| caught.downcast_ref::<String>().cloned())
            .expect("the suite panics with a message");
        assert!(
            message.starts_with("two live instances have distinct handles"),
            "the broken rule stays the reported failure, not the cleanup panic: {message}"
        );
        let mut cleanup = compute.releases.lock().expect("no panic holds the lock")[2..].to_vec();
        cleanup.sort();
        assert_eq!(
            cleanup,
            [Instance::new(1), Instance::new(2)],
            "cleanup attempts every held handle after a release panics"
        );
    }

    /// The panic payload of a release that unwinds.
    struct Unwound;

    /// How a double's first release call fails.
    enum FirstRelease {
        /// It answers an error.
        Errs,
        /// It unwinds with `Unwound`.
        Unwinds,
    }

    /// Fails its first release call as `first` names, answers `Ok(())` to every later one, and records every
    /// release call. Each provision answers a handle of its own.
    struct FailsOnce {
        first: FirstRelease,
        provisions: AtomicU64,
        releases: Mutex<Vec<Instance>>,
    }

    impl Compute for FailsOnce {
        fn provision(&self, _owner: TaskId, _until: Timestamp) -> Result<Instance, PortError> {
            Ok(Instance::new(
                self.provisions.fetch_add(1, Ordering::SeqCst) + 7,
            ))
        }

        fn release(&self, instance: Instance) -> Result<(), PortError> {
            let mut releases = self.releases.lock().expect("no panic holds the lock");
            releases.push(instance);
            let first = releases.len() == 1;
            drop(releases);
            match self.first {
                FirstRelease::Errs if first => Err(PortError::new(
                    PortErrorKind::Unavailable,
                    "the first release fails",
                )),
                FirstRelease::Unwinds if first => panic::panic_any(Unwound),
                _ => Ok(()),
            }
        }
    }

    /// Provisions and releases one instance through a guard over a double whose first release fails as `first`
    /// names. Checks the failure the guard's release raises, that the instance stays held after one release
    /// call, and that the drop releases it again.
    fn released_again_at_the_drop(first: FirstRelease) {
        let compute = FailsOnce {
            first,
            provisions: AtomicU64::new(0),
            releases: Mutex::default(),
        };
        let mut held = Held {
            compute: &compute,
            live: Vec::new(),
            issued: Vec::new(),
        };
        let owner = TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range");
        let instance = held.provision(owner, Timestamp::from_millis(60_000));
        let caught = panic::catch_unwind(AssertUnwindSafe(|| held.release(instance)))
            .expect_err("the first release fails the guard's release");
        match compute.first {
            FirstRelease::Errs => {
                let message = caught
                    .downcast_ref::<String>()
                    .expect("the guard's assertion panics with a message");
                assert!(
                    message.contains("release answers"),
                    "a release that answers an error fails the guard's rule: {message}"
                );
            }
            FirstRelease::Unwinds => {
                assert!(
                    caught.is::<Unwound>(),
                    "the adapter's own unwind reaches the caller"
                );
            }
        }
        assert_eq!(
            held.live,
            [instance],
            "a failed release leaves the instance held"
        );
        assert_eq!(
            *compute.releases.lock().expect("no panic holds the lock"),
            [instance],
            "the guard has called release once before its drop"
        );
        drop(held);
        assert_eq!(
            *compute.releases.lock().expect("no panic holds the lock"),
            [instance, instance],
            "the drop releases the instance again"
        );
    }

    #[test]
    fn a_release_that_unwinds_is_tried_again_at_the_drop() {
        released_again_at_the_drop(FirstRelease::Unwinds);
    }

    #[test]
    fn a_release_that_answers_an_error_is_tried_again_at_the_drop() {
        released_again_at_the_drop(FirstRelease::Errs);
    }
}
