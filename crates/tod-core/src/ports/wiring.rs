//! `Ports` holds one adapter for each port a kernel verb calls, and `InMemoryPorts` builds the in-memory adapters
//! for one worker or several over one shared store.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::blob_store::{BlobStore, InMemoryBlobStore};
use super::clock::{Clock, InMemoryClock};
use super::compute::{Compute, InMemoryCompute};
use super::destination::{Destination, InMemoryDestination};
use super::entropy::{Entropy, InMemoryEntropy};
use super::intake::{InMemoryIntake, Intake};
use super::model_access::{InMemoryModelAccess, ModelAccess};
use super::record_store::{InMemoryRecordStore, RecordStore};
use super::sandbox::{InMemorySandbox, Sandbox};
use crate::records::Timestamp;

/// The nine called ports of one worker. The record store's `now` is the clock of every stored time (a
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
    /// The host wires every worker of one destination id to one destination store, within which the key rule
    /// of [`Destination`] holds.
    pub destination: Arc<dyn Destination>,
    /// Runs the jobs of `run_tool` on the instances of `compute`.
    pub sandbox: Arc<dyn Sandbox>,
    /// Provisions the instance a task's tool calls run on.
    pub compute: Arc<dyn Compute>,
    /// `Kernel::model_call` and `Kernel::provider_call` are its two callers.
    pub model_access: Arc<dyn ModelAccess>,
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

/// A draw takes two generator steps, so a window of 2^32 steps holds 2^31 draws; the next draw is the next
/// worker's first.
const MAX_WORKER_DRAWS: u64 = 1 << 31;

/// Ordinal 2^32 brings the stride round to the family's seed, so the last worker has ordinal 2^32 - 1.
const MAX_WORKER_ORDINAL: u64 = (1 << 32) - 1;

/// A worker's SplitMix64 stream and the count of draws it has given, which `next_u128` holds to
/// [`MAX_WORKER_DRAWS`].
#[derive(Debug)]
struct WorkerEntropy {
    stream: InMemoryEntropy,
    draws: AtomicU64,
}

impl WorkerEntropy {
    const fn new(seed: u64) -> Self {
        Self {
            stream: InMemoryEntropy::new(seed),
            draws: AtomicU64::new(0),
        }
    }
}

impl Entropy for WorkerEntropy {
    /// Panics on the draw past the 2^31-th, which would repeat the next worker's first draw.
    fn next_u128(&self) -> u128 {
        let counted = self
            .draws
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |draws| {
                draws
                    .checked_add(1)
                    .filter(|&draws| draws <= MAX_WORKER_DRAWS)
            });
        assert!(
            counted.is_ok(),
            "a worker of the in-memory ports takes at most 2^31 draws; the next one would repeat the next \
             worker's first draw"
        );
        self.stream.next_u128()
    }
}

/// The in-memory adapters of one worker. `new` builds the first worker over a fresh store; `worker` builds a
/// further worker with its own store handle, clock and entropy stream over the same records, blob store,
/// intake, destination, sandbox, compute and model stand-in. The sandbox runs its jobs on the instances of that
/// compute adapter. The stand-in takes the family's seed and draws nothing from a worker's entropy stream.
#[derive(Debug)]
pub struct InMemoryPorts {
    record_store: Arc<InMemoryRecordStore>,
    blob_store: Arc<InMemoryBlobStore>,
    clock: Arc<InMemoryClock>,
    entropy: Arc<WorkerEntropy>,
    intake: Arc<InMemoryIntake>,
    destination: Arc<InMemoryDestination>,
    sandbox: Arc<InMemorySandbox>,
    compute: Arc<InMemoryCompute>,
    model_access: Arc<InMemoryModelAccess>,
    seed: u64,
    workers: Arc<AtomicU64>,
}

impl InMemoryPorts {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let compute = Arc::new(InMemoryCompute::default());
        Self {
            record_store: Arc::new(InMemoryRecordStore::new()),
            blob_store: Arc::new(InMemoryBlobStore::new()),
            clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
            entropy: Arc::new(WorkerEntropy::new(seed)),
            intake: Arc::new(InMemoryIntake::new()),
            destination: Arc::new(InMemoryDestination::new()),
            sandbox: Arc::new(InMemorySandbox::new(Arc::clone(&compute))),
            compute,
            model_access: Arc::new(InMemoryModelAccess::new(seed)),
            seed,
            workers: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The `n`-th call of `worker` on any value built from one `new`, dropped workers counted, returns a worker
    /// whose entropy seed is `seed + n * g * 2^32` modulo 2^64, where `g` is SplitMix64's increment
    /// `0x9e37_79b9_7f4a_7c15`; the first worker is ordinal 0. Each worker's stream is a window of 2^31 draws,
    /// so two workers of one family mint different ids in one millisecond. Both bounds are checked: a worker's
    /// draw past its 2^31-th panics, since it would repeat the next worker's first draw, and the 2^32-th call of
    /// `worker` on a family panics, since ordinal 2^32 would reuse the family's seed. One seed and one order of
    /// `worker` calls give every worker the same stream of draws; the same ids also need the same clock readings
    /// at each mint and the same order of draws, so the calls come from one driver in one order.
    ///
    /// # Panics
    ///
    /// On the 2^32-th call of `worker` on one family.
    #[must_use]
    pub fn worker(&self) -> Self {
        let counted = self
            .workers
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |ordinal| {
                ordinal
                    .checked_add(1)
                    .filter(|&ordinal| ordinal <= MAX_WORKER_ORDINAL)
            });
        let Ok(previous) = counted else {
            panic!(
                "a family of in-memory ports makes at most 2^32 - 1 calls of worker(); ordinal 2^32 would \
                 reuse the family's seed"
            );
        };
        // The update admitted `previous + 1 <= MAX_WORKER_ORDINAL`, so the sum stays in range.
        let ordinal = previous + 1;
        let worker_seed = self
            .seed
            .wrapping_add(ordinal.wrapping_mul(WORKER_STREAM_STRIDE));
        Self {
            record_store: Arc::new(self.record_store.worker()),
            blob_store: Arc::clone(&self.blob_store),
            clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
            entropy: Arc::new(WorkerEntropy::new(worker_seed)),
            intake: Arc::clone(&self.intake),
            destination: Arc::clone(&self.destination),
            sandbox: Arc::clone(&self.sandbox),
            compute: Arc::clone(&self.compute),
            model_access: Arc::clone(&self.model_access),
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
            sandbox: self.sandbox.clone(),
            compute: self.compute.clone(),
            model_access: self.model_access.clone(),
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

    #[must_use]
    pub fn sandbox(&self) -> &InMemorySandbox {
        &self.sandbox
    }

    #[must_use]
    pub fn compute(&self) -> &InMemoryCompute {
        &self.compute
    }

    /// The shared stand-in, as an `Arc` a hook can hold.
    #[must_use]
    pub const fn model_access(&self) -> &Arc<InMemoryModelAccess> {
        &self.model_access
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        InMemoryPorts, MAX_WORKER_DRAWS, MAX_WORKER_ORDINAL, SPLIT_MIX_INCREMENT, WorkerEntropy,
    };
    use crate::ports::compute::LiveInstance;
    use crate::ports::entropy::{Entropy, InMemoryEntropy};
    use crate::ports::intake::Arrival;
    use crate::ports::model_access::{InMemoryModelAccess, ModelAccess, ModelFault, ModelRequest};
    use crate::ports::record_store::{CommitError, Expect, Record, Transaction};
    use crate::ports::sandbox::{COMMAND_V1, Presence, ResourceHandle, Submitted};
    use crate::records::{
        CompartmentId, ContentHash, CorrelationId, DeliveryKey, DestinationId, EffectKind,
        EventKind, InstructionVersion, Key, ModelVersion, Operation, OperationId, Position,
        ScopeId, Serves, SourceId, Task, TaskId, Timestamp,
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
        let family = InMemoryPorts::new(7);
        drop(family.worker());
        for n in [2, 3] {
            let expected = InMemoryEntropy::new(7_u64.wrapping_add(stride.wrapping_mul(n)));
            assert_eq!(
                family.worker().ports().entropy.next_u128(),
                expected.next_u128(),
                "worker {n} behind dropped ones: worker 1 drew nothing, worker 2 drew once"
            );
        }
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

    /// The bits of a draw that reach an id.
    const ID_BITS: u128 = (1 << 80) - 1;

    fn with_one_draw_left(seed: u64) -> InMemoryPorts {
        let mut first = InMemoryPorts::new(seed);
        // The first worker's stream and its count stand one draw below the bound: a draw takes two steps.
        let drawn = MAX_WORKER_DRAWS - 1;
        first.entropy = Arc::new(WorkerEntropy {
            stream: InMemoryEntropy::new(
                seed.wrapping_add(drawn.wrapping_mul(2).wrapping_mul(SPLIT_MIX_INCREMENT)),
            ),
            draws: AtomicU64::new(drawn),
        });
        first
    }

    #[test]
    fn the_last_draw_inside_the_streams_bound_is_given() {
        let seed = 7;
        let first = with_one_draw_left(seed);
        let next_first_draw = first.worker().ports().entropy.next_u128();
        let refused = InMemoryEntropy::new(
            seed.wrapping_add(
                MAX_WORKER_DRAWS
                    .wrapping_mul(2)
                    .wrapping_mul(SPLIT_MIX_INCREMENT),
            ),
        );
        assert_eq!(
            refused.next_u128(),
            next_first_draw,
            "the draw past the bound would repeat the next worker's first draw"
        );
        let entropy = first.ports().entropy;
        let last = entropy.next_u128();
        assert_ne!(last, next_first_draw, "the last draw inside the bound");
        assert_ne!(
            last & ID_BITS,
            next_first_draw & ID_BITS,
            "the last draw inside the bound, in an id"
        );
        assert_eq!(
            first.entropy.draws.load(Ordering::Relaxed),
            MAX_WORKER_DRAWS,
            "the last draw uses the draws up"
        );
    }

    #[test]
    fn a_draw_past_the_streams_bound_panics() {
        let (first, alone) = (with_one_draw_left(7), with_one_draw_left(7));
        // `alone` makes no worker, so its family is without a sibling when its draws end.
        let sibling = first.worker();
        let _next_first_draw = sibling.ports().entropy.next_u128();
        let held = first.ports().entropy;
        let _last = (held.next_u128(), alone.ports().entropy.next_u128());
        for (entropy, handle) in [
            (held, "held since the last draw, beside a sibling"),
            (alone.ports().entropy, "made behind the last draw"),
        ] {
            let past =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| entropy.next_u128()))
                    .expect_err(handle);
            let text = past
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| past.downcast_ref::<String>().map(String::as_str))
                .expect("a panic message");
            assert!(
                text.contains("a worker of the in-memory ports takes at most 2^31 draws"),
                "{handle}: the panic names the worker's bound: {text}"
            );
        }
        drop(sibling);
    }

    #[test]
    #[should_panic(
        expected = "a family of in-memory ports makes at most 2^32 - 1 calls of worker()"
    )]
    fn a_worker_call_past_the_familys_bound_panics() {
        let seed = 7;
        let first = InMemoryPorts::new(seed);
        let root_first_draw = InMemoryPorts::new(seed).ports().entropy.next_u128();
        // The family has made all but one of its calls, so the next call has the last ordinal.
        first
            .workers
            .store(MAX_WORKER_ORDINAL - 1, Ordering::Relaxed);
        let last = first.worker().ports().entropy.next_u128();
        let seeded = InMemoryEntropy::new(
            seed.wrapping_add(MAX_WORKER_ORDINAL.wrapping_mul(super::WORKER_STREAM_STRIDE)),
        );
        assert_eq!(last, seeded.next_u128(), "the last worker's seed");
        assert_ne!(last, root_first_draw, "the last worker inside the bound");
        assert_ne!(
            last & ID_BITS,
            root_first_draw & ID_BITS,
            "the last worker inside the bound, in an id"
        );
        let refused = InMemoryEntropy::new(
            seed.wrapping_add((1_u64 << 32).wrapping_mul(super::WORKER_STREAM_STRIDE)),
        );
        assert_eq!(
            refused.next_u128(),
            root_first_draw,
            "ordinal 2^32 would reuse the family's seed"
        );
        let _past = first.worker();
    }

    #[test]
    fn the_call_after_ordinal_u32_max_panics() {
        let first = InMemoryPorts::new(7);
        first
            .workers
            .store(u64::from(u32::MAX) - 1, Ordering::Relaxed);
        let _last = first.worker();
        let past = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| first.worker()))
            .expect_err("the call after ordinal u32::MAX panics");
        let text = past
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| past.downcast_ref::<String>().map(String::as_str))
            .expect("a panic message");
        assert!(
            text.starts_with(
                "a family of in-memory ports makes at most 2^32 - 1 calls of worker()"
            ),
            "the panic names the family's bound: {text}"
        );
    }

    #[test]
    fn the_debug_output_of_ports_names_the_type_alone() {
        let ports = InMemoryPorts::new(3).ports();
        assert_eq!(format!("{ports:?}"), "Ports { .. }");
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
    fn workers_share_the_sandbox_and_the_compute() {
        let first = InMemoryPorts::new(3);
        let worker = first.worker();
        let (first_ports, worker_ports) = (first.ports(), worker.ports());
        let at = Timestamp::from_millis(1);
        let owner = TaskId::mint(at, 2).expect("a time inside the 48-bit range");
        let until = Timestamp::from_millis(10);
        let instance = first_ports.compute.provision(owner, until).unwrap();
        let held = worker_ports.compute.held(owner).unwrap();
        assert_eq!(held, vec![LiveInstance { instance, until }]);
        assert_eq!(worker.compute().live(), vec![(owner, held[0])]);

        let job = CorrelationId::mint(at, 4).expect("a time inside the 48-bit range");
        let command = [COMMAND_V1, 7];
        let submitted = worker_ports.sandbox.submit(instance, job, &command);
        assert_eq!(
            submitted,
            Ok(Submitted::New),
            "the worker runs on the first's instance"
        );
        first.sandbox().append(job, b"out");
        let read = worker_ports.sandbox.log(job, 0, 8).unwrap();
        assert_eq!(read.bytes, b"out", "the worker reads the first's log");
        assert_eq!(
            first_ports.sandbox.probe(ResourceHandle::Job(job)),
            Presence::Live
        );
        assert_eq!(first.sandbox().submitted().len(), 1, "one submit in all");
        assert_eq!(worker_ports.compute.release(instance), Ok(()));
        assert_eq!(
            first_ports.sandbox.probe(ResourceHandle::Job(job)),
            Presence::Gone,
            "a release through the worker ends the first's job"
        );
    }

    #[test]
    fn workers_share_the_model_stand_in() {
        let first = InMemoryPorts::new(3);
        let worker = first.worker();
        let (first_ports, worker_ports) = (first.ports(), worker.ports());
        let model = ModelVersion::new("model-1").unwrap();
        let quoted = worker_ports.model_access.quote(&model, 3, 0);
        assert_eq!(quoted, first_ports.model_access.quote(&model, 3, 0));
        let request = ModelRequest {
            prompt: b"abc",
            breakpoints: &[],
            model: &model,
            instructions: &InstructionVersion::new("rules-1").unwrap(),
            max_output: 4,
        };
        let at = Timestamp::from_millis(1);
        let correlation = CorrelationId::mint(at, 4).expect("a time inside the 48-bit range");
        let answer = first_ports
            .model_access
            .call(correlation, &request)
            .unwrap();
        let alike = InMemoryModelAccess::new(3)
            .call(correlation, &request)
            .unwrap();
        let other = InMemoryModelAccess::new(4)
            .call(correlation, &request)
            .unwrap();
        assert_eq!(
            answer.output, alike.output,
            "the wired stand-in takes the family's seed"
        );
        assert_ne!(
            answer.output, other.output,
            "another seed answers otherwise"
        );
        assert_eq!(
            worker.model_access().calls().len(),
            1,
            "a worker's stand-in logs the first worker's call"
        );
        let spent = worker_ports.model_access.call(correlation, &request);
        assert_eq!(
            spent.err().map(|error| error.fault()),
            Some(ModelFault::Invalid),
            "a worker's stand-in holds the first worker's spent ids"
        );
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
        first.clock().set(Timestamp::from_millis(30));
        for (maker, name) in [(&first, "the ports"), (&worker, "a worker")] {
            let fresh = maker.worker().ports();
            assert_eq!(
                (fresh.clock.now(), fresh.record_store.now()),
                (Timestamp::from_millis(0), Ok(Timestamp::from_millis(500))),
                "a new worker of {name}"
            );
        }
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
