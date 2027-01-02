//! `raise_alerts` records one note for each observed onset of stale intake or old work, and `Kernel::status`
//! reads the fleet's states and standing alerts and writes nothing.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Alert, Key, Note, NoteId, SourceCursor, SourceId, Timestamp};

use crate::{Kernel, KernelError, Plan, unavailable};

mod status;

pub use status::{FleetStatus, SourceState, SourceStatus, StandingAlert};

/// The onsets of a cursor's two alert conditions at one reading of the store's clock, `None` for a condition
/// that does not hold.
pub(crate) struct Conditions {
    /// The last good check, or the cursor's creation before one, plus `stale_after_ms`.
    pub(crate) stale: Option<Timestamp>,
    /// The oldest pending event's time plus `pending_after_ms`: the onset a new old-work episode takes. A
    /// standing episode keeps the onset stored in the cursor's `pending_alert_at`.
    pub(crate) old_work: Option<Timestamp>,
}

/// Judges `cursor`'s two conditions at the store's time `now`, with `oldest` the time of the source's oldest
/// pending event. Stale intake holds when the last good check, or `created_at` before one, is more than
/// `stale_after_ms` old. Old work holds when the oldest pending event is more than `pending_after_ms` old.
/// `conditions` treats timestamps after `now` as zero milliseconds old.
pub(crate) fn conditions(
    cursor: &SourceCursor,
    oldest: Option<Timestamp>,
    now: Timestamp,
) -> Conditions {
    let past = |base: Timestamp, bound: u64| {
        let late = now.as_millis().saturating_sub(base.as_millis()) > bound;
        late.then(|| Timestamp::from_millis(base.as_millis().saturating_add(bound)))
    };
    let base = cursor.checked_at.unwrap_or(cursor.created_at);
    Conditions {
        stale: past(base, cursor.stale_after_ms),
        old_work: oldest.and_then(|oldest| past(oldest, cursor.pending_after_ms)),
    }
}

impl Kernel {
    /// `raise_alerts` records a stale-intake note when stale intake holds and the note's id is absent. When old
    /// work holds and `pending_alert_at` is empty, it sets the field to the onset and records the old-work note
    /// if that id is absent; when old work does not hold and the field is set, it empties the field. Each
    /// note's text goes into the cursor's compartment of the blob store before the one commit. The commit puts
    /// each note under `Absent`, and puts the cursor under the version read when the field changes or checks it
    /// at that version otherwise, so a good check that lands first fails the commit. `raise_alerts` commits only
    /// when it adds a note or changes `pending_alert_at`. It returns the ids of the notes it put, the stale
    /// note's first. The store's clock is read before and after the pending summary, and an attempt whose
    /// old-work verdict differs between the two readings plans nothing and retries, so the verdict holds at the
    /// summary's instant; the later reading judges both conditions and dates the notes.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unregistered source, `OutOfRange` for an onset past the time range of an id,
    /// `Unavailable` for a failed port call, and `Contended` once `ATTEMPTS` attempts have each ended in a
    /// changed verdict, a moved cursor or a commit conflict. `OutOfRange` and an empty answer require the
    /// cursor to hold the version the attempt read. An `OutOfRange` call
    /// commits no record, and the attempt that meets the onset puts no blob; an earlier attempt that lost its
    /// commit to a conflict may have left an alert's fixed text in the blob store.
    pub fn raise_alerts(&self, source: &SourceId) -> Result<Vec<NoteId>, KernelError> {
        let key = Key::SourceCursor(source.clone());
        self.attempt(|| {
            let (mut cursor, version) = self.fetch::<SourceCursor>(key.clone())?;
            let before = self.now()?;
            let oldest = self.ports.record_store.pending_event_summary(source);
            let oldest = oldest.map_err(unavailable)?.oldest();
            let now = self.now()?;
            let held = conditions(&cursor, oldest, now);
            if conditions(&cursor, oldest, before).old_work.is_some() != held.old_work.is_some() {
                return Ok(Plan::Retry);
            }
            let mut planned = Vec::new();
            if let Some(onset) = held.stale {
                let source = source.clone();
                planned.push(Alert::StaleIntake { source, onset });
            }
            let moved = match (held.old_work, cursor.pending_alert_at) {
                (Some(onset), None) => {
                    let source = source.clone();
                    planned.push(Alert::OldWork { source, onset });
                    cursor.pending_alert_at = Some(onset);
                    true
                }
                (None, Some(_)) => {
                    cursor.pending_alert_at = None;
                    true
                }
                (Some(_), Some(_)) | (None, None) => false,
            };
            // A cursor version mismatch invalidates both `OutOfRange` and an empty `Plan::Done` and requires
            // `Plan::Retry`.
            let held_still = || -> Result<bool, KernelError> {
                Ok(self.get(&key)?.map(|row| row.version()) == Some(version))
            };
            let mut notes = Vec::new();
            for alert in planned {
                let note = alert.note(cursor.scope, cursor.compartment, now);
                let Some(note) = note else {
                    return if held_still()? {
                        Err(KernelError::OutOfRange)
                    } else {
                        Ok(Plan::Retry)
                    };
                };
                if self.load::<Note>(&Key::Note(note.id))?.is_none() {
                    notes.push((alert.text(), note));
                }
            }
            if notes.is_empty() && !moved {
                return Ok(if held_still()? {
                    Plan::Done(Vec::new())
                } else {
                    Plan::Retry
                });
            }
            let mut transaction = Transaction::new();
            let mut ids = Vec::new();
            for (text, note) in notes {
                let blob = self
                    .ports
                    .blob_store
                    .put(cursor.compartment, text.as_bytes());
                blob.map_err(unavailable)?;
                ids.push(note.id);
                transaction = transaction.put(Record::Note(note), Expect::Absent);
            }
            transaction = if moved {
                transaction.put(Record::SourceCursor(cursor), Expect::Version(version))
            } else {
                transaction.check(key.clone(), Expect::Version(version))
            };
            Ok(Plan::Commit(transaction, ids))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event,
        EventId, EventKind, FencingToken, Operation, OperationId, ScopeId, Serves, SourceCursor,
        SourceId, TaskId, Timestamp, WorkerId,
    };
    use tod_core::verbs::Lease;

    use super::conditions;
    use crate::{Kernel, KernelError};

    struct Unread;

    impl BlobStore for Unread {
        fn put(&self, _: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            Ok(ContentHash::of(bytes))
        }

        fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
            Err(PortError::new(PortErrorKind::Refused, "other bytes"))
        }
    }

    #[test]
    fn a_look_answers_unavailable_over_an_unread_payload_and_payload_missing_over_a_lost_one() {
        let (wired, at) = (InMemoryPorts::new(0), Timestamp::from_millis(1));
        let (scope, task) = (ScopeId::mint(at, 1).unwrap(), TaskId::mint(at, 2).unwrap());
        let home = CompartmentId::of(scope);
        let (id, source) = (EventId::mint(at, 3).unwrap(), SourceId::new("ci").unwrap());
        let delivery = DeliveryId::new(source, DeliveryKey::new("d").unwrap());
        let (kind, hash) = (EventKind::new("build").unwrap(), ContentHash::of(b"gone"));
        let mut event = Event::new(id, delivery, kind, hash, scope, home, at);
        event.task = Some(task);
        let put = Transaction::new().put(Record::Event(event), Expect::Absent);
        assert_eq!(wired.record_store().commit(put), Ok(()));
        let look = |ports: Ports, ids: &[EventId]| {
            let kernel = Kernel::new(ports, WorkerId::mint(at, 4).unwrap());
            kernel.payloads_stand(&Lease::new(task, FencingToken::INITIAL, at), ids)
        };
        assert_eq!(look(wired.ports(), &[id]), Err(KernelError::PayloadMissing));
        for absent in [1, 5] {
            let mixed = [id, EventId::mint(at, absent).unwrap()];
            assert_eq!(look(wired.ports(), &mixed), Err(KernelError::Unavailable));
        }
        let mut unread = wired.ports();
        unread.blob_store = Arc::new(Unread);
        assert_eq!(look(unread, &[id]), Err(KernelError::Unavailable));
    }

    #[test]
    fn an_operation_s_alert_past_the_last_id_time_answers_out_of_range() {
        let (wired, at) = (InMemoryPorts::new(0), Timestamp::from_millis(1));
        let (scope, task) = (ScopeId::mint(at, 1).unwrap(), TaskId::mint(at, 2).unwrap());
        let (home, hash) = (CompartmentId::of(scope), ContentHash::of(b"gone"));
        let to = DestinationId::new("tracker").unwrap();
        let kind = EffectKind::new("comment").unwrap();
        let id = OperationId::derive(home, task, Serves::Goal, &kind, &to);
        let late = Timestamp::from_millis(1 << 48);
        let operation = Operation::new(id, task, hash, to, scope, home, late);
        let kernel = Kernel::new(wired.ports(), WorkerId::mint(at, 4).unwrap());
        let raised = kernel.raise_unheld(&operation);
        assert_eq!(raised, Err(KernelError::OutOfRange));
    }

    /// A base or an oldest pending time after `now` reads as zero milliseconds old, so neither condition holds
    /// at zero thresholds.
    #[test]
    fn times_after_now_are_not_late() {
        let scope = ScopeId::mint(Timestamp::from_millis(1), 7).unwrap();
        let source = SourceId::new("future").unwrap();
        let now = Timestamp::from_millis(1_000);
        let later = Timestamp::from_millis(5_000);
        let mut cursor = SourceCursor::new(source, 0, scope, CompartmentId::of(scope), later);
        cursor.pending_after_ms = 0;
        for checked_at in [None, Some(later)] {
            cursor.checked_at = checked_at;
            let held = conditions(&cursor, Some(later), now);
            assert_eq!((held.stale, held.old_work), (None, None), "{checked_at:?}");
        }
        cursor.checked_at = None;
        let held = conditions(&cursor, Some(now), later);
        assert_eq!((held.stale, held.old_work), (None, Some(now)));
    }
}
