use std::collections::BTreeSet;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{Expect, IndexEntry, Record, Transaction};
use tod_core::records::{
    ConnectionId, ContentHash, DeliveredBy, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    IntakeFailure, Key, MAX_BODY_LEN, Position, SourceCursor, SourceId, TaskId, Timestamp, encode,
};
use tod_core::verbs::{HealthState, IntakeHealth, IntakeOutcome};

use crate::{Kernel, KernelError, Plan, unavailable, unpack};

/// The detail of the `Refused` failure that a refused arrival leaves on its source's cursor.
const REFUSAL: &str = "the arrival is too large to store or to bind";

/// The connection id that [`Kernel::intake`] stamps on each new event; see
/// `docs/decisions/206-intake-stamps-the-intake-connection-on-every-event.md`.
pub const INTAKE_CONNECTION: &str = "intake";

/// See [`INTAKE_CONNECTION`].
#[must_use]
pub fn intake_connection() -> ConnectionId {
    ConnectionId::new(INTAKE_CONNECTION).expect("`INTAKE_CONNECTION` is a label")
}

/// When `chunk.seeking`, `end == start`, and `cursor.last_failure.is_none()`, `take_chunk` preserves an existing
/// `cursor.checked_at` up to `cursor.stale_after_ms / FRESH_SHARE` milliseconds old.
pub const FRESH_SHARE: u64 = 64;

enum Unread {
    Failed(IntakeFailure, u64),
    Refused,
}

struct DatedPrefix {
    version: u64,
    remaining: usize,
    at: Timestamp,
}

struct Chunk {
    limit: usize,
    prefix: Option<DatedPrefix>,
    seeking: bool,
}

/// `Taking` holds one source's `Chunk` and its count of deliveries still to take across calls of `take`.
pub(crate) struct Taking {
    left: usize,
    chunk: Chunk,
}

impl Taking {
    pub(crate) const fn new(max: usize) -> Self {
        Self {
            left: max,
            chunk: Chunk {
                limit: 0,
                prefix: None,
                seeking: false,
            },
        }
    }

    /// For a seeking pass, `take_chunk` preserves the stored cursor when `end == start`,
    /// `cursor.last_failure.is_none()`, and `cursor.checked_at` is at most `cursor.stale_after_ms / FRESH_SHARE`
    /// milliseconds older than the chunk's `self.now()` reading; see
    /// `docs/decisions/589-a-seeking-pass-spares-the-commit-of-a-fresh-good-check.md`.
    pub(crate) const fn seeking(max: usize) -> Self {
        let mut taking = Self::new(max);
        taking.chunk.seeking = true;
        taking
    }

    /// `Ok(true)` tells the caller to take another chunk from `source`.
    pub(crate) fn take(
        &mut self,
        kernel: &Kernel,
        source: &SourceId,
        outcome: &mut IntakeOutcome,
    ) -> Result<bool, KernelError> {
        self.chunk.limit = self.left.min(COMMIT_BOUND);
        let consumed = kernel.intake_chunk(source, &mut self.chunk, outcome)?;
        self.left = self.left.saturating_sub(consumed);
        Ok(consumed > 0 && self.left > 0)
    }
}

impl Kernel {
    /// Takes up to `max` arrivals in chunks of at most `COMMIT_BOUND`. Each chunk reads after the stored
    /// position and commits its new events with the cursor. A chunk that commits its arrivals then
    /// acknowledges through the stored position. The call
    /// returns after a chunk that consumes no delivery or once it has consumed `max`.
    ///
    /// The outcome includes only chunks whose commit reported success. If any such chunk consumed a delivery,
    /// the call returns `Ok` even if its acknowledgement or a later chunk fails. A commit that reports
    /// `Unavailable` may have applied; [`Self::pending_events`] lists its events while they remain pending.
    ///
    /// See `docs/decisions/171-intake-returns-every-chunk-it-knows-committed.md` for the `intake` contract,
    /// `docs/decisions/173-a-refused-arrival-is-a-stored-failure-and-its-prefix-is-take.md` for a refused arrival,
    /// and `docs/decisions/206-intake-stamps-the-intake-connection-on-every-event.md` for the connection each
    /// new event names.
    pub fn intake(&self, source: &SourceId, max: usize) -> Result<IntakeOutcome, KernelError> {
        let mut outcome = IntakeOutcome::new(Vec::new(), 0, Position::START);
        match self.intake_into(source, max, &mut outcome) {
            Err(error) if outcome.stored.is_empty() && outcome.duplicates == 0 => Err(error),
            _ => Ok(outcome),
        }
    }

    /// `intake_into` propagates the first `intake_chunk` error unchanged, even when `outcome` already holds stored
    /// ids or duplicates. `outcome` keeps the stored ids and the duplicate count of each chunk whose commit reported
    /// success, including a chunk whose acknowledgement failed.
    pub(crate) fn intake_into(
        &self,
        source: &SourceId,
        max: usize,
        outcome: &mut IntakeOutcome,
    ) -> Result<(), KernelError> {
        let mut taking = Taking::new(max);
        while taking.take(self, source, outcome)? {}
        Ok(())
    }

    /// A committed chunk joins `outcome` ahead of its acknowledgement, so a chunk whose acknowledgement fails
    /// stays in `outcome`. If `take_chunk` reports a failure, `intake_chunk` passes the failure and the observed
    /// cursor version to `store_failure`; once that storing succeeds, `intake_chunk` returns the failure's error
    /// before any acknowledgement. After the plan commits a refusal at index `0`, `intake_chunk` returns
    /// `TooLarge`.
    fn intake_chunk(
        &self,
        source: &SourceId,
        chunk: &mut Chunk,
        outcome: &mut IntakeOutcome,
    ) -> Result<usize, KernelError> {
        let plan = || self.take_chunk(source, chunk);
        let taken = match self.attempt(plan)? {
            Ok(taken) => taken,
            Err(Unread::Failed(failure, seen)) => {
                self.attempt(|| self.store_failure(source, &failure, seen))?;
                return Err(KernelError::SourceUnreadable);
            }
            Err(Unread::Refused) => return Err(KernelError::TooLarge),
        };
        let consumed = taken.stored.len() + taken.duplicates;
        // A successful cursor put advances its version once. The remaining prefix keeps its date
        // only if the next plan reads that successor version.
        if let Some(prefix) = &mut chunk.prefix {
            prefix.remaining -= consumed;
            if prefix.remaining == 0 {
                chunk.prefix = None;
            } else {
                // A chunk that consumes no delivery is the last chunk of its `Taking`.
                prefix.version += 1;
            }
        }
        outcome.stored.extend(taken.stored);
        outcome.duplicates += taken.duplicates;
        outcome.position = taken.position;
        self.ports
            .intake
            .ack(source, taken.position)
            .map_err(unavailable)?;
        Ok(consumed)
    }

    /// When the first refused arrival has index `nth` and `nth > 0`, `take_chunk` limits the read to the `nth` arrivals before it.
    /// When `nth == 0`, the plan commits a `Refused` failure on the cursor. After that commit, `intake_chunk` returns `TooLarge`.
    fn take_chunk(
        &self,
        source: &SourceId,
        chunk: &mut Chunk,
    ) -> Result<Plan<Result<IntakeOutcome, Unread>>, KernelError> {
        let key = Key::SourceCursor(source.clone());
        let (mut cursor, version) = self.fetch::<SourceCursor>(key.clone())?;
        let limit = match &chunk.prefix {
            Some(prefix) if prefix.version == version => prefix.remaining,
            _ => {
                chunk.prefix = None;
                chunk.limit
            }
        };
        let batch = match self.ports.intake.read(source, cursor.position, limit) {
            Ok(batch) => batch,
            Err(reason) => {
                let failure = IntakeFailure::new(self.now()?, reason);
                let (_, seen) = self.fetch::<SourceCursor>(key)?;
                return Ok(Plan::Done(Err(Unread::Failed(failure, seen))));
            }
        };
        let (start, end, arrivals) = (cursor.position, batch.position(), batch.arrivals());
        if arrivals.len() > limit || end < start || (end == start && !arrivals.is_empty()) {
            return Err(KernelError::Unavailable);
        }
        let checked_at = self.now()?;
        let fresh = |at: Timestamp| {
            let age = checked_at.as_millis().checked_sub(at.as_millis());
            age.is_some_and(|age| age <= cursor.stale_after_ms / FRESH_SHARE)
        };
        if chunk.seeking
            && end == start
            && cursor.last_failure.is_none()
            && cursor.checked_at.is_some_and(fresh)
        {
            return Ok(Plan::Done(Ok(IntakeOutcome::new(Vec::new(), 0, end))));
        }
        // `seen` catches repeated delivery keys within the chunk even when the first arrival is still pending.
        // `witness` calls `event_by_delivery` once per distinct delivery key in the chunk. The commit checks each
        // event found at the version its lookup read, so a found event that a peer changed since the lookup makes
        // the commit a `Conflict`.
        let mut seen = BTreeSet::new();
        let mut witnesses = Vec::new();
        let mut pending = Vec::new();
        let mut lost = Vec::new();
        for (nth, arrival) in batch.arrivals().iter().enumerate() {
            if !seen.insert(arrival.key()) {
                continue;
            }
            match self.witness(source, arrival.key())? {
                Some((event, version)) => {
                    let bytes = self.payload_lost_here(&cursor, &event, arrival.key(), arrivals)?;
                    lost.extend(bytes);
                    witnesses.push((Key::Event(event.id), version));
                }
                None => pending.push((nth, arrival)),
            }
        }
        let duplicates = batch.arrivals().len() - pending.len();
        // One `put_batch` call stores the plan's pending payloads in arrival order ahead of every mint, and an
        // answer with another count of hashes fails the chunk; see
        // `docs/decisions/226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`.
        let mut new = Vec::with_capacity(pending.len());
        let mut payloads: Vec<&[u8]> = pending
            .iter()
            .map(|(_, arrival)| arrival.payload())
            .collect();
        // `lost` holds at most one payload for each found key. Appending the lost payloads keeps the first
        // `pending.len()` hashes aligned with pending arrivals; see
        // `docs/decisions/407-a-repeat-of-a-delivery-puts-its-event-s-lost-payload-again.md`.
        payloads.extend(lost);
        if !payloads.is_empty() {
            let hashes = self
                .ports
                .blob_store
                .put_batch(cursor.compartment, &payloads)
                .map_err(unavailable)?;
            if hashes.len() != payloads.len() {
                return Err(KernelError::Unavailable);
            }
            for ((nth, arrival), payload) in pending.into_iter().zip(hashes) {
                new.push((nth, self.mint(EventId::mint)?, payload, arrival));
            }
        }
        let now = match &chunk.prefix {
            Some(prefix) => prefix.at,
            None => self.now()?,
        };
        let mut transaction = Transaction::new();
        for (key, version) in witnesses {
            transaction = transaction.check(key, Expect::Version(version));
        }
        let mut stored = Vec::new();
        for (nth, id, payload, arrival) in new {
            let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
            let kind = arrival.kind().clone();
            let (scope, compartment) = (cursor.scope, cursor.compartment);
            let mut event = Event::new(id, delivery, kind, payload, scope, compartment, now);
            event.subjects = arrival.subjects().to_vec();
            event.task = arrival.task();
            event.correlation_id = arrival.correlation_id();
            event.delivered_by = DeliveredBy::Connection(intake_connection());
            let Some(record) = admissible(event) else {
                if nth > 0 {
                    chunk.limit = nth;
                    chunk.prefix = Some(DatedPrefix {
                        version,
                        remaining: nth,
                        at: now,
                    });
                    return Ok(Plan::Retry);
                }
                // If the refusal commit conflicts, `take_chunk` retries with a read limit of one arrival.
                chunk.limit = 1;
                chunk.prefix = None;
                let refused = PortError::new(PortErrorKind::Refused, REFUSAL);
                cursor.last_failure = Some(IntakeFailure::new(now, refused));
                let refusal = Record::SourceCursor(cursor);
                let put = Transaction::new().put(refusal, Expect::Version(version));
                return Ok(Plan::Commit(put, Err(Unread::Refused)));
            };
            transaction = transaction.put(record, Expect::Absent);
            stored.push(id);
        }
        cursor.position = batch.position();
        cursor.checked_at = Some(checked_at);
        let kept = |failure: &IntakeFailure| limit == 0 && is_refusal(failure);
        cursor.last_failure = cursor.last_failure.take().filter(kept);
        let transaction = transaction.put(Record::SourceCursor(cursor), Expect::Version(version));
        let taken = IntakeOutcome::new(stored, duplicates, batch.position());
        Ok(Plan::Commit(transaction, Ok(taken)))
    }

    /// When several events match `source` and `key`, `witness` returns the event of the least record key and its
    /// store version.
    fn witness(
        &self,
        source: &SourceId,
        key: &DeliveryKey,
    ) -> Result<Option<(Event, u64)>, KernelError> {
        let delivery = DeliveryId::new(source.clone(), key.clone());
        let stored = self.ports.record_store.event_by_delivery(&delivery);
        stored.map_err(unavailable)?.map(unpack).transpose()
    }

    /// A repeated delivery restores a missing payload when the cursor and the event share a compartment and an
    /// arrival for `key` supplies bytes that hash to `event.payload_hash`. The function returns the first matching
    /// arrival's bytes.
    fn payload_lost_here<'a>(
        &self,
        cursor: &SourceCursor,
        event: &Event,
        key: &DeliveryKey,
        arrivals: &'a [Arrival],
    ) -> Result<Option<&'a [u8]>, KernelError> {
        let blobs = &self.ports.blob_store;
        let read = blobs.get_within(event.compartment, &event.payload_hash, 0);
        let absent = matches!(read.map_err(unavailable)?, BoundedBlob::Absent);
        if !absent || cursor.compartment != event.compartment {
            return Ok(None);
        }
        let mut own = arrivals.iter().filter(|arrival| arrival.key() == key);
        let same = own.find(|arrival| ContentHash::of(arrival.payload()) == event.payload_hash);
        Ok(same.map(Arrival::payload))
    }

    /// On an `intake.last` error, `last_position` timestamps the failure and fetches the source cursor version for
    /// `store_failure`. Once `store_failure` succeeds, `last_position` returns `SourceUnreadable`.
    pub(crate) fn last_position(&self, source: &SourceId) -> Result<Position, KernelError> {
        self.ports.intake.last(source).or_else(|reason| {
            let failure = IntakeFailure::new(self.now()?, reason);
            let key = Key::SourceCursor(source.clone());
            let (_, seen) = self.fetch::<SourceCursor>(key)?;
            self.attempt(|| self.store_failure(source, &failure, seen))?;
            Err(KernelError::SourceUnreadable)
        })
    }

    /// Stores `failure` on the cursor, which keeps its position, so a retry after a conflict reads the source
    /// no second time. A cursor keeps its evidence when its good check or stored failure is newer than
    /// `failure`, or has the same timestamp and the cursor version differs from `seen`, the version fetched after `read`
    /// or `last` failed.
    fn store_failure(
        &self,
        source: &SourceId,
        failure: &IntakeFailure,
        seen: u64,
    ) -> Result<Plan<()>, KernelError> {
        let key = Key::SourceCursor(source.clone());
        let (mut cursor, version) = self.fetch::<SourceCursor>(key)?;
        let failed_at = cursor.last_failure.as_ref().map(IntakeFailure::at);
        let newest = cursor.checked_at.max(failed_at);
        let at = Some(failure.at());
        if newest > at || (newest == at && version != seen) {
            return Ok(Plan::Done(()));
        }
        // The timestamp tracks read attempts; the refusal remains the last observation of the head.
        let reason = cursor
            .last_failure
            .as_ref()
            .filter(|prior| is_refusal(prior))
            .map_or(failure.reason(), IntakeFailure::reason);
        cursor.last_failure = Some(IntakeFailure::new(failure.at(), reason.clone()));
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
        Ok(Plan::Commit(put, ()))
    }

    /// Judged inside the call from the stored cursor, the source's pending events and the store's clock, with
    /// no commit, so every kernel handle reads one answer. The clock is read before and after the source's
    /// pending summary, and the cursor again after both; a changed staleness verdict or cursor version starts
    /// the reads over, and after `ATTEMPTS` such starts the call returns `Contended`. A failed `read` or `last` counts as a
    /// sign of life beside a good check: an outage reads `Unreadable` while failed reads keep arriving within
    /// `stale_after_ms` of each other, and `Stale` once the newest attempt is older.
    pub fn intake_health(&self, source: &SourceId) -> Result<IntakeHealth, KernelError> {
        let key = Key::SourceCursor(source.clone());
        self.attempt(|| {
            let (cursor, version) = self.fetch::<SourceCursor>(key.clone())?;
            let failed_at = cursor.last_failure.as_ref().map(IntakeFailure::at);
            let alive_at = cursor
                .checked_at
                .max(failed_at)
                .unwrap_or(cursor.created_at);
            let stale = |now: Timestamp| {
                now.as_millis().saturating_sub(alive_at.as_millis()) > cursor.stale_after_ms
            };
            let before = stale(self.now()?);
            let summary = self
                .ports
                .record_store
                .pending_event_summary(source)
                .map_err(unavailable)?;
            let pending = summary.count();
            let after = stale(self.now()?);
            if before != after || self.fetch::<SourceCursor>(key.clone())?.1 != version {
                return Ok(Plan::Retry);
            }
            let state = if after {
                HealthState::Stale
            } else if cursor.last_failure.is_some() {
                HealthState::Unreadable
            } else if pending == 0 {
                HealthState::Quiet
            } else {
                HealthState::Busy
            };
            let mut health = IntakeHealth::new(state, cursor.position, pending);
            health.checked_at = cursor.checked_at;
            health.last_failure = cursor.last_failure;
            health.oldest_pending_at = summary.oldest();
            Ok(Plan::Done(health))
        })
    }

    /// Returns, once each and ascending by event id, the id of every event of the source that is `Pending` from
    /// before the call until its return, bound events included. An event committed or handled during the call
    /// may appear in the result. `pending_events` returns `NotFound` for an unregistered source
    /// and lists the ids in event id order.
    ///
    /// See `docs/decisions/171-pending-events-reads-the-ids-of-a-source-s-pending-events.md` for the
    /// `pending_events` contract.
    pub fn pending_events(&self, source: &SourceId) -> Result<Vec<EventId>, KernelError> {
        self.fetch::<SourceCursor>(Key::SourceCursor(source.clone()))?;
        let entry = IndexEntry::PendingSource(source.clone());
        self.holding_as(&entry, |(event, _): (Event, u64)| event.id)
    }
}

// Each subject encodes as 16 bytes. Beyond the three texts, 256 bytes cover the five other IDs,
// payload hash, timestamp, option tags, status, schema tags, length prefixes and the intake connection in `delivered_by`.
const ALWAYS_FITS: usize =
    (MAX_BODY_LEN - SourceId::MAX_LEN - DeliveryKey::MAX_LEN - EventKind::MAX_LEN - 256) / 16;

/// Returns the original event if its stored body fits with a task ID present.
fn admissible(mut event: Event) -> Option<Record> {
    if event.subjects.len() <= ALWAYS_FITS {
        return Some(Record::Event(event));
    }
    let unbound = event.task.is_none();
    // Every task id encodes in 16 bytes, so this one stands for the task any binder sets.
    let any = || TaskId::mint(Timestamp::from_millis(0), 0).expect("time 0 lies in the id range");
    event.task.get_or_insert_with(any);
    let mut record = Record::Event(event);
    let fits = encode(&record).is_ok();
    if let Record::Event(event) = &mut record
        && unbound
    {
        event.task = None;
    }
    fits.then_some(record)
}

fn is_refusal(failure: &IntakeFailure) -> bool {
    let reason = failure.reason();
    reason.kind() == PortErrorKind::Refused && reason.detail() == REFUSAL
}

#[cfg(test)]
mod tests {
    use super::*;
    use tod_core::records::{CompartmentId, CorrelationId, ScopeId, SubjectId};

    fn widest_event(subjects: usize) -> Record {
        let at = Timestamp::from_millis(0);
        let scope = ScopeId::mint(at, 0).unwrap();
        let source = SourceId::new(&"s".repeat(SourceId::MAX_LEN)).unwrap();
        let key = DeliveryKey::new(&"k".repeat(DeliveryKey::MAX_LEN)).unwrap();
        let kind = EventKind::new(&"e".repeat(EventKind::MAX_LEN)).unwrap();
        let mut event = Event::new(
            EventId::mint(at, 0).unwrap(),
            DeliveryId::new(source, key),
            kind,
            ContentHash::of(&[]),
            scope,
            CompartmentId::of(scope),
            Timestamp::from_millis(u64::MAX),
        );
        event.subjects = vec![SubjectId::mint(at, 0).unwrap(); subjects];
        event.task = TaskId::mint(at, 0);
        event.correlation_id = CorrelationId::mint(at, 0);
        event.delivered_by = DeliveredBy::Connection(ConnectionId::new("intake").unwrap());
        Record::Event(event)
    }

    #[test]
    fn largest_fast_path_event_fits_with_all_optional_fields() {
        assert!(encode(&widest_event(ALWAYS_FITS)).is_ok());
    }

    /// Sixteen subjects encode as 256 bytes, the margin of `ALWAYS_FITS`.
    #[test]
    fn an_event_one_margin_past_the_fast_path_passes_the_body() {
        assert!(encode(&widest_event(ALWAYS_FITS + 16)).is_err());
    }
}
