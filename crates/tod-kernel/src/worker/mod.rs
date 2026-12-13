//! The caller steps `Worker` one pass at a time for one untrusted run. Each pass seeks work, follows the wake
//! path (`claim`, `reconcile_task`, `wake_context`, `submit`), or relays at most one request of the run under
//! the worker's lease, acting as the lease's task. Each pass judges time by one reading of the store's clock at
//! its top.

use std::cell::Cell;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{DueIndex, PageLimit, Record};
use tod_core::ports::runner::{RunPoll, Runner, Submitted};
use tod_core::ports::wiring::Ports;
use tod_core::records::{CorrelationId, Key, SourceId, Task, TaskId, Timestamp, WorkerId};
use tod_core::verbs::{LEASE_TERM_MS, Lease};

use crate::{Kernel, KernelError, unpack};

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
    sources: Vec<(SourceId, Option<(Key, usize)>)>,
    due_after: Option<(Timestamp, Key)>,
    completion_after: Option<(CorrelationId, tod_core::records::EventId)>,
    claim_after: Option<(Timestamp, Key)>,
    limits: RunLimits,
    phase: Phase,
    held: Cell<Option<CorrelationId>>,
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
        if let Some(run) = self.held.take() {
            let stop = || drop(self.runner.stop(run));
            if let Err(payload) = catch_unwind(AssertUnwindSafe(stop)) {
                std::mem::forget(payload);
            }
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
        let mut seen = std::collections::BTreeSet::new();
        let sources = sources
            .into_iter()
            .filter(|source| seen.insert(source.clone()));
        Ok(Self {
            kernel: Kernel::new(ports, worker),
            runner,
            sources: sources.map(|source| (source, None)).collect(),
            due_after: None,
            completion_after: None,
            claim_after: None,
            limits,
            phase: Phase::Seeking,
            held: Cell::new(None),
        })
    }

    /// If `self.kernel.now()` fails, the worker returns a quiet pass and preserves its phase.
    pub fn pass(&mut self) -> WorkerPass {
        let Ok(now) = self.kernel.now() else {
            return WorkerPass {
                renewed: false,
                did: PassKind::Quiet,
            };
        };
        let mut renewed = false;
        let did = match self.advance(now, &mut renewed) {
            Ok(did) => did,
            Err(cause) => {
                self.stop();
                PassKind::Ended(cause)
            }
        };
        WorkerPass { renewed, did }
    }

    fn stop(&self) {
        if let Some(run) = self.held.take() {
            drop(self.runner.stop(run));
        }
    }

    fn advance(&mut self, now: Timestamp, renewed: &mut bool) -> Result<PassKind, EndCause> {
        let mut phase = std::mem::replace(&mut self.phase, Phase::Seeking);
        match &mut phase {
            Phase::Running { deadline, .. } if now >= *deadline => return Err(EndCause::Deadline),
            Phase::Waking { lease, .. } | Phase::Running { lease, .. }
                if renewal_due(now, lease) =>
            {
                *renewed = true;
                match self.kernel.renew(lease) {
                    Ok(next) => *lease = next,
                    Err(KernelError::TaskCancelled) => return Err(EndCause::Cancelled),
                    Err(KernelError::Contended | KernelError::Unavailable) => {}
                    Err(_) => return Err(EndCause::LeaseLost),
                }
            }
            _ => {}
        }
        let (next, did) = match phase {
            Phase::Seeking => self.seek(),
            Phase::Waking { lease, retry } => self.wake(now, lease, retry)?,
            Phase::Running { ref lease, run, .. } => {
                let did = self.run(lease, run)?;
                (phase, did)
            }
        };
        self.phase = next;
        Ok(did)
    }

    fn seek(&mut self) -> (Phase, PassKind) {
        self.stop();
        self.take_in();
        let page = self.limits.page;
        let listed = match self.claim_after.take() {
            None => self.kernel.next_work(page).map(|work| work.claimable),
            Some(after) => self.claimable_behind(&after),
        };
        let Ok(listed) = listed else {
            return (Phase::Seeking, PassKind::Idle);
        };
        for &task in &listed {
            match self.kernel.claim(task) {
                Ok(lease) => return (Phase::Waking { lease, retry: None }, PassKind::Claimed),
                Err(KernelError::Unavailable) => return (Phase::Seeking, PassKind::Idle),
                Err(_) => {}
            }
        }
        let last = listed.last().filter(|_| listed.len() == page.get());
        self.claim_after = last.and_then(|&task| self.listed_at(task));
        (Phase::Seeking, PassKind::Idle)
    }

    fn claimable_behind(&self, after: &(Timestamp, Key)) -> Result<Vec<TaskId>, KernelError> {
        let index = DueIndex::ClaimableFrom;
        let rows = inbox::due_page(&self.kernel, index, Some(after), self.limits.page)?;
        let ids = rows.into_iter().map(|row| Ok(unpack::<Task>(row)?.0.id));
        ids.collect()
    }

    fn listed_at(&self, task: TaskId) -> Option<(Timestamp, Key)> {
        let key = Key::Task(task);
        let (row, _) = self.kernel.load::<Task>(&key).ok()??;
        let at = DueIndex::ClaimableFrom.time_of(&Record::Task(row))?;
        Some((at, key))
    }

    fn wake(
        &self,
        now: Timestamp,
        lease: Lease,
        retry: Option<(CorrelationId, u8)>,
    ) -> Result<(Phase, PassKind), EndCause> {
        let first = retry.is_none();
        let (run, unknown) = match retry {
            Some(retry) => retry,
            None => (self.prepare(&lease).map_err(|_| EndCause::NotStarted)?, 0),
        };
        self.held.set(Some(run));
        match self.runner.submit(run, lease.task).map_err(|e| e.kind()) {
            Ok(Submitted::Duplicate) | Err(PortErrorKind::Unavailable | PortErrorKind::Refused)
                if first =>
            {
                self.held.set(None);
                Err(EndCause::NotStarted)
            }
            Ok(Submitted::New | Submitted::Duplicate) => {
                let deadline = now.as_millis().saturating_add(self.limits.deadline_ms);
                let running = Phase::Running {
                    lease,
                    run,
                    deadline: Timestamp::from_millis(deadline),
                };
                Ok((running, PassKind::Started))
            }
            Err(PortErrorKind::Unavailable | PortErrorKind::Refused) => Err(EndCause::NotStarted),
            Err(_) if unknown + 1 < UNKNOWN_SUBMITS => {
                let retry = Some((run, unknown + 1));
                Ok((Phase::Waking { lease, retry }, PassKind::Quiet))
            }
            Err(_) => Err(EndCause::NotStarted),
        }
    }

    /// Submission retries reuse the run id minted by `prepare`.
    fn prepare(&self, lease: &Lease) -> Result<CorrelationId, KernelError> {
        self.kernel.reconcile_task(lease.task)?;
        self.kernel.wake_context(lease.task)?;
        self.kernel.mint(CorrelationId::mint)
    }

    fn run(&self, lease: &Lease, run: CorrelationId) -> Result<PassKind, EndCause> {
        let (seq, request) = match self.runner.poll(run).map_err(|error| error.kind()) {
            Ok(RunPoll::Asked { seq, request }) => (seq, request),
            Ok(RunPoll::Ended(_)) | Err(PortErrorKind::Refused) => {
                return Err(EndCause::PeerGone);
            }
            Ok(RunPoll::Idle) | Err(_) => return Ok(PassKind::Quiet),
        };
        if seq > u64::from(self.limits.turns) {
            return Err(EndCause::TurnCap);
        }
        let relay::Answer { reply, turn, then } = relay::relay(&self.kernel, lease, request)?;
        let answered = self.runner.answer(run, seq, reply);
        if let Some(cause) = then {
            return Err(cause);
        }
        answered.map_err(|_| EndCause::AnswerFailed)?;
        Ok(PassKind::Relayed(turn))
    }
}

const fn renewal_due(now: Timestamp, lease: &Lease) -> bool {
    now.as_millis() >= lease.expires_at.as_millis().saturating_sub(RENEW_AHEAD_MS)
}
