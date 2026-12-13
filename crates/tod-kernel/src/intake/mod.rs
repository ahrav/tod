use std::collections::BTreeSet;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{Expect, IndexEntry, Record, Transaction};
use tod_core::records::{
    DeliveryId, DeliveryKey, Event, EventId, IntakeFailure, Key, Position, SourceCursor, SourceId,
    TaskId, Timestamp, encode,
};
use tod_core::verbs::{HealthState, IntakeHealth, IntakeOutcome};

use crate::{Kernel, KernelError, Plan, unavailable};

/// The detail of the `Refused` failure that a refused arrival leaves on its source's cursor.
const REFUSAL: &str = "the arrival is too large to store or to bind";

/// `Unread` carries the failure and the observed cursor version for `store_failure`, and the error that
/// `intake_chunk` returns.
type Unread = (IntakeFailure, u64, KernelError);

impl Kernel {
    /// Takes up to `max` arrivals in chunks of at most `COMMIT_BOUND`. Each chunk is one read after the stored
    /// position, one commit of its new events with the cursor under the cursor's version, and one
    /// acknowledgement through the stored position, so the acknowledgement follows the durable events. The call
    /// returns after a chunk that consumes no delivery or once it has consumed `max`.
    ///
    /// Once a chunk's commit has stored an event or counted a duplicate, the call returns `Ok`, also where an
    /// acknowledgement or a later chunk fails; it returns an error only where its outcome holds no stored id and
    /// no duplicate.
    ///
    /// See `docs/decisions/171-intake-returns-every-chunk-it-knows-committed.md` for the `intake` contract, and
    /// `docs/decisions/173-a-refused-arrival-is-a-stored-failure-and-its-prefix-is-take.md` for a refused arrival.
    pub fn intake(&self, source: &SourceId, max: usize) -> Result<IntakeOutcome, KernelError> {
        let mut outcome = IntakeOutcome::new(Vec::new(), 0, Position::START);
        let mut remaining = max;
        loop {
            let chunk = remaining.min(COMMIT_BOUND);
            let consumed = match self.intake_chunk(source, chunk, &mut outcome) {
                Ok(consumed) => consumed,
                Err(error) if outcome.stored.is_empty() && outcome.duplicates == 0 => {
                    return Err(error);
                }
                Err(_) => return Ok(outcome),
            };
            remaining = remaining.saturating_sub(consumed);
            if consumed == 0 || remaining == 0 {
                return Ok(outcome);
            }
        }
    }

    /// A committed chunk joins `outcome` ahead of its acknowledgement, so a chunk whose acknowledgement fails
    /// stays in `outcome`. If `take_chunk` reports a failure, `intake_chunk` passes the failure and the observed
    /// cursor version to `store_failure`; once that storing succeeds, `intake_chunk` returns the failure's error
    /// before any acknowledgement.
    fn intake_chunk(
        &self,
        source: &SourceId,
        mut chunk: usize,
        outcome: &mut IntakeOutcome,
    ) -> Result<usize, KernelError> {
        let taken = match self.attempt(|| self.take_chunk(source, &mut chunk))? {
            Ok(taken) => taken,
            Err((failure, seen, answer)) => {
                self.attempt(|| self.store_failure(source, &failure, seen))?;
                return Err(answer);
            }
        };
        let consumed = taken.stored.len() + taken.duplicates;
        outcome.stored.extend(taken.stored);
        outcome.duplicates += taken.duplicates;
        outcome.position = taken.position;
        self.ports
            .intake
            .ack(source, taken.position)
            .map_err(unavailable)?;
        Ok(consumed)
    }

    /// One read of at most `chunk` arrivals and the commit that stores them, with what the chunk stored. The
    /// check carries a store reading taken when the read returned, and the new events one taken after their
    /// payloads were stored. A failed read plans no commit and gives the failure, with the store's time after
    /// the read returned and the cursor version read after it.
    ///
    /// `take_chunk` checks pending events with `admissible` in arrival order until the first refusal. For the
    /// first refused arrival at index `nth` of the read, when `nth > 0`, `take_chunk` sets `chunk` to `nth` and
    /// returns `Plan::Retry` to read the prefix again. When `nth == 0`, the plan pairs a `Refused` cursor failure
    /// with `KernelError::TooLarge`.
    fn take_chunk(
        &self,
        source: &SourceId,
        chunk: &mut usize,
    ) -> Result<Plan<Result<IntakeOutcome, Unread>>, KernelError> {
        let key = Key::SourceCursor(source.clone());
        let (mut cursor, version) = self.fetch::<SourceCursor>(key.clone())?;
        let batch = match self.ports.intake.read(source, cursor.position, *chunk) {
            Ok(batch) => batch,
            Err(reason) => {
                let failure = IntakeFailure::new(self.now()?, reason);
                let (_, seen) = self.fetch::<SourceCursor>(key)?;
                return Ok(Plan::Done(Err((
                    failure,
                    seen,
                    KernelError::SourceUnreadable,
                ))));
            }
        };
        let checked_at = self.now()?;
        // `seen` catches repeated delivery keys within the chunk even when the first arrival is still pending.
        // `witness` calls `event_by_delivery` once per distinct delivery key in the chunk. The commit checks each
        // event found at the version its lookup read, so a found event that a peer changed since the lookup makes
        // the commit a `Conflict`.
        let mut seen = BTreeSet::new();
        let mut witnesses = Vec::new();
        let mut pending = Vec::new();
        for (nth, arrival) in batch.arrivals().iter().enumerate() {
            if !seen.insert(arrival.key()) {
                continue;
            }
            match self.witness(source, arrival.key())? {
                Some(witness) => witnesses.push(witness),
                None => pending.push((nth, arrival)),
            }
        }
        let duplicates = batch.arrivals().len() - pending.len();
        let mut new = Vec::with_capacity(pending.len());
        for (nth, arrival) in pending {
            let payload = self
                .ports
                .blob_store
                .put(cursor.compartment, arrival.payload())
                .map_err(unavailable)?;
            new.push((nth, self.mint(EventId::mint)?, payload, arrival));
        }
        let now = self.now()?;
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
            if !admissible(&event)? {
                if nth > 0 {
                    *chunk = nth;
                    return Ok(Plan::Retry);
                }
                let failure =
                    IntakeFailure::new(now, PortError::new(PortErrorKind::Refused, REFUSAL));
                let (_, observed) = self.fetch::<SourceCursor>(key)?;
                return Ok(Plan::Done(Err((failure, observed, KernelError::TooLarge))));
            }
            transaction = transaction.put(Record::Event(event), Expect::Absent);
            stored.push(id);
        }
        cursor.position = batch.position();
        cursor.checked_at = Some(checked_at);
        // A zero `chunk` preserves a stored refusal.
        let kept = cursor.last_failure.take();
        cursor.last_failure = kept.filter(|failure| *chunk == 0 && is_refusal(failure));
        let transaction = transaction.put(Record::SourceCursor(cursor), Expect::Version(version));
        let taken = IntakeOutcome::new(stored, duplicates, batch.position());
        Ok(Plan::Commit(transaction, Ok(taken)))
    }

    /// When several events match `source` and `key`, `witness` returns the least record key and its store version.
    fn witness(
        &self,
        source: &SourceId,
        key: &DeliveryKey,
    ) -> Result<Option<(Key, u64)>, KernelError> {
        let delivery = DeliveryId::new(source.clone(), key.clone());
        let stored = self.ports.record_store.event_by_delivery(&delivery);
        let row = stored.map_err(unavailable)?;
        Ok(row.map(|row| (row.record().key(), row.version())))
    }

    /// Stores `failure` on the cursor, which keeps its position, so a retry after a conflict reads the source
    /// no second time. A cursor keeps its evidence when its good check or stored failure is newer than
    /// `failure`, or as old while the cursor's version has moved past `seen`, the version read after the read.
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
        cursor.last_failure = Some(failure.clone());
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
        Ok(Plan::Commit(put, ()))
    }

    /// Judged inside the call from the stored cursor, the source's pending events and the store's clock, with
    /// no commit, so every kernel handle reads one answer. The clock is read before and after the source's
    /// pending summary, and the cursor again after both; a changed staleness verdict or cursor version starts
    /// the reads over, and after `ATTEMPTS` such starts the call returns `Contended`. A failed read counts as a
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

/// `true` where `event` fits `MAX_BODY_LEN` with a task bound in place of a `None` task, so the chunk's commit
/// can store the event within the size limit, as can `register_wait`, a step's new wait, `settle_wait` and `bind`
/// after binding a task.
fn admissible(event: &Event) -> Result<bool, KernelError> {
    let mut bound = event.clone();
    // Every task id encodes in 16 bytes, so this one stands for the task any binder sets.
    let any = TaskId::mint(Timestamp::from_millis(0), 0).ok_or(KernelError::OutOfRange)?;
    bound.task.get_or_insert(any);
    Ok(encode(&Record::Event(bound)).is_ok())
}

fn is_refusal(failure: &IntakeFailure) -> bool {
    let reason = failure.reason();
    reason.kind() == PortErrorKind::Refused && reason.detail() == REFUSAL
}
