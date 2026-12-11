//! `Compute` provisions instances that a task owns until a stated time, and releases them.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{TaskId, Timestamp};

/// The handle of one provisioned instance. A handle carries no backend: it names an instance only in the backend
/// that issued it, across that backend's adapter values and restarts that accept its handles, and a port that
/// takes one judges it against its own backend alone.
#[must_use = "a provisioned instance stays held until it is released"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instance(u64);

impl Instance {
    /// The instance whose handle is `handle`.
    pub const fn new(handle: u64) -> Self {
        Self(handle)
    }
}

/// One live instance and the time at which its backend ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveInstance {
    pub instance: Instance,
    pub until: Timestamp,
}

/// An instance belongs to the owner that provisioned it and is live until it is released or its backend ends
/// it. A backend ends an instance once its own clock reaches the instance's `until`. An ended instance stays
/// ended, its handle is never issued again, and it leaves `held`.
pub trait Compute: Send + Sync {
    /// `provision` starts a new instance on every call; it belongs to `owner` and is live until it is released
    /// or the backend ends it. The handle names no other instance provisioned through the same backend, live or
    /// ended, across adapter values and restarts that accept its handles, so a late release never ends another
    /// instance.
    ///
    /// After `OutcomeUnknown` an instance may stand whose handle the caller lacks, and the caller finds it
    /// through `held` before it provisions for the same purpose again. `held` lists every live instance of the
    /// owner, the unknown provision's included once the backend has started it, and names no request, so the
    /// caller accounts for every instance it lists; an empty read leaves open whether the failed call took
    /// effect or will take effect later.
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError>;

    /// `held` returns the instances of `owner` that are neither released nor ended, each with its `until`, in
    /// the order of their handles. It compares no time: an instance past its `until` that the backend has not
    /// ended yet is listed.
    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError>;

    /// `release` ends `instance`, a handle of this backend. Releasing an instance that has ended answers `Ok(())`
    /// and changes nothing.
    fn release(&self, instance: Instance) -> Result<(), PortError>;
}

/// Numbers its instances from 1 in the order of provisioning and reuses no handle; once every `u64` handle is
/// used, `provision` refuses with `Refused`. Each value is its own backend and numbers independently. It keeps
/// the live set of each instance's owner and `until` and reads no clock: an instance ends by `release` or by
/// the control `reap`. `release` answers `Ok(())` for every handle, one it never provisioned included.
#[derive(Default)]
pub struct InMemoryCompute {
    state: Mutex<ComputeState>,
}

/// Formats no field, so a formatter runs while the adapter holds no lock.
impl fmt::Debug for InMemoryCompute {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InMemoryCompute")
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct ComputeState {
    last_handle: u64,
    live: BTreeMap<Instance, (TaskId, Timestamp)>,
    unknown_once: bool,
}

impl InMemoryCompute {
    fn state(&self) -> MutexGuard<'_, ComputeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every live instance with its owner, in the order of the handles.
    #[must_use]
    pub fn live(&self) -> Vec<(TaskId, LiveInstance)> {
        self.state()
            .live
            .iter()
            .map(|(&instance, &(owner, until))| (owner, LiveInstance { instance, until }))
            .collect()
    }

    /// Ends each live instance whose `until` is at or before `now`, as a backend whose clock reads `now` does.
    pub fn reap(&self, now: Timestamp) {
        self.state().live.retain(|_, &mut (_, until)| until > now);
    }

    /// The next `provision` call consumes this arm. If a handle is available, `provision` starts the instance and
    /// returns `OutcomeUnknown`, and `held` lists the instance. If every handle is used, `provision` returns
    /// `Refused` and leaves the live set unchanged.
    pub fn answer_unknown_once(&self) {
        self.state().unknown_once = true;
    }

    /// Whether `instance` stands in the live set.
    #[must_use]
    pub(crate) fn holds(&self, instance: Instance) -> bool {
        self.state().live.contains_key(&instance)
    }
}

impl Compute for InMemoryCompute {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        let mut state = self.state();
        let unknown = std::mem::take(&mut state.unknown_once);
        state.last_handle = state.last_handle.checked_add(1).ok_or_else(|| {
            PortError::new(PortErrorKind::Refused, "every instance handle is used")
        })?;
        let instance = Instance(state.last_handle);
        state.live.insert(instance, (owner, until));
        if unknown {
            return Err(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "the instance started and its handle was lost",
            ));
        }
        Ok(instance)
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        Ok(self
            .state()
            .live
            .iter()
            .filter(|&(_, &(holder, _))| holder == owner)
            .map(|(&instance, &(_, until))| LiveInstance { instance, until })
            .collect())
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        self.state().live.remove(&instance);
        Ok(())
    }
}

/// The instances the suite holds with their owners, and every handle it was given. Dropping it, on a broken rule
/// too, attempts once to release each instance still held, and the broken rule stays the reported failure. When
/// a release unwinds, the guard leaks the panic payload to skip its destructor and continues with the next held
/// instance. If `release` aborts, cleanup stops at that instance.
struct Held<'a> {
    compute: &'a dyn Compute,
    owners: [TaskId; 2],
    until: Timestamp,
    live: Vec<(TaskId, Instance)>,
    issued: Vec<Instance>,
}

impl Held<'_> {
    /// Provisions an instance and checks that its handle names no instance issued earlier in this run, then
    /// that `held` lists what the suite holds. After `OutcomeUnknown` it reads `held` of `owner` once and takes
    /// every listed instance into its cleanup before it reports the failed provision.
    #[track_caller]
    fn provision(&mut self, owner: TaskId) -> Instance {
        let instance = match self.compute.provision(owner, self.until) {
            Ok(instance) => instance,
            Err(error) => {
                if error.kind() == PortErrorKind::OutcomeUnknown {
                    self.adopt(owner);
                }
                panic!("provision answers: {error:?}");
            }
        };
        self.live.push((owner, instance));
        assert!(
            !self.issued.contains(&instance),
            "two live instances have distinct handles, and a new instance takes no ended instance's handle"
        );
        self.issued.push(instance);
        self.check_held();
        instance
    }

    /// Takes each instance that `held` of `owner` lists into the cleanup, once. A failed or unwinding read takes
    /// none, and its panic payload is leaked as the drop leaks one.
    fn adopt(&mut self, owner: TaskId) {
        let compute = self.compute;
        match std::panic::catch_unwind(AssertUnwindSafe(|| compute.held(owner))) {
            Ok(Ok(listed)) => {
                for live in listed {
                    if !self.live.iter().any(|&(_, held)| held == live.instance) {
                        self.live.push((owner, live.instance));
                    }
                }
            }
            Ok(Err(_)) => {}
            Err(payload) => std::mem::forget(payload),
        }
    }

    /// If `self.compute.release(instance)` returns `Err` or unwinds, the suite retains the instance in `self.live`.
    #[track_caller]
    fn release(&mut self, instance: Instance) {
        assert_eq!(self.compute.release(instance), Ok(()), "release answers");
        self.live.retain(|&(_, held)| held != instance);
        self.check_held();
    }

    /// `held` of each owner equals the instances the suite holds for it, each with `until`, in handle order.
    #[track_caller]
    fn check_held(&self) {
        for owner in self.owners {
            let mut expected: Vec<LiveInstance> = self
                .live
                .iter()
                .filter(|&&(holder, _)| holder == owner)
                .map(|&(_, instance)| LiveInstance {
                    instance,
                    until: self.until,
                })
                .collect();
            expected.sort_by_key(|live| live.instance);
            assert_eq!(
                self.compute.held(owner),
                Ok(expected),
                "held lists the owner's live instances with their limits, in handle order, and no released one"
            );
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        for (_, instance) in self.live.drain(..) {
            let release = || self.compute.release(instance);
            if let Err(payload) = std::panic::catch_unwind(AssertUnwindSafe(release)) {
                std::mem::forget(payload);
            }
        }
    }
}

/// The suite panics at the first broken rule, and first attempts to release every instance it holds. `owners`
/// are two distinct tasks and `until` a time the adapter accepts that stays ahead of the backend's clock while
/// the suite runs. The caller's precondition: neither owner holds an instance when the call starts, nothing
/// outside the suite provisions or releases an instance of either owner until the call returns, and the backend
/// serves no workload whose instances a wrong handle could name, since the cleanup releases every handle the
/// adapter returned and, after `OutcomeUnknown`, every instance `held` lists for the owner. The suite
/// holds at most two instances at once. The first owner gets two live instances; after one is released, twice,
/// the first owner gets a third while the second lives, then the second owner gets a fourth; after every
/// instance is released, a fifth. Each new handle must differ from every handle of the run. After each
/// provision and each release, `held` of each owner must equal the instances the suite holds for that owner,
/// each with `until`, in the order of `Instance`.
pub fn conformance(compute: &dyn Compute, owners: [TaskId; 2], until: Timestamp) {
    assert_ne!(
        owners[0], owners[1],
        "the caller passes two distinct owners"
    );
    for owner in owners {
        assert_eq!(
            compute.held(owner).expect("held answers"),
            Vec::new(),
            "held lists an instance of an owner when the call starts, where the caller's precondition asks for none"
        );
    }
    let mut held = Held {
        compute,
        owners,
        until,
        live: Vec::new(),
        issued: Vec::new(),
    };
    let first = held.provision(owners[0]);
    let second = held.provision(owners[0]);
    held.release(first);
    assert_eq!(
        compute.release(first),
        Ok(()),
        "releasing an instance that has ended answers Ok"
    );
    held.check_held();
    let third = held.provision(owners[0]);
    held.release(second);
    let fourth = held.provision(owners[1]);
    held.release(third);
    held.release(fourth);
    let fifth = held.provision(owners[1]);
    held.release(fifth);
}

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};

    use super::{Compute, InMemoryCompute, Instance, LiveInstance, conformance};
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
    /// payload on the first release after the third provision. It keeps a live list for `held`, so the suite's
    /// reads pass up to the reused handle; `held` adds no provision and no release to the counts.
    #[derive(Default)]
    struct Recycling {
        provisions: Mutex<u64>,
        releases: Mutex<Vec<Instance>>,
        live: Mutex<Vec<(TaskId, LiveInstance)>>,
        payload_drops: Arc<AtomicUsize>,
    }

    impl Compute for Recycling {
        fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
            let mut provisions = self.provisions.lock().expect("no panic holds the lock");
            *provisions += 1;
            let instance = Instance::new(if *provisions == 2 { 2 } else { 1 });
            let mut live = self.live.lock().expect("no panic holds the lock");
            live.push((owner, LiveInstance { instance, until }));
            Ok(instance)
        }

        fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
            let live = self.live.lock().expect("no panic holds the lock");
            let mut held: Vec<LiveInstance> = live
                .iter()
                .filter(|&&(holder, _)| holder == owner)
                .map(|&(_, held)| held)
                .collect();
            held.sort_by_key(|held| held.instance);
            Ok(held)
        }

        fn release(&self, instance: Instance) -> Result<(), PortError> {
            let after_reuse = *self.provisions.lock().expect("no panic holds the lock") >= 3;
            let mut releases = self.releases.lock().expect("no panic holds the lock");
            releases.push(instance);
            let first_cleanup = after_reuse && releases.len() == 3;
            drop(releases);
            self.live
                .lock()
                .expect("no panic holds the lock")
                .retain(|&(_, held)| held.instance != instance);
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

    fn owners() -> [TaskId; 2] {
        [1, 2].map(|draw| {
            TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
        })
    }

    fn message(caught: &(dyn std::any::Any + Send)) -> String {
        caught
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| caught.downcast_ref::<String>().cloned())
            .expect("the suite panics with a message")
    }

    #[test]
    fn cleanup_meets_the_injected_release_panic() {
        let compute = Recycling::default();
        let until = Timestamp::from_millis(60_000);
        let caught =
            panic::catch_unwind(AssertUnwindSafe(|| conformance(&compute, owners(), until)));
        assert!(caught.is_err(), "the reused handle breaks the suite");
        assert_eq!(
            Arc::strong_count(&compute.payload_drops),
            2,
            "the injected payload stands, leaked by the guard, beside the double's own count"
        );
    }

    /// An in-memory backend whose first `release` call fails, by an unwind or by an error, and leaves the
    /// instance live.
    #[derive(Default)]
    struct FirstReleaseFails {
        inner: InMemoryCompute,
        releases: Mutex<Vec<Instance>>,
        answers_an_error: bool,
    }

    impl Compute for FirstReleaseFails {
        fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
            self.inner.provision(owner, until)
        }

        fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
            self.inner.held(owner)
        }

        fn release(&self, instance: Instance) -> Result<(), PortError> {
            let mut releases = self.releases.lock().unwrap_or_else(PoisonError::into_inner);
            releases.push(instance);
            let first = releases.len() == 1;
            drop(releases);
            if first && self.answers_an_error {
                return Err(PortError::new(
                    PortErrorKind::Unavailable,
                    "the first release fails",
                ));
            }
            assert!(!first, "the first release unwinds");
            self.inner.release(instance)
        }
    }

    #[test]
    fn cleanup_releases_again_an_instance_whose_release_failed() {
        for answers_an_error in [false, true] {
            let compute = FirstReleaseFails {
                answers_an_error,
                ..FirstReleaseFails::default()
            };
            let until = Timestamp::from_millis(60_000);
            let caught =
                panic::catch_unwind(AssertUnwindSafe(|| conformance(&compute, owners(), until)))
                    .expect_err("the failed release breaks the suite");
            let expected = if answers_an_error {
                "release answers"
            } else {
                "the first release unwinds"
            };
            assert!(
                message(caught.as_ref()).contains(expected),
                "the failed release stays the reported failure"
            );
            let releases = compute
                .releases
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            assert_eq!(releases[0], Instance::new(1), "the first release fails");
            let mut cleanup = releases[1..].to_vec();
            cleanup.sort();
            assert_eq!(
                cleanup,
                [Instance::new(1), Instance::new(2)],
                "cleanup releases the instance whose release failed and the other held instance, once each"
            );
            assert_eq!(compute.inner.live(), [], "no instance stays live");
        }
    }

    /// An in-memory backend that arms `answer_unknown_once` before its provision at `unknown_at`, counted from 0.
    #[derive(Default)]
    struct UnknownAt {
        inner: InMemoryCompute,
        unknown_at: usize,
        provisions: AtomicUsize,
    }

    impl Compute for UnknownAt {
        fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
            if self.provisions.fetch_add(1, Ordering::SeqCst) == self.unknown_at {
                self.inner.answer_unknown_once();
            }
            self.inner.provision(owner, until)
        }

        fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
            self.inner.held(owner)
        }

        fn release(&self, instance: Instance) -> Result<(), PortError> {
            self.inner.release(instance)
        }
    }

    #[test]
    fn cleanup_releases_the_instance_of_an_unknown_provision() {
        for unknown_at in 0..5 {
            let compute = UnknownAt {
                unknown_at,
                ..UnknownAt::default()
            };
            let until = Timestamp::from_millis(60_000);
            let caught =
                panic::catch_unwind(AssertUnwindSafe(|| conformance(&compute, owners(), until)))
                    .expect_err("the unknown provision breaks the suite");
            assert!(
                message(caught.as_ref()).starts_with("provision answers"),
                "the failed provision stays the reported failure"
            );
            assert_eq!(
                compute.provisions.load(Ordering::SeqCst),
                unknown_at + 1,
                "the suite stops at the unknown provision"
            );
            assert_eq!(
                compute.inner.live(),
                [],
                "cleanup released the instance that started and every instance the suite held"
            );
        }
    }

    #[test]
    fn an_armed_provision_with_every_handle_used_is_refused() {
        let compute = InMemoryCompute::default();
        compute.state().last_handle = u64::MAX - 1;
        let [holder, requester] = owners();
        let until = Timestamp::from_millis(60_000);
        let last = compute.provision(holder, until).expect("provision answers");
        assert_eq!(last, Instance::new(u64::MAX), "the last handle");
        compute.answer_unknown_once();
        assert_eq!(
            compute
                .provision(requester, until)
                .map_err(|error| error.kind()),
            Err(PortErrorKind::Refused),
            "every handle is used"
        );
        assert!(!compute.state().unknown_once, "the call consumed the arm");
        let standing = LiveInstance {
            instance: last,
            until,
        };
        assert_eq!(
            compute.live(),
            [(holder, standing)],
            "the live set is unchanged"
        );
        assert_eq!(
            compute.held(holder),
            Ok(vec![standing]),
            "the holder keeps its instance"
        );
        assert_eq!(
            compute.held(requester),
            Ok(vec![]),
            "the requester got none"
        );
    }

    #[test]
    #[should_panic(expected = "the caller's precondition")]
    fn an_owner_that_holds_an_instance_breaks_the_precondition() {
        let compute = InMemoryCompute::default();
        let owners = owners();
        let until = Timestamp::from_millis(60_000);
        let _held = compute
            .provision(owners[1], until)
            .expect("provision answers");
        conformance(&compute, owners, until);
    }

    #[test]
    #[should_panic(expected = "the caller passes two distinct owners")]
    fn two_equal_owners_break_the_precondition() {
        let [owner, _] = owners();
        let until = Timestamp::from_millis(60_000);
        conformance(&InMemoryCompute::default(), [owner, owner], until);
    }

    /// A backend whose every provision answers `OutcomeUnknown` and whose third `held` read, the one the suite
    /// makes to adopt the unknown provision's instance, unwinds with a `CountsDrops` payload.
    #[derive(Default)]
    struct HeldUnwinds {
        helds: AtomicUsize,
        payload_drops: Arc<AtomicUsize>,
    }

    impl Compute for HeldUnwinds {
        fn provision(&self, _owner: TaskId, _until: Timestamp) -> Result<Instance, PortError> {
            Err(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "the handle was lost",
            ))
        }

        fn held(&self, _owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
            if self.helds.fetch_add(1, Ordering::SeqCst) == 2 {
                panic::panic_any(CountsDrops(Arc::clone(&self.payload_drops)));
            }
            Ok(Vec::new())
        }

        fn release(&self, _instance: Instance) -> Result<(), PortError> {
            Ok(())
        }
    }

    #[test]
    fn cleanup_runs_no_destructor_of_a_caught_held_panic() {
        let compute = HeldUnwinds::default();
        let until = Timestamp::from_millis(60_000);
        let caught =
            panic::catch_unwind(AssertUnwindSafe(|| conformance(&compute, owners(), until)))
                .expect_err("the unknown provision breaks the suite");
        assert_eq!(
            compute.helds.load(Ordering::SeqCst),
            3,
            "the suite reads held once after the unknown provision"
        );
        assert_eq!(
            compute.payload_drops.load(Ordering::SeqCst),
            0,
            "the suite drops no payload of a held read that panics"
        );
        assert!(
            message(caught.as_ref()).starts_with("provision answers"),
            "the failed provision stays the reported failure"
        );
    }

    /// The port's three methods, in the order of `Flipped::counts`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Method {
        Provision,
        Held,
        Release,
    }

    /// One wrong answer: the call of `method` at `index`, counted from 0, answers wrongly in the way that
    /// `variant` selects.
    #[derive(Debug, Clone, Copy)]
    struct Flip {
        method: Method,
        index: usize,
        variant: usize,
    }

    /// An in-memory backend that counts its calls by method, keeps the owner of each provision and answers one
    /// call wrongly. The wrapped adapter runs every call, so its live set is that of a sound backend. With
    /// `keeps_released` a release answers `Ok(())` and leaves the instance live, the second falsifier of
    /// P5-RECOVERY.
    #[derive(Default)]
    struct Flipped {
        inner: InMemoryCompute,
        flip: Option<Flip>,
        keeps_released: bool,
        counts: Mutex<[usize; 3]>,
        provisioned_for: Mutex<Vec<TaskId>>,
    }

    impl Flipped {
        /// Counts one call of `method` and returns the variant of its wrong answer where this call takes one.
        fn turn(&self, method: Method) -> Option<usize> {
            let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
            let index = counts[method as usize];
            counts[method as usize] += 1;
            self.flip
                .filter(|flip| flip.method == method && flip.index == index)
                .map(|flip| flip.variant)
        }
    }

    impl Compute for Flipped {
        fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
            self.provisioned_for
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(owner);
            let answer = self.inner.provision(owner, until);
            match (self.turn(Method::Provision), answer) {
                (Some(1), Ok(instance)) => Ok(Instance::new(instance.0 + 1_000)),
                (Some(_), _) => Err(PortError::new(
                    PortErrorKind::Unavailable,
                    "a flipped answer",
                )),
                (None, answer) => answer,
            }
        }

        fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
            let mut held = self.inner.held(owner)?;
            match self.turn(Method::Held) {
                None => {}
                Some(0) if held.is_empty() => held.push(LiveInstance {
                    instance: Instance::new(u64::MAX),
                    until: Timestamp::from_millis(0),
                }),
                Some(0) => {
                    for live in &mut held {
                        live.until = Timestamp::from_millis(live.until.as_millis() + 1);
                    }
                }
                Some(_) if held.is_empty() => {
                    return Err(PortError::new(
                        PortErrorKind::Unavailable,
                        "a flipped answer",
                    ));
                }
                Some(_) if held.len() == 1 => held.clear(),
                Some(_) => held.reverse(),
            }
            Ok(held)
        }

        fn release(&self, instance: Instance) -> Result<(), PortError> {
            let flip = self.turn(Method::Release);
            if self.keeps_released {
                return Ok(());
            }
            self.inner.release(instance)?;
            match flip {
                Some(_) => Err(PortError::new(
                    PortErrorKind::Unavailable,
                    "a flipped answer",
                )),
                None => Ok(()),
            }
        }
    }

    /// Runs the suite over a fresh backend and returns its calls by method and the owner of each provision.
    fn flipped_run(flip: Option<Flip>, keeps_released: bool) -> ([usize; 3], Vec<TaskId>) {
        let compute = Flipped {
            flip,
            keeps_released,
            ..Flipped::default()
        };
        conformance(&compute, owners(), Timestamp::from_millis(60_000));
        let counts = *compute
            .counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let provisioned_for = compute
            .provisioned_for
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        (counts, provisioned_for)
    }

    #[test]
    fn the_compute_suite_judges_every_answer_it_reads() {
        let (calls, provisioned_for) = flipped_run(None, false);
        assert_eq!(
            calls,
            [5, 24, 6],
            "the suite makes 5 provisions, 24 held reads and 6 releases"
        );
        let [first, second] = owners();
        assert_eq!(
            provisioned_for,
            [first, first, first, second, second],
            "the suite provisions three instances for its first owner, then two for its second"
        );
        let wrong_answers = [
            (Method::Provision, 2),
            (Method::Held, 2),
            (Method::Release, 1),
        ];
        for ((method, variants), count) in wrong_answers.into_iter().zip(calls) {
            for index in 0..count {
                for variant in 0..variants {
                    let flip = Flip {
                        method,
                        index,
                        variant,
                    };
                    let run = panic::catch_unwind(|| flipped_run(Some(flip), false));
                    assert!(
                        run.is_err(),
                        "the suite fails a backend that gives one wrong answer: {flip:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_compute_suite_fails_a_released_instance_in_held() {
        let caught = panic::catch_unwind(|| flipped_run(None, true))
            .expect_err("the suite fails the backend");
        let text = message(caught.as_ref());
        assert!(
            text.contains(
                "held lists the owner's live instances with their limits, in handle order, and no released one"
            ),
            "the first held read after a release reports the released instance: {text}"
        );
    }
}
