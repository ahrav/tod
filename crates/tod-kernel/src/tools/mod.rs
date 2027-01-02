use tod_core::machines;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::ports::compute::LiveInstance;
use tod_core::ports::record_store::{Expect, IndexEntry, Record, Transaction};
use tod_core::ports::sandbox::{COMMAND_V1, Presence, ResourceHandle, Submitted};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, Key, Note, NoteId, PayloadRef, ScopeId,
    Task, TaskId, TaskState, Timestamp, TraceEntry, Trigger, Wait, WaitState,
};
use tod_core::run::MAX_FRAME_BODY_LEN;
use tod_core::verbs::{
    CallKind, JobOutput, JobReport, Lease, QUESTION_TERM_MS, Question, SANDBOX_TERM_MS,
    ToolRequest, call_note_id,
};

use crate::entries::{Asked, asked, host_run};
use crate::gate::chain_reads;
use crate::leases::guarded;
use crate::tasks::Reach;
use crate::{DenialKind, Kernel, KernelError, Plan, unavailable, unpack};

type Rows = Vec<(Key, Option<u64>)>;

fn is_parked(task: &Task) -> bool {
    task.state == TaskState::Waiting && task.is_well_formed()
}

fn call_deadline(now: Timestamp, term: u64) -> Result<Timestamp, KernelError> {
    NoteId::mint(now, 0).ok_or(KernelError::OutOfRange)?;
    now.as_millis()
        .checked_add(term)
        .map(Timestamp::from_millis)
        .ok_or(KernelError::OutOfRange)
}

fn call_note(id: NoteId, wait: &Wait, body: ContentHash) -> Note {
    let mut note = Note::new(id, body, wait.scope, wait.compartment, wait.created_at);
    note.sources = vec![Key::Wait(wait.correlation_id)];
    note
}

fn open_wait(task: &Task, correlation: CorrelationId, deadline: Timestamp, now: Timestamp) -> Wait {
    Wait::new(
        correlation,
        task.id,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
        task.scope,
        task.compartment,
        now,
    )
}

fn call_entry(
    request: Asked,
    task: &Task,
    (job, body): (CorrelationId, ContentHash),
    at: Timestamp,
) -> TraceEntry {
    let mut entry = asked(task, host_run(task.id), request, at);
    entry.payload_ref = PayloadRef::Stored(body);
    entry.inputs = vec![Key::Wait(job)];
    entry
}

fn sandbox_error(kind: PortErrorKind) -> KernelError {
    if kind == PortErrorKind::Refused {
        KernelError::Refused
    } else {
        KernelError::Unavailable
    }
}

impl Kernel {
    fn replanned(
        &self,
        lease: &Lease,
        compartment: CompartmentId,
    ) -> Result<Option<(Task, u64)>, KernelError> {
        let (task, version) = self.running(lease)?;
        Ok((task.compartment == compartment).then_some((task, version)))
    }

    fn after_contention<T>(
        &self,
        lease: &Lease,
        result: Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        match result {
            Err(KernelError::Contended) => match self.lease_held(lease) {
                Err(
                    error @ (KernelError::TaskCancelled
                    | KernelError::LeaseLost
                    | KernelError::NotLeased),
                ) => Err(error),
                _ => Err(KernelError::Contended),
            },
            other => other,
        }
    }

    pub fn run_tool(
        &self,
        lease: &Lease,
        request: ToolRequest,
    ) -> Result<CorrelationId, KernelError> {
        let (task, version) = self.running(lease)?;
        if request.input.first() != Some(&COMMAND_V1) || request.input.len() > MAX_FRAME_BODY_LEN {
            return Err(KernelError::Refused);
        }
        let store = self.unpaused_store()?;
        let now = self.now()?;
        let limit = call_deadline(now, SANDBOX_TERM_MS)?;
        let instance = self.sandbox_of(task.id, now, limit)?;
        let compartment = task.compartment;
        let body = self
            .ports
            .blob_store
            .put(compartment, &request.input)
            .map_err(unavailable)?;
        let correlation = self.mint(CorrelationId::mint)?;
        let id = call_note_id(CallKind::Tool, correlation, now).ok_or(KernelError::OutOfRange)?;
        let mut read = Some((task, version, store));
        let plan = || {
            let (mut task, version, store) = match read.take() {
                Some(first) => first,
                None => match self.replanned(lease, compartment)? {
                    Some((task, version)) => (task, version, self.unpaused_store()?),
                    None => return Ok(Plan::Retry),
                },
            };
            let wait = open_wait(&task, correlation, instance.until, now);
            let note = call_note(id, &wait, body);
            task.exposed = true;
            let entry = call_entry(("tool", correlation), &task, (correlation, body), now);
            let transaction = Transaction::new()
                .fence(lease.task, lease.token)
                .check(Key::Scope(ScopeId::STORE), store)
                .put(Record::TraceEntry(entry), Expect::Absent)
                .put(Record::Task(task), Expect::Version(version))
                .put(Record::Wait(wait), Expect::Absent)
                .put(Record::Note(note), Expect::Absent);
            Ok(Plan::Commit(transaction, ()))
        };
        let committed = self.attempt_with_conflict(plan, |key| self.last_conflict(key));
        self.after_contention(lease, committed)?;
        let submitted = self
            .ports
            .sandbox
            .submit(instance.instance, correlation, &request.input);
        match submitted.map_err(|error| error.kind()) {
            Err(kind @ (PortErrorKind::Unavailable | PortErrorKind::Refused)) => {
                let cancelled = self.cancel_call(lease, correlation);
                self.after_contention(lease, cancelled)?;
                Err(sandbox_error(kind))
            }
            Ok(Submitted::New | Submitted::Duplicate) | Err(_) => Ok(correlation),
        }
    }

    fn sandbox_of(
        &self,
        task: TaskId,
        now: Timestamp,
        limit: Timestamp,
    ) -> Result<LiveInstance, KernelError> {
        let held = self.ports.compute.held(task).map_err(unavailable)?;
        if held.iter().any(|live| live.until <= now) {
            return Err(KernelError::Unavailable);
        }
        let latest = held
            .into_iter()
            .max_by_key(|live| (live.until, live.instance));
        match latest {
            Some(live) => Ok(live),
            None => {
                let instance = self
                    .ports
                    .compute
                    .provision(task, limit)
                    .map_err(unavailable)?;
                Ok(LiveInstance {
                    instance,
                    until: limit,
                })
            }
        }
    }

    fn cancel_call(&self, lease: &Lease, correlation: CorrelationId) -> Result<(), KernelError> {
        self.attempt(|| {
            let Some((mut wait, version)) = self.load::<Wait>(&Key::Wait(correlation))? else {
                return Ok(Plan::Done(()));
            };
            if wait.task != lease.task {
                return Err(KernelError::WrongTask);
            }
            if wait.state != WaitState::Open {
                return Ok(Plan::Done(()));
            }
            let (mut task, task_version) = self.lease_held(lease)?;
            wait.state = machines::wait(wait.state, WaitState::Cancelled)?;
            let transaction = if task.state == TaskState::Waiting {
                task.state = machines::task(task.state, TaskState::Pending, false)?;
                Transaction::new()
                    .fence(lease.task, lease.token)
                    .put(Record::Task(task), Expect::Version(task_version))
            } else {
                guarded(lease, task_version)
            };
            let transaction = transaction.put(Record::Wait(wait), Expect::Version(version));
            Ok(Plan::Commit(transaction, ()))
        })
    }

    /// `serve_gone` returns `Ok(true)` when a report in `jobs` has presence `Gone`, `lease_held` succeeds, and every
    /// `serve_call` succeeds, including when `is_clear` returns `false`.
    ///
    /// When `serve_call` invokes `cancel`, `serve_gone` calls `is_clear`. `serve_gone` calls `cancel_call` if `is_clear`
    /// returns `true` and leaves the wait `Open` otherwise. See
    /// `docs/decisions/501-the-waking-pass-cancels-a-gone-call-only-where-the-worker-ha.md`.
    pub(crate) fn serve_gone(
        &self,
        lease: &Lease,
        owner: &Task,
        jobs: &[(JobReport, Rows)],
        is_clear: impl Fn() -> bool,
    ) -> Result<bool, KernelError> {
        if !jobs.iter().any(|(job, _)| job.presence == Presence::Gone) {
            return Ok(false);
        }
        self.lease_held(lease)?;
        for (report, judged) in jobs {
            self.serve_call(owner, (report, judged), Some(lease), |_| {
                if !is_clear() {
                    return Ok(());
                }
                self.cancel_call(lease, report.job)
            })?;
        }
        Ok(true)
    }

    pub(crate) fn serve_parked(
        &self,
        wait: &(Wait, u64),
        deferred: impl Fn(&Wait) -> bool,
    ) -> Result<(), KernelError> {
        let parked = self.load::<Task>(&Key::Task(wait.0.task))?;
        let Some((owner, read)) = parked.filter(|(task, _)| is_parked(task)) else {
            return Ok(());
        };
        let Some((report, mut judged)) = self.job_report(wait)? else {
            return Ok(());
        };
        judged.push((Key::Task(owner.id), Some(read)));
        self.serve_call(&owner, (&report, &judged), None, |judged| {
            if deferred(judged) {
                return Ok(());
            }
            self.cancel_parked(judged, read)
        })
    }

    fn instance_of(&self, wait: &Wait) -> Result<Option<LiveInstance>, KernelError> {
        let held = self.ports.compute.held(wait.task).map_err(unavailable)?;
        let limit = held.into_iter().filter(|live| live.until == wait.deadline);
        Ok(limit.max_by_key(|live| live.instance))
    }

    fn serve_call(
        &self,
        owner: &Task,
        (report, judged): (&JobReport, &[(Key, Option<u64>)]),
        lease: Option<&Lease>,
        cancel: impl FnOnce(&Wait) -> Result<(), KernelError>,
    ) -> Result<(), KernelError> {
        if report.presence != Presence::Gone {
            return Ok(());
        }
        let open = self.load::<Wait>(&Key::Wait(report.job))?;
        let stands = (WaitState::Open, owner.id, owner.compartment);
        let placed = |(wait, _): &(Wait, u64)| {
            (wait.state, wait.task, wait.compartment) == stands && wait.deadline > wait.created_at
        };
        let Some((wait, _)) = open.filter(placed) else {
            return Ok(());
        };
        let Some(live) = self.instance_of(&wait)? else {
            if self.completion_of(&wait, Reach::ToEnd)?.is_none() {
                cancel(&wait)?;
            }
            return Ok(());
        };
        let Some((task, version)) = self.load::<Task>(&Key::Task(owner.id))? else {
            return Ok(());
        };
        if task.state == TaskState::Cancelled || task.compartment != wait.compartment {
            return Ok(());
        }
        let mut grants = Vec::new();
        let chain = self.scope_chain(task.scope, &mut grants)?;
        let scopes = if lease.is_some() { 0 } else { grants.len() };
        let rows = [judged, &grants[..scopes]].concat();
        grants.push((Key::Task(task.id), Some(version)));
        if !self.unchanged(&grants)? {
            return Ok(());
        }
        if !chain.is_some_and(|chain| chain_reads(&chain, wait.compartment)) {
            return Err(KernelError::Denied(DenialKind::Read));
        }
        let cap = MAX_FRAME_BODY_LEN as u64;
        let blobs = &self.ports.blob_store;
        let stored = blobs.get_within(wait.compartment, &report.command, cap);
        let bytes = match stored.map_err(unavailable)? {
            BoundedBlob::Within(bytes) if ContentHash::of(&bytes) == report.command => bytes,
            BoundedBlob::Absent if is_parked(owner) => return Err(KernelError::PayloadMissing),
            BoundedBlob::Absent => return Ok(()),
            _ => return Err(KernelError::Unavailable),
        };
        let at = self.now()?;
        if live.until <= at {
            return Ok(());
        }
        let id = self.mint(CorrelationId::mint)?;
        let entry = call_entry(("tool-again", id), &task, (report.job, report.command), at);
        match self.record_asked(lease, &rows, entry) {
            Err(KernelError::Contended) => return Ok(()),
            stored => stored?,
        }
        if live.until <= self.now()? {
            return Ok(());
        }
        if self.unchanged(&grants)? {
            let _ = self.ports.sandbox.submit(live.instance, report.job, &bytes);
        }
        Ok(())
    }

    /// `cancel_parked` leaves the wait `Open` when the store clock reads at or past its deadline. A failed clock reading
    /// also leaves the wait `Open`.
    /// A concurrent update to either the wait or the parked task invalidates the cancellation transaction.
    ///
    /// When the store clock reads at or past the wait's deadline, `cancel_parked` leaves the wait `Open` for
    /// `settle_due_page` because the intake may still hold the wait's completion unread. `cancel_call` cancels an `Open`
    /// wait before and after its deadline. See
    /// `docs/decisions/480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md`.
    fn cancel_parked(&self, judged: &Wait, read: u64) -> Result<(), KernelError> {
        let mut judged_at = Some(read);
        self.attempt(|| {
            let open = self.load::<Wait>(&Key::Wait(judged.correlation_id))?;
            let Some((mut wait, version)) = open.filter(|(wait, _)| wait == judged) else {
                return Ok(Plan::Done(()));
            };
            let parked = self.load::<Task>(&Key::Task(judged.task))?;
            let Some((mut task, task_version)) = parked.filter(|(task, _)| is_parked(task)) else {
                return Ok(Plan::Done(()));
            };
            if judged_at.take() != Some(task_version)
                && (self.instance_of(judged)?.is_some()
                    || self.completion_of(judged, Reach::ToEnd)?.is_some())
            {
                return Ok(Plan::Done(()));
            }
            if wait.deadline <= self.now()? {
                return Ok(Plan::Done(()));
            }
            wait.state = machines::wait(wait.state, WaitState::Cancelled)?;
            task.state = machines::task(task.state, TaskState::Pending, false)?;
            let transaction = Transaction::new()
                .put(Record::Task(task), Expect::Version(task_version))
                .put(Record::Wait(wait), Expect::Version(version));
            Ok(Plan::Commit(transaction, ()))
        })
    }

    pub fn ask_person(
        &self,
        lease: &Lease,
        question: Question,
    ) -> Result<CorrelationId, KernelError> {
        let (task, version) = self.running(lease)?;
        let now = self.now()?;
        let deadline = call_deadline(now, QUESTION_TERM_MS)?;
        let compartment = task.compartment;
        let text = question.text.as_str().as_bytes();
        let body = self
            .ports
            .blob_store
            .put(compartment, text)
            .map_err(unavailable)?;
        let correlation = self.mint(CorrelationId::mint)?;
        let id =
            call_note_id(CallKind::Question, correlation, now).ok_or(KernelError::OutOfRange)?;
        let mut read = Some((task, version));
        let asked = self.attempt(|| {
            let (task, version) = match read.take() {
                Some(first) => first,
                None => match self.replanned(lease, compartment)? {
                    Some(fresh) => fresh,
                    None => return Ok(Plan::Retry),
                },
            };
            let wait = open_wait(&task, correlation, deadline, now);
            let note = call_note(id, &wait, body);
            let entry = call_entry(("question", correlation), &task, (correlation, body), now);
            let transaction = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::TraceEntry(entry), Expect::Absent)
                .put(Record::Task(task), Expect::Version(version))
                .put(Record::Wait(wait), Expect::Absent)
                .put(Record::Note(note), Expect::Absent);
            Ok(Plan::Commit(transaction, correlation))
        });
        match self.after_contention(lease, asked) {
            Err(KernelError::LeaseLost) if self.cancelled(lease.task) => {
                Err(KernelError::TaskCancelled)
            }
            other => other,
        }
    }

    pub fn jobs(&self, task: TaskId) -> Result<Vec<JobReport>, KernelError> {
        let jobs = self.judged_jobs(task)?.into_iter();
        Ok(jobs.map(|(report, _)| report).collect())
    }

    pub(crate) fn judged_jobs(&self, task: TaskId) -> Result<Vec<(JobReport, Rows)>, KernelError> {
        let entry = IndexEntry::OpenWaitTask(task);
        let mut reports = self.select_indexed(&entry, |row| {
            let held = unpack::<Wait>(row)?;
            if (held.0.task, held.0.state) != (task, WaitState::Open) {
                return Err(KernelError::Unavailable);
            }
            self.job_report(&held)
        })?;
        reports.sort_by_key(|(report, _)| (report.presence, report.job));
        Ok(reports)
    }

    fn job_report(&self, held: &(Wait, u64)) -> Result<Option<(JobReport, Rows)>, KernelError> {
        let (wait, opened) = (&held.0, Some(held.1));
        let job = wait.correlation_id;
        let Some(id) = call_note_id(CallKind::Tool, job, wait.created_at) else {
            return Ok(None);
        };
        let note = self.load::<Note>(&Key::Note(id))?;
        let serves = |(note, _): &(Note, u64)| {
            note.compartment == wait.compartment && note.sources == [Key::Wait(job)]
        };
        let Some((note, noted)) = note.filter(serves) else {
            return Ok(None);
        };
        let presence = self.ports.sandbox.probe(ResourceHandle::Job(job));
        let noted = Some(noted);
        let rows = vec![(Key::Wait(job), opened), (Key::Note(id), noted)];
        Ok(Some((JobReport::new(job, note.body, presence), rows)))
    }

    pub fn job_log(
        &self,
        lease: &Lease,
        job: CorrelationId,
        from: u64,
        max: usize,
    ) -> Result<JobOutput, KernelError> {
        let read = self.attempt(|| {
            let (rows, _) = self.readable_job(lease, job)?;
            let log = self
                .ports
                .sandbox
                .log(job, from, max)
                .map_err(|error| sandbox_error(error.kind()))?;
            if !self.unchanged(&rows)? {
                return Ok(Plan::Retry);
            }
            Ok(Plan::Done(JobOutput::new(job, log.bytes, log.next)))
        });
        self.after_contention(lease, read)
    }

    /// `job_presence` applies `job_log`'s read checks and probes the sandbox only for an `Open` wait. A wait in
    /// another state answers `NotFound`.
    pub(crate) fn job_presence(
        &self,
        lease: &Lease,
        job: CorrelationId,
    ) -> Result<Presence, KernelError> {
        let read = self.attempt(|| {
            let (rows, state) = self.readable_job(lease, job)?;
            if state != WaitState::Open {
                return Err(KernelError::NotFound(Key::Wait(job)));
            }
            let presence = self.ports.sandbox.probe(ResourceHandle::Job(job));
            if !self.unchanged(&rows)? {
                return Ok(Plan::Retry);
            }
            Ok(Plan::Done(presence))
        });
        self.after_contention(lease, read)
    }

    fn readable_job(
        &self,
        lease: &Lease,
        job: CorrelationId,
    ) -> Result<(Rows, WaitState), KernelError> {
        let (task, task_version) = self.lease_held(lease)?;
        let key = Key::Wait(job);
        let (wait, wait_version) = self.fetch::<Wait>(key.clone())?;
        if wait.task != lease.task {
            return Err(KernelError::WrongTask);
        }
        let id =
            call_note_id(CallKind::Tool, job, wait.created_at).ok_or(KernelError::NotFound(key))?;
        let (note, note_version) = self.fetch::<Note>(Key::Note(id))?;
        let mut rows = vec![
            (Key::Task(task.id), Some(task_version)),
            (Key::Wait(job), Some(wait_version)),
            (Key::Note(id), Some(note_version)),
        ];
        let chain = self.scope_chain(task.scope, &mut rows)?;
        if wait.compartment != task.compartment
            || note.compartment != wait.compartment
            || !chain.is_some_and(|chain| chain_reads(&chain, wait.compartment))
        {
            return Err(KernelError::Denied(DenialKind::Read));
        }
        Ok((rows, wait.state))
    }
}
