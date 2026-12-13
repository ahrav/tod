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
    /// The oldest pending event's time plus `pending_after_ms`.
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
    /// note's first.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unregistered source, `OutOfRange` for an onset past the time range of an id, with
    /// nothing written, `Unavailable` for a failed port call and `Contended` after `ATTEMPTS` conflicts.
    pub fn raise_alerts(&self, source: &SourceId) -> Result<Vec<NoteId>, KernelError> {
        let key = Key::SourceCursor(source.clone());
        self.attempt(|| {
            let (mut cursor, version) = self.fetch::<SourceCursor>(key.clone())?;
            let now = self.now()?;
            let oldest = self.ports.record_store.pending_event_summary(source);
            let held = conditions(&cursor, oldest.map_err(unavailable)?.oldest(), now);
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
            let mut notes = Vec::new();
            for alert in planned {
                let note = alert.note(cursor.scope, cursor.compartment, now);
                let note = note.ok_or(KernelError::OutOfRange)?;
                if self.load::<Note>(&Key::Note(note.id))?.is_none() {
                    notes.push((alert.text(), note));
                }
            }
            if notes.is_empty() && !moved {
                return Ok(Plan::Done(Vec::new()));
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
