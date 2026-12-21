//! `docs/decisions/449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md` specifies the source read
//! and its checks. `docs/decisions/449-a-kept-read-is-a-note-that-cites-its-connection-over-a-store.md` specifies the
//! kept note, its id and its stored form.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use tod_core::ports::connector::{Answer, Cover, Freshness, Read, Revision};
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{ConnectionId, ConnectionState, Key, Locator, Note, NoteId, Task, TaskId};
use tod_core::retention::{HeldAnswer, Registered, Retention, Use, Withheld};
use tod_core::verbs::Lease;

use crate::entries::derive;
use crate::{DenialKind, Kernel, KernelError, commit_error, unavailable};

const KEPT_READ: &str = "kept-read";

const POSITIONS: u8 = 8;

const VERSION_LINE: &str = "tod kept read v1";

#[derive(Debug, Default)]
pub struct Connectors(BTreeMap<ConnectionId, Registered>);

impl Connectors {
    /// `register` inserts `registered` and returns `true` when `id` is vacant; otherwise it preserves the existing
    /// entry and returns `false`.
    pub fn register(&mut self, id: ConnectionId, registered: Registered) -> bool {
        match self.0.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(registered);
                true
            }
            Entry::Occupied(_) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRefusal {
    /// `Kernel::read` denied read access to the connection's row.
    Gate,
    /// `admitted_entry` requires `ConnectionState::Admitted` before it looks up the registration.
    State,
    /// The connection's id is vacant in `Connectors`.
    Unlisted,
}

#[derive(Debug)]
pub enum Reading {
    Refused(HostRefusal),
    Answered {
        held: HeldAnswer,
        kept: Option<NoteId>,
        withheld: Option<Withheld>,
    },
}

impl Kernel {
    /// If `admitted_entry` returns a refusal, `read_connector` returns `Ok(Reading::Refused(refusal))` before
    /// calling the connector.
    pub fn read_connector(
        &self,
        connectors: &Connectors,
        lease: &Lease,
        connection: &ConnectionId,
        read: &Read,
    ) -> Result<Reading, KernelError> {
        let (task, _) = self.running(lease)?;
        let registered = match self.admitted_entry(connectors, task.id, connection)? {
            Ok(registered) => registered,
            Err(refusal) => return Ok(Reading::Refused(refusal)),
        };
        let held = registered.read(read);
        let (kept, withheld) = self.keep(lease, &task, connection, read, &held)?;
        Ok(Reading::Answered {
            held,
            kept,
            withheld,
        })
    }

    /// If `Kernel::read` returns another record kind for the connection key, `admitted_entry` returns
    /// `Err(KernelError::Unavailable)`.
    fn admitted_entry<'a>(
        &self,
        connectors: &'a Connectors,
        task: TaskId,
        connection: &ConnectionId,
    ) -> Result<Result<&'a Registered, HostRefusal>, KernelError> {
        let row = match self.read(task, &Key::Connection(connection.clone())) {
            Ok(Record::Connection(row)) => row,
            Ok(_) => return Err(KernelError::Unavailable),
            Err(KernelError::Denied(DenialKind::Read)) => return Ok(Err(HostRefusal::Gate)),
            Err(error) => return Err(error),
        };
        if row.state != ConnectionState::Admitted {
            return Ok(Err(HostRefusal::State));
        }
        Ok(connectors.0.get(connection).ok_or(HostRefusal::Unlisted))
    }

    fn keep(
        &self,
        lease: &Lease,
        task: &Task,
        connection: &ConnectionId,
        read: &Read,
        held: &HeldAnswer,
    ) -> Result<(Option<NoteId>, Option<Withheld>), KernelError> {
        let answer = held.answer();
        if answer.cover() != Cover::Whole(Freshness::Unstated) {
            return Ok((None, None));
        }
        let (content, withheld) = match held.bytes(Use::Keep) {
            Some(Ok(bytes)) => (Some(bytes), None),
            Some(Err(
                withheld @ Withheld {
                    declaration: Retention::ReferenceOnly,
                    ..
                },
            )) => (None, Some(withheld)),
            Some(Err(withheld)) => return Ok((None, Some(withheld))),
            None => return Ok((None, None)),
        };
        let Some(id) = self.free_position(task.id, connection, &read.resource)? else {
            return Ok((None, withheld));
        };
        let stored = stored_form(answer, content);
        let blob_store = &self.ports.blob_store;
        let body = blob_store
            .put(task.compartment, &stored)
            .map_err(unavailable)?;
        let mut note = Note::new(id, body, task.scope, task.compartment, self.now()?);
        note.sources = vec![Key::Connection(connection.clone())];
        let commit = Transaction::new()
            .fence(lease.task, lease.token)
            .put(Record::Note(note), Expect::Absent);
        self.ports
            .record_store
            .commit(commit)
            .map_err(commit_error)?;
        Ok((Some(id), withheld))
    }

    fn free_position(
        &self,
        task: TaskId,
        connection: &ConnectionId,
        resource: &Locator,
    ) -> Result<Option<NoteId>, KernelError> {
        for position in 0..POSITIONS {
            let id = kept_note_id(task, connection, resource, position);
            if self.load::<Note>(&Key::Note(id))?.is_none() {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }
}

fn kept_note_id(
    task: TaskId,
    connection: &ConnectionId,
    resource: &Locator,
    position: u8,
) -> NoteId {
    let mut field = Vec::new();
    for part in [
        connection.as_str().as_bytes(),
        resource.as_str().as_bytes(),
        &[position],
    ] {
        field.extend_from_slice(&(part.len() as u64).to_le_bytes());
        field.extend_from_slice(part);
    }
    derive(NoteId::mint, KEPT_READ, task, &field)
}

fn stored_form(answer: &Answer, content: Option<&[u8]>) -> Vec<u8> {
    let form = if content.is_some() {
        "answer"
    } else {
        "notice"
    };
    let window = answer.window().map_or_else(
        || String::from("none"),
        |window| format!("{} {}", window.from().as_millis(), window.to().as_millis()),
    );
    let observed = answer.observed().as_millis();
    let head = format!(
        "{VERSION_LINE}\n{form}\nobserved {observed}\nfreshness unstated\nwindow {window}\n"
    );
    let mut bytes = head.into_bytes();
    let texts = [
        ("reference", Some(answer.reference().as_str())),
        ("revision", answer.revision().map(Revision::as_str)),
    ];
    for (label, text) in texts {
        let line = text.map_or_else(
            || format!("{label} none\n"),
            |text| format!("{label} {} {text}\n", text.len()),
        );
        bytes.extend_from_slice(line.as_bytes());
    }
    bytes.extend_from_slice(content.unwrap_or_default());
    bytes
}

#[cfg(test)]
mod tests {
    use tod_core::records::{ConnectionId, Locator, TaskId, Timestamp};

    use super::kept_note_id;

    #[test]
    fn a_kept_note_id_has_a_known_answer() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let connection = ConnectionId::new("tracker").expect("a connection id");
        let resource = Locator::new("deploys\napi").expect("a resource");
        let id = kept_note_id(task, &connection, &resource, 3).to_string();
        assert_eq!(
            id, "01a3185c5000e181782e0a63196ba75a",
            "the kept-read id of {task}, tracker, the resource and position 3"
        );
    }
}
