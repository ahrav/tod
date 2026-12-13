//! The caller steps `Worker` one pass at a time for one untrusted run. Each pass seeks work, follows the wake
//! path (`claim`, `reconcile_task`, `wake_context`, `submit`), or relays at most one request of the run under
//! the worker's lease, acting as the lease's task. Each pass judges time by one reading of the store's clock at
//! its top. When the run or the wake ends, the worker stops the peer and leaves committed state unchanged.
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
    /// A waking pass failed before the runner accepted the run.
    NotStarted,
    /// The poll answered the run's end, or `Refused`.
    PeerGone,
    /// `answer` returned an error, after the verb's commit.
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
    /// The first waking pass sets `run`. `unknown` counts submissions that returned an unknown outcome.
    Waking {
        lease: Lease,
        run: Option<CorrelationId>,
        unknown: u8,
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
    /// `sources` pairs each source with the last key of its previous page.
    sources: Vec<(SourceId, Option<Key>)>,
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
        match std::mem::replace(&mut self.phase, Phase::Seeking) {
            Phase::Seeking => WorkerPass {
                renewed: false,
                did: self.seek(),
            },
            Phase::Waking {
                lease,
                run,
                unknown,
            } => self.wake(now, lease, run, unknown),
            Phase::Running {
                lease,
                run,
                deadline,
            } => self.run(now, lease, run, deadline),
        }
    }

    fn seek(&mut self) -> PassKind {
        self.take_in();
        let Ok(work) = self.kernel.next_work(self.limits.page) else {
            return PassKind::Idle;
        };
        for task in work.claimable {
            match self.kernel.claim(task) {
                Ok(lease) => {
                    self.phase = Phase::Waking {
                        lease,
                        run: None,
                        unknown: 0,
                    };
                    return PassKind::Claimed;
                }
                Err(KernelError::Unavailable) => break,
                Err(_) => {}
            }
        }
        PassKind::Idle
    }

    fn wake(
        &mut self,
        now: Timestamp,
        lease: Lease,
        run: Option<CorrelationId>,
        unknown: u8,
    ) -> WorkerPass {
        let mut renewed = false;
        let submitted = run.filter(|_| unknown > 0);
        let lease = match self.renewal(now, lease, &mut renewed) {
            Ok(lease) => lease,
            Err(cause) => return self.end(renewed, cause, submitted),
        };
        let run = match run.map_or_else(|| self.prepare(&lease), Ok) {
            Ok(run) => run,
            Err(_) => return self.end(renewed, EndCause::NotStarted, None),
        };
        let did = match self.runner.submit(run, lease.task) {
            Ok(Submitted::New | Submitted::Duplicate) => {
                let deadline = now.as_millis().saturating_add(self.limits.deadline_ms);
                self.phase = Phase::Running {
                    lease,
                    run,
                    deadline: Timestamp::from_millis(deadline),
                };
                PassKind::Started
            }
            Err(error)
                if matches!(
                    error.kind(),
                    PortErrorKind::Unavailable | PortErrorKind::Refused
                ) =>
            {
                return self.end(renewed, EndCause::NotStarted, Some(run));
            }
            Err(_) if unknown + 1 >= UNKNOWN_SUBMITS => {
                return self.end(renewed, EndCause::NotStarted, Some(run));
            }
            Err(_) => {
                self.phase = Phase::Waking {
                    lease,
                    run: Some(run),
                    unknown: unknown + 1,
                };
                PassKind::Quiet
            }
        };
        WorkerPass { renewed, did }
    }

    /// Submission retries reuse the run id minted by `prepare`.
    fn prepare(&self, lease: &Lease) -> Result<CorrelationId, KernelError> {
        self.kernel.reconcile_task(lease.task)?;
        self.kernel.wake_context(lease.task)?;
        self.kernel.mint(CorrelationId::mint)
    }

    fn run(
        &mut self,
        now: Timestamp,
        lease: Lease,
        run: CorrelationId,
        deadline: Timestamp,
    ) -> WorkerPass {
        if now >= deadline {
            return self.end(false, EndCause::Deadline, Some(run));
        }
        let mut renewed = false;
        let lease = match self.renewal(now, lease, &mut renewed) {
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
                self.phase = Phase::Running {
                    lease,
                    run,
                    deadline,
                };
                return quiet(renewed);
            }
        };
        if seq > u64::from(self.limits.turns) {
            return self.end(renewed, EndCause::TurnCap, Some(run));
        }
        let (reply, turn, then) = match relay::relay(&self.kernel, &lease, request) {
            relay::Relayed::Answer(reply, turn, then) => (reply, turn, then),
            relay::Relayed::End(cause) => return self.end(renewed, cause, Some(run)),
        };
        let answered = self.runner.answer(run, seq, reply);
        if let Some(cause) = then {
            return self.end(renewed, cause, Some(run));
        }
        if answered.is_err() {
            return self.end(renewed, EndCause::AnswerFailed, Some(run));
        }
        self.phase = Phase::Running {
            lease,
            run,
            deadline,
        };
        WorkerPass {
            renewed,
            did: PassKind::Relayed(turn),
        }
    }

    fn renewal(&self, now: Timestamp, lease: Lease, renewed: &mut bool) -> Result<Lease, EndCause> {
        let due = lease.expires_at.as_millis().saturating_sub(RENEW_AHEAD_MS);
        if now.as_millis() < due {
            return Ok(lease);
        }
        *renewed = true;
        match self.kernel.renew(&lease) {
            Ok(renewed) => Ok(renewed),
            Err(KernelError::TaskCancelled) => Err(EndCause::Cancelled),
            Err(KernelError::Contended | KernelError::Unavailable) => Ok(lease),
            Err(_) => Err(EndCause::LeaseLost),
        }
    }

    fn end(
        &mut self,
        renewed: bool,
        cause: EndCause,
        submitted: Option<CorrelationId>,
    ) -> WorkerPass {
        if let Some(run) = submitted {
            drop(self.runner.stop(run));
        }
        self.phase = Phase::Seeking;
        WorkerPass {
            renewed,
            did: PassKind::Ended(cause),
        }
    }
}

const fn quiet(renewed: bool) -> WorkerPass {
    WorkerPass {
        renewed,
        did: PassKind::Quiet,
    }
}
