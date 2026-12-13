//! The caller steps `Worker` one pass at a time for one untrusted run. Each pass seeks work, follows the wake
//! path (`claim`, `reconcile_task`, `wake_context`, `submit`), or relays at most one request of the run under
//! the worker's lease, acting as the lease's task. Each pass judges time by one reading of the store's clock at
//! its top.
//!
//! Across passes, the worker retains the phase, lease, run id, deadline, unknown-submit count for the wake, and
//! page key for each source.

use std::fmt;
use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::PageLimit;
use tod_core::ports::runner::{RunPoll, Runner, Submitted};
use tod_core::ports::wiring::Ports;
use tod_core::records::{CorrelationId, Key, SourceId, Timestamp, WorkerId};
use tod_core::verbs::{LEASE_TERM_MS, Lease};

use crate::{Kernel, KernelError};

mod inbox;
mod relay;

/// Renewal becomes due when the store's clock reaches the lease's expiry minus `RENEW_AHEAD_MS`.
const RENEW_AHEAD_MS: u64 = LEASE_TERM_MS / 3 * 2;

/// The third unknown submit of one wake ends it.
const UNKNOWN_SUBMITS: u8 = 3;

/// `turns` caps the requests relayed to one run. `deadline_ms` counts store time from the pass that started
/// the run. `page` bounds `next_work`, the take-in's page and the `max` of `intake`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunLimits {
    pub turns: u32,
    pub deadline_ms: u64,
    pub page: PageLimit,
}

impl RunLimits {
    #[must_use]
    pub const fn new(turns: u32, deadline_ms: u64, page: PageLimit) -> Self {
        Self {
            turns,
            deadline_ms,
            page,
        }
    }
}

/// `renewed` is true where the pass called `renew`, whatever `renew` answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerPass {
    pub renewed: bool,
    pub did: PassKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassKind {
    /// The worker stays in the seeking phase.
    Idle,
    /// The worker acquired a claim while seeking.
    Claimed,
    /// The runner accepted the run.
    Started,
    /// The phase stays as it was.
    Quiet,
    Relayed(Turn),
    /// The run or the wake ended, and the next pass seeks.
    Ended(EndCause),
}

/// `refused` holds the kernel's error where a verb refused the request. A refusal the relay gives before any
/// verb runs leaves it `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub request: RequestKind,
    pub refused: Option<KernelError>,
    pub dispatched: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestKind {
    WakeContext,
    Read,
    CommitStep,
    RegisterWait,
    RequestEffect,
    RunTool,
    AskPerson,
    ModelCall,
    JobRead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndCause {
    NotStarted,
    /// The poll answered the run's end, or `Refused`.
    PeerGone,
    /// `answer` returned an error.
    AnswerFailed,
    /// The peer handed over a request numbered above `RunLimits::turns`.
    TurnCap,
    /// The store's clock reached the run's deadline.
    Deadline,
    /// A `Park` step committed.
    Parked,
    /// A `Finish` step committed.
    Finished,
    /// A `Park` or `Finish` step answered `Unavailable`, and its commit may have applied.
    Unsettled,
    Cancelled,
    LeaseLost,
}

/// `stored`, `bound` and `retired` count events of one take-in. `offered` counts its `settle_wait` calls with
/// a completion, and `settled` counts its `settle_wait` calls that return `Settled`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TakeIn {
    pub stored: usize,
    pub bound: usize,
    pub offered: usize,
    pub retired: usize,
    pub settled: usize,
}

enum Phase {
    Seeking,
    /// After the first submission with an unknown outcome, `retry` stores the run id and counts the submissions
    /// with unknown outcomes for that run.
    Waking {
        lease: Lease,
        retry: Option<(CorrelationId, u8)>,
    },
    Running {
        lease: Lease,
        run: CorrelationId,
        deadline: Timestamp,
    },
}

pub struct Worker {
    kernel: Kernel,
    runner: Arc<dyn Runner>,
    /// `sources` pairs each source with the last key of its previous page and the time of its scan's first page.
    sources: Vec<(SourceId, Option<(Key, Timestamp)>)>,
    limits: RunLimits,
    phase: Phase,
}

impl fmt::Debug for Worker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Worker")
            .field("limits", &self.limits)
            .field("sources", &self.sources)
            .finish_non_exhaustive()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let run = match &self.phase {
            Phase::Seeking => None,
            Phase::Waking { retry, .. } => retry.map(|(run, _)| run),
            Phase::Running { run, .. } => Some(*run),
        };
        if let Some(run) = run {
            drop(self.runner.stop(run));
        }
    }
}

impl Worker {
    /// # Errors
    ///
    /// If `WorkerId::mint` returns `None`, `Worker::new` returns `KernelError::OutOfRange` after consuming one
    /// entropy draw.
    pub fn new(
        ports: Ports,
        runner: Arc<dyn Runner>,
        sources: Vec<SourceId>,
        limits: RunLimits,
    ) -> Result<Self, KernelError> {
        let draw = ports.entropy.next_u128();
        let worker = WorkerId::mint(ports.clock.now(), draw).ok_or(KernelError::OutOfRange)?;
        Ok(Self {
            kernel: Kernel::new(ports, worker),
            runner,
            sources: sources.into_iter().map(|source| (source, None)).collect(),
            limits,
            phase: Phase::Seeking,
        })
    }

    /// If `self.kernel.now()` fails, the worker returns a quiet pass and preserves its phase.
    pub fn pass(&mut self) -> WorkerPass {
        let Ok(now) = self.kernel.now() else {
            return quiet(false);
        };
        let (next, pass) = match std::mem::replace(&mut self.phase, Phase::Seeking) {
            Phase::Seeking => self.seek(now),
            Phase::Waking { lease, retry } => self.wake(now, lease, retry),
            Phase::Running {
                lease,
                run,
                deadline,
            } => self.run(now, lease, run, deadline),
        };
        self.phase = next;
        pass
    }

    fn seek(&mut self, now: Timestamp) -> (Phase, WorkerPass) {
        self.take_in_at(Some(now));
        let idle = WorkerPass {
            renewed: false,
            did: PassKind::Idle,
        };
        let Ok(work) = self.kernel.next_work(self.limits.page) else {
            return (Phase::Seeking, idle);
        };
        for task in work.claimable {
            match self.kernel.claim(task) {
                Ok(lease) => {
                    let claimed = WorkerPass {
                        renewed: false,
                        did: PassKind::Claimed,
                    };
                    return (Phase::Waking { lease, retry: None }, claimed);
                }
                Err(KernelError::Unavailable) => break,
                Err(_) => {}
            }
        }
        (Phase::Seeking, idle)
    }

    fn wake(
        &self,
        now: Timestamp,
        lease: Lease,
        retry: Option<(CorrelationId, u8)>,
    ) -> (Phase, WorkerPass) {
        let submitted = retry.map(|(run, _)| run);
        let renewed = renewal_due(now, &lease);
        let lease = match self.renewal(renewed, lease) {
            Ok(lease) => lease,
            Err(cause) => return self.end(renewed, cause, submitted),
        };
        let (run, unknown) = match retry {
            Some(retry) => retry,
            None => match self.prepare(&lease) {
                Ok(run) => (run, 0),
                Err(_) => return self.end(renewed, EndCause::NotStarted, None),
            },
        };
        match self.runner.submit(run, lease.task) {
            Ok(Submitted::New | Submitted::Duplicate) => {
                let deadline = now.as_millis().saturating_add(self.limits.deadline_ms);
                let running = Phase::Running {
                    lease,
                    run,
                    deadline: Timestamp::from_millis(deadline),
                };
                let did = PassKind::Started;
                (running, WorkerPass { renewed, did })
            }
            Err(error)
                if unknown + 1 >= UNKNOWN_SUBMITS
                    || matches!(
                        error.kind(),
                        PortErrorKind::Unavailable | PortErrorKind::Refused
                    ) =>
            {
                self.end(renewed, EndCause::NotStarted, Some(run))
            }
            Err(_) => {
                let retry = Some((run, unknown + 1));
                (Phase::Waking { lease, retry }, quiet(renewed))
            }
        }
    }

    /// Submission retries reuse the run id minted by `prepare`.
    fn prepare(&self, lease: &Lease) -> Result<CorrelationId, KernelError> {
        self.kernel.reconcile_task(lease.task)?;
        self.kernel.wake_context(lease.task)?;
        self.kernel.mint(CorrelationId::mint)
    }

    fn run(
        &self,
        now: Timestamp,
        lease: Lease,
        run: CorrelationId,
        deadline: Timestamp,
    ) -> (Phase, WorkerPass) {
        if now >= deadline {
            return self.end(false, EndCause::Deadline, Some(run));
        }
        let renewed = renewal_due(now, &lease);
        let lease = match self.renewal(renewed, lease) {
            Ok(lease) => lease,
            Err(cause) => return self.end(renewed, cause, Some(run)),
        };
        let (seq, request) = match self.runner.poll(run) {
            Ok(RunPoll::Asked { seq, request }) => (seq, request),
            Ok(RunPoll::Ended(_)) => return self.end(renewed, EndCause::PeerGone, Some(run)),
            Err(error) if error.kind() == PortErrorKind::Refused => {
                return self.end(renewed, EndCause::PeerGone, Some(run));
            }
            Ok(RunPoll::Idle) | Err(_) => {
                let running = Phase::Running {
                    lease,
                    run,
                    deadline,
                };
                return (running, quiet(renewed));
            }
        };
        if seq > u64::from(self.limits.turns) {
            return self.end(renewed, EndCause::TurnCap, Some(run));
        }
        let (reply, turn, then) = match relay::relay(&self.kernel, &lease, request) {
            relay::Relayed::Answer { reply, turn, then } => (reply, turn, then),
            relay::Relayed::End(cause) => return self.end(renewed, cause, Some(run)),
        };
        let answered = self.runner.answer(run, seq, reply);
        if let Some(cause) = then {
            return self.end(renewed, cause, Some(run));
        }
        if answered.is_err() {
            return self.end(renewed, EndCause::AnswerFailed, Some(run));
        }
        let running = Phase::Running {
            lease,
            run,
            deadline,
        };
        let did = PassKind::Relayed(turn);
        (running, WorkerPass { renewed, did })
    }

    fn renewal(&self, due: bool, lease: Lease) -> Result<Lease, EndCause> {
        if !due {
            return Ok(lease);
        }
        match self.kernel.renew(&lease) {
            Ok(renewed) => Ok(renewed),
            Err(KernelError::TaskCancelled) => Err(EndCause::Cancelled),
            Err(KernelError::Contended | KernelError::Unavailable) => Ok(lease),
            Err(_) => Err(EndCause::LeaseLost),
        }
    }

    fn end(
        &self,
        renewed: bool,
        cause: EndCause,
        submitted: Option<CorrelationId>,
    ) -> (Phase, WorkerPass) {
        if let Some(run) = submitted {
            drop(self.runner.stop(run));
        }
        let did = PassKind::Ended(cause);
        (Phase::Seeking, WorkerPass { renewed, did })
    }
}

const fn renewal_due(now: Timestamp, lease: &Lease) -> bool {
    now.as_millis() >= lease.expires_at.as_millis().saturating_sub(RENEW_AHEAD_MS)
}

const fn quiet(renewed: bool) -> WorkerPass {
    WorkerPass {
        renewed,
        did: PassKind::Quiet,
    }
}
