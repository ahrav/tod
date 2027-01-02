use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{DueIndex, PageLimit, TaskRow};
use tod_core::ports::runner::{RunPoll, Runner, Submitted};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CorrelationId, Cost, FencingToken, Key, Position, RunId, SourceId, TaskId, TaskState,
    Timestamp, Wait, WorkerId,
};
use tod_core::run::RunRequest;
use tod_core::verbs::{LEASE_TERM_MS, Lease, ModelPolicy, ProviderPolicy};

use crate::intake::Taking;
use crate::leases::resting;
use crate::undecoded::decoded;
use crate::{Kernel, KernelError, Plan};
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
    /// returns `Quiet` when it leaves a polled `RunRequest::ProviderCall` or `RunRequest::ModelCall` unanswered, and so
    /// does a running pass that leaves a polled `RunRequest::ProviderCall` unanswered until `Worker::with_room`'s look
    /// has room.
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

/// Answers whether a provider call whose body has the given length has no room now. Ahead of a claim the second
/// argument is `None`, and a length above what an empty window holds counts as that one. At a call the argument holds
/// the moment of the call's first look with no room, which that look sets. One window behind it, and for a call that no
/// window holds, it reads `false`.
pub type Look = Arc<dyn Fn(u64, Option<&mut Option<u64>>) -> bool + Send + Sync>;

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
    /// The walk goes on behind a task whose payload, note or page failed to read, and has yet to come round to it.
    claim_unread: bool,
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
    /// The greatest length of a run's first provider call that `run` has polled.
    first_call: u64,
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
            claim_unread: false,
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
            first_call: 0,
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

    /// `with_provider` replaces any policy already set on the worker, and the look that came with it.
    #[must_use]
    pub fn with_provider(self, policy: ProviderPolicy, wait_budget: Cost) -> Self {
        self.with_room(policy, wait_budget, None)
    }

    /// `with_room` sets the policy as `with_provider` does. While `room` answers true, a pass claims nothing, and a
    /// provider call of a run that is prepared behind this call stays pending where no check ahead of the call's first
    /// id refuses it. Ahead of a claim, `seek` asks for the longest first call of a run so far.
    #[must_use]
    pub fn with_room(mut self, policy: ProviderPolicy, budget: Cost, room: Option<Look>) -> Self {
        self.policy = Some(Arc::new(relay::Policy::Provider {
            policy,
            wait_budget: budget,
            room,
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

    /// Asks the policy's `Look` ahead of a claim.
    fn is_full(&self) -> bool {
        let room = self.policy.as_deref().and_then(relay::Policy::room);
        room.is_some_and(|full| full(self.first_call, None))
    }

    /// `seek` calls `take` even when the first call to `take_chunks` returns zero, and then `claim` where `is_full` reads
    /// false. A zero on a later round ends the pass before `take`.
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
        let mut full = self.is_full();
        if !full && let Some(ended) = self.claim(now) {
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
            if acts(&done) > acted || self.claim_after.is_some() {
                full = self.is_full();
                if !full && let Some(ended) = self.claim(at) {
                    return ended;
                }
            }
        }
        let between = (self.claim_after.is_some() && !full)
            || self.sources.iter().any(|(_, scan)| scan.is_some());
        if all_read && between && before < MIDWAY_PASSES {
            self.midway_passes = before + 1;
        }
        (Phase::Seeking, PassKind::Idle)
    }

    fn claim(&mut self, now: Timestamp) -> Option<(Phase, PassKind)> {
        let page = self.limits.page;
        // Where `claim_kept` ends the pass, `self.claim_after` keeps its place only while `self.claim_unread` is set.
        let mut after = self.claim_after.take();
        if let Some(ended) = self.claim_kept(now) {
            self.claim_after = after.filter(|_| self.claim_unread);
            return Some(ended);
        }
        if after.is_none() {
            self.claim_unread = false;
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
            // The next page begins behind the last row listed, whether that row decodes or not.
            let last = listed.last().filter(|_| listed.len() == page.get());
            after = last.map(|(at, row)| (*at, row.key()));
            let (mut all_bound, mut called) = (true, false);
            for (at, row) in listed {
                let Ok(Some((row, _))) = decoded(row) else {
                    continue;
                };
                let (task, token) = (row.id, row.fencing_token);
                if let Some((refused, walk)) = self.resting_set.get_mut(&task)
                    && *refused == token
                    && resting(&row, now)
                {
                    *walk = self.claim_walk;
                    continue;
                }
                if row.grants_since_step > 0 {
                    match self.kernel.is_passed_by(&row) {
                        Ok(false) => {}
                        Ok(true) => continue,
                        Err(_) => {
                            self.claim_after = Some((at, Key::Task(task)));
                            self.claim_unread = true;
                            return Some((Phase::Seeking, PassKind::Idle));
                        }
                    }
                }
                called = true;
                match self.kernel.claim(task) {
                    Ok(lease) => {
                        return Some((Phase::Waking { lease, retry: None }, PassKind::Claimed));
                    }
                    Err(KernelError::Unavailable) if self.kernel.broke(task) => {}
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
            if after.is_none() && self.claim_unread {
                return self.claim(now);
            }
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
            let Ok(row) = self.kernel.load_decoded(task) else {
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
                    Err(KernelError::Unavailable) if self.kernel.broke(task) => {
                        self.kept.remove(at);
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
    ) -> Result<Vec<(Timestamp, TaskRow)>, KernelError> {
        let (index, page) = (DueIndex::ClaimableFrom, self.limits.page);
        self.kernel
            .due_tasks(index, self.kernel.now()?, after, page)
    }

    /// `reader` makes a kernel over the ports of this worker under the worker id `id`. It shares the set that this worker's
    /// loads note in.
    #[must_use]
    pub fn reader(&self, id: WorkerId) -> Kernel {
        let mut reader = Kernel::new(self.kernel.ports.clone(), id);
        reader.undecoded = Arc::clone(&self.kernel.undecoded);
        reader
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
    /// worker's policy and wait budget.
    fn prepare(&self, lease: &Lease) -> Result<(CorrelationId, relay::Rule), KernelError> {
        let sent = self.kernel.reconcile_task(lease.task);
        let owner = {
            let wake = self.repeated(|| self.kernel.wake_context(lease.task))?;
            let stand = self.kernel.payloads_stand(lease, &wake.pending_events);
            if let Err(error) = sent.and(stand) {
                let _ = self.kernel.clear_dead_holds(lease, None);
                return Err(error);
            }
            wake.task
        };
        let run = self.kernel.mint(CorrelationId::mint)?;
        let run_id = self.kernel.mint(RunId::mint)?;
        let mut jobs = self.kernel.jobs(lease.task)?;
        let is_clear = || self.is_clear(&self.last_positions());
        if self.kernel.serve_gone(lease, &owner, &jobs, is_clear)? {
            jobs = self.kernel.jobs(lease.task)?;
        }
        let pairs: Vec<_> = jobs.iter().map(|job| (job.job, job.presence)).collect();
        self.repeated(|| self.kernel.begin_run(lease, run_id, &pairs))?;
        let _ = self.kernel.clear_dead_holds(lease, Some(run_id));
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
    /// `RunRequest::ProviderCall` or a `RunRequest::ModelCall` pending and returns `Ok(PassKind::Quiet)`. It does the
    /// same with a request for which `relay` returns `Ok(None)`.
    fn run(
        &mut self,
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
        if let RunRequest::ProviderCall(body) = &request
            && !std::mem::replace(&mut rule.called, true)
        {
            self.first_call = self.first_call.max(body.len() as u64);
        }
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
        let Some(answer) = relay::relay(&self.kernel, lease, request, rule)? else {
            return Ok(PassKind::Quiet);
        };
        let relay::Answer { reply, turn, then } = answer;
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

const fn take_in_due(now: Timestamp, taken: Timestamp, lease: &Lease) -> bool {
    now.as_millis().saturating_sub(taken.as_millis()) >= TAKE_IN_MS && !renewal_due(now, lease)
}
