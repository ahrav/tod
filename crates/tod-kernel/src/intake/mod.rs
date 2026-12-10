use std::collections::BTreeSet;

use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    DeliveryId, Event, EventId, EventStatus, IntakeFailure, Key, Position, SourceCursor, SourceId,
    Timestamp,
};
use tod_core::verbs::{HealthState, IntakeHealth, IntakeOutcome};

use crate::{ATTEMPTS, Kernel, KernelError, Plan, unavailable};

impl Kernel {
    /// Takes up to `max` arrivals in chunks of at most `COMMIT_BOUND`. Each chunk is one read after the stored
    /// position, one commit of its new events with the cursor under the cursor's version, and one
    /// acknowledgement through the stored position, so the acknowledgement follows the durable events. The call
    /// returns after a chunk that consumes no delivery or once it has consumed `max`.
    pub fn intake(&self, source: &SourceId, max: usize) -> Result<IntakeOutcome, KernelError> {
        let mut outcome = IntakeOutcome::new(Vec::new(), 0, Position::START);
        let mut remaining = max;
        loop {
            let chunk = remaining.min(COMMIT_BOUND);
            let taken = match self.attempt(|| self.take_chunk(source, chunk))? {
                Ok(taken) => taken,
                Err(failure) => {
                    self.attempt(|| self.store_failure(source, &failure))?;
                    return Err(KernelError::SourceUnreadable);
                }
            };
            self.ports
                .intake
                .ack(source, taken.position)
                .map_err(unavailable)?;
            let consumed = taken.stored.len() + taken.duplicates;
            outcome.stored.extend(taken.stored);
            outcome.duplicates += taken.duplicates;
            outcome.position = taken.position;
            remaining = remaining.saturating_sub(consumed);
            if consumed == 0 || remaining == 0 {
                return Ok(outcome);
            }
        }
    }

    /// One read of at most `chunk` arrivals and the commit that stores them, with what the chunk stored. A
    /// failed read plans no commit and gives the failure with the store's time after the read returned.
    fn take_chunk(
        &self,
        source: &SourceId,
        chunk: usize,
    ) -> Result<Plan<Result<IntakeOutcome, IntakeFailure>>, KernelError> {
        let key = Key::SourceCursor(source.clone());
        let (mut cursor, version) = self.fetch::<SourceCursor>(key)?;
        let batch = match self.ports.intake.read(source, cursor.position, chunk) {
            Ok(batch) => batch,
            Err(reason) => return Ok(Plan::Done(Err(IntakeFailure::new(self.now()?, reason)))),
        };
        let mut seen: BTreeSet<_> = self
            .scan::<Event>()?
            .into_iter()
            .filter(|(event, _)| event.delivery_id.source() == source)
            .map(|(event, _)| event.delivery_id.key().clone())
            .collect();
        let (mut new, mut duplicates) = (Vec::new(), 0);
        for arrival in batch.arrivals() {
            if !seen.insert(arrival.key().clone()) {
                duplicates += 1;
                continue;
            }
            let payload = self
                .ports
                .blob_store
                .put(cursor.compartment, arrival.payload())
                .map_err(unavailable)?;
            new.push((self.mint(EventId::mint)?, payload, arrival));
        }
        let now = self.now()?;
        let mut transaction = Transaction::new();
        let mut stored = Vec::new();
        for (id, payload, arrival) in new {
            let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
            let kind = arrival.kind().clone();
            let (scope, compartment) = (cursor.scope, cursor.compartment);
            let mut event = Event::new(id, delivery, kind, payload, scope, compartment, now);
            event.subjects = arrival.subjects().to_vec();
            event.task = arrival.task();
            event.correlation_id = arrival.correlation_id();
            transaction = transaction.put(Record::Event(event), Expect::Absent);
            stored.push(id);
        }
        cursor.position = batch.position();
        cursor.checked_at = Some(now);
        cursor.last_failure = None;
        let transaction = transaction.put(Record::SourceCursor(cursor), Expect::Version(version));
        let taken = IntakeOutcome::new(stored, duplicates, batch.position());
        Ok(Plan::Commit(transaction, Ok(taken)))
    }

    /// Stores `failure` on the cursor, which keeps its position, so a retry after a conflict reads the source
    /// no second time. A cursor whose good check or stored failure is newer than `failure` keeps its evidence.
    fn store_failure(
        &self,
        source: &SourceId,
        failure: &IntakeFailure,
    ) -> Result<Plan<()>, KernelError> {
        let key = Key::SourceCursor(source.clone());
        let (mut cursor, version) = self.fetch::<SourceCursor>(key)?;
        let failed_at = cursor.last_failure.as_ref().map(IntakeFailure::at);
        if cursor.checked_at.max(failed_at) > Some(failure.at()) {
            return Ok(Plan::Done(()));
        }
        cursor.last_failure = Some(failure.clone());
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
        Ok(Plan::Commit(put, ()))
    }

    /// Judged inside the call from the stored cursor, the source's pending events and the store's clock, with
    /// no commit, so every kernel handle reads one answer. The cursor is read again after the events, and a
    /// changed cursor version starts the reads over, up to `ATTEMPTS` times, then the call returns `Contended`.
    /// A failed read counts as a sign of life beside a good check: an outage reads `Unreadable` while failed
    /// reads keep arriving within `stale_after_ms` of each other, and `Stale` once the newest attempt is older.
    pub fn intake_health(&self, source: &SourceId) -> Result<IntakeHealth, KernelError> {
        let key = Key::SourceCursor(source.clone());
        for _ in 0..ATTEMPTS {
            let (cursor, version) = self.fetch::<SourceCursor>(key.clone())?;
            let now = self.now()?;
            let (mut pending, mut oldest) = (0, None::<Timestamp>);
            for (event, _) in self.scan::<Event>()? {
                if event.delivery_id.source() == source && event.status == EventStatus::Pending {
                    pending += 1;
                    oldest = Some(oldest.map_or(event.created_at, |at| at.min(event.created_at)));
                }
            }
            if self.fetch::<SourceCursor>(key.clone())?.1 != version {
                continue;
            }
            let failed_at = cursor.last_failure.as_ref().map(IntakeFailure::at);
            let alive_at = cursor
                .checked_at
                .max(failed_at)
                .unwrap_or(cursor.created_at);
            let silent_ms = now.as_millis().saturating_sub(alive_at.as_millis());
            let state = if silent_ms > cursor.stale_after_ms {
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
            health.oldest_pending_at = oldest;
            return Ok(health);
        }
        Err(KernelError::Contended)
    }
}
