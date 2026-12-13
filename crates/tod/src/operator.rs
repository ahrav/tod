use std::fmt;
use std::io::Write;

use tod_core::ports::record_store::{
    CommitError, Expect, Record, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{Alert, Key, Scope, ScopeId, TaskId, Timestamp, WorkerId};
use tod_kernel::{Kernel, KernelError};

use crate::cli::Command;
use crate::render;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
#[repr(u8)]
pub enum Exit {
    Ran = 0,
    Failed = 1,
    Usage = 2,
}

/// `Failure` messages use fixed text, plus the task id where `cancel` fails at its task: an absent or `Done`
/// task, a failed walk, or the read of the task after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

fn failure(reason: &str) -> Failure {
    Failure(reason.to_owned())
}

const UNAVAILABLE: &str = "a store is unavailable";
const CONTENDED: &str = "other writers changed the store's scope on each attempt";
const UNKNOWN: &str =
    "the commit's outcome is unknown; tod status shows whether the store is paused";

const ATTEMPTS: usize = 8;

/// The store versions of the store's scope that a new pause takes: its own put and the put of the resume that
/// lifts it, counted against the largest version as the ledger counts a send's.
const PAUSE_VERSIONS: u64 = 2;
const NO_VERSION: &str = "the store's scope has no version left for its resume";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub at: Timestamp,
    pub paused_at: Option<Timestamp>,
}

/// `run` acts on `ports`, which the caller opens for `command.root()`; it opens nothing itself. `Exit::Failed`
/// can follow committed effects, among them alert notes that `status` recorded before a later raise or its
/// second read failed, a cancel walk that stopped part way or whose read after it failed, a commit whose outcome
/// is unknown, and an output write that failed after the command's work. The fixed worker id is enough because
/// no command claims a lease.
pub fn run(command: &Command, ports: &Ports, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    let result = match command {
        Command::Status { .. } => status(&kernel(ports), out),
        Command::Pause { .. } => pause(ports).and_then(|head| header(out, head)),
        Command::Resume { .. } => resume(ports).and_then(|head| header(out, head)),
        Command::Cancel { task, .. } => cancel(&kernel(ports), &*ports.record_store, *task, out),
    };
    match result {
        Ok(()) => Exit::Ran,
        Err(reason) => {
            let _ = writeln!(err, "tod {}: {reason}", command.word());
            Exit::Failed
        }
    }
}

fn kernel(ports: &Ports) -> Kernel {
    let worker =
        WorkerId::mint(Timestamp::from_millis(0), 1).expect("time 0 lies inside the id range");
    Kernel::new(ports.clone(), worker)
}

fn header(out: &mut dyn Write, head: Header) -> Result<(), Failure> {
    print(out, &[render::header(head.at, head.paused_at, None)])
}

fn print(out: &mut dyn Write, lines: &[String]) -> Result<(), Failure> {
    let mut text = lines.join("\n");
    text.push('\n');
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|_| failure("standard output failed"))
}

/// If `raise_alerts` fails, `status` processes the remaining sources and attempts to print a second status read
/// before returning an error.
fn status(kernel: &Kernel, out: &mut dyn Write) -> Result<(), Failure> {
    let read = || {
        kernel
            .status()
            .map_err(|_| failure("the status read failed"))
    };
    let mut raised = true;
    for source in read()?.sources {
        raised &= kernel.raise_alerts(&source.source).is_ok();
    }
    print(out, &render::fleet(&read()?))?;
    if raised {
        Ok(())
    } else {
        Err(failure("an alert's record failed"))
    }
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
/// conflicts. A scope whose version leaves fewer than `PAUSE_VERSIONS` store versions returns its own `Failure`
/// before any text or record is put, so a standing pause always has a version left for its resume. A commit the store answers `Unavailable` takes its own reason, since its outcome is unknown: a
/// later `tod status` shows the store's pause as it stands, and the alert's text can stand in the blob store
/// either way.
pub fn pause(ports: &Ports) -> Result<Header, Failure> {
    let (kernel, blobs) = (kernel(ports), &*ports.blob_store);
    let records = &*ports.record_store;
    for _ in 0..ATTEMPTS {
        let (at, held) = store_scope(&kernel, records)?;
        let (mut scope, expect, expected) = match held {
            None => (Scope::store(at), Expect::Absent, 0),
            Some((scope, _)) if scope.paused_at.is_some() => {
                let paused_at = scope.paused_at;
                return Ok(Header { at, paused_at });
            }
            Some((_, version)) if version.checked_add(PAUSE_VERSIONS).is_none() => {
                return Err(failure(NO_VERSION));
            }
            Some((scope, version)) => (scope, Expect::Version(version), version),
        };
        scope.paused_at = Some(at);
        let alert = Alert::Pause {
            scope: ScopeId::STORE,
            onset: at,
            expected,
        };
        let note = alert.note(scope.scope, scope.compartment, at);
        let note = note.ok_or_else(|| failure("the store's time is past the range of an id"))?;
        let text = alert.text().as_bytes();
        blobs
            .put(scope.compartment, text)
            .map_err(|_| failure(UNAVAILABLE))?;
        let transaction = Transaction::new()
            .put(Record::Scope(scope), expect)
            .put(Record::Note(note), Expect::Absent);
        match records.commit(transaction) {
            Ok(()) => {
                let paused_at = Some(at);
                return Ok(Header { at, paused_at });
            }
            Err(CommitError::Conflict(Key::Scope(_))) => {}
            Err(CommitError::Conflict(_)) => {
                return Err(failure("a note stands at the alert's id"));
            }
            Err(CommitError::Unavailable) => return Err(failure(UNKNOWN)),
            Err(_) => return Err(failure(UNAVAILABLE)),
        }
    }
    Err(failure(CONTENDED))
}

/// For a paused scope, `resume` clears `paused_at` with `Expect::Version`, so a concurrent update triggers a
/// retry. It reads the store's scope through the kernel's loader, as `status`, `bind` and the dispatch mark do,
/// so it lifts every pause the kernel honours at the store's scope and keeps every other field of the record as
/// stored. The kernel honours no pause on a row out of `Scope::store`'s shape. A pause on a scope of a cursor's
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
    let (kernel, records) = (kernel(ports), &*ports.record_store);
    for _ in 0..ATTEMPTS {
        let (at, held) = store_scope(&kernel, records)?;
        let done = Header {
            at,
            paused_at: None,
        };
        let Some((mut scope, version)) = held.filter(|(scope, _)| scope.paused_at.is_some()) else {
            return Ok(done);
        };
        scope.paused_at = None;
        let transaction = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
        match records.commit(transaction) {
            Ok(()) => return Ok(done),
            Err(CommitError::Conflict(_)) => {}
            Err(CommitError::Unavailable) => return Err(failure(UNKNOWN)),
            Err(_) => return Err(failure(UNAVAILABLE)),
        }
    }
    Err(failure(CONTENDED))
}

/// The store's scope with its version, read through `Kernel::store_scope_row`, then the store's time. The clock
/// reading follows the read, so it is no earlier than the store-clock readings that the writer of the version read
/// took before its commit.
fn store_scope(
    kernel: &Kernel,
    records: &dyn RecordStore,
) -> Result<(Timestamp, Option<(Scope, u64)>), Failure> {
    let row = kernel.store_scope_row().map_err(|_| failure(UNAVAILABLE))?;
    let at = records.now().map_err(|_| failure(UNAVAILABLE))?;
    Ok((at, row))
}

fn cancel(
    kernel: &Kernel,
    records: &dyn RecordStore,
    task: TaskId,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let refused = |reason: &str| Failure(format!("{task}: {reason}"));
    let absent = "no task stands at the id";
    kernel.cancel_task(task).map_err(|error| match error {
        KernelError::NotFound(Key::Task(id)) if id == task => refused(absent),
        KernelError::IllegalTransition => refused("the task is done"),
        KernelError::Unavailable | KernelError::Contended => {
            refused("the cancel stopped and may stand in part")
        }
        _ => refused("the cancel failed"),
    })?;
    let row = records
        .get(&Key::Task(task))
        .map_err(|_| refused(UNAVAILABLE))?;
    let Some(Record::Task(held)) = row.map(Versioned::into_record) else {
        return Err(refused(absent));
    };
    print(out, &[render::task(held.id, held.state)])
}
