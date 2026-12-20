use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{DueIndex, PageLimit};
use tod_core::ports::runner::{RunPoll, Runner, Submitted};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CorrelationId, Cost, Key, RunId, SourceId, Task, TaskId, TaskState, Timestamp, Wait, WorkerId,
};
use tod_core::verbs::{LEASE_TERM_MS, Lease, ModelPolicy};

use crate::{Kernel, KernelError, Plan, unpack};

mod inbox;
mod relay;

const SEEK_PAGES: usize = 4;

/// Renewal becomes due when the store's clock reaches the lease's expiry minus `RENEW_AHEAD_MS`.
const RENEW_AHEAD_MS: u64 = LEASE_TERM_MS / 3 * 2;

/// The third unknown submit of one wake ends it.
const UNKNOWN_SUBMITS: u8 = 3;

const WALK_PERIOD_MS: u64 = LEASE_TERM_MS;

/// `turns` caps the requests relayed to one run. `deadline_ms` counts store time from the pass that started
/// the run. `page` sets the row limit of each source's pending page, and the `max` of `intake_into`.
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
    RowKeys,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndCause {
    NotStarted,
    /// The poll answered the run's end, or `Refused`.
    PeerGone,
    /// `answer` returned an error, or a refused model answer exceeded one frame and the worker answered the run with
    /// `Invalid`.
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
    /// A model call faulted with the recovery `Stop`, and the request had no answer.
    ModelStop,
    /// A model call's answer was refused: the run had that answer, then ended.
    ModelRefused,
}

/// `stored`, `bound` and `retired` count events of one take-in. `offered` counts its `settle_wait` calls with
/// a completion, and `settled` counts its `settle_wait` calls that return `Settled`. `lost` holds each key at
/// most once: `Key::Event(event)` where `settle_event` returned `PayloadMissing` for that completion, or
/// `Key::Wait` where `serve_parked` returned `PayloadMissing` for that wait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TakeIn {
    pub stored: usize,
    pub bound: usize,
    pub offered: usize,
    pub retired: usize,
    pub settled: usize,
    pub lost: Vec<Key>,
}

enum Phase {
    Seeking,
    /// After the first submission with an unknown outcome, `retry` stores the submit's id and the run's rule, and
    /// counts the submissions with unknown outcomes for that run.
    Waking {
        lease: Lease,
        retry: Option<(CorrelationId, relay::Rule, u8)>,
    },
    Running {
        lease: Lease,
        run: CorrelationId,
        deadline: Timestamp,
        rule: relay::Rule,
    },
}

pub struct Worker {
    kernel: Kernel,
    runner: Arc<dyn Runner>,
    sources: Vec<(SourceId, Option<(Key, usize)>)>,
    due_after: Option<(Timestamp, Key)>,
    completion_after: Option<(Wait, tod_core::records::EventId)>,
    claim_after: Option<(Timestamp, Key)>,
    /// The tasks whose runs this worker ended with a committed park, oldest first, at most `RunLimits::page`.
    kept: VecDeque<TaskId>,
    walk_after: Option<(Timestamp, Key)>,
    walk_through: Timestamp,
    walk_ended: Option<Timestamp>,
    lost: Vec<Key>,
    limits: RunLimits,
    model: Option<Arc<relay::Policy>>,
    phase: Phase,
    held: Cell<Option<(CorrelationId, TaskId)>>,
    /// `Some` once `claiming_woken` is called: the tasks whose runs this worker ended with a committed park,
    /// oldest first, at most `limits.page` of them. A seeking pass claims the first of them that a settlement
    /// stored `Pending`.
    parked: Option<Vec<TaskId>>,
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
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.stop())) {
            std::mem::forget(payload);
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
            kept: VecDeque::new(),
            walk_after: None,
            walk_through: Timestamp::from_millis(0),
            walk_ended: None,
            lost: Vec::new(),
            limits,
            model: None,
            phase: Phase::Seeking,
            held: Cell::new(None),
            parked: None,
        })
    }

    /// The policy and the budget hold for each run that a later waking pass prepares. A run that this worker
    /// already prepared keeps the pair it started with.
    #[must_use]
    pub fn with_model(mut self, policy: ModelPolicy, wait_budget: Cost) -> Self {
        self.model = Some(Arc::new((policy, wait_budget)));
        self
    }

    /// A prototype for a measured comparison. From this call on, a seeking pass first claims a task whose run
    /// this worker parked and that a settlement has stored `Pending` since, while this worker's stored lease
    /// on it stands. By default, a seeking pass claims such a task once the work queue lists it, one
    /// millisecond past that lease's expiry.
    #[must_use]
    pub fn claiming_woken(mut self) -> Self {
        self.parked = Some(Vec::new());
        self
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
        if let Some((run, task)) = self.held.take() {
            drop(self.runner.stop(run, task));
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
            Phase::Seeking => self.seek(now),
            Phase::Waking { lease, retry } => self.wake(now, lease, retry)?,
            Phase::Running {
                ref lease,
                run,
                ref mut rule,
                ..
            } => {
                let did = self.run(lease, run, rule);
                if did == Err(EndCause::Parked) {
                    self.keep(lease.task);
                    self.keep_parked(lease.task);
                }
                (phase, did?)
            }
        };
        self.phase = next;
        Ok(did)
    }

    fn keep_parked(&mut self, task: TaskId) {
        let page = self.limits.page.get();
        let Some(parked) = &mut self.parked else {
            return;
        };
        parked.retain(|held| *held != task);
        if parked.len() == page {
            parked.remove(0);
        }
        parked.push(task);
    }

    /// Claims the first task this worker parked that stands `Pending` under this worker's stored lease. The
    /// work queue lists such a task one millisecond past its stored expiry, and `claim` grants the holder's
    /// claim before that. A task stays in the list while it stands `Waiting` under this worker's lease and the
    /// store's clock has not passed that lease's expiry.
    fn claim_woken(&mut self) -> Option<Lease> {
        let listed = self.parked.as_mut().map(std::mem::take)?;
        let Ok(now) = self.kernel.now() else {
            self.parked = Some(listed);
            return None;
        };
        let (mut kept, mut granted) = (Vec::new(), None);
        for task in listed {
            if granted.is_some() {
                kept.push(task);
                continue;
            }
            let row = match self.kernel.load::<Task>(&Key::Task(task)) {
                Ok(Some((row, _))) => row,
                Ok(None) => continue,
                Err(_) => {
                    kept.push(task);
                    continue;
                }
            };
            let own = row.lease_holder == Some(self.kernel.worker)
                && row.lease_expires_at.is_some_and(|expiry| now <= expiry);
            match row.state {
                TaskState::Waiting if own => kept.push(task),
                TaskState::Pending if own => match self.kernel.claim(task) {
                    Ok(lease) => granted = Some(lease),
                    Err(KernelError::Contended | KernelError::Unavailable) => kept.push(task),
                    Err(_) => {}
                },
                _ => {}
            }
        }
        self.parked = Some(kept);
        granted
    }

    fn keep(&mut self, task: TaskId) {
        if self.kept.len() == self.limits.page.get() {
            self.kept.pop_front();
        }
        self.kept.push_back(task);
    }

    fn seek(&mut self, now: Timestamp) -> (Phase, PassKind) {
        self.stop();
        self.take_in();
        if let Some(lease) = self.claim_woken() {
            return (Phase::Waking { lease, retry: None }, PassKind::Claimed);
        }
        let page = self.limits.page;
        // If `claim_kept` ends the pass, `self.claim_after` stays `None`; otherwise the page read uses `after`.
        let mut after = self.claim_after.take();
        if let Some(ended) = self.claim_kept(now) {
            return ended;
        }
        for _ in 0..SEEK_PAGES {
            let Ok(listed) = self.claimable_page(after.as_ref()) else {
                return (Phase::Seeking, PassKind::Idle);
            };
            let mut all_bound = true;
            for &(task, _) in &listed {
                match self.kernel.claim(task) {
                    Ok(lease) => return (Phase::Waking { lease, retry: None }, PassKind::Claimed),
                    Err(KernelError::Unavailable | KernelError::Paused) => {
                        return (Phase::Seeking, PassKind::Idle);
                    }
                    Err(KernelError::RestartBound) => {}
                    Err(_) => all_bound = false,
                }
            }
            let last = listed.last().filter(|_| listed.len() == page.get());
            after = last.map(|&(task, at)| (at, Key::Task(task)));
            if after.is_none() || !all_bound {
                break;
            }
        }
        self.claim_after = after;
        (Phase::Seeking, PassKind::Idle)
    }

    fn claim_kept(&mut self, now: Timestamp) -> Option<(Phase, PassKind)> {
        let mut at = 0;
        while let Some(&task) = self.kept.get(at) {
            let Ok(row) = self.kernel.load::<Task>(&Key::Task(task)) else {
                return Some((Phase::Seeking, PassKind::Idle));
            };
            let held = row.map(|(row, _)| row).filter(|row| {
                row.lease_holder == Some(self.kernel.worker)
                    && row.lease_expires_at.is_some_and(|expiry| now <= expiry)
            });
            match held.map(|row| row.state) {
                Some(TaskState::Waiting) => at += 1,
                Some(TaskState::Pending) => match self.kernel.claim(task) {
                    Ok(lease) => {
                        self.kept.remove(at);
                        return Some((Phase::Waking { lease, retry: None }, PassKind::Claimed));
                    }
                    Err(KernelError::Unavailable | KernelError::Paused) => {
                        return Some((Phase::Seeking, PassKind::Idle));
                    }
                    Err(_) => at += 1,
                },
                None | Some(TaskState::Running | TaskState::Done | TaskState::Cancelled) => {
                    self.kept.remove(at);
                }
            }
        }
        None
    }

    /// When `seek` keeps a cursor, it uses the listed `ClaimableFrom` time even if the last task's lease has since been renewed.
    fn claimable_page(
        &self,
        after: Option<&(Timestamp, Key)>,
    ) -> Result<Vec<(TaskId, Timestamp)>, KernelError> {
        let index = DueIndex::ClaimableFrom;
        let rows = inbox::due_page(&self.kernel, index, after, self.limits.page)?;
        let listed = rows.into_iter().map(|row| {
            let at = index.time_of(row.record());
            let (task, _) = unpack::<Task>(row)?;
            Ok((task.id, at.ok_or(KernelError::Unavailable)?))
        });
        listed.collect()
    }

    fn wake(
        &self,
        now: Timestamp,
        lease: Lease,
        retry: Option<(CorrelationId, relay::Rule, u8)>,
    ) -> Result<(Phase, PassKind), EndCause> {
        let first = retry.is_none();
        let (run, rule, unknown) = match retry {
            Some(retry) => retry,
            None => {
                let (run, rule) = self.prepare(&lease).map_err(|_| EndCause::NotStarted)?;
                (run, rule, 0)
            }
        };
        self.held.set(Some((run, lease.task)));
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
                    rule,
                };
                Ok((running, PassKind::Started))
            }
            Err(PortErrorKind::Unavailable | PortErrorKind::Refused) => Err(EndCause::NotStarted),
            Err(_) if unknown + 1 < UNKNOWN_SUBMITS => {
                let retry = Some((run, rule, unknown + 1));
                Ok((Phase::Waking { lease, retry }, PassKind::Quiet))
            }
            Err(_) => Err(EndCause::NotStarted),
        }
    }

    /// Submission retries reuse the submit's id and the rule that `prepare` makes with the run's id and the
    /// worker's model policy and wait budget.
    fn prepare(&self, lease: &Lease) -> Result<(CorrelationId, relay::Rule), KernelError> {
        self.kernel.reconcile_task(lease.task)?;
        let owner = self.repeated(|| self.kernel.wake_context(lease.task))?.task;
        let run = self.kernel.mint(CorrelationId::mint)?;
        let run_id = self.kernel.mint(RunId::mint)?;
        let mut jobs = self.kernel.jobs(lease.task)?;
        if self.kernel.serve_gone(lease, &owner, &jobs)? {
            jobs = self.kernel.jobs(lease.task)?;
        }
        let pairs: Vec<_> = jobs.iter().map(|job| (job.job, job.presence)).collect();
        self.repeated(|| self.kernel.begin_run(lease, run_id, &pairs))?;
        Ok((run, relay::Rule::new(run_id, self.model.clone())))
    }

    fn repeated<T>(
        &self,
        mut call: impl FnMut() -> Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        self.kernel.attempt(|| match call() {
            Err(KernelError::Contended) => Ok(Plan::Retry),
            answer => answer.map(Plan::Done),
        })
    }

    fn run(
        &self,
        lease: &Lease,
        run: CorrelationId,
        rule: &mut relay::Rule,
    ) -> Result<PassKind, EndCause> {
        let (seq, request) = match self
            .runner
            .poll(run, lease.task)
            .map_err(|error| error.kind())
        {
            Ok(RunPoll::Asked { seq, request }) => (seq, request),
            Ok(RunPoll::Ended(_)) | Err(PortErrorKind::Refused) => {
                return Err(EndCause::PeerGone);
            }
            Ok(RunPoll::Idle) | Err(_) => return Ok(PassKind::Quiet),
        };
        if seq > u64::from(self.limits.turns) {
            return Err(EndCause::TurnCap);
        }
        let relay::Answer { reply, turn, then } = relay::relay(&self.kernel, lease, request, rule)?;
        let answered = self.runner.answer(run, lease.task, seq, reply);
        if let Some(cause @ (EndCause::Parked | EndCause::Finished)) = then {
            return Err(cause);
        }
        answered.map_err(|_| EndCause::AnswerFailed)?;
        if let Some(cause) = then {
            return Err(cause);
        }
        Ok(PassKind::Relayed(turn))
    }
}

const fn renewal_due(now: Timestamp, lease: &Lease) -> bool {
    now.as_millis() >= lease.expires_at.as_millis().saturating_sub(RENEW_AHEAD_MS)
}
