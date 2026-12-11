//! `Sandbox` runs a command as a job of a compute instance under the correlation id of the wait that its result
//! settles; `Submitted` states the repeat rule, and `probe` keeps a failed reach apart from a gone resource.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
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
/// accepted. The derived order is `Unknown < Gone < Live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    /// bytes after byte 0 are the adapter's. The sandbox's compute backend issued the `sandbox` handle. After
    /// `OutcomeUnknown`, the sandbox may already have accepted a job under `correlation`, and a retry under
    /// `correlation` returns `New` or `Duplicate`. See `Submitted` for the repeat rule.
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
    /// its instance is live, with or without a job, and `Gone` otherwise. While the authority is reached, a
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
#[derive(Debug)]
pub struct InMemorySandbox {
    compute: Arc<InMemoryCompute>,
    state: Mutex<SandboxState>,
}

#[derive(Debug, Default)]
struct SandboxState {
    severed: bool,
    fault: Option<Fault>,
    jobs: BTreeMap<CorrelationId, Job>,
    submitted: Vec<Submission>,
}

impl SandboxState {
    fn held_job(&mut self, job: CorrelationId, compute: &InMemoryCompute) -> Option<&mut Job> {
        self.jobs
            .get_mut(&job)
            .filter(|held| compute.holds(held.instance))
    }
}

#[derive(Debug)]
enum Fault {
    Fail(PortErrorKind),
    LoseResponse,
}

#[derive(Debug)]
struct Job {
    instance: Instance,
    log: Vec<u8>,
}

/// The kind of a failed answer, so a suite compares answers by kind and leaves the detail aside.
fn error_kind<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

/// The event kind of the arrival that `InMemorySandbox::finish` returns.
const TOOL_RESULT: &str = "tool-result";

#[track_caller]
fn unheld(job: CorrelationId) -> ! {
    panic!(
        "the sandbox holds the job {job:?}: an accepted submit names it and its instance is live"
    )
}

/// The caller holds the sandbox lock from its read of `live` through this call, so the read, the check of an
/// accepted id and the insert of a new job form one step of the sandbox's state, and overlapping submits of one id
/// accept one job.
fn admit_job(
    jobs: &mut BTreeMap<CorrelationId, Job>,
    live: bool,
    instance: Instance,
    correlation: CorrelationId,
    command: &[u8],
) -> Result<Submitted, PortError> {
    let Entry::Vacant(free) = jobs.entry(correlation) else {
        return Ok(Submitted::Duplicate);
    };
    if !live {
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

impl InMemorySandbox {
    /// A sandbox with no job, its authority reached, over the instances of `compute`.
    #[must_use]
    pub fn new(compute: Arc<InMemoryCompute>) -> Self {
        Self {
            compute,
            state: Mutex::new(SandboxState::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, SandboxState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Extends the log of `job` by `bytes`.
    ///
    /// # Panics
    ///
    /// `append` panics unless an accepted `submit` names `job` and the compute adapter still lists the job's
    /// instance as live.
    #[track_caller]
    pub fn append(&self, job: CorrelationId, bytes: &[u8]) {
        let mut state = self.state();
        if let Some(held) = state.held_job(job, &self.compute) {
            held.log.extend_from_slice(bytes);
            return;
        }
        drop(state);
        unheld(job);
    }

    /// Returns the arrival that carries the result of `job`, for a test to push into a source; the adapter
    /// publishes nothing. Its delivery key is the 32 lowercase hexadecimal characters of the id's 16 bytes, its
    /// kind `tool-result`, its payload `result` and its correlation id `job`. The job keeps its state: it still
    /// probes `Live` and its log still reads.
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
            let live = self.compute.holds(sandbox);
            match fault {
                Some(Fault::Fail(kind)) => Err(PortError::new(kind, "the submit failed as armed")),
                Some(Fault::LoseResponse) => {
                    let _replaced_by_the_lost_answer =
                        admit_job(&mut state.jobs, live, sandbox, correlation, command);
                    Err(PortError::new(
                        PortErrorKind::OutcomeUnknown,
                        "the submit's response was lost",
                    ))
                }
                None => admit_job(&mut state.jobs, live, sandbox, correlation, command),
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
        let mut state = self.state();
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
        let mut state = self.state();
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
/// live for the whole call, and no earlier submit to this adapter value accepted an id minted from `run`, on any
/// instance. It submits only under correlation ids it mints from `run`. It leaves `instance` live.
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
/// no earlier submit to this adapter value accepted an id minted from `run`, on any instance. It mints its ids
/// from `run` as `conformance` does. It checks the declared recoveries, then probes one handle of each kind and a
/// job with no accepted submit while the instance is live, while the authority is out of reach, after it is back
/// and after the instance ended. On a normal return it leaves the authority reached and the instance ended; a
/// broken rule panics at once and can leave the authority out of reach or the instance live.
pub fn conformance_recovery(
    sandbox: &dyn Sandbox,
    instance: Instance,
    end: &dyn Fn(Instance),
    reach: &dyn Fn(bool),
    run: u64,
) {
    let [a, b, c] = [1, 2, 3].map(|draw| {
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
    let four = [job, workspace, cache, ResourceHandle::Job(b)];
    let probe = |handle| sandbox.probe(handle);
    let v1: &[u8] = &[COMMAND_V1];

    for kind in ResourceKind::ALL {
        assert_eq!(
            sandbox.recovery(kind),
            sandbox.recovery(kind),
            "recovery answers the same value on every call"
        );
    }
    assert_eq!(
        sandbox.recovery(ResourceKind::Job),
        Recovery::Reattach,
        "a job reattaches"
    );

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

    reach(false);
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
    assert_eq!(
        error_kind(sandbox.submit(instance, c, v1)),
        Err(PortErrorKind::Unavailable),
        "a submit while the authority is out of reach is unavailable"
    );

    reach(true);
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

    reach(false);
    assert_eq!(
        three.map(probe),
        [Presence::Unknown; 3],
        "a handle that read gone reads unknown while the authority is out of reach"
    );
    reach(true);
    assert_eq!(
        three.map(probe),
        [Presence::Gone; 3],
        "a handle of an ended instance never reads live again"
    );
}
