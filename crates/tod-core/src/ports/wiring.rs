//! `Ports` holds one adapter for each port a kernel verb calls, and `InMemoryPorts` builds the in-memory adapters
//! for one worker or several over one shared store.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::blob_store::{BlobStore, InMemoryBlobStore};
use super::clock::{Clock, InMemoryClock};
use super::destination::{Destination, InMemoryDestination};
use super::entropy::{Entropy, InMemoryEntropy};
use super::intake::{InMemoryIntake, Intake};
use super::record_store::{InMemoryRecordStore, RecordStore};
use crate::records::Timestamp;

/// The six called ports of one worker. The record store's `now` is the clock of every stored time (a
/// `created_at`, a lease expiry, a wait's deadline, an intake check); `clock` feeds only the time prefix of the
/// ids the worker mints.
#[derive(Clone)]
pub struct Ports {
    pub record_store: Arc<dyn RecordStore>,
    pub blob_store: Arc<dyn BlobStore>,
    /// The worker's own clock, read only to mint ids; no stored time, expiry, deadline or check comes from it.
    pub clock: Arc<dyn Clock>,
    pub entropy: Arc<dyn Entropy>,
    pub intake: Arc<dyn Intake>,
    pub destination: Arc<dyn Destination>,
}

/// The adapters are trait objects with no `Debug` bound, so the output names the type and no adapter state.
impl fmt::Debug for Ports {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ports").finish_non_exhaustive()
    }
}

/// The increment SplitMix64 adds to its state at each step, as `InMemoryEntropy` adds it.
const SPLIT_MIX_INCREMENT: u64 = 0x9e37_79b9_7f4a_7c15;

/// A worker's seed lies this many generator steps of 2^32 ahead of the previous worker's, so each worker's stream
/// is a window of 2^32 steps of one sequence.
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

    /// The `n`-th call of `worker` on any value built from one `new`, dropped workers counted, returns a worker
    /// whose entropy seed is `seed + n * g * 2^32` modulo 2^64, where `g` is SplitMix64's increment
    /// `0x9e37_79b9_7f4a_7c15`; the first worker is ordinal 0. Two workers mint different ids in one millisecond
    /// while fewer than 2^32 calls of `worker` have been made on the family and each worker has drawn fewer than
    /// 2^31 times; past either bound two streams can meet. One seed and one order of `worker` calls give every
    /// worker the same stream of draws; the same ids also need the same clock readings at each mint and the same
    /// order of draws, so the calls come from one driver in one order.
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
        CompartmentId, ContentHash, DeliveryKey, DestinationId, EffectKind, EventKind, Key,
        Operation, OperationId, Position, ScopeId, Serves, SourceId, Task, TaskId, Timestamp,
    };

    /// A fresh worker's clock reads 0, so every id here differs from another only by its draw.
    fn first_ids(ports: &InMemoryPorts) -> Vec<TaskId> {
        let ports = ports.ports();
        let at = ports.clock.now();
        assert_eq!(at, Timestamp::from_millis(0), "a fresh worker's clock");
        (0..1024)
            .map(|_| {
                TaskId::mint(at, ports.entropy.next_u128()).expect("a time inside the 48-bit range")
            })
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

        // The workers are made in ordinal order and drawn from in reverse, so a stream shared between them fails.
        let again = InMemoryPorts::new(7);
        let workers = [again.worker(), again.worker(), again.worker()];
        for n in (1..=3).rev() {
            assert_eq!(first_ids(&workers[n - 1]), minted[n], "worker {n} replays");
        }
        let other = InMemoryPorts::new(8);
        assert_ne!(
            first_ids(&other.worker()),
            minted[1],
            "a worker's ids follow the seed"
        );
    }

    #[test]
    fn a_worker_seed_is_the_family_seed_plus_its_ordinal_times_the_stride() {
        // The stride is SplitMix64's increment times 2^32 modulo 2^64, written out.
        let stride = 0x7f4a_7c15_0000_0000_u64;
        for seed in [7, u64::MAX] {
            let first = InMemoryPorts::new(seed);
            let (one, two) = (first.worker(), first.worker());
            let three = one.worker();
            for (n, worker) in [(0_u64, &first), (1, &one), (2, &two), (3, &three)] {
                let expected = InMemoryEntropy::new(seed.wrapping_add(n.wrapping_mul(stride)));
                assert_eq!(
                    worker.ports().entropy.next_u128(),
                    expected.next_u128(),
                    "worker {n} of seed {seed}"
                );
            }
        }
        // Worker 1 of this family starts at seed 0, whose first two SplitMix64 outputs are published.
        let family = InMemoryPorts::new(0_u64.wrapping_sub(stride));
        assert_eq!(
            family.worker().ports().entropy.next_u128(),
            0xe220_a839_7b1d_cdaf_6e78_9e6a_a1b9_65f4
        );
    }

    #[test]
    fn the_stride_counts_entropy_steps() {
        // A draw takes two generator steps, so a seed two increments ahead starts at the second draw.
        let (seed, steps) = (11_u64, 2_u64);
        let first = InMemoryEntropy::new(seed);
        let ahead =
            InMemoryEntropy::new(seed.wrapping_add(steps.wrapping_mul(SPLIT_MIX_INCREMENT)));
        let _first_draw = first.next_u128();
        assert_eq!(first.next_u128(), ahead.next_u128());
    }

    #[test]
    fn workers_share_records_intake_blobs_and_destination() {
        let first = InMemoryPorts::new(3);
        let worker = first.worker();
        let (first_ports, worker_ports) = (first.ports(), worker.ports());
        let at = Timestamp::from_millis(1);
        let scope = ScopeId::mint(at, 1).expect("a time inside the 48-bit range");
        let compartment = CompartmentId::of(scope);
        let task = Task::new(
            TaskId::mint(at, 2).expect("a time inside the 48-bit range"),
            Serves::Goal,
            scope,
            compartment,
            at,
        );
        let put = Transaction::new().put(Record::Task(task.clone()), Expect::Absent);
        assert_eq!(first_ports.record_store.commit(put), Ok(()));
        let read = worker_ports.record_store.get(&Key::Task(task.id)).unwrap();
        assert_eq!(read.map(|row| row.into_record()), Some(Record::Task(task)));

        let source = SourceId::new("ci").unwrap();
        let kind = EventKind::new("build").unwrap();
        let arrival = Arrival::new(DeliveryKey::new("d1").unwrap(), kind, vec![], vec![1]);
        first.intake().push(&source, arrival);
        let batch = worker_ports
            .intake
            .read(&source, Position::START, 4)
            .unwrap();
        assert_eq!(
            batch.arrivals().len(),
            1,
            "a worker reads the first worker's source"
        );

        let hash = first_ports.blob_store.put(compartment, b"x").unwrap();
        let blob = worker_ports.blob_store.get(compartment, &hash);
        assert_eq!(blob, Ok(Some(b"x".to_vec())));

        let to = DestinationId::new("tracker").unwrap();
        let effect = EffectKind::new("comment").unwrap();
        let task = TaskId::mint(at, 3).expect("a time inside the 48-bit range");
        let id = OperationId::derive(compartment, task, Serves::Goal, &effect, &to);
        let payload = b"body";
        let operation = Operation::new(
            id,
            task,
            ContentHash::of(payload),
            to.clone(),
            scope,
            compartment,
            at,
        );
        let receipt = first_ports
            .destination
            .deliver(&operation, payload)
            .unwrap();
        assert_eq!(
            worker_ports.destination.lookup(&operation),
            Ok(Some(receipt))
        );
        assert_eq!(worker.destination().sends(&to), vec![id]);
        let writes = worker.destination().writes(&to);
        assert_eq!(writes.len(), 1, "the destination holds one write");
        assert_eq!(writes[0].payload(), payload);
    }

    #[test]
    fn the_store_clock_and_each_worker_clock_move_apart() {
        let first = InMemoryPorts::new(3);
        let worker = first.worker();
        let (first_ports, worker_ports) = (first.ports(), worker.ports());
        first.record_store().advance(500);
        worker.clock().set(Timestamp::from_millis(40));
        assert_eq!(
            worker_ports.record_store.now(),
            Ok(Timestamp::from_millis(500))
        );
        assert_eq!(first_ports.clock.now(), Timestamp::from_millis(0));
        assert_eq!(worker_ports.clock.now(), Timestamp::from_millis(40));
    }

    #[test]
    fn a_kill_stops_only_the_killed_store_handle() {
        let first = InMemoryPorts::new(3);
        let worker = first.worker();
        let (first_ports, worker_ports) = (first.ports(), worker.ports());
        worker.record_store().kill_after(0);
        assert_eq!(
            worker_ports.record_store.commit(Transaction::new()),
            Err(CommitError::Unavailable)
        );
        assert_eq!(
            first_ports.record_store.commit(Transaction::new()),
            Ok(()),
            "each worker has its own handle"
        );
    }
}
