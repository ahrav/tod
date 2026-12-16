//! `Sandbox` runs a command as a job of a compute instance under the correlation id of the wait that its result
//! settles; `Submitted` states the repeat rule, and `probe` keeps a failed reach apart from a gone resource.
//!
//! `Ports::sandbox` holds it, and `run_tool` submits each tool call's job through it.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub use super::runner::Submitted;

use super::compute::{InMemoryCompute, Instance};
use super::intake::Arrival;
use super::runner::submits_once;
use crate::port_error::{PortError, PortErrorKind};
use crate::records::{CorrelationId, DeliveryKey, EventKind, Timestamp};

/// The version that byte 0 of a command holds.
pub const COMMAND_V1: u8 = 1;

/// The kinds of resource a sandbox holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    Job,
    Workspace,
    Cache,
}

impl ResourceKind {
    /// Every kind, in declaration order.
    pub const ALL: [Self; 3] = [Self::Job, Self::Workspace, Self::Cache];
}

/// How a resource of one kind is recovered after its holder is lost. `Reattach`: a new holder takes up the
/// resource where it stands. `Rebuild`: a new holder builds the resource again from its recorded inputs.
/// `Recompute`: a new holder computes the resource again when it needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Recovery {
    Reattach,
    Rebuild,
    Recompute,
}

/// `Unknown`: the probe did not reach the authority. `Gone`: it reached the authority and the handle is not
/// live. `Live`: it reached the authority, the instance has not ended and, for a job, a submit under the id was
/// accepted. A probe that gets no valid answer from the authority, declined, lost or late, is `Unknown`; a valid
/// answer that the handle is not live is `Gone`. The derived order is `Unknown < Gone < Live`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Presence {
    Unknown,
    Gone,
    Live,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceHandle {
    Job(CorrelationId),
    Workspace(Instance),
    Cache(Instance),
}

impl ResourceHandle {
    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    #[must_use]
    pub const fn kind(self) -> ResourceKind {
        match self {
            Self::Job(_) => ResourceKind::Job,
            Self::Workspace(_) => ResourceKind::Workspace,
            Self::Cache(_) => ResourceKind::Cache,
        }
    }
}

/// `next` is the offset after the last byte returned, where the next read starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLog {
    pub bytes: Vec<u8>,
    pub next: u64,
}

pub trait Sandbox: Send + Sync {
    /// `submit` runs `command` as one job of `sandbox` under `correlation` and returns without waiting for the
    /// result. It judges in this order: an authority that is not reached answers `Unavailable`; an earlier
    /// accepted submit under `correlation` answers `Duplicate`, whatever instance and command the repeat names,
    /// an ended instance included; an instance that has ended, was released or was never issued answers
    /// `Refused`; a command that is empty, or whose byte 0 is not `COMMAND_V1`, answers `Refused`; otherwise the
    /// call accepts one job and answers `New`. The key is the correlation id alone, across instances, and the
    /// bytes after byte 0 are the adapter's. `sandbox` names an instance of the sandbox's compute backend. After
    /// `OutcomeUnknown`, the sandbox may already have accepted a job under `correlation`; a retry under
    /// `correlation` is judged in the same order, and one that succeeds answers `New` or `Duplicate`. The job's
    /// result arrives later as an intake event under `correlation`; `InMemorySandbox::finish` returns that arrival
    /// for a test to push, and publishes nothing. See `Submitted` for the repeat rule.
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError>;

    /// `log` returns at most `max` bytes of the job's output from offset `from`, and `next`, the offset after
    /// the last byte returned. The first answer that applies: `Unavailable` where the authority is not reached;
    /// `Refused` where the sandbox does not hold the job (no accepted submit, or its instance ended); `Refused`
    /// where `from` is past the end; an empty byte sequence with `next == from` where `from` equals the end or
    /// `max` is 0. Otherwise, `log` returns at least one and at most `max` contiguous bytes starting at `from`,
    /// of the output in this read's view, and `next` is `from` plus their count. A byte at an offset never
    /// changes.
    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError>;

    /// `recovery` is total over `ResourceKind::ALL` and answers the same value on every call; a job is
    /// `Reattach`.
    #[must_use]
    fn recovery(&self, kind: ResourceKind) -> Recovery;

    /// `probe` answers `Unknown` for every handle where the authority is not reached in this call, a handle
    /// that read `Gone` before and one never issued included. Reached, a job is `Live` where a submit under its
    /// id was accepted and its instance is live, and `Gone` otherwise; a workspace or a cache is `Live` where
    /// its instance, an instance of the sandbox's compute backend, is live, with or without a job, and `Gone`
    /// otherwise. A probe that gets no valid answer from the authority is `Unknown`. While the authority is reached, a
    /// handle of an issued instance that ended stays `Gone`. A `Gone` answer can precede `Live` in two cases: a
    /// job id with no accepted submit reads `Live` once a submit under it is accepted, and a workspace or a
    /// cache of an instance not yet issued reads `Live` once the backend issues the instance. Each probe is a
    /// fresh read-only check.
    #[must_use]
    fn probe(&self, handle: ResourceHandle) -> Presence;
}

/// One `submit` call as the in-memory sandbox answered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Submission {
    pub instance: Instance,
    pub correlation: CorrelationId,
    pub answer: Result<Submitted, PortErrorKind>,
}

/// The in-memory sandbox runs its jobs on the instances of one `InMemoryCompute`: an instance is live while it
/// stands in that adapter's live set, so an instance past its `until` that no `reap` has ended reads live. It
/// declares `Rebuild` for a workspace and `Recompute` for a cache. Its controls set what a peer would do: a
/// job's output, its result, a failed or lost submit and an authority out of reach. A control that names a job
/// the adapter does not hold (no accepted submit, or its instance ended) panics.
pub struct InMemorySandbox {
    compute: Arc<InMemoryCompute>,
    state: Mutex<SandboxState>,
    #[cfg(test)]
    release_before_lock: Option<Instance>,
}

/// Formats no field, so a formatter runs while the adapter holds no lock.
impl fmt::Debug for InMemorySandbox {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InMemorySandbox")
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct SandboxState {
    severed: bool,
    fault: Option<Fault>,
    jobs: BTreeMap<CorrelationId, Job>,
    submitted: Vec<Submission>,
}

enum Fault {
    Fail(PortErrorKind),
    LoseResponse,
}

struct Job {
    instance: Instance,
    log: Vec<u8>,
}

impl Job {
    /// The adapter holds a job while its instance stands in the compute adapter's live set at this call.
    fn held(&self, compute: &InMemoryCompute) -> bool {
        compute.holds(self.instance)
    }
}

impl SandboxState {
    fn held_job(&self, job: CorrelationId, compute: &InMemoryCompute) -> Option<&Job> {
        self.jobs.get(&job).filter(|held| held.held(compute))
    }

    /// Rows 2 to 5 of `Sandbox::submit`'s order. The caller holds the sandbox lock through this call, so the
    /// check of an accepted id, the read of the instance's liveness and the insert form one step of the sandbox's
    /// state, and overlapping submits of one id accept at most one job.
    fn admit(
        &mut self,
        compute: &InMemoryCompute,
        instance: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        let Entry::Vacant(free) = self.jobs.entry(correlation) else {
            return Ok(Submitted::Duplicate);
        };
        if !compute.holds(instance) {
            return Err(PortError::new(
                PortErrorKind::Refused,
                "the instance is not live",
            ));
        }
        if command.first() != Some(&COMMAND_V1) {
            return Err(PortError::new(
                PortErrorKind::Refused,
                "the command is not of version 1",
            ));
        }
        free.insert(Job {
            instance,
            log: Vec::new(),
        });
        Ok(Submitted::New)
    }
}

/// The kind of a failed answer, so a suite compares answers by kind and leaves the detail aside.
fn error_kind<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

/// The event kind of the arrival that `InMemorySandbox::finish` returns.
const TOOL_RESULT: &str = "tool-result";

#[track_caller]
fn unheld(job: CorrelationId) -> ! {
    panic!("the sandbox does not hold job {job:?}: no submit was accepted or its instance ended")
}

impl InMemorySandbox {
    /// A sandbox with no job, its authority reached, over the instances of `compute`.
    #[must_use]
    pub fn new(compute: Arc<InMemoryCompute>) -> Self {
        Self {
            compute,
            state: Mutex::new(SandboxState::default()),
            #[cfg(test)]
            release_before_lock: None,
        }
    }

    fn state(&self) -> MutexGuard<'_, SandboxState> {
        #[cfg(test)]
        if let Some(instance) = self.release_before_lock {
            super::compute::Compute::release(&*self.compute, instance).expect("release answers");
        }
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Extends the log of `job` by `bytes`, whether or not the authority is severed.
    ///
    /// # Panics
    ///
    /// `append` panics unless an accepted `submit` names `job` and the compute adapter still lists the job's
    /// instance as live.
    #[track_caller]
    pub fn append(&self, job: CorrelationId, bytes: &[u8]) {
        let mut state = self.state();
        if let Some(held) = state
            .jobs
            .get_mut(&job)
            .filter(|held| held.held(&self.compute))
        {
            held.log.extend_from_slice(bytes);
            return;
        }
        drop(state);
        unheld(job);
    }

    /// Returns the arrival that carries the result of `job`, for a test to push into a source; the adapter
    /// publishes nothing. Its delivery key is the 32 lowercase hexadecimal characters of the id's 16 bytes, its
    /// kind `tool-result`, its payload `result` and its correlation id `job`. `finish` acts whether or not the
    /// authority is severed and changes no job and no log byte, so a probe and a read answer after it as they
    /// answered before it.
    ///
    /// # Panics
    ///
    /// `finish` panics unless an accepted `submit` names `job` and the compute adapter still lists the job's
    /// instance as live.
    #[track_caller]
    #[must_use = "the arrival reaches a source only when the test pushes it"]
    pub fn finish(&self, job: CorrelationId, result: &[u8]) -> Arrival {
        let held = self.state().held_job(job, &self.compute).is_some();
        if !held {
            unheld(job);
        }
        let key = format!("{:032x}", u128::from_be_bytes(job.to_bytes()));
        Arrival::new(
            DeliveryKey::new(&key).expect("32 hexadecimal characters make a valid key"),
            EventKind::new(TOOL_RESULT).expect("a valid label"),
            Vec::new(),
            result.to_vec(),
        )
        .with_correlation_id(job)
    }

    /// Arms one fault, replacing an armed one. The next `submit` call takes the arm: reached, it accepts nothing
    /// and answers `kind`; severed, it answers `Unavailable`.
    pub fn fail_next_submit(&self, kind: PortErrorKind) {
        self.state().fault = Some(Fault::Fail(kind));
    }

    /// Arms one fault, replacing an armed one. The next `submit` call takes the arm: reached, it does what it would
    /// do unarmed and answers `OutcomeUnknown` in place of its answer; severed, it answers `Unavailable`.
    pub fn lose_next_submit_response(&self) {
        self.state().fault = Some(Fault::LoseResponse);
    }

    /// Takes the authority out of reach for every instance at once: every `probe` answers `Unknown` and every
    /// `log` and `submit` answers `Unavailable`, and no job, log byte or instance changes.
    pub fn sever(&self) {
        self.state().severed = true;
    }

    /// Brings the authority back in reach.
    pub fn restore(&self) {
        self.state().severed = false;
    }

    /// Every `submit` call in call order, failed calls included.
    #[must_use]
    pub fn submitted(&self) -> Vec<Submission> {
        self.state().submitted.clone()
    }
}

impl Sandbox for InMemorySandbox {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        let mut state = self.state();
        let fault = state.fault.take();
        let answer = if state.severed {
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "the sandbox is out of reach",
            ))
        } else {
            match fault {
                Some(Fault::Fail(kind)) => Err(PortError::new(kind, "the submit failed as armed")),
                Some(Fault::LoseResponse) => {
                    let _replaced_by_the_lost_answer =
                        state.admit(&self.compute, sandbox, correlation, command);
                    Err(PortError::new(
                        PortErrorKind::OutcomeUnknown,
                        "the submit's response was lost",
                    ))
                }
                None => state.admit(&self.compute, sandbox, correlation, command),
            }
        };
        state.submitted.push(Submission {
            instance: sandbox,
            correlation,
            answer: answer.as_ref().copied().map_err(PortError::kind),
        });
        answer
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        let state = self.state();
        if state.severed {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "the sandbox is out of reach",
            ));
        }
        let held = state.held_job(job, &self.compute).ok_or_else(|| {
            PortError::new(PortErrorKind::Refused, "the sandbox holds no such job")
        })?;
        let start = usize::try_from(from)
            .ok()
            .filter(|&start| start <= held.log.len())
            .ok_or_else(|| {
                PortError::new(PortErrorKind::Refused, "the offset is past the log's end")
            })?;
        let end = start.saturating_add(max).min(held.log.len());
        let bytes = held.log[start..end].to_vec();
        let next = from + u64::try_from(bytes.len()).expect("a log's length fits in u64");
        Ok(JobLog { bytes, next })
    }

    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    fn recovery(&self, kind: ResourceKind) -> Recovery {
        match kind {
            ResourceKind::Job => Recovery::Reattach,
            ResourceKind::Workspace => Recovery::Rebuild,
            ResourceKind::Cache => Recovery::Recompute,
        }
    }

    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    fn probe(&self, handle: ResourceHandle) -> Presence {
        let state = self.state();
        if state.severed {
            return Presence::Unknown;
        }
        let live = match handle {
            ResourceHandle::Job(id) => state.held_job(id, &self.compute).is_some(),
            ResourceHandle::Workspace(instance) | ResourceHandle::Cache(instance) => {
                self.compute.holds(instance)
            }
        };
        if live { Presence::Live } else { Presence::Gone }
    }
}

/// The suite panics at the first broken rule. `instance` is a live instance and `commands` are two distinct
/// commands whose byte 0 is `COMMAND_V1`. The caller's precondition: the authority is reached and `instance` is
/// live for the whole call, no fault is armed at the start or during the call, no earlier submit to this adapter
/// value accepted an id minted from `run`, on any instance, and no other caller submits under those ids during
/// the call; a refused submit takes no id. It submits only under correlation ids it mints from `run`. It leaves
/// `instance` live.
pub fn conformance(sandbox: &dyn Sandbox, instance: Instance, commands: [&[u8]; 2], run: u64) {
    submits_once(
        &|correlation, command| sandbox.submit(instance, correlation, command),
        commands,
        run,
    );
}

/// The handle of the resource of `kind` that the suite's job `job` of `instance` names.
#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
const fn handle_of(kind: ResourceKind, job: CorrelationId, instance: Instance) -> ResourceHandle {
    match kind {
        ResourceKind::Job => ResourceHandle::Job(job),
        ResourceKind::Workspace => ResourceHandle::Workspace(instance),
        ResourceKind::Cache => ResourceHandle::Cache(instance),
    }
}

/// The recovery suite panics at the first broken rule. `instance` is a live instance, `end` ends it and `reach`
/// takes the authority out of reach (`false`) and back (`true`). The caller's precondition: the authority is
/// reached at the start, only `reach` and `end` change its reach or the instance's liveness during the call, and
/// the ids minted from `run` are fresh across all instances of this adapter value and reserved for the suite.
/// The caller keeps fault injection disarmed throughout the call. Each kind keeps its first declared recovery
/// across submissions, loss and restoration of reach, and the end of the instance. Retrying a fresh id after
/// an unavailable submit must accept a new job on the live instance. The suite probes the job, workspace and
/// cache of the instance and a job with no accepted submit while the instance is live, while the authority is
/// out of reach and after it is back; after the instance ended it probes the job, the workspace and the cache
/// reached, out of reach and reached again. On a normal return it leaves the authority reached and the instance
/// ended; a broken rule panics at once and can leave the authority out of reach or the instance live.
pub fn conformance_recovery(
    sandbox: &dyn Sandbox,
    instance: Instance,
    end: &dyn Fn(Instance),
    reach: &dyn Fn(bool),
    run: u64,
) {
    let [a, b, c, d] = [1, 2, 3, 4].map(|draw| {
        CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
            .expect("time 0 lies inside the id range")
    });
    let empty = |next| {
        Ok(JobLog {
            bytes: Vec::new(),
            next,
        })
    };
    let [job, workspace, cache] = ResourceKind::ALL.map(|kind| handle_of(kind, a, instance));
    let three = [job, workspace, cache];
    assert_eq!(
        three.map(ResourceHandle::kind),
        ResourceKind::ALL,
        "the suite builds a handle of each kind it names"
    );
    let four = [job, workspace, cache, ResourceHandle::Job(b)];
    let probe = |handle| sandbox.probe(handle);
    let v1: &[u8] = &[COMMAND_V1];

    let recoveries = || ResourceKind::ALL.map(|kind| sandbox.recovery(kind));
    let declared = ResourceKind::ALL.map(|kind| {
        let first = sandbox.recovery(kind);
        assert_eq!(
            sandbox.recovery(kind),
            first,
            "recovery answers the same value on every call"
        );
        first
    });
    let [job_recovery, _, _] = declared;
    assert_eq!(job_recovery, Recovery::Reattach, "a job reattaches");

    assert_eq!(
        sandbox.probe(ResourceHandle::Job(a)),
        Presence::Gone,
        "a job with no accepted submit is gone"
    );
    for command in [&[][..], &[0], &[COMMAND_V1 + 1]] {
        assert_eq!(
            error_kind(sandbox.submit(instance, a, command)),
            Err(PortErrorKind::Refused),
            "a command that is empty or of another version is refused"
        );
    }
    assert_eq!(
        sandbox.probe(ResourceHandle::Job(a)),
        Presence::Gone,
        "a refused submit accepts no job"
    );
    assert_eq!(
        error_kind(sandbox.submit(instance, a, v1)),
        Ok(Submitted::New),
        "a version 1 command on a live instance is accepted"
    );
    let live = [
        Presence::Live,
        Presence::Live,
        Presence::Live,
        Presence::Gone,
    ];
    assert_eq!(
        four.map(probe),
        live,
        "the job, the workspace and the cache of a live instance are live, a job never submitted is gone"
    );
    assert_eq!(
        error_kind(sandbox.log(a, 0, 0)),
        empty(0),
        "a read of 0 bytes returns none"
    );
    assert_eq!(
        error_kind(sandbox.log(b, 0, 1)),
        Err(PortErrorKind::Refused),
        "the log of a job never submitted is refused"
    );
    assert_eq!(
        recoveries(),
        declared,
        "a kind declares the same recovery once the sandbox holds a job"
    );

    reach(false);
    assert_eq!(
        recoveries(),
        declared,
        "a kind declares the same recovery while the authority is out of reach"
    );
    assert_eq!(
        four.map(probe),
        [Presence::Unknown; 4],
        "every probe while the authority is out of reach is unknown, never gone"
    );
    assert_eq!(
        error_kind(sandbox.log(a, 0, 1)),
        Err(PortErrorKind::Unavailable),
        "a log read while the authority is out of reach is unavailable"
    );
    for id in [c, d] {
        assert_eq!(
            error_kind(sandbox.submit(instance, id, v1)),
            Err(PortErrorKind::Unavailable),
            "a submit while the authority is out of reach is unavailable"
        );
    }

    reach(true);
    assert_eq!(
        recoveries(),
        declared,
        "a kind declares the same recovery once the authority is back"
    );
    assert_eq!(
        four.map(probe),
        live,
        "once the authority is back the probes answer as before"
    );
    assert_eq!(
        probe(ResourceHandle::Job(c)),
        Presence::Gone,
        "an unavailable submit accepted nothing"
    );
    assert_eq!(
        error_kind(sandbox.submit(instance, d, v1)),
        Ok(Submitted::New),
        "an unavailable submit leaves its id free for a live retry"
    );
    assert_eq!(
        error_kind(sandbox.log(a, 0, 0)),
        empty(0),
        "the log reads again"
    );

    end(instance);
    assert_eq!(
        three.map(probe),
        [Presence::Gone; 3],
        "the job, the workspace and the cache of an ended instance are gone"
    );
    assert_eq!(
        error_kind(sandbox.log(a, 0, 1)),
        Err(PortErrorKind::Refused),
        "the log of a job of an ended instance is refused"
    );
    assert_eq!(
        error_kind(sandbox.submit(instance, c, v1)),
        Err(PortErrorKind::Refused),
        "a submit on an ended instance is refused"
    );
    assert_eq!(
        error_kind(sandbox.submit(instance, a, v1)),
        Ok(Submitted::Duplicate),
        "a repeat under an accepted id answers Duplicate, an ended instance included"
    );
    assert_eq!(
        recoveries(),
        declared,
        "a kind declares the same recovery after the instance ended"
    );

    reach(false);
    assert_eq!(
        recoveries(),
        declared,
        "a kind declares the same recovery while the ended instance is out of reach"
    );
    assert_eq!(
        three.map(probe),
        [Presence::Unknown; 3],
        "a handle that read gone reads unknown while the authority is out of reach"
    );
    reach(true);
    assert_eq!(
        recoveries(),
        declared,
        "a kind declares the same recovery once the ended instance is reachable again"
    );
    assert_eq!(
        three.map(probe),
        [Presence::Gone; 3],
        "a handle of an ended instance never reads live again"
    );
}

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};

    use super::{
        COMMAND_V1, InMemorySandbox, JobLog, Presence, Recovery, ResourceHandle, ResourceKind,
        Sandbox, Submitted, conformance, conformance_recovery,
    };
    use crate::port_error::{PortError, PortErrorKind};
    use crate::ports::compute::{Compute, InMemoryCompute, Instance};
    use crate::records::{CorrelationId, TaskId, Timestamp};

    fn job(draw: u128) -> CorrelationId {
        CorrelationId::mint(Timestamp::from_millis(7), draw).expect("a time inside the id range")
    }

    fn provisioned() -> (Arc<InMemoryCompute>, InMemorySandbox, Instance) {
        let compute = Arc::new(InMemoryCompute::default());
        let sandbox = InMemorySandbox::new(Arc::clone(&compute));
        let owner = TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range");
        let instance = compute
            .provision(owner, Timestamp::from_millis(60_000))
            .expect("provision answers");
        (compute, sandbox, instance)
    }

    #[test]
    fn the_controls_drop_the_lock_before_they_panic() {
        let (compute, sandbox, instance) = provisioned();
        let ended = job(2);
        assert_eq!(
            sandbox.submit(instance, ended, &[COMMAND_V1]),
            Ok(Submitted::New),
            "submit answers"
        );
        assert_eq!(compute.release(instance), Ok(()), "release answers");
        for unheld in [job(1), ended] {
            let appended = panic::catch_unwind(AssertUnwindSafe(|| sandbox.append(unheld, b"a")));
            assert!(
                appended.is_err(),
                "append panics for a job it does not hold"
            );
            assert!(
                !sandbox.state.is_poisoned(),
                "append drops the lock before it panics"
            );
            let finished = panic::catch_unwind(AssertUnwindSafe(|| sandbox.finish(unheld, b"r")));
            assert!(
                finished.is_err(),
                "finish panics for a job it does not hold"
            );
            assert!(
                !sandbox.state.is_poisoned(),
                "finish drops the lock before it panics"
            );
        }
    }

    #[test]
    fn submit_reads_liveness_after_acquiring_the_lock() {
        let (_compute, mut sandbox, instance) = provisioned();
        sandbox.release_before_lock = Some(instance);
        assert_eq!(
            sandbox
                .submit(instance, job(1), &[COMMAND_V1])
                .map_err(|error| error.kind()),
            Err(PortErrorKind::Refused),
            "the instance ended before submit acquired the sandbox lock"
        );
    }

    /// The port's four methods, in the order of `Flipped::counts`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Method {
        Submit,
        Log,
        Recovery,
        Probe,
    }

    const METHODS: [Method; 4] = [Method::Submit, Method::Log, Method::Recovery, Method::Probe];

    /// One wrong answer: the call of `method` at `index`, counted from 0, answers wrongly in the way that
    /// `variant`, 0 or 1, selects.
    #[derive(Debug, Clone, Copy)]
    struct Flip {
        method: Method,
        index: usize,
        variant: usize,
    }

    /// A standing flaw of a sandbox.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Flaw {
        /// Every probe that did not reach the authority answers `Gone`, the first falsifier of P5-RECOVERY.
        GoneWhenSevered,
        /// A command with this byte 0, or an empty command for `None`, runs as a version 1 command.
        Accepts(Option<u8>),
        WorkspaceChangesAfterTwoReads,
        WorkspaceChangesOnConsecutiveRead,
        WorkspaceChangesWhileRestoredAndLive,
    }

    /// An in-memory sandbox that counts its calls by method, answers one of them wrongly and has one standing
    /// flaw. The wrapped adapter runs every call, so its jobs and logs are those of a sound sandbox.
    struct Flipped {
        inner: InMemorySandbox,
        flip: Option<Flip>,
        flaw: Option<Flaw>,
        counts: Mutex<[usize; 4]>,
        probed: Mutex<Vec<ResourceKind>>,
        workspace_reads: AtomicUsize,
        restored: AtomicBool,
    }

    impl Flipped {
        fn over(inner: InMemorySandbox, flip: Option<Flip>) -> Self {
            Self {
                inner,
                flip,
                flaw: None,
                counts: Mutex::default(),
                probed: Mutex::default(),
                workspace_reads: AtomicUsize::default(),
                restored: AtomicBool::default(),
            }
        }

        /// Counts one call of `method` and returns the variant of its wrong answer where this call takes one.
        fn turn(&self, method: Method) -> Option<usize> {
            let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
            let index = counts[method as usize];
            counts[method as usize] += 1;
            self.flip
                .filter(|flip| flip.method == method && flip.index == index)
                .map(|flip| flip.variant)
        }

        fn counts(&self) -> [usize; 4] {
            *self.counts.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    fn flipped(kind: PortErrorKind) -> PortError {
        PortError::new(kind, "a flipped answer")
    }

    impl Sandbox for Flipped {
        fn submit(
            &self,
            sandbox: Instance,
            correlation: CorrelationId,
            command: &[u8],
        ) -> Result<Submitted, PortError> {
            let command = match self.flaw {
                Some(Flaw::Accepts(version)) if command.first().copied() == version => {
                    &[COMMAND_V1][..]
                }
                _ => command,
            };
            let answer = self.inner.submit(sandbox, correlation, command);
            let kind = answer.as_ref().map_err(PortError::kind);
            match (self.turn(Method::Submit), kind) {
                (None, _) => answer,
                (Some(0), Ok(Submitted::New)) => Ok(Submitted::Duplicate),
                (Some(0), Ok(Submitted::Duplicate)) => Ok(Submitted::New),
                (Some(0), Err(PortErrorKind::Refused)) => Err(flipped(PortErrorKind::Unavailable)),
                (Some(0), Err(_)) => Err(flipped(PortErrorKind::Refused)),
                (Some(_), Ok(_)) => Err(flipped(PortErrorKind::Unavailable)),
                (Some(_), Err(_)) => Ok(Submitted::New),
            }
        }

        fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
            let answer = self.inner.log(job, from, max);
            match (self.turn(Method::Log), answer) {
                (None, answer) => answer,
                (Some(0), Ok(log)) => Ok(JobLog {
                    next: log.next + 1,
                    ..log
                }),
                (Some(_), Ok(mut log)) => {
                    log.bytes.push(0);
                    Ok(log)
                }
                (Some(0), Err(error)) if error.kind() == PortErrorKind::Refused => {
                    Err(flipped(PortErrorKind::Unavailable))
                }
                (Some(0), Err(_)) => Err(flipped(PortErrorKind::Refused)),
                (Some(_), Err(_)) => Ok(JobLog {
                    bytes: Vec::new(),
                    next: from,
                }),
            }
        }

        #[deny(
            clippy::wildcard_enum_match_arm,
            clippy::match_wildcard_for_single_variants
        )]
        fn recovery(&self, kind: ResourceKind) -> Recovery {
            let answer = self.inner.recovery(kind);
            let flip = self.turn(Method::Recovery);
            let workspace = kind == ResourceKind::Workspace;
            let changed = match self.flaw {
                Some(Flaw::WorkspaceChangesAfterTwoReads) => {
                    workspace && self.workspace_reads.fetch_add(1, Ordering::Relaxed) < 2
                }
                Some(Flaw::WorkspaceChangesOnConsecutiveRead) => {
                    self.workspace_reads
                        .swap(usize::from(workspace), Ordering::Relaxed)
                        == 1
                        && workspace
                }
                Some(Flaw::WorkspaceChangesWhileRestoredAndLive) => {
                    workspace
                        && self.restored.load(Ordering::Relaxed)
                        && !self.inner.compute.live().is_empty()
                }
                _ => false,
            };
            if changed {
                return Recovery::Recompute;
            }
            let others = match answer {
                Recovery::Reattach => [Recovery::Rebuild, Recovery::Recompute],
                Recovery::Rebuild => [Recovery::Recompute, Recovery::Reattach],
                Recovery::Recompute => [Recovery::Reattach, Recovery::Rebuild],
            };
            flip.map_or(answer, |variant| others[variant])
        }

        #[deny(
            clippy::wildcard_enum_match_arm,
            clippy::match_wildcard_for_single_variants
        )]
        fn probe(&self, handle: ResourceHandle) -> Presence {
            self.probed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(handle.kind());
            let answer = self.inner.probe(handle);
            let others = match answer {
                Presence::Unknown => [Presence::Gone, Presence::Live],
                Presence::Gone => [Presence::Live, Presence::Unknown],
                Presence::Live => [Presence::Unknown, Presence::Gone],
            };
            let flip = self.turn(Method::Probe);
            if self.flaw == Some(Flaw::GoneWhenSevered) && answer == Presence::Unknown {
                return Presence::Gone;
            }
            flip.map_or(answer, |variant| others[variant])
        }
    }

    /// Runs the recovery suite over a fresh pair, ended by `release`, and returns its calls by method and the
    /// kind of each handle it probed.
    fn recovery_run(flip: Option<Flip>, flaw: Option<Flaw>) -> ([usize; 4], Vec<ResourceKind>) {
        let (compute, inner, instance) = provisioned();
        let sandbox = Flipped {
            flaw,
            ..Flipped::over(inner, flip)
        };
        let end = |ended| assert_eq!(compute.release(ended), Ok(()), "release answers");
        let reach = |reached| {
            sandbox.restored.store(reached, Ordering::Relaxed);
            if reached {
                sandbox.inner.restore();
            } else {
                sandbox.inner.sever();
            }
        };
        conformance_recovery(&sandbox, instance, &end, &reach, 1);
        let probed = sandbox
            .probed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        (sandbox.counts(), probed)
    }

    #[test]
    fn the_recovery_suite_judges_every_answer_it_reads() {
        let (calls, probed) = recovery_run(None, None);
        assert_eq!(
            calls,
            [9, 5, 24, 24],
            "the suite's seven steps make 9 submits, 5 log reads, 24 recovery reads and 24 probes"
        );
        let probes_of = |kind| probed.iter().filter(|&&probed| probed == kind).count();
        assert_eq!(
            ResourceKind::ALL.map(probes_of),
            [12, 6, 6],
            "the suite probes a job 12 times and the workspace and the cache 6 times each"
        );
        for (method, count) in METHODS.into_iter().zip(calls) {
            for index in 0..count {
                for variant in 0..2 {
                    let flip = Flip {
                        method,
                        index,
                        variant,
                    };
                    let run = panic::catch_unwind(|| recovery_run(Some(flip), None));
                    assert!(
                        run.is_err(),
                        "the suite fails a sandbox that gives one wrong answer: {flip:?}"
                    );
                }
            }
        }
    }

    /// The message of the rule that fails a sandbox with the standing flaw `flaw`.
    fn broken_rule(flaw: Flaw) -> String {
        let caught = panic::catch_unwind(|| recovery_run(None, Some(flaw)))
            .expect_err("the suite fails the sandbox");
        caught
            .downcast_ref::<String>()
            .expect("the suite panics with a message")
            .clone()
    }

    #[test]
    fn recovery_changes_on_a_consecutive_workspace_read() {
        let message = broken_rule(Flaw::WorkspaceChangesOnConsecutiveRead);
        assert!(
            message.contains("recovery answers the same value on every call"),
            "{message}"
        );
    }

    #[test]
    fn recovery_changes_after_two_equal_workspace_reads() {
        let message = broken_rule(Flaw::WorkspaceChangesAfterTwoReads);
        assert!(
            message.contains("once the sandbox holds a job"),
            "{message}"
        );
    }

    #[test]
    fn recovery_changes_only_while_restored_and_live() {
        let message = broken_rule(Flaw::WorkspaceChangesWhileRestoredAndLive);
        assert!(message.contains("once the authority is back"), "{message}");
    }

    #[test]
    fn the_recovery_suite_fails_a_failed_probe_mapped_to_gone() {
        let message = broken_rule(Flaw::GoneWhenSevered);
        assert!(
            message
                .contains("every probe while the authority is out of reach is unknown, never gone"),
            "the severed step reports the failed probe mapped to gone: {message}"
        );
    }

    #[test]
    fn the_recovery_suite_fails_a_sandbox_that_runs_a_command_of_another_version() {
        for accepted in [None, Some(0), Some(COMMAND_V1 + 1)] {
            let message = broken_rule(Flaw::Accepts(accepted));
            assert!(
                message.contains("a command that is empty or of another version is refused"),
                "the live step reports the accepted command with byte 0 {accepted:?}: {message}"
            );
        }
    }

    /// Runs the submit suite over a fresh pair and returns the count of its submits.
    fn submit_run(flip: Option<Flip>) -> usize {
        let (_compute, inner, instance) = provisioned();
        let sandbox = Flipped::over(inner, flip);
        conformance(&sandbox, instance, [b"\x01one", b"\x01two"], 1);
        sandbox.counts()[Method::Submit as usize]
    }

    #[test]
    fn the_submit_suite_judges_every_answer_it_reads() {
        let submits = submit_run(None);
        assert!(submits > 0, "the suite submits through the sandbox");
        for index in 0..submits {
            for variant in 0..2 {
                let flip = Flip {
                    method: Method::Submit,
                    index,
                    variant,
                };
                let run = panic::catch_unwind(|| submit_run(Some(flip)));
                assert!(
                    run.is_err(),
                    "the suite fails a sandbox that gives one wrong answer: {flip:?}"
                );
            }
        }
    }
}
