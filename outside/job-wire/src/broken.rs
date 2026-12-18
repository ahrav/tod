use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::sandbox::{
    COMMAND_V1, JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
};
use tod_core::records::{CorrelationId, TaskId, Timestamp};

use crate::backend::{Ask, Id, Line, Lost, PAGE, Reply};
use crate::{WireCompute, WireSandbox, correlation, handle_of, lost};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Flaw {
    HeldUnsorted,
    HeldEveryOwner,
    HeldKeepsEnded,
    HeldComparesTime,
    HeldRoundsUntil,
    HeldEmptyUnreached,
    ReleaseLeaves,
    ReleaseEndedRefused,
    ProvisionReuses,
    LostProvisionUnavailable,
    UntilFromOwnTerm,
    KeyPerInstance,
    InstanceBeforeDuplicate,
    CommandBeforeDuplicate,
    RepeatIsNew,
    AcceptsOtherVersion,
    AcceptsEmpty,
    RefusalTakesId,
    EndedRefusalTakesId,
    UnavailableTakesId,
    LostSubmitUnavailable,
    UnreachedSubmitUnknown,
    DeclinedIsRefused,
    CheckThenAct,
    ProbeGoneUnreached,
    ProbeLostIsGone,
    ProbeFromMemory,
    ProbeKeepsGone,
    WorkspaceNeedsJob,
    LogAfterEnd,
    LogEmptyPastEnd,
    LogNextPlusMax,
    LogStopsAtPage,
    LogLossyText,
    LogUnreachedRefused,
    JobRebuilds,
    RecoveryFollowsReach,
}

pub const COMPUTE_FLAWS: usize = 11;

/// Each flaw with the sentence of its port's text that it breaks. The first `COMPUTE_FLAWS` rows are flaws of
/// the compute adapter and the rest are flaws of the sandbox adapter.
pub const FLAWS: [(Flaw, &str); 37] = [
    (
        Flaw::HeldUnsorted,
        "held returns the instances in the order of their handles",
    ),
    (Flaw::HeldEveryOwner, "held returns the instances of owner"),
    (Flaw::HeldKeepsEnded, "an ended instance leaves held"),
    (Flaw::HeldComparesTime, "held compares no time"),
    (
        Flaw::HeldRoundsUntil,
        "held returns each instance with its until",
    ),
    (
        Flaw::HeldEmptyUnreached,
        "held returns a PortError for a failed read",
    ),
    (Flaw::ReleaseLeaves, "release ends instance"),
    (
        Flaw::ReleaseEndedRefused,
        "releasing an instance that has ended answers Ok",
    ),
    (
        Flaw::ProvisionReuses,
        "provision starts a new instance on every call",
    ),
    (
        Flaw::LostProvisionUnavailable,
        "Unavailable: the adapter knows the call took no effect",
    ),
    (
        Flaw::UntilFromOwnTerm,
        "a backend ends an instance once its own clock reaches the instance's until",
    ),
    (
        Flaw::KeyPerInstance,
        "the key is the correlation id alone, across instances",
    ),
    (
        Flaw::InstanceBeforeDuplicate,
        "an earlier accepted submit answers Duplicate, an ended instance included",
    ),
    (
        Flaw::CommandBeforeDuplicate,
        "an earlier accepted submit answers Duplicate, whatever command the repeat names",
    ),
    (
        Flaw::RepeatIsNew,
        "an earlier accepted submit under correlation answers Duplicate",
    ),
    (
        Flaw::AcceptsOtherVersion,
        "a command whose byte 0 is not COMMAND_V1 answers Refused",
    ),
    (
        Flaw::AcceptsEmpty,
        "a command that is empty answers Refused",
    ),
    (Flaw::RefusalTakesId, "a refused submit takes no id"),
    (
        Flaw::EndedRefusalTakesId,
        "a call that fails with Refused changes nothing under the id",
    ),
    (
        Flaw::UnavailableTakesId,
        "a call that fails with Unavailable changes nothing under the id",
    ),
    (
        Flaw::LostSubmitUnavailable,
        "a call that fails with Unavailable accepts nothing",
    ),
    (
        Flaw::UnreachedSubmitUnknown,
        "an authority that is not reached answers Unavailable",
    ),
    (
        Flaw::DeclinedIsRefused,
        "Unavailable: it declined the call on a condition that can pass",
    ),
    (
        Flaw::CheckThenAct,
        "overlapping submits of one id accept at most one job",
    ),
    (
        Flaw::ProbeGoneUnreached,
        "probe answers Unknown where the authority is not reached",
    ),
    (
        Flaw::ProbeLostIsGone,
        "a probe that gets no valid answer from the authority is Unknown",
    ),
    (
        Flaw::ProbeFromMemory,
        "a job is Live where its instance is live, and Gone otherwise",
    ),
    (
        Flaw::ProbeKeepsGone,
        "a job id with no accepted submit reads Live once a submit under it is accepted",
    ),
    (
        Flaw::WorkspaceNeedsJob,
        "a workspace or a cache is Live where its instance is live, with or without a job",
    ),
    (
        Flaw::LogAfterEnd,
        "log answers Refused where the job's instance ended",
    ),
    (
        Flaw::LogEmptyPastEnd,
        "log answers Refused where from is past the end",
    ),
    (
        Flaw::LogNextPlusMax,
        "next is from plus the count of the bytes returned",
    ),
    (
        Flaw::LogStopsAtPage,
        "log returns at least one byte where from is before the end and max is above 0",
    ),
    (Flaw::LogLossyText, "log returns bytes of the job's output"),
    (
        Flaw::LogUnreachedRefused,
        "log answers Unavailable where the authority is not reached",
    ),
    (Flaw::JobRebuilds, "a job is Reattach"),
    (
        Flaw::RecoveryFollowsReach,
        "recovery answers the same value on every call",
    ),
];

fn changed(error: PortError, from: PortErrorKind, mark: &str, to: PortErrorKind) -> PortError {
    if error.kind() == from && error.detail().contains(mark) {
        PortError::new(to, error.detail())
    } else {
        error
    }
}

fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

pub struct BrokenCompute {
    flaw: Flaw,
    inner: WireCompute,
    line: Line,
    bound: Duration,
    issued: Mutex<Vec<(TaskId, LiveInstance)>>,
}

impl BrokenCompute {
    #[must_use]
    pub fn new(flaw: Flaw, line: Line, bound: Duration) -> Self {
        Self {
            flaw,
            inner: WireCompute::new(line.clone(), bound),
            line,
            bound,
            issued: Mutex::default(),
        }
    }

    fn issued(&self) -> MutexGuard<'_, Vec<(TaskId, LiveInstance)>> {
        self.issued.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn clock(&self) -> Result<u64, PortError> {
        match self.line.ask(Ask::Clock, self.bound) {
            Ok(Reply::Clock(now)) => Ok(now),
            other => Err(lost(other)),
        }
    }

    fn listed(&self, owner: Option<TaskId>, sort: bool) -> Result<Vec<LiveInstance>, PortError> {
        let owner = owner.map(TaskId::to_bytes);
        match self.line.ask(Ask::List { owner }, self.bound) {
            Ok(Reply::Listed(mut rows)) => {
                if sort {
                    rows.sort_unstable();
                }
                let live = rows.into_iter().map(|(handle, until)| LiveInstance {
                    instance: Instance::new(handle),
                    until: Timestamp::from_millis(until),
                });
                Ok(live.collect())
            }
            other => Err(lost(other)),
        }
    }
}

impl Compute for BrokenCompute {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        match self.flaw {
            Flaw::ProvisionReuses => {
                let held = self.inner.held(owner).unwrap_or_default();
                match held.iter().find(|live| live.until == until) {
                    Some(live) => Ok(live.instance),
                    None => self.inner.provision(owner, until),
                }
            }
            Flaw::LostProvisionUnavailable => {
                let answer = self.inner.provision(owner, until);
                let (from, to) = (PortErrorKind::OutcomeUnknown, PortErrorKind::Unavailable);
                answer.map_err(|error| changed(error, from, "", to))
            }
            Flaw::UntilFromOwnTerm => {
                let own = self.clock()?.saturating_add(3_600_000);
                self.inner.provision(owner, Timestamp::from_millis(own))
            }
            Flaw::HeldKeepsEnded => {
                let instance = self.inner.provision(owner, until)?;
                self.issued()
                    .push((owner, LiveInstance { instance, until }));
                Ok(instance)
            }
            _ => self.inner.provision(owner, until),
        }
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        match self.flaw {
            Flaw::HeldUnsorted => self.listed(Some(owner), false),
            Flaw::HeldEveryOwner => self.listed(None, true),
            Flaw::HeldKeepsEnded => {
                let mut held = self.inner.held(owner)?;
                let issued = self.issued();
                let own = issued.iter().filter(|(holder, _)| *holder == owner);
                held.extend(own.map(|&(_, live)| live));
                held.sort_by_key(|live| live.instance);
                held.dedup_by_key(|live| live.instance);
                Ok(held)
            }
            Flaw::HeldComparesTime => {
                let held = self.inner.held(owner)?;
                let margin = self.clock()?.saturating_add(1_000);
                let inside = held
                    .into_iter()
                    .filter(|live| live.until.as_millis() > margin);
                Ok(inside.collect())
            }
            Flaw::HeldRoundsUntil => {
                let held = self.inner.held(owner)?.into_iter();
                let rounded = held.map(|live| LiveInstance {
                    until: Timestamp::from_millis(live.until.as_millis() / 1_000 * 1_000),
                    ..live
                });
                Ok(rounded.collect())
            }
            Flaw::HeldEmptyUnreached => Ok(self.inner.held(owner).unwrap_or_default()),
            _ => self.inner.held(owner),
        }
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        match self.flaw {
            Flaw::ReleaseLeaves => Ok(()),
            Flaw::ReleaseEndedRefused => {
                let handle = handle_of(instance);
                match self.line.ask(Ask::Instance { handle }, self.bound) {
                    Ok(Reply::Up) => self.inner.release(instance),
                    Ok(Reply::Down | Reply::Never) => Err(refused("the instance is not live")),
                    other => Err(lost(other)),
                }
            }
            Flaw::HeldKeepsEnded => {
                self.inner.release(instance)?;
                self.issued().retain(|(_, live)| live.instance != instance);
                Ok(())
            }
            _ => self.inner.release(instance),
        }
    }
}

#[derive(Default)]
struct Seen {
    taken: HashSet<Id>,
    on: HashMap<Id, u64>,
    gone: HashSet<Id>,
    copy: HashMap<Id, Vec<u8>>,
}

pub struct BrokenSandbox {
    flaw: Flaw,
    inner: WireSandbox,
    line: Line,
    bound: Duration,
    seen: Mutex<Seen>,
}

fn keyed(job: CorrelationId, handle: u64) -> CorrelationId {
    let mut id = job.to_bytes();
    for (byte, mask) in id[6..8]
        .iter_mut()
        .zip((handle as u16 | 0x8000).to_be_bytes())
    {
        *byte ^= mask;
    }
    correlation(id)
}

impl BrokenSandbox {
    #[must_use]
    pub fn new(flaw: Flaw, line: Line, bound: Duration) -> Self {
        Self {
            flaw,
            inner: WireSandbox::new(line.clone(), bound),
            line,
            bound,
            seen: Mutex::default(),
        }
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reached(&self) -> Result<(), PortError> {
        match self.line.ask(Ask::Clock, self.bound) {
            Ok(Reply::Clock(_)) => Ok(()),
            other => Err(lost(other)),
        }
    }

    fn judge(
        &self,
        sandbox: Instance,
        job: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        let (id, handle) = (job.to_bytes(), handle_of(sandbox));
        let valid = command.first() == Some(&COMMAND_V1);
        let sound = || self.inner.submit(sandbox, job, command);
        let (unavailable, unknown) = (PortErrorKind::Unavailable, PortErrorKind::OutcomeUnknown);
        match self.flaw {
            Flaw::KeyPerInstance => match self.seen().on.get(&id).copied() {
                Some(first) if first != handle => {
                    self.inner.submit(sandbox, keyed(job, handle), command)
                }
                _ => sound(),
            },
            Flaw::InstanceBeforeDuplicate => {
                match self.line.ask(Ask::Instance { handle }, self.bound) {
                    Ok(Reply::Up) => sound(),
                    Ok(Reply::Down | Reply::Never) => Err(refused("the instance is not live")),
                    other => Err(lost(other)),
                }
            }
            Flaw::CommandBeforeDuplicate if !valid => {
                self.reached()?;
                Err(refused("the command is not of version 1"))
            }
            Flaw::RepeatIsNew => sound().map(|_| Submitted::New),
            Flaw::AcceptsOtherVersion if !valid && !command.is_empty() => {
                let mut read = command.to_vec();
                read[0] = COMMAND_V1;
                self.inner.submit(sandbox, job, &read)
            }
            Flaw::AcceptsEmpty if command.is_empty() => {
                self.inner.submit(sandbox, job, &[COMMAND_V1])
            }
            Flaw::RefusalTakesId | Flaw::EndedRefusalTakesId | Flaw::UnavailableTakesId => {
                if self.seen().taken.contains(&id) {
                    return Ok(Submitted::Duplicate);
                }
                let answer = sound();
                let kind = answer.as_ref().err().map(PortError::kind);
                let takes = match (self.flaw, kind) {
                    (Flaw::RefusalTakesId, Some(PortErrorKind::Refused)) => true,
                    (Flaw::EndedRefusalTakesId, Some(PortErrorKind::Refused)) => valid,
                    (Flaw::UnavailableTakesId, Some(PortErrorKind::Unavailable)) => true,
                    _ => false,
                };
                if takes {
                    self.seen().taken.insert(id);
                }
                answer
            }
            Flaw::LostSubmitUnavailable => {
                sound().map_err(|error| changed(error, unknown, "", unavailable))
            }
            Flaw::UnreachedSubmitUnknown => {
                sound().map_err(|error| changed(error, unavailable, "not reached", unknown))
            }
            Flaw::DeclinedIsRefused => sound()
                .map_err(|error| changed(error, unavailable, "declined", PortErrorKind::Refused)),
            Flaw::CheckThenAct if valid => match self.line.ask(Ask::Has { id }, self.bound) {
                Ok(Reply::Has(true)) => Ok(Submitted::Duplicate),
                Ok(Reply::Has(false)) => {
                    std::thread::sleep(Duration::from_millis(2));
                    sound().map(|_| Submitted::New)
                }
                other => Err(lost(other)),
            },
            _ => sound(),
        }
    }

    fn copied(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        let id = job.to_bytes();
        match self.inner.log(job, from, max) {
            Ok(log) => {
                let mut seen = self.seen();
                let copy = seen.copy.entry(id).or_default();
                if from as usize == copy.len() {
                    copy.extend_from_slice(&log.bytes);
                }
                Ok(log)
            }
            Err(error) if error.detail().contains("no such job") => {
                let seen = self.seen();
                if !seen.on.contains_key(&id) {
                    return Err(error);
                }
                let copy = seen.copy.get(&id).map_or(&[][..], Vec::as_slice);
                let start = usize::try_from(from)
                    .ok()
                    .filter(|&start| start <= copy.len());
                let start = start.ok_or_else(|| refused("the offset is past the log's end"))?;
                let bytes = copy[start..start.saturating_add(max).min(copy.len())].to_vec();
                let next = from + bytes.len() as u64;
                Ok(JobLog { bytes, next })
            }
            Err(error) => Err(error),
        }
    }
}

impl Sandbox for BrokenSandbox {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        let answer = self.judge(sandbox, correlation, command);
        if answer == Ok(Submitted::New) {
            let mut seen = self.seen();
            seen.on
                .entry(correlation.to_bytes())
                .or_insert(handle_of(sandbox));
        }
        answer
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        let sound = || self.inner.log(job, from, max);
        let empty = JobLog {
            bytes: Vec::new(),
            next: from,
        };
        match self.flaw {
            Flaw::LogAfterEnd => self.copied(job, from, max),
            Flaw::LogEmptyPastEnd => match sound() {
                Err(error) if error.detail().contains("past the log's end") => Ok(empty),
                other => other,
            },
            Flaw::LogNextPlusMax => sound().map(|log| JobLog {
                next: from.saturating_add(max as u64),
                ..log
            }),
            Flaw::LogStopsAtPage if from >= PAGE as u64 => {
                self.inner.log(job, from, 0).map(|_| empty)
            }
            Flaw::LogStopsAtPage => self.inner.log(job, from, max.min(PAGE - from as usize)),
            Flaw::LogLossyText => sound().map(|mut log| {
                for byte in &mut log.bytes {
                    if *byte >= 0x80 {
                        *byte = b'?';
                    }
                }
                log
            }),
            Flaw::LogUnreachedRefused => sound().map_err(|error| {
                let from = PortErrorKind::Unavailable;
                changed(error, from, "not reached", PortErrorKind::Refused)
            }),
            _ => sound(),
        }
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        match (self.flaw, kind) {
            (Flaw::JobRebuilds, ResourceKind::Job) => Recovery::Rebuild,
            (Flaw::RecoveryFollowsReach, ResourceKind::Cache) if self.reached().is_err() => {
                Recovery::Rebuild
            }
            _ => self.inner.recovery(kind),
        }
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        let sound = self.inner.probe(handle);
        match (self.flaw, handle) {
            (Flaw::ProbeGoneUnreached, _) if sound == Presence::Unknown => Presence::Gone,
            (Flaw::ProbeLostIsGone, _) if sound == Presence::Unknown => {
                match self.line.ask(Ask::Clock, self.bound) {
                    Err(Lost::Unreached) => Presence::Unknown,
                    _ => Presence::Gone,
                }
            }
            (Flaw::ProbeFromMemory, ResourceHandle::Job(job)) if sound != Presence::Unknown => {
                if self.seen().on.contains_key(&job.to_bytes()) {
                    Presence::Live
                } else {
                    Presence::Gone
                }
            }
            (Flaw::ProbeKeepsGone, ResourceHandle::Job(job)) if sound != Presence::Unknown => {
                let mut seen = self.seen();
                if sound == Presence::Gone {
                    seen.gone.insert(job.to_bytes());
                }
                if seen.gone.contains(&job.to_bytes()) {
                    Presence::Gone
                } else {
                    sound
                }
            }
            (
                Flaw::WorkspaceNeedsJob,
                ResourceHandle::Workspace(instance) | ResourceHandle::Cache(instance),
            ) if sound == Presence::Live => {
                let handle = handle_of(instance);
                if self.seen().on.values().any(|on| *on == handle) {
                    Presence::Live
                } else {
                    Presence::Gone
                }
            }
            _ => sound,
        }
    }
}
