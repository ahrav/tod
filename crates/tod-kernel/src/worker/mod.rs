use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{DueIndex, Expect, PageLimit, Record, Transaction};
use tod_core::ports::runner::{RunPoll, Runner, Submitted};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CorrelationId, Cost, FaultClass, FencingToken, Key, Position, RunId, SourceId, Task, TaskId,
    TaskState, Timestamp, TraceEntry, Wait, WorkerId,
};
use tod_core::run::RunRequest;
use tod_core::trace::TraceError;
use tod_core::verbs::{LEASE_TERM_MS, Lease, ModelPolicy, ProviderPolicy};

use crate::entries::{Fault, Place, decided};
use crate::intake::Taking;
use crate::leases::resting;
use crate::{Kernel, KernelError, Plan, commit_error, unpack};
use inbox::Ahead;

mod inbox;
mod relay;

/// Each `claim` invocation attempts claims on at most `SEEK_PAGES` pages.
const SEEK_PAGES: usize = 4;

/// Each `claim` invocation reads at most `READ_ON_PAGES` pages on which it attempts no claim. Each `take`
/// invocation reads at most `READ_ON_PAGES` pending pages per source.
const READ_ON_PAGES: usize = 64;

const MIDWAY_PASSES: usize = 64;

/// Renewal becomes due when the store's clock reaches the lease's expiry minus `RENEW_AHEAD_MS`.
const RENEW_AHEAD_MS: u64 = LEASE_TERM_MS / 3 * 2;

/// A running pass takes in when its first clock reading `now` is before the run's deadline and at least `TAKE_IN_MS`
/// past `Worker::taken_at`, and `renewal_due(now, lease)` is false for the lease that the worker holds after the
/// pass's renewal check. A successful renewal supplies that lease. `KernelError::Contended` and
/// `KernelError::Unavailable` keep the original lease, which is still due.
pub const TAKE_IN_MS: u64 = 1_000;

/// `seek` starts a later round while the store's clock stands less than `SEEK_BOUND_MS` past the pass's reading.
const SEEK_BOUND_MS: u64 = LEASE_TERM_MS / 6;

/// The third unknown submit of one wake ends it.
const UNKNOWN_SUBMITS: u8 = 3;

const WALK_PERIOD_MS: u64 = LEASE_TERM_MS;

/// When `noted` holds `NOTED_WAITS` entries, `reached_note` clears it before inserting a new `id`.
const NOTED_WAITS: usize = 4_096;

/// `turns` caps the requests relayed to one run. `deadline_ms` counts store time from the pass that started
/// the run. `page` sets the row limit of each source's pending page, the `max` of `intake_into`, and the `max` of
/// each source's `Taking` in a seeking pass.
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
    /// The phase stays as it was. A running pass whose `renewal_due` is still true after its renewal check also
    /// returns `Quiet` when it leaves a polled `RunRequest::ProviderCall` or `RunRequest::ModelCall` unanswered.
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
    ProviderCall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndCause {
    NotStarted,
    /// The poll answered the run's end, or `Refused`.
    PeerGone,
    /// `answer` returned an error, or a refused model answer exceeded one frame and the worker answered the run with
    /// `Invalid`, or the store took no entry for the ground of an answer, which the worker then withheld.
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
    /// The run ended after an answer with stop reason `StopReason::Refused`.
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
    /// Maps each source to the position its last take reached. `keep_reached` removes a source whose take returned
    /// `SourceUnreadable` or `TooLarge`, and stores `Position::START` for any other take that committed no chunk.
    /// `commit_error` maps `CommitError::Invalid` to `TooLarge`, so `keep_reached` also removes a source whose chunk
    /// commit or `store_failure` commit returned `CommitError::Invalid`.
    reached: BTreeMap<SourceId, Position>,
    noted: BTreeMap<CorrelationId, inbox::WaitNote>,
    may_have_walk_notes: bool,
    due_after: Option<(Timestamp, Key)>,
    completion_after: Option<(Wait, tod_core::records::EventId)>,
    claim_after: Option<(Timestamp, Key)>,
    /// Maps each task whose claim returned `RestartBound` in `claim` to the fencing token of its listed row and the
    /// number of the walk that last refused or skipped it.
    resting_set: BTreeMap<TaskId, (FencingToken, u64)>,
    /// `claim` increments `claim_walk` when it starts from the first claimable page.
    claim_walk: u64,
    midway_passes: usize,
    /// The tasks whose runs this worker ended with a committed park, oldest first, at most `RunLimits::page`.
    kept: VecDeque<TaskId>,
    walk_after: Option<(Timestamp, Key)>,
    walk_through: Timestamp,
    walk_ended: Option<Timestamp>,
    /// The store's clock reading of the worker's last pass that took in.
    taken_at: Timestamp,
    lost: Vec<Key>,
    limits: RunLimits,
    policy: Option<Arc<relay::Policy>>,
    phase: Phase,
    held: Cell<Option<(CorrelationId, TaskId)>>,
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
            reached: BTreeMap::new(),
            noted: BTreeMap::new(),
            may_have_walk_notes: false,
            due_after: None,
            completion_after: None,
            claim_after: None,
            resting_set: BTreeMap::new(),
            claim_walk: 0,
            midway_passes: 0,
            kept: VecDeque::new(),
            walk_after: None,
            walk_through: Timestamp::from_millis(0),
            walk_ended: None,
            taken_at: Timestamp::from_millis(0),
            lost: Vec::new(),
            limits,
            policy: None,
            phase: Phase::Seeking,
            held: Cell::new(None),
        })
    }

    /// The policy and the budget hold for each run that a later waking pass prepares. A run that this worker
    /// already prepared keeps the pair it started with.
    #[must_use]
    pub fn with_model(mut self, policy: ModelPolicy, wait_budget: Cost) -> Self {
        self.policy = Some(Arc::new(relay::Policy::Model {
            policy,
            wait_budget,
        }));
        self
    }

    /// `with_provider` replaces any policy already set on the worker.
    #[must_use]
    pub fn with_provider(mut self, policy: ProviderPolicy, wait_budget: Cost) -> Self {
        self.policy = Some(Arc::new(relay::Policy::Provider {
            policy,
            wait_budget,
        }));
        self
    }

    /// If `self.kernel.now()` fails, the worker returns a quiet pass and preserves its phase. A running pass uses
    /// its initial clock reading to check the deadline, the renewal and the take-in. After a take-in it reads the
    /// clock again and rechecks the deadline before polling.
    pub fn pass(&mut self) -> WorkerPass {
        let Ok(now) = self.kernel.now() else {
            self.midway_passes = 0;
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

    #[must_use]
    pub const fn midway(&self) -> bool {
        self.midway_passes > 0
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
                deadline,
                ref mut rule,
            } => {
                let did = if take_in_due(now, self.taken_at, lease) {
                    self.taken_at = now;
                    self.take_in();
                    match self.kernel.now() {
                        Ok(later) if later >= deadline => Err(EndCause::Deadline),
                        Ok(_) => self.run(now, lease, run, rule),
                        Err(_) => Ok(PassKind::Quiet),
                    }
                } else {
                    self.run(now, lease, run, rule)
                };
                if did == Err(EndCause::Parked) {
                    self.keep(lease.task);
                }
                (phase, did?)
            }
        };
        self.phase = next;
        Ok(did)
    }

    fn keep(&mut self, task: TaskId) {
        if self.kept.len() == self.limits.page.get() {
            self.kept.pop_front();
        }
        self.kept.push_back(task);
    }

    /// `seek` calls `take` and `claim` even when the first call to `take_chunks` returns zero. A zero on a later
    /// round ends the pass before `take`.
    fn seek(&mut self, now: Timestamp) -> (Phase, PassKind) {
        self.stop();
        self.taken_at = now;
        let before = std::mem::take(&mut self.midway_passes);
        let page = self.limits.page.get();
        let mut open = Vec::new();
        open.resize_with(self.sources.len(), || Some(Taking::seeking(page)));
        let mut done = TakeIn::default();
        self.take_chunks(&mut open, &mut done);
        let mut all_read = self.take(Ahead::Chunks, &mut done);
        if let Some(ended) = self.claim(now) {
            return ended;
        }
        let acts = |done: &TakeIn| done.bound + done.settled + done.retired;
        while open.iter().any(Option::is_some)
            && let Ok(at) = self.kernel.now()
            && at.as_millis().saturating_sub(now.as_millis()) < SEEK_BOUND_MS
        {
            let (stored, acted) = (done.stored, acts(&done));
            if self.take_chunks(&mut open, &mut done) == 0 {
                break;
            }
            if done.stored > stored || done.lost.iter().any(|key| matches!(key, Key::Event(_))) {
                all_read &= self.take(Ahead::LaterChunks, &mut done);
            }
            if (acts(&done) > acted || self.claim_after.is_some())
                && let Some(ended) = self.claim(at)
            {
                return ended;
            }
        }
        let between =
            self.claim_after.is_some() || self.sources.iter().any(|(_, scan)| scan.is_some());
        if all_read && between && before < MIDWAY_PASSES {
            self.midway_passes = before + 1;
        }
        (Phase::Seeking, PassKind::Idle)
    }

    fn claim(&mut self, now: Timestamp) -> Option<(Phase, PassKind)> {
        let page = self.limits.page;
        // If `claim_kept` ends the pass, `self.claim_after` stays `None`; otherwise the page read uses `after`.
        let mut after = self.claim_after.take();
        if let Some(ended) = self.claim_kept(now) {
            return Some(ended);
        }
        if after.is_none() {
            self.claim_walk += 1;
            // An entry stays while either of the two walks before this one refused or skipped its task.
            self.resting_set
                .retain(|_, (_, walk)| *walk + 2 >= self.claim_walk);
        }
        let (mut called_pages, mut passed_pages) = (0, 0);
        while called_pages < SEEK_PAGES && passed_pages < READ_ON_PAGES {
            let Ok(listed) = self.claimable_page(after.as_ref()) else {
                return Some((Phase::Seeking, PassKind::Idle));
            };
            let (mut all_bound, mut called) = (true, false);
            for (row, _) in &listed {
                let (task, token) = (row.id, row.fencing_token);
                if let Some((refused, walk)) = self.resting_set.get_mut(&task)
                    && *refused == token
                    && resting(row, now)
                {
                    *walk = self.claim_walk;
                    continue;
                }
                called = true;
                match self.kernel.claim(task) {
                    Ok(lease) => {
                        return Some((Phase::Waking { lease, retry: None }, PassKind::Claimed));
                    }
                    Err(KernelError::Unavailable | KernelError::Paused) => {
                        return Some((Phase::Seeking, PassKind::Idle));
                    }
                    Err(KernelError::RestartBound) => {
                        self.resting_set.insert(task, (token, self.claim_walk));
                    }
                    Err(_) => all_bound = false,
                }
            }
            called_pages += usize::from(called);
            passed_pages += usize::from(!called);
            let last = listed.last().filter(|_| listed.len() == page.get());
            after = last.map(|(row, at)| (*at, Key::Task(row.id)));
            if after.is_none() || !all_bound {
                break;
            }
        }
        self.claim_after = after;
        None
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

    /// When `claim` keeps a cursor, it uses the listed `ClaimableFrom` time even if the last task's lease has since been renewed.
    fn claimable_page(
        &self,
        after: Option<&(Timestamp, Key)>,
    ) -> Result<Vec<(Task, Timestamp)>, KernelError> {
        let index = DueIndex::ClaimableFrom;
        let rows = inbox::due_page(&self.kernel, index, after, self.limits.page)?;
        let listed = rows.into_iter().map(|row| {
            let at = index.time_of(row.record());
            let (task, _) = unpack::<Task>(row)?;
            Ok((task, at.ok_or(KernelError::Unavailable)?))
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
                let mut met = None;
                let prepared = self.prepare(&lease, &mut met);
                let (run, rule) =
                    prepared.map_err(|error| self.not_started(&lease, fault_of(&error), met))?;
                (run, rule, 0)
            }
        };
        self.held.set(Some((run, lease.task)));
        let submitted = self.runner.submit(run, lease.task).map_err(|e| e.kind());
        let failed = submitted.err();
        let fault = failed.map_or((FaultClass::Conflict, "conflict"), port_fault);
        match submitted {
            Ok(Submitted::Duplicate) | Err(PortErrorKind::Unavailable | PortErrorKind::Refused)
                if first =>
            {
                self.held.set(None);
                Err(self.not_started(&lease, fault, None))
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
            Err(PortErrorKind::Unavailable | PortErrorKind::Refused) => {
                Err(self.not_started(&lease, fault, None))
            }
            Err(_) if unknown + 1 < UNKNOWN_SUBMITS => {
                let retry = Some((run, rule, unknown + 1));
                Ok((Phase::Waking { lease, retry }, PassKind::Quiet))
            }
            Err(_) => Err(self.not_started(&lease, fault, None)),
        }
    }

    /// The wake ends as `NotStarted` whether or not its entry was stored.
    fn not_started(&self, lease: &Lease, fault: Fault, met: Option<Key>) -> EndCause {
        let named = ("wake", &lease.token.get().to_le_bytes()[..]);
        let task = std::iter::once(Key::Task(lease.task));
        let inputs = task.chain(met).collect();
        let _ = self.record(lease, |place, now| {
            decided(place, named, inputs, Some(fault), now)
        });
        EndCause::NotStarted
    }

    /// Commits one entry under the lease's fence alone. Where that commit answers `Unavailable`, `record` returns
    /// `Ok` only if one read finds the entry as it was put.
    fn record(
        &self,
        lease: &Lease,
        entry: impl FnOnce(Place, Timestamp) -> TraceEntry,
    ) -> Result<(), KernelError> {
        let kernel = &self.kernel;
        let (task, _) = kernel.fetch::<Task>(Key::Task(lease.task))?;
        let place = Place::new(task.id, task.scope, task.compartment);
        let entry = Record::TraceEntry(entry(place, kernel.now()?));
        let fenced = Transaction::new().fence(lease.task, lease.token);
        let put = fenced.put(entry.clone(), Expect::Absent);
        match kernel.ports.record_store.commit(put).map_err(commit_error) {
            Err(KernelError::Unavailable) => match kernel.get(&entry.key())? {
                Some(held) if *held.record() == entry => Ok(()),
                _ => Err(KernelError::Unavailable),
            },
            committed => committed,
        }
    }

    /// Submission retries reuse the submit's id and the rule that `prepare` makes with the run's id and the
    /// worker's policy and wait budget.
    /// An error that names an operation or a wait leaves its key in `met`.
    fn prepare(
        &self,
        lease: &Lease,
        met: &mut Option<Key>,
    ) -> Result<(CorrelationId, relay::Rule), KernelError> {
        self.kernel.reconcile_each(lease.task, met)?;
        let owner = self.repeated(|| self.kernel.wake_context(lease.task))?.task;
        let run = self.kernel.mint(CorrelationId::mint)?;
        let run_id = self.kernel.mint(RunId::mint)?;
        let mut jobs = self.kernel.jobs(lease.task)?;
        let is_clear = || self.is_clear(&self.last_positions());
        let kernel = &self.kernel;
        if kernel.serve_gone(lease, &owner, &jobs, is_clear, met)? {
            jobs = self.kernel.jobs(lease.task)?;
        }
        let pairs: Vec<_> = jobs.iter().map(|job| (job.job, job.presence)).collect();
        self.repeated(|| self.kernel.begin_run(lease, run_id, &pairs))?;
        let _ = self.kernel.clear_dead_holds(lease, run_id);
        Ok((run, relay::Rule::new(run_id, self.policy.clone())))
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

    /// If `renewal_due(now, lease)` is true and `seq` is at most `self.limits.turns`, `run` leaves a
    /// `RunRequest::ProviderCall` or a `RunRequest::ModelCall` pending and returns `Ok(PassKind::Quiet)`.
    fn run(
        &self,
        now: Timestamp,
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
        if matches!(
            request,
            RunRequest::ProviderCall(_) | RunRequest::ModelCall(_)
        ) && renewal_due(now, lease)
        {
            return Ok(PassKind::Quiet);
        }
        let (relay::Answer { reply, turn, then }, judged) =
            relay::relay(&self.kernel, lease, request, rule)?;
        if let Some((fault, operation)) = judged {
            let (run, sent) = (rule.kept.run(), fault.0 == FaultClass::Unavailable);
            let label = if sent { "send" } else { "refused" };
            let by = [&run.to_bytes()[..], &seq.to_le_bytes()].concat();
            let inputs = operation.into_iter().collect();
            let stored = self.record(lease, |place, now| TraceEntry {
                run,
                ..decided(place, (label, &by), inputs, Some(fault), now)
            });
            stored.map_err(|error| match error {
                KernelError::LeaseLost => EndCause::LeaseLost,
                _ => EndCause::AnswerFailed,
            })?;
        }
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

const fn port_fault(kind: PortErrorKind) -> Fault {
    match kind {
        PortErrorKind::Unavailable => (FaultClass::Unavailable, "unavailable"),
        PortErrorKind::Refused => (FaultClass::InvalidInput, "refused"),
        _ => (FaultClass::UnknownOutcome, "unknown-outcome"),
    }
}

/// The class and the code of an error that ends a wake.
const fn fault_of(error: &KernelError) -> Fault {
    use FaultClass::{Conflict, DeniedByPolicy, InternalFault, NotFound};
    match error {
        KernelError::Trace(TraceError::Port(error)) => port_fault(error.kind()),
        KernelError::Unavailable => port_fault(PortErrorKind::Unavailable),
        KernelError::Denied(_) => (DeniedByPolicy, "denied"),
        KernelError::NotFound(_) | KernelError::PayloadMissing => (NotFound, "not-found"),
        KernelError::Contended => (Conflict, "conflict"),
        _ => (InternalFault, "internal-fault"),
    }
}

const fn renewal_due(now: Timestamp, lease: &Lease) -> bool {
    now.as_millis() >= lease.expires_at.as_millis().saturating_sub(RENEW_AHEAD_MS)
}

const fn take_in_due(now: Timestamp, taken: Timestamp, lease: &Lease) -> bool {
    now.as_millis().saturating_sub(taken.as_millis()) >= TAKE_IN_MS && !renewal_due(now, lease)
}

#[cfg(test)]
mod tests {
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::records::{FaultClass, Key, SourceId};
    use tod_core::trace::TraceError;

    use super::fault_of;
    use crate::{DenialKind, KernelError};

    #[test]
    fn each_error_that_ends_a_wake_has_the_class_and_the_word_of_its_kind() {
        let port = |kind| KernelError::Trace(TraceError::Port(PortError::new(kind, "")));
        let absent = KernelError::NotFound(Key::SourceCursor(SourceId::new("ci").unwrap()));
        let (gone, denied) = (FaultClass::Unavailable, FaultClass::DeniedByPolicy);
        let (found, inner) = (FaultClass::NotFound, FaultClass::InternalFault);
        let (unknown, input) = (FaultClass::UnknownOutcome, FaultClass::InvalidInput);
        let rows = [
            (port(PortErrorKind::Unavailable), (gone, "unavailable")),
            (port(PortErrorKind::Refused), (input, "refused")),
            (
                port(PortErrorKind::OutcomeUnknown),
                (unknown, "unknown-outcome"),
            ),
            (KernelError::Unavailable, (gone, "unavailable")),
            (KernelError::Denied(DenialKind::Read), (denied, "denied")),
            (absent, (found, "not-found")),
            (KernelError::PayloadMissing, (found, "not-found")),
            (KernelError::Contended, (FaultClass::Conflict, "conflict")),
            (KernelError::WrongTask, (inner, "internal-fault")),
        ];
        for (error, fault) in rows {
            assert_eq!(fault_of(&error), fault, "{error:?}");
        }
    }
}
