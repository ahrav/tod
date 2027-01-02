use std::borrow::Cow;
use std::fmt;
use std::io::Write;
use std::sync::Arc;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::InMemoryIntake;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{
    CommitError, Expect, Record, RecordStore, TaskRow, Transaction, Versioned,
};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{Alert, Key, Scope, ScopeId, SourceId, TaskId, Timestamp, WorkerId};
use tod_kernel::{CancelOutcome, Kernel, KernelError};

use crate::cli::Command;
use crate::render;
use crate::triage::route::Source;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
#[repr(u8)]
pub enum Exit {
    Ran = 0,
    Failed = 1,
    Usage = 2,
    /// Another open handle holds the lock on the command's root.
    Held = 3,
}

/// `Failure` messages use fixed text, plus the task id where `cancel` fails at its task: an absent or `Done`
/// task, a failed walk, or the read of the task after it.
/// `pause` and `resume` add `: ` and the `PortError`'s text where the record store's `now` fails, and `pause`
/// also where the blob store's `put` fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(Cow<'static, str>);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

fn failure(reason: &'static str) -> Failure {
    Failure(Cow::Borrowed(reason))
}

fn unavailable(error: PortError) -> Failure {
    Failure(format!("{UNAVAILABLE}: {error}").into())
}

const UNAVAILABLE: &str = "a store is unavailable";
const CONTENDED: &str = "other writers changed the store's scope on each attempt";
const UNKNOWN: &str =
    "the commit's outcome is unknown; tod status shows whether the store is paused";

const ATTEMPTS: usize = 8;

/// The pause and its resume each require a record store version.
const PAUSE_VERSIONS: u64 = 2;
const NO_VERSION: &str = "the store's scope has no version left for its resume";

#[derive(Default)]
pub struct Beside {
    /// After the fleet read succeeds, `status` calls `host` once if present and passes the reading to
    /// `render::fleet`, which adds `host_ms` and `store_ahead_ms` to the status header.
    pub host: Option<Box<dyn Fn() -> Timestamp>>,
    pub service: Option<LastWord>,
    /// A caller sets `spooled` for a judged service root alone. Where it is set and the fleet lists the source
    /// `triage`, `status` raises and prints the stale-intake and old-work alerts of that source and of the sources in
    /// the `projects` argument of [`run_over`] alone.
    pub spooled: Option<Spooled>,
}

/// `status` passes `Spooled` to `render::spool` and its `form_level` and `records_layout` to `render::store`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spooled {
    pub source: String,
    pub layout: i64,
    pub left: Option<u64>,
    pub range: Option<&'static str>,
    pub last: Option<u64>,
    pub acked: Option<u64>,
    pub failed: Option<PortErrorKind>,
    pub failing_since_ms: Option<u64>,
    pub form_level: u64,
    pub records_layout: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub triage: Option<Spooled>,
    pub named: Vec<(String, Spooled)>,
    pub spend_lines: Vec<String>,
}

pub type Projects = Option<Listing>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LastWord {
    pub status: Option<String>,
    pub reason: Option<String>,
    pub pid: Option<u32>,
    pub process: Process,
    /// The `at_ms` member of the health file, which `HealthFile::write` takes from its own clock's `now`.
    pub at_ms: Option<u64>,
}

/// On Linux, `process(pid)` classifies `/proc/<pid>/stat`: `Gone` for an absent entry beside a present
/// `/proc/self/stat` or for a state `Z` or `X`, `Live` for any other state, and `Unknown` for the rest.
/// On every other target it answers `Unknown`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Process {
    Live,
    Gone,
    #[default]
    Unknown,
}

impl Process {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Gone => "gone",
            Self::Unknown => "-",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub at: Timestamp,
    pub paused_at: Option<Timestamp>,
}

/// `run` acts on `ports`, which the caller opens for `command.root()`; it opens nothing itself. `Exit::Failed`
/// can follow committed effects, among them alert notes that `status` recorded before a later raise or its
/// second read failed, a cancel walk that stopped part way or whose read after it failed, a commit whose outcome
/// is unknown, and an output write that failed after the command's work. The fixed worker id is enough because
/// `run` uses the kernel only to read rows, raise alerts and cancel a task.
/// `Load::Recovery` claims leases in `recovery::drain_after_stop` under worker ids that `worker_id` mints.
pub fn run(command: &Command, ports: &Ports, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    run_with(command, ports, &Beside::default(), out, err)
}

/// For `status`, `run_with` prints the fleet lines first, followed by the `spool` line and the `store` line where
/// `beside.spooled` is set, then the `service` line where `beside.service` is set.
///
/// When `beside.spooled` is set and the fleet lists `triage`, `status` calls `raise_alerts` for `triage` only.
pub fn run_with(
    command: &Command,
    ports: &Ports,
    beside: &Beside,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Exit {
    run_over(command, ports, beside, &Some(Default::default()), out, err)
}

/// When `projects` is `None`, `status` fails with `the status read failed` before calling `kernel.status()`.
pub fn run_over(
    command: &Command,
    ports: &Ports,
    beside: &Beside,
    projects: &Projects,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Exit {
    let print_header = |head: Header| print(out, render::header(head.at, head.paused_at, None));
    let result = match command {
        Command::Status { .. } => status(&kernel(ports), beside, projects, out),
        Command::Pause { .. } => pause(ports).and_then(print_header),
        Command::Resume { .. } => resume(ports).and_then(print_header),
        Command::Cancel { task, .. } => cancel(ports, *task).and_then(|line| print(out, line)),
    };
    match result {
        Ok(()) => Exit::Ran,
        Err(reason) => {
            let _ = writeln!(err, "tod {}: {reason}", command.word());
            Exit::Failed
        }
    }
}

/// `ports` supplies `run` with the operator command's open record and blob stores.
#[must_use]
pub fn ports(records: Arc<dyn RecordStore>, blobs: Arc<dyn BlobStore>) -> Ports {
    let compute = Arc::new(InMemoryCompute::default());
    Ports {
        record_store: records,
        blob_store: blobs,
        clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
        entropy: Arc::new(InMemoryEntropy::new(0)),
        intake: Arc::new(InMemoryIntake::new()),
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    }
}

/// Callers must use this kernel only to read rows and raise alerts. Every instance shares a worker id, so `claim`
/// can take another instance's live lease.
pub(crate) fn kernel(ports: &Ports) -> Kernel {
    Kernel::new(ports.clone(), reader())
}

/// The worker id of each kernel that claims no task.
pub(crate) fn reader() -> WorkerId {
    WorkerId::mint(Timestamp::from_millis(0), 1).expect("time 0 lies inside the id range")
}

fn print(out: &mut dyn Write, mut text: String) -> Result<(), Failure> {
    text.push('\n');
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|_| failure("standard output failed"))
}

/// If `raise_alerts` fails, `status` processes the remaining sources and attempts to print a second status read
/// before returning an error.
fn status(
    kernel: &Kernel,
    beside: &Beside,
    projects: &Projects,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let unread = || failure("the status read failed");
    let read = || kernel.status().map_err(|_| unread());
    let listing = projects.as_ref().ok_or_else(unread)?;
    let mut raised = true;
    let (sources, triage) = (read()?.sources, Source::Triage.id());
    let configured = beside.spooled.is_some() && sources.iter().any(|one| one.source == triage);
    let of_project = |source: &SourceId| {
        let mut named = listing.named.iter();
        named.any(|(_, spooled)| spooled.source == source.as_str())
    };
    let watched = |source: &SourceId| !configured || *source == triage || of_project(source);
    for source in sources.iter().filter(|one| watched(&one.source)) {
        raised &= kernel.raise_alerts(&source.source).is_ok();
    }
    // For `Status`, the caller invokes `status::read` and `status::projects` before `run_over` reads the fleet.
    let mut fleet = read()?;
    fleet.alerts.retain(|standing| match &standing.alert {
        Alert::StaleIntake { source, .. } | Alert::OldWork { source, .. } => watched(source),
        Alert::Pause { .. }
        | Alert::Budget { .. }
        | Alert::RestartBound { .. }
        | Alert::OperationUnheld { .. }
        | Alert::EventUnheld { .. } => true,
    });
    let host = beside.host.as_ref().map(|host| host());
    let mut lines = render::fleet(&fleet, host);
    if let Some(spooled) = &beside.spooled {
        let line = |spooled: &Spooled| {
            let mut sources = fleet.sources.iter();
            let cursor = sources.find(|one| one.source.as_str() == spooled.source);
            let position = cursor.map(|one| one.health.position.get());
            render::spool(spooled, position, fleet.at)
        };
        lines.push(line(spooled));
        lines.extend(listing.triage.iter().map(line));
        for (name, spooled) in &listing.named {
            lines.push(format!("{} project={name}", line(spooled)));
        }
        lines.push(render::store(spooled.form_level, spooled.records_layout));
        lines.extend(listing.spend_lines.iter().cloned());
    }
    if let Some(word) = &beside.service {
        lines.push(render::service(word, host));
    }
    print(out, lines.join("\n"))?;
    raised
        .then_some(())
        .ok_or_else(|| failure("an alert's record failed"))
}

/// `pause` returns the existing `paused_at` for a paused store. Otherwise one transaction records both the pause
/// at the store's time and its alert note. Each attempt reads the store's scope and then the store's time, so
/// the pause time is no earlier than any pause the read saw.
///
/// # Errors
///
/// `pause` reads the store's scope through `Kernel::store_scope_row`, which answers `Unavailable` for a row out
/// of `Scope::store`'s shape; `pause` then returns the unavailable store's `Failure` before it puts any text or
/// record, so the alert's text and note take the store's own compartment. `pause` also returns `Failure` on a
/// store error, a timestamp outside the note id range, a note key conflict, or `ATTEMPTS` consecutive scope key
/// conflicts. Each committed pause leaves a version for resume. If the store cannot supply both versions,
/// `pause` returns `Failure` before writing the alert blob. A commit that returns `Unavailable` has an unknown
/// outcome: `tod status` reads the stored pause, and the blob store can hold the alert text either way.
pub fn pause(ports: &Ports) -> Result<Header, Failure> {
    set_paused(ports, true)
}

/// For a paused scope, `resume` clears `paused_at` with `Expect::Version`, so a concurrent update triggers a
/// retry. It reads the store's scope through the kernel's loader, as `status`, `claim`, `bind` and the dispatch
/// mark do, so it lifts every pause the kernel honours at the store's scope and keeps every other field of the
/// record as stored. The kernel honours no pause on a row out of `Scope::store`'s shape. A pause on a scope of a cursor's
/// chain is outside the command.
///
/// # Errors
///
/// `resume` returns the unavailable store's `Failure`, with nothing written, where the kernel's loader answers
/// `Unavailable`: a failed read, a record of another kind at the store's scope key, or a row out of
/// `Scope::store`'s shape. It also returns `Failure` on a store error or `ATTEMPTS` consecutive scope key
/// conflicts. A commit the store answers `Unavailable` takes its own reason, since its outcome is unknown: a
/// later `tod status` shows the store's pause as it stands.
pub fn resume(ports: &Ports) -> Result<Header, Failure> {
    set_paused(ports, false)
}

fn set_paused(ports: &Ports, paused: bool) -> Result<Header, Failure> {
    let (kernel, records) = (kernel(ports), &*ports.record_store);
    for _ in 0..ATTEMPTS {
        let held = kernel.store_scope_row().map_err(|_| failure(UNAVAILABLE))?;
        let at = records.now().map_err(unavailable)?;
        let paused_at = held.as_ref().and_then(|(scope, _)| scope.paused_at);
        if paused_at.is_some() == paused {
            return Ok(Header { at, paused_at });
        }
        let (mut scope, expect, expected) = match held {
            Some((scope, version)) => (scope, Expect::Version(version), version),
            None => (Scope::store(at), Expect::Absent, 0),
        };
        let paused_at = paused.then_some(at);
        scope.paused_at = paused_at;
        let note = if paused {
            if records.max_version().saturating_sub(expected) < PAUSE_VERSIONS {
                return Err(failure(NO_VERSION));
            }
            let alert = Alert::Pause {
                scope: ScopeId::STORE,
                onset: at,
                expected,
            };
            let note = alert
                .note(scope.scope, scope.compartment, at)
                .ok_or_else(|| failure("the store's time is past the range of an id"))?;
            ports
                .blob_store
                .put(scope.compartment, alert.text().as_bytes())
                .map_err(unavailable)?;
            Some(note)
        } else {
            None
        };
        let mut transaction = Transaction::new().put(Record::Scope(scope), expect);
        if let Some(note) = note {
            transaction = transaction.put(Record::Note(note), Expect::Absent);
        }
        match records.commit(transaction) {
            Ok(()) => return Ok(Header { at, paused_at }),
            Err(CommitError::Conflict(key)) if paused && !matches!(key, Key::Scope(_)) => {
                return Err(failure("a note stands at the alert's id"));
            }
            Err(CommitError::Conflict(_)) => {}
            Err(CommitError::Unavailable) => return Err(failure(UNKNOWN)),
            Err(_) => return Err(failure(UNAVAILABLE)),
        }
    }
    Err(failure(CONTENDED))
}

fn cancel(ports: &Ports, task: TaskId) -> Result<String, Failure> {
    let refused = |reason: &str| Failure(format!("{task}: {reason}").into());
    let absent = "no task stands at the id";
    let outcome = kernel(ports).cancel(task).map_err(|error| match error {
        KernelError::NotFound(Key::Task(id)) if id == task => refused(absent),
        KernelError::IllegalTransition => refused("the task is done"),
        KernelError::Unavailable | KernelError::Contended | KernelError::TooLarge => {
            refused("the cancel stopped and may stand in part")
        }
        KernelError::WaitUnsettled => refused("an event's wait is not settled"),
        KernelError::WaitOpen => refused("an open wait of the task stands"),
        KernelError::FormLevel => refused(
            "the root's form level takes no event, and nothing is changed: start the service once, then say this again",
        ),
        _ => refused("the cancel failed"),
    })?;
    if outcome == CancelOutcome::SetAside {
        return Ok(format!("task id={task} state=undecoded"));
    }
    let row = ports.record_store.task_row(task);
    let row = TaskRow::sound(row.map_err(|_| refused(UNAVAILABLE))?);
    let broken = "the task is cancelled, and its stored body no longer decodes";
    let row = row.map_err(|_| refused(broken))?;
    let Some(Record::Task(held)) = row.map(Versioned::into_record) else {
        return Err(refused(absent));
    };
    Ok(render::task(held.id, held.state))
}
