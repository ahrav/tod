//! `docs/decisions/449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md` specifies the source read
//! and its checks. `docs/decisions/449-a-kept-read-is-a-note-that-cites-its-connection-over-a-store.md` specifies the
//! kept note, its id and its stored form.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use tod_core::ports::connector::{Cover, Freshness, Read, Revision};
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
    #[must_use]
    pub fn register(&mut self, id: ConnectionId, registered: Registered) -> bool {
        let Entry::Vacant(entry) = self.0.entry(id) else {
            return false;
        };
        entry.insert(registered);
        true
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
    /// A check of the host ended the read before the connector call.
    Refused(HostRefusal),
    Answered {
        held: HeldAnswer,
        kept: Option<NoteId>,
        /// For `Whole(Unstated)`, `withheld` holds the error from `held.bytes(Use::Keep)`. For every other cover
        /// `withheld` is `None`.
        withheld: Option<Withheld>,
    },
}

impl Kernel {
    /// If `admitted_entry` returns a refusal, `read_connector` returns `Ok(Reading::Refused(refusal))` before
    /// calling the connector.
    ///
    /// # Errors
    ///
    /// If `task.exposed` is false, `read_connector` returns `Err(KernelError::Unavailable)` before `admitted_entry`.
    /// `commit_error` maps `Fenced` to `LeaseLost` and `Conflict` to `Contended`.
    pub fn read_connector(
        &self,
        connectors: &Connectors,
        lease: &Lease,
        connection: &ConnectionId,
        read: &Read,
    ) -> Result<Reading, KernelError> {
        let (task, _) = self.running(lease)?;
        if !task.exposed {
            return Err(KernelError::Unavailable);
        }
        let registered = match self.admitted_entry(connectors, task.id, connection)? {
            Ok(registered) => registered,
            Err(refusal) => return Ok(Reading::Refused(refusal)),
        };
        let held = registered.read(read);
        let (kept, withheld) = self.keep(lease, &task, connection, &read.resource, &held)?;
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
        resource: &Locator,
        held: &HeldAnswer,
    ) -> Result<(Option<NoteId>, Option<Withheld>), KernelError> {
        if held.cover() != Cover::Whole(Freshness::Unstated) {
            return Ok((None, None));
        }
        let (content, withheld) = match held.bytes(Use::Keep) {
            Some(Ok(bytes)) => (Some(bytes), None),
            Some(Err(withheld)) if withheld.declaration == Retention::ReferenceOnly => {
                (None, Some(withheld))
            }
            Some(Err(withheld)) => return Ok((None, Some(withheld))),
            None => return Ok((None, None)),
        };
        let Some(id) = self.free_position(task.id, connection, resource)? else {
            return Ok((None, withheld));
        };
        let now = self.now()?;
        let (blobs, records) = (&self.ports.blob_store, &self.ports.record_store);
        let stored = stored_form(held, content);
        let body = blobs.put(task.compartment, &stored).map_err(unavailable)?;
        let mut note = Note::new(id, body, task.scope, task.compartment, now);
        note.sources = vec![Key::Connection(connection.clone())];
        let commit = Transaction::new()
            .fence(lease.task, lease.token)
            .put(Record::Note(note), Expect::Absent);
        records.commit(commit).map_err(commit_error)?;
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

fn stored_form(held: &HeldAnswer, content: Option<&[u8]>) -> Vec<u8> {
    debug_assert_eq!(held.cover(), Cover::Whole(Freshness::Unstated));
    let form = content.map_or("notice", |_| "answer");
    let window = held.window().map_or_else(
        || String::from("none"),
        |window| format!("{} {}", window.from().as_millis(), window.to().as_millis()),
    );
    let sized = |text: &str| format!("{} {text}", text.len());
    let revision = held.revision().map(Revision::as_str);
    let revision = revision.map_or_else(|| String::from("none"), sized);
    let observed = held.observed().as_millis();
    let reference = sized(held.reference().as_str());
    let head = format!(
        "{VERSION_LINE}\n{form}\nobserved {observed}\nfreshness unstated\nwindow {window}\n\
         reference {reference}\nrevision {revision}\n"
    );
    [head.as_bytes(), content.unwrap_or_default()].concat()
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
