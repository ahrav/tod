use std::fmt;
use std::io::Write;

use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{
    CommitError, Expect, Record, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{Alert, Key, Scope, ScopeId, TaskId, Timestamp, WorkerId};
use tod_kernel::{Kernel, KernelError};

use crate::cli::Command;
use crate::render;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Exit {
    Ran = 0,
    Failed = 1,
    Usage = 2,
}

/// `Failure` messages use fixed text plus the task id when the command names a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn failure(reason: &str) -> Failure {
    Failure(reason.to_owned())
}

const UNAVAILABLE: &str = "a store is unavailable";
const CONTENDED: &str = "other writers changed the store's scope on each attempt";

const ATTEMPTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub at: Timestamp,
    pub paused_at: Option<Timestamp>,
}

pub fn run(command: &Command, ports: &Ports, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    let worker = WorkerId::mint(Timestamp::from_millis(0), 1);
    let kernel = worker.map(|worker| Kernel::new(ports.clone(), worker));
    let records = &*ports.record_store;
    let result = match (command, kernel) {
        (_, None) => Err(failure("no worker id")),
        (Command::Status { .. }, Some(kernel)) => status(&kernel, out),
        (Command::Pause { .. }, Some(_)) => {
            pause(records, &*ports.blob_store).and_then(|head| print(out, &[header(head)]))
        }
        (Command::Resume { .. }, Some(_)) => {
            resume(records).and_then(|head| print(out, &[header(head)]))
        }
        (Command::Cancel { task, .. }, Some(kernel)) => cancel(&kernel, records, *task, out),
    };
    match result {
        Ok(()) => Exit::Ran,
        Err(reason) => {
            let _ = writeln!(err, "tod {}: {reason}", command.word());
            Exit::Failed
        }
    }
}

fn header(head: Header) -> String {
    render::header(head.at, head.paused_at, None)
}

fn print(out: &mut dyn Write, lines: &[String]) -> Result<(), Failure> {
    let mut text = lines.join("\n");
    text.push('\n');
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|_| failure("standard output failed"))
}

/// If `raise_alerts` fails, `status` processes the remaining sources and attempts to print a fresh snapshot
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
/// at the store's time and its alert note. On retry, `pause` rereads the store's time and scope.
///
/// # Errors
///
/// `pause` returns `Failure` if an occupied store scope key holds anything other than a parentless `Scope` that
/// passes `is_well_formed`, if a store call fails, and after `ATTEMPTS` conflicts.
pub fn pause(records: &dyn RecordStore, blobs: &dyn BlobStore) -> Result<Header, Failure> {
    let key = Key::Scope(ScopeId::STORE);
    for _ in 0..ATTEMPTS {
        let at = records.now().map_err(|_| failure(UNAVAILABLE))?;
        let held = records.get(&key).map_err(|_| failure(UNAVAILABLE))?;
        let (mut scope, expect, expected) = match held {
            None => (Scope::store(at), Expect::Absent, 0),
            Some(row) => {
                let version = row.version();
                let scope = match row.into_record() {
                    Record::Scope(scope) if scope.parent.is_none() && scope.is_well_formed() => {
                        scope
                    }
                    _ => return Err(failure("the record at the store's scope is no store scope")),
                };
                if scope.paused_at.is_some() {
                    let paused_at = scope.paused_at;
                    return Ok(Header { at, paused_at });
                }
                (scope, Expect::Version(version), version)
            }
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
            Err(CommitError::Conflict(_)) => {}
            Err(_) => return Err(failure(UNAVAILABLE)),
        }
    }
    Err(failure(CONTENDED))
}

/// For a paused scope, `resume` clears `paused_at` with `Expect::Version`, so a concurrent update triggers a
/// retry.
///
/// # Errors
///
/// `resume` returns `Failure` if a store call fails, if the store scope key holds another record kind, or after
/// `ATTEMPTS` conflicts.
pub fn resume(records: &dyn RecordStore) -> Result<Header, Failure> {
    let key = Key::Scope(ScopeId::STORE);
    for _ in 0..ATTEMPTS {
        let at = records.now().map_err(|_| failure(UNAVAILABLE))?;
        let held = records.get(&key).map_err(|_| failure(UNAVAILABLE))?;
        let Some(row) = held else {
            return Ok(Header {
                at,
                paused_at: None,
            });
        };
        let version = row.version();
        let Record::Scope(mut scope) = row.into_record() else {
            return Err(failure(UNAVAILABLE));
        };
        if scope.paused_at.take().is_none() {
            return Ok(Header {
                at,
                paused_at: None,
            });
        }
        let transaction = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
        match records.commit(transaction) {
            Ok(()) => {
                return Ok(Header {
                    at,
                    paused_at: None,
                });
            }
            Err(CommitError::Conflict(_)) => {}
            Err(_) => return Err(failure(UNAVAILABLE)),
        }
    }
    Err(failure(CONTENDED))
}

fn cancel(
    kernel: &Kernel,
    records: &dyn RecordStore,
    task: TaskId,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let refused = |reason: &str| Failure(format!("{task}: {reason}"));
    kernel.cancel_task(task).map_err(|error| match error {
        KernelError::NotFound(_) => refused("no task stands at the id"),
        KernelError::IllegalTransition => refused("the task is done"),
        _ => refused("the cancel failed"),
    })?;
    let row = records
        .get(&Key::Task(task))
        .map_err(|_| refused(UNAVAILABLE))?;
    let Some(Record::Task(held)) = row.map(Versioned::into_record) else {
        return Err(refused("no task stands at the id"));
    };
    print(out, &[render::task(held.id, held.state)])
}
