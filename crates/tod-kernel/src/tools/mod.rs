use tod_core::machines;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::compute::LiveInstance;
use tod_core::ports::record_store::{Expect, IndexEntry, Record, Transaction};
use tod_core::ports::sandbox::{COMMAND_V1, Presence, ResourceHandle, Submitted};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, Key, Note, NoteId, Task, TaskId,
    TaskState, Timestamp, Trigger, Wait, WaitState,
};
use tod_core::verbs::{
    CallKind, JobOutput, JobReport, Lease, QUESTION_TERM_MS, Question, SANDBOX_TERM_MS,
    ToolRequest, call_note_id,
};

use crate::gate::chain_reads;
use crate::leases::guarded;
use crate::tasks::Reach;
use crate::{DenialKind, Kernel, KernelError, Plan, unavailable, unpack};

type Rows = Vec<(Key, Option<u64>)>;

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
        if request.input.first() != Some(&COMMAND_V1) {
            return Err(KernelError::Refused);
        }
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
        let mut read = Some((task, version));
        let committed = self.attempt(|| {
            let (mut task, version) = match read.take() {
                Some(first) => first,
                None => match self.replanned(lease, compartment)? {
                    Some(fresh) => fresh,
                    None => return Ok(Plan::Retry),
                },
            };
            let wait = open_wait(&task, correlation, instance.until, now);
            let note = call_note(id, &wait, body);
            task.exposed = true;
            let transaction = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Task(task), Expect::Version(version))
                .put(Record::Wait(wait), Expect::Absent)
                .put(Record::Note(note), Expect::Absent);
            Ok(Plan::Commit(transaction, ()))
        });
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

    pub(crate) fn serve_gone(&self, lease: &Lease, jobs: &[JobReport]) -> Result<(), KernelError> {
        let gone = jobs.iter().filter(|job| job.presence == Presence::Gone);
        for report in gone {
            let Some((wait, _)) = self.load::<Wait>(&Key::Wait(report.job))? else {
                continue;
            };
            if wait.state == WaitState::Open {
                let cancel = || self.cancel_call(lease, report.job);
                self.serve_call(&wait, &report.command, cancel)?;
            }
        }
        Ok(())
    }

    pub(crate) fn serve_parked(&self, wait: &Wait) -> Result<(), KernelError> {
        let parked = self.load::<Task>(&Key::Task(wait.task))?;
        if !parked.is_some_and(|(task, _)| task.state == TaskState::Waiting) {
            return Ok(());
        }
        let job = wait.correlation_id;
        let Some(id) = call_note_id(CallKind::Tool, job, wait.created_at) else {
            return Ok(());
        };
        let Some((note, _)) = self.load::<Note>(&Key::Note(id))? else {
            return Ok(());
        };
        if self.ports.sandbox.probe(ResourceHandle::Job(job)) != Presence::Gone {
            return Ok(());
        }
        match self.load::<Wait>(&Key::Wait(job))? {
            Some((open, _)) if open.state == WaitState::Open => {
                self.serve_call(&open, &note.body, || self.cancel_parked(job))
            }
            _ => Ok(()),
        }
    }

    fn serve_call(
        &self,
        wait: &Wait,
        command: &ContentHash,
        cancel: impl FnOnce() -> Result<(), KernelError>,
    ) -> Result<(), KernelError> {
        let held = self.ports.compute.held(wait.task).map_err(unavailable)?;
        let Some(live) = held.into_iter().find(|live| live.until == wait.deadline) else {
            if self.completion_of(wait, Reach::ToEnd)?.is_none() {
                cancel()?;
            }
            return Ok(());
        };
        if live.until <= self.now()? {
            return Ok(());
        }
        let stored = self.ports.blob_store.get(wait.compartment, command);
        if let Some(bytes) = stored.map_err(unavailable)? {
            let sandbox = &self.ports.sandbox;
            let _ = sandbox.submit(live.instance, wait.correlation_id, &bytes);
        }
        Ok(())
    }

    /// A concurrent update to either the wait or the parked task invalidates the cancellation transaction.
    fn cancel_parked(&self, correlation: CorrelationId) -> Result<(), KernelError> {
        self.attempt(|| {
            let Some((mut wait, version)) = self.load::<Wait>(&Key::Wait(correlation))? else {
                return Ok(Plan::Done(()));
            };
            if wait.state != WaitState::Open {
                return Ok(Plan::Done(()));
            }
            let Some((mut task, task_version)) = self.load::<Task>(&Key::Task(wait.task))? else {
                return Ok(Plan::Done(()));
            };
            if task.state != TaskState::Waiting {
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
            let transaction = Transaction::new()
                .fence(lease.task, lease.token)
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
        let entry = IndexEntry::OpenWaitTask(task);
        let mut reports = self.select_indexed(&entry, |row| {
            let (wait, _) = unpack::<Wait>(row)?;
            let job = wait.correlation_id;
            let Some(id) = call_note_id(CallKind::Tool, job, wait.created_at) else {
                return Ok(None);
            };
            let Some((note, _)) = self.load::<Note>(&Key::Note(id))? else {
                return Ok(None);
            };
            let presence = self.ports.sandbox.probe(ResourceHandle::Job(job));
            Ok(Some(JobReport::new(job, note.body, presence)))
        })?;
        reports.sort_by_key(|report| (report.presence, report.job));
        Ok(reports)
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
