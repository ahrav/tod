use tod_core::machines;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::LiveInstance;
use tod_core::ports::record_store::{Expect, IndexEntry, Record, Transaction};
use tod_core::ports::sandbox::{COMMAND_V1, ResourceHandle, Submitted};
use tod_core::records::{
    CancelRule, ContentHash, CorrelationId, Key, Note, NoteId, Task, TaskId, TaskState, Timestamp,
    Trigger, Wait, WaitState,
};
use tod_core::verbs::{
    CallKind, JobOutput, JobReport, Lease, QUESTION_TERM_MS, Question, SANDBOX_TERM_MS,
    ToolRequest, call_note_id,
};

use crate::leases::guarded;
use crate::{Kernel, KernelError, Plan, unavailable};

fn term_after(now: Timestamp, term: u64) -> Result<Timestamp, KernelError> {
    now.as_millis()
        .checked_add(term)
        .map(Timestamp::from_millis)
        .ok_or(KernelError::OutOfRange)
}

fn note_time(now: Timestamp) -> Result<(), KernelError> {
    NoteId::mint(now, 0)
        .map(drop)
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

fn sandbox_error(error: &PortError) -> KernelError {
    if error.kind() == PortErrorKind::Refused {
        KernelError::Refused
    } else {
        KernelError::Unavailable
    }
}

impl Kernel {
    fn lease_held(&self, lease: &Lease) -> Result<(Task, u64), KernelError> {
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        if held.0.state == TaskState::Cancelled {
            return Err(KernelError::TaskCancelled);
        }
        self.fenced(lease, held)
    }

    fn running(&self, lease: &Lease) -> Result<(Task, u64), KernelError> {
        let (task, version) = self.lease_held(lease)?;
        if task.state != TaskState::Running {
            return Err(KernelError::IllegalTransition);
        }
        Ok((task, version))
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
        let limit = term_after(now, SANDBOX_TERM_MS)?;
        note_time(now)?;
        let instance = self.sandbox_of(task.id, now, limit)?;
        let body = self
            .ports
            .blob_store
            .put(task.compartment, &request.input)
            .map_err(unavailable)?;
        let correlation = self.mint(CorrelationId::mint)?;
        let id = call_note_id(CallKind::Tool, correlation, now).ok_or(KernelError::OutOfRange)?;
        let mut read = Some((task, version));
        self.attempt(|| {
            let (mut task, version) = match read.take() {
                Some(first) => first,
                None => self.running(lease)?,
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
        })?;
        let submitted = self
            .ports
            .sandbox
            .submit(instance.instance, correlation, &request.input);
        match submitted.map_err(|error| error.kind()) {
            Ok(Submitted::New | Submitted::Duplicate) | Err(PortErrorKind::OutcomeUnknown) => {
                Ok(correlation)
            }
            Err(PortErrorKind::Unavailable) => {
                self.cancel_call(lease, correlation)?;
                Err(KernelError::Unavailable)
            }
            Err(PortErrorKind::Refused) => {
                self.cancel_call(lease, correlation)?;
                Err(KernelError::Refused)
            }
            Err(_) => Ok(correlation),
        }
    }

    fn sandbox_of(
        &self,
        task: TaskId,
        now: Timestamp,
        limit: Timestamp,
    ) -> Result<LiveInstance, KernelError> {
        let held = self.ports.compute.held(task).map_err(unavailable)?;
        let usable = held
            .into_iter()
            .filter(|live| now < live.until)
            .max_by_key(|live| (live.until, live.instance));
        if let Some(live) = usable {
            return Ok(live);
        }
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

    fn cancel_call(&self, lease: &Lease, correlation: CorrelationId) -> Result<(), KernelError> {
        self.attempt(|| {
            let Some((mut wait, version)) = self.load::<Wait>(&Key::Wait(correlation))? else {
                return Ok(Plan::Done(()));
            };
            if wait.state != WaitState::Open {
                return Ok(Plan::Done(()));
            }
            wait.state = machines::wait(wait.state, WaitState::Cancelled)?;
            let transaction = Transaction::new()
                .fence(lease.task, lease.token)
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
        let deadline = term_after(now, QUESTION_TERM_MS)?;
        note_time(now)?;
        let text = question.text.as_str().as_bytes();
        let body = self
            .ports
            .blob_store
            .put(task.compartment, text)
            .map_err(unavailable)?;
        let correlation = self.mint(CorrelationId::mint)?;
        let id =
            call_note_id(CallKind::Question, correlation, now).ok_or(KernelError::OutOfRange)?;
        let mut read = Some((task, version));
        self.attempt(|| {
            let (task, version) = match read.take() {
                Some(first) => first,
                None => self.running(lease)?,
            };
            let wait = open_wait(&task, correlation, deadline, now);
            let note = call_note(id, &wait, body);
            let transaction = guarded(lease, version)
                .put(Record::Wait(wait), Expect::Absent)
                .put(Record::Note(note), Expect::Absent);
            Ok(Plan::Commit(transaction, correlation))
        })
    }

    /// `jobs` returns one report per open wait for `task` that has a matching tool call note.
    pub fn jobs(&self, task: TaskId) -> Result<Vec<JobReport>, KernelError> {
        let entry = IndexEntry::OpenWaitTask(task);
        let waits = self.holding_as(&entry, |(wait, _): (Wait, u64)| wait)?;
        let mut reports = Vec::new();
        for wait in waits {
            let job = wait.correlation_id;
            let Some(id) = call_note_id(CallKind::Tool, job, wait.created_at) else {
                continue;
            };
            if let Some((note, _)) = self.load::<Note>(&Key::Note(id))? {
                let presence = self.ports.sandbox.probe(ResourceHandle::Job(job));
                reports.push(JobReport::new(job, note.body, presence));
            }
        }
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
        self.lease_held(lease)?;
        let key = Key::Wait(job);
        let (wait, _) = self.fetch::<Wait>(key.clone())?;
        if wait.task != lease.task {
            return Err(KernelError::WrongTask);
        }
        let id =
            call_note_id(CallKind::Tool, job, wait.created_at).ok_or(KernelError::NotFound(key))?;
        self.fetch::<Note>(Key::Note(id))?;
        let log = self
            .ports
            .sandbox
            .log(job, from, max)
            .map_err(|error| sandbox_error(&error))?;
        Ok(JobOutput::new(job, log.bytes, log.next))
    }
}
