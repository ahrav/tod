//! `Ports` holds one adapter for each port a kernel verb calls, and `InMemoryPorts` builds the in-memory adapters
//! for one worker or several over one shared store.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::blob_store::{BlobStore, InMemoryBlobStore};
use super::clock::{Clock, InMemoryClock};
use super::destination::{Destination, InMemoryDestination};
use super::entropy::{Entropy, InMemoryEntropy};
use super::intake::{InMemoryIntake, Intake};
use super::record_store::{InMemoryRecordStore, RecordStore};
use crate::records::Timestamp;

#[derive(Clone)]
pub struct Ports {
    pub record_store: Arc<dyn RecordStore>,
    pub blob_store: Arc<dyn BlobStore>,
    pub clock: Arc<dyn Clock>,
    pub entropy: Arc<dyn Entropy>,
    pub intake: Arc<dyn Intake>,
    pub destination: Arc<dyn Destination>,
}

/// The increment SplitMix64 adds to its state at each step, as `InMemoryEntropy` adds it.
const SPLIT_MIX_INCREMENT: u64 = 0x9e37_79b9_7f4a_7c15;

/// `WORKER_STREAM_STRIDE` equals the SplitMix64 increment times 2^32 modulo 2^64.
const WORKER_STREAM_STRIDE: u64 = SPLIT_MIX_INCREMENT.wrapping_mul(1 << 32);

/// The in-memory adapters of one worker. `new` builds the first worker over a fresh store; `worker` builds a
/// further worker with its own store handle, clock and entropy stream over the same records, blob store,
/// intake and destination.
#[derive(Debug)]
pub struct InMemoryPorts {
    record_store: Arc<InMemoryRecordStore>,
    blob_store: Arc<InMemoryBlobStore>,
    clock: Arc<InMemoryClock>,
    entropy: Arc<InMemoryEntropy>,
    intake: Arc<InMemoryIntake>,
    destination: Arc<InMemoryDestination>,
    seed: u64,
    workers: Arc<AtomicU64>,
}

impl InMemoryPorts {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            record_store: Arc::new(InMemoryRecordStore::new()),
            blob_store: Arc::new(InMemoryBlobStore::new()),
            clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
            entropy: Arc::new(InMemoryEntropy::new(seed)),
            intake: Arc::new(InMemoryIntake::new()),
            destination: Arc::new(InMemoryDestination::new()),
            seed,
            workers: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The `n`-th call of `worker` on any value built from one `new` returns a worker whose entropy seed is
    /// `seed + n * WORKER_STREAM_STRIDE` modulo 2^64.
    #[must_use]
    pub fn worker(&self) -> Self {
        let ordinal = self.workers.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let worker_seed = self
            .seed
            .wrapping_add(ordinal.wrapping_mul(WORKER_STREAM_STRIDE));
        Self {
            record_store: Arc::new(self.record_store.worker()),
            blob_store: Arc::clone(&self.blob_store),
            clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
            entropy: Arc::new(InMemoryEntropy::new(worker_seed)),
            intake: Arc::clone(&self.intake),
            destination: Arc::clone(&self.destination),
            seed: self.seed,
            workers: Arc::clone(&self.workers),
        }
    }

    #[must_use]
    pub fn ports(&self) -> Ports {
        Ports {
            record_store: self.record_store.clone(),
            blob_store: self.blob_store.clone(),
            clock: self.clock.clone(),
            entropy: self.entropy.clone(),
            intake: self.intake.clone(),
            destination: self.destination.clone(),
        }
    }

    #[must_use]
    pub fn record_store(&self) -> &InMemoryRecordStore {
        &self.record_store
    }

    #[must_use]
    pub fn clock(&self) -> &InMemoryClock {
        &self.clock
    }

    #[must_use]
    pub fn intake(&self) -> &InMemoryIntake {
        &self.intake
    }

    #[must_use]
    pub fn destination(&self) -> &InMemoryDestination {
        &self.destination
    }
}

#[cfg(test)]
mod tests {
    use super::{InMemoryPorts, SPLIT_MIX_INCREMENT};
    use crate::ports::entropy::{Entropy, InMemoryEntropy};
    use crate::ports::intake::Arrival;
    use crate::ports::record_store::{CommitError, Expect, Record, Transaction};
    use crate::records::{
        CompartmentId, DeliveryKey, EventKind, Key, Position, ScopeId, Serves, SourceId, Task,
        TaskId, Timestamp,
    };

    fn first_ids(ports: &InMemoryPorts) -> Vec<TaskId> {
        let ports = ports.ports();
        (0..1024)
            .map(|_| TaskId::mint(ports.clock.now(), ports.entropy.next_u128()))
            .collect()
    }

    #[test]
    fn one_seed_mints_the_same_first_ids() {
        let ids = first_ids(&InMemoryPorts::new(7));
        assert_eq!(ids, first_ids(&InMemoryPorts::new(7)));
        assert_ne!(ids, first_ids(&InMemoryPorts::new(8)));
    }

    #[test]
    fn workers_mint_apart_in_one_millisecond_by_ordinal() {
        let first = InMemoryPorts::new(7);
        let (one, two) = (first.worker(), first.worker());
        let three = one.worker();
        let minted = [&first, &one, &two, &three].map(first_ids);
        let mut all: Vec<TaskId> = minted.concat();
        all.sort_unstable();
        all.dedup();
        assert_eq!(
            all.len(),
            4096,
            "four workers at clock 0 mint 4096 distinct ids"
        );

        let again = InMemoryPorts::new(7);
        let workers = [again.worker(), again.worker(), again.worker()];
        assert_eq!(
            workers.each_ref().map(first_ids),
            [1, 2, 3].map(|n| minted[n].clone())
        );
    }

    #[test]
    fn the_stride_counts_entropy_steps() {
        // A draw takes two generator steps, so a seed two increments ahead starts at the second draw.
        let (seed, steps) = (11_u64, 2_u64);
        let first = InMemoryEntropy::new(seed);
        let ahead =
            InMemoryEntropy::new(seed.wrapping_add(steps.wrapping_mul(SPLIT_MIX_INCREMENT)));
        first.next_u128();
        assert_eq!(first.next_u128(), ahead.next_u128());
    }

    #[test]
    fn workers_share_records_and_sources_and_keep_their_own_clocks() {
        let first = InMemoryPorts::new(3);
        let worker = first.worker();
        let at = Timestamp::from_millis(1);
        let scope = ScopeId::mint(at, 1);
        let task = Task::new(
            TaskId::mint(at, 2),
            Serves::Goal,
            scope,
            CompartmentId::of(scope),
            at,
        );
        let put = Transaction::new().put(Record::Task(task.clone()), Expect::Absent);
        assert_eq!(first.ports().record_store.commit(put), Ok(()));
        let read = worker
            .ports()
            .record_store
            .get(&Key::Task(task.id))
            .unwrap();
        assert_eq!(read.map(|row| row.into_record()), Some(Record::Task(task)));

        let source = SourceId::new("ci").unwrap();
        let key = DeliveryKey::new("d1").unwrap();
        let arrival = Arrival::new(
            key.clone(),
            EventKind::new("build").unwrap(),
            vec![],
            vec![1],
        );
        first.intake().push(&source, arrival);
        let batch = worker
            .ports()
            .intake
            .read(&source, Position::START, 4)
            .unwrap();
        assert_eq!(
            batch.arrivals().len(),
            1,
            "a worker reads the first worker's source"
        );
        let hash = first
            .ports()
            .blob_store
            .put(CompartmentId::of(scope), b"x")
            .unwrap();
        let blob = worker
            .ports()
            .blob_store
            .get(CompartmentId::of(scope), &hash);
        assert_eq!(blob, Ok(Some(b"x".to_vec())));

        first.record_store().advance(500);
        worker.clock().set(Timestamp::from_millis(40));
        assert_eq!(
            worker.ports().record_store.now(),
            Ok(Timestamp::from_millis(500))
        );
        assert_eq!(first.ports().clock.now(), Timestamp::from_millis(0));
        assert_eq!(worker.ports().clock.now(), Timestamp::from_millis(40));

        worker.record_store().kill_after(0);
        let empty = Transaction::new();
        assert_eq!(
            worker.ports().record_store.commit(empty.clone()),
            Err(CommitError::Unavailable)
        );
        assert_eq!(
            first.ports().record_store.commit(empty),
            Ok(()),
            "each worker has its own handle"
        );
    }
}
