//! The sealed invariant cases and their file-local helpers.
//!
//! Each case drives the kernel's verbs over the in-memory ports and judges the stored state through an
//! observer store handle that stays live for the whole case, the destination's `writes`, `sends` and
//! `lookup`, the intake's `acked` and `delivered_through`, and the blob store's `get`. The file names the
//! contract alone: `InMemoryPorts` and its controls, `Kernel` and its verbs, the record store's `Key`,
//! `Record`, `RecordKind`, `Transaction` and `Expect`, the records' constructors, the request and outcome
//! types, the bound constants and six refusals of `KernelError`.
//!
//! `TOD_SEED` (decimal, 0 when unset) picks each case's workload from a stream of the seed and a label written
//! in the case. Every failure message names the case, the seed and the run, so a failure replays from them:
//! `TOD_SEED=<seed> cargo test -p tod-core --test invariants -- <case name> --exact`.

mod invariant {
    use std::cell::Cell;
    use std::fmt::{self, Debug};

    use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
    use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{
        Authority, Budget, CancelRule, CompartmentId, CorrelationId, Cost, DeliveryKey,
        DestinationId, EffectKind, Event, EventId, EventKind, Key, Operation, Scope, ScopeId,
        Serves, SourceCursor, SourceId, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState,
        Timestamp, Trigger, Wait, WorkerId,
    };
    use tod_core::verbs::{EffectRequest, Lease, WaitRequest};
    use tod_kernel::{Kernel, KernelError};

    /// `TOD_SEED` as a decimal unsigned 64-bit value, 0 when unset. Every case reads it first, so a set value
    /// that does not parse fails every case.
    fn tod_seed() -> u64 {
        let Some(text) = std::env::var_os("TOD_SEED") else {
            return 0;
        };
        let text = text.to_string_lossy();
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        match text.parse::<u64>() {
            Ok(seed) if digits => seed,
            _ => panic!("TOD_SEED={text:?} is not a decimal unsigned 64-bit value"),
        }
    }

    /// A case's own stream of choices: SplitMix64 over the seed and the case's label. A case draws its whole
    /// schedule from it before its first run, and every step wraps.
    struct Stream {
        state: u64,
    }

    impl Stream {
        fn new(seed: u64, label: &str) -> Self {
            let label = label.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
            });
            Self {
                state: seed ^ label,
            }
        }

        fn draw(&mut self) -> u64 {
            self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut mixed = self.state;
            mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            mixed ^ (mixed >> 31)
        }

        /// A value in `low..=high`.
        fn between(&mut self, low: u64, high: u64) -> u64 {
            let span = high.wrapping_sub(low).wrapping_add(1);
            low.wrapping_add(self.draw() % span)
        }

        /// An index below `len`.
        fn index(&mut self, len: usize) -> usize {
            (self.draw() % len as u64) as usize
        }

        fn chance(&mut self) -> bool {
            self.draw() >> 63 == 1
        }

        fn shuffle<T>(&mut self, items: &mut [T]) {
            for last in (1..items.len()).rev() {
                let other = self.index(last + 1);
                items.swap(last, other);
            }
        }
    }

    /// One run of a case. Every failure message names it.
    #[derive(Clone, Copy)]
    struct Run {
        case: &'static str,
        seed: u64,
        variant: &'static str,
        kill: Option<u64>,
    }

    impl Run {
        fn new(case: &'static str, seed: u64, variant: &'static str) -> Self {
            Self {
                case,
                seed,
                variant,
                kill: None,
            }
        }

        /// The same run with its killable worker's store handle refusing every commit after its first `commits`.
        fn killed_after(self, commits: u64) -> Self {
            Self {
                variant: "kill sweep",
                kill: Some(commits),
                ..self
            }
        }

        /// The result of one verb call, asserted by one of `Call`'s methods where the call is made.
        fn call<T>(self, call: &str, got: Result<T, KernelError>) -> Call<T> {
            Call {
                run: self,
                call: call.to_owned(),
                got,
            }
        }
    }

    impl fmt::Display for Run {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                f,
                "{} at TOD_SEED={}, {}",
                self.case, self.seed, self.variant
            )?;
            match self.kill {
                Some(commits) => write!(f, ", killed after {commits} commits"),
                None => Ok(()),
            }
        }
    }

    /// The one assertion helper for verb results. Each method asserts one call's result, and its message names
    /// the call and the run.
    struct Call<T> {
        run: Run,
        call: String,
        got: Result<T, KernelError>,
    }

    impl<T: Debug + PartialEq> Call<T> {
        /// The call succeeds; the value it returns is kept and passed on.
        #[track_caller]
        fn ok(self) -> T {
            match self.got {
                Ok(value) => value,
                Err(error) => panic!(
                    "{}: {} returned Err({error:?}) where it succeeds",
                    self.run, self.call
                ),
            }
        }

        /// The call returns exactly `want`.
        #[track_caller]
        fn is(self, want: T) -> T {
            match self.got {
                Ok(value) if value == want => value,
                got => panic!(
                    "{}: {} returned {got:?} where it returns Ok({want:?})",
                    self.run, self.call
                ),
            }
        }

        /// The call is refused with exactly `want`.
        #[track_caller]
        fn refused(self, want: KernelError) {
            self.gives(Err(want));
        }

        /// The call returns exactly `want`: a value or a refusal.
        #[track_caller]
        fn gives(self, want: Result<T, KernelError>) {
            assert!(
                self.got == want,
                "{}: {} returned {:?} where it returns {want:?}",
                self.run,
                self.call,
                self.got
            );
        }
    }

    /// The store's clock at the start of every run, in milliseconds since the Unix epoch.
    const STORE_START_MS: u64 = 1_800_000_000_000;
    /// The deadline of every wait: thirty days after the start, past every clock move of a case.
    const WAIT_DEADLINE_MS: u64 = STORE_START_MS + 30 * OFFSET_MAX_MS;
    /// The largest offset a case draws for a clock: one day.
    const OFFSET_MAX_MS: u64 = 86_400_000;
    /// The registered source's staleness bound: two days, longer than every clock move of a case.
    const STALE_AFTER_MS: u64 = 2 * OFFSET_MAX_MS;
    /// The destinations the fixture's scope publishes to. A case keys an effect's continuation by its index.
    const DESTINATIONS: [&str; 6] = ["tracker", "mail", "board", "wiki", "feed", "notes"];

    /// Every fixture id is minted at the store's start, inside the 48-bit time range of an id.
    const MINTED: &str = "a fixture id minted inside the id's time range";

    /// The draw of the fixture's `n`-th minted id. The high bits mark it as the fixture's.
    fn fixture_draw(n: u64) -> u128 {
        (0xf1c5 << 64) | u128::from(n)
    }

    fn destination(index: usize) -> DestinationId {
        DestinationId::new(DESTINATIONS[index]).expect("a valid destination")
    }

    fn arrival(key: &str, kind: &str, subjects: Vec<SubjectId>, payload: &[u8]) -> Arrival {
        let key = DeliveryKey::new(key).expect("a valid delivery key");
        let kind = EventKind::new(kind).expect("a valid event kind");
        Arrival::new(key, kind, subjects, payload.to_vec())
    }

    /// A wait on the completion event that carries `correlation`, cancelled together with its task.
    fn wait_on(correlation: CorrelationId) -> WaitRequest {
        let deadline = Timestamp::from_millis(WAIT_DEADLINE_MS);
        WaitRequest::new(
            correlation,
            Trigger::CompletionEvent,
            deadline,
            CancelRule::WithTask,
        )
    }

    /// An effect of kind `comment` at the destination of index `to`.
    fn effect(to: usize, payload: &[u8]) -> EffectRequest {
        let kind = EffectKind::new("comment").expect("a valid effect kind");
        EffectRequest::new(kind, destination(to), payload.to_vec())
    }

    /// The ports of one run, one scope and one registered source. `base` is the setup handle: every fixture
    /// write and every setup verb goes through it or through `host`, its kernel. `observer` serves every read
    /// of stored state. A run kills neither of them.
    struct Fixture {
        run: Run,
        base: InMemoryPorts,
        observer: InMemoryPorts,
        host: Kernel,
        scope: ScopeId,
        compartment: CompartmentId,
        source: SourceId,
        skew: u64,
        draws: Cell<u64>,
        workers: Cell<u64>,
        pushes: Cell<usize>,
    }

    impl Fixture {
        /// Fresh in-memory ports from the run's seed with the store's clock at its start, each worker's clock
        /// `skew` milliseconds or more apart from it, and one scope with its registered source. The scope reads
        /// its own compartment and publishes to every destination of `DESTINATIONS`.
        fn new(run: Run, skew: u64) -> Self {
            let at = Timestamp::from_millis(STORE_START_MS);
            let base = InMemoryPorts::new(run.seed);
            base.record_store().set(at);
            base.clock()
                .set(Timestamp::from_millis(STORE_START_MS.wrapping_add(skew)));
            let observer = base.worker();
            let scope = ScopeId::mint(at, fixture_draw(0)).expect(MINTED);
            let compartment = CompartmentId::of(scope);
            let authority = (0..DESTINATIONS.len()).fold(
                Authority::empty().with_read(compartment),
                |authority, index| authority.with_publish(destination(index)),
            );
            let budget = Budget::capped_at(Cost::from_billionths(1_000_000_000));
            let source = SourceId::new("ci").expect("a valid source");
            let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, at);
            let registration = Transaction::new()
                .put(
                    Record::Scope(Scope::new(scope, authority, budget, compartment, at)),
                    Expect::Absent,
                )
                .put(Record::SourceCursor(cursor), Expect::Absent);
            let committed = base.ports().record_store.commit(registration);
            assert_eq!(
                committed,
                Ok(()),
                "{run}: the fixture registers its scope and source"
            );
            let host = Kernel::new(
                base.ports(),
                WorkerId::mint(at, fixture_draw(1)).expect(MINTED),
            );
            Self {
                run,
                base,
                observer,
                host,
                scope,
                compartment,
                source,
                skew,
                draws: Cell::new(2),
                workers: Cell::new(0),
                pushes: Cell::new(0),
            }
        }

        fn at(&self) -> Timestamp {
            Timestamp::from_millis(STORE_START_MS)
        }

        fn draw(&self) -> u128 {
            let n = self.draws.get();
            self.draws.set(n.wrapping_add(1));
            fixture_draw(n)
        }

        /// A new subject of kind `finding`, committed through the setup handle.
        fn subject(&self) -> SubjectId {
            let id = SubjectId::mint(self.at(), self.draw()).expect(MINTED);
            let kind = SubjectKind::new("finding").expect("a valid subject kind");
            let subject = Subject::new(id, kind, self.scope, self.compartment, self.at());
            let put = Transaction::new().put(Record::Subject(subject), Expect::Absent);
            let committed = self.base.ports().record_store.commit(put);
            assert_eq!(
                committed,
                Ok(()),
                "{}: the fixture commits a subject",
                self.run
            );
            id
        }

        fn correlation(&self) -> CorrelationId {
            CorrelationId::mint(self.at(), self.draw()).expect(MINTED)
        }

        /// A further worker over the shared store. Its clock stands apart from the store's clock, ahead for odd
        /// ordinals and behind for even ones.
        fn worker(&self) -> Worker {
            let ordinal = self.workers.get().wrapping_add(1);
            self.workers.set(ordinal);
            let apart = self.skew.wrapping_add(ordinal.wrapping_mul(1_009));
            let clock = if ordinal % 2 == 1 {
                STORE_START_MS.wrapping_add(apart)
            } else {
                STORE_START_MS.wrapping_sub(apart)
            };
            self.worker_clocked(Timestamp::from_millis(clock))
        }

        /// A further worker whose clock reads `clock`.
        fn worker_clocked(&self, clock: Timestamp) -> Worker {
            let ports = self.base.worker();
            ports.clock().set(clock);
            let id = WorkerId::mint(self.at(), self.draw()).expect(MINTED);
            let kernel = Kernel::new(ports.ports(), id);
            Worker {
                ports,
                kernel,
                id,
                run: self.run,
            }
        }

        /// The worker the kill sweep kills: in a kill run its store handle refuses every commit after the run's
        /// kill point.
        fn killable(&self) -> Worker {
            let worker = self.worker();
            if let Some(commits) = self.run.kill {
                worker.ports.record_store().kill_after(commits);
            }
            worker
        }

        fn push(&self, arrival: Arrival) {
            self.pushes.set(self.pushes.get() + 1);
            self.base.intake().push(&self.source, arrival);
        }

        /// Calls `intake` on `kernel` until a call returns no stored event and no duplicate, and returns the
        /// events the calls stored, in order. Each call is asserted to succeed.
        #[track_caller]
        fn intake_settled(&self, kernel: &Kernel, max: usize) -> Vec<EventId> {
            let bound = self.pushes.get() + 2;
            let mut stored = Vec::new();
            for call in 1..=bound {
                let name = format!("intake({}, {max}), call {call}", self.source.as_str());
                let outcome = self.run.call(&name, kernel.intake(&self.source, max)).ok();
                if outcome.stored.is_empty() && outcome.duplicates == 0 {
                    return stored;
                }
                stored.extend(outcome.stored);
            }
            panic!(
                "{}: intake stored or skipped deliveries on each of {bound} calls",
                self.run
            );
        }

        /// A task made through intake and bind from one arrival whose first subject is a new finding, with the
        /// arrival's event bound to it.
        #[track_caller]
        fn finding_task(&self) -> (SubjectId, TaskId, EventId) {
            let subject = self.subject();
            let key = format!("finding-{}", self.pushes.get());
            self.push(arrival(&key, "finding", vec![subject], key.as_bytes()));
            let stored = self.intake_settled(&self.host, COMMIT_BOUND);
            let [event] = stored[..] else {
                panic!("{}: intake stored {stored:?} for one arrival", self.run);
            };
            let bound = self
                .run
                .call(&format!("bind({event:?})"), self.host.bind(event))
                .ok();
            let Some(task) = bound else {
                panic!(
                    "{}: bind({event:?}) left the finding's event unbound",
                    self.run
                );
            };
            let made = self.task(task);
            let run = self.run;
            assert_eq!(
                made.serves,
                Serves::Finding(subject),
                "{run}: the new task serves the finding"
            );
            assert_eq!(
                made.state,
                TaskState::Pending,
                "{run}: the new task is pending"
            );
            let read = self.event(event);
            assert_eq!(
                read.task,
                Some(task),
                "{run}: bind stores the task on the event"
            );
            (subject, made.id, read.id)
        }

        fn set_store_clock(&self, at: Timestamp) {
            self.observer.record_store().set(at);
        }

        /// The records of `kind` with their store versions, in key order, read by the observer.
        fn rows(&self, kind: RecordKind) -> Vec<(Record, u64)> {
            match self.observer.record_store().scan(kind) {
                Ok(rows) => rows
                    .into_iter()
                    .map(|row| {
                        let version = row.version();
                        (row.into_record(), version)
                    })
                    .collect(),
                Err(error) => panic!(
                    "{}: the observer's scan of {kind:?} failed: {error:?}",
                    self.run
                ),
            }
        }

        /// The record at `key` with its store version, read by the observer.
        fn row(&self, key: &Key) -> Option<(Record, u64)> {
            match self.observer.record_store().get(key) {
                Ok(row) => row.map(|row| {
                    let version = row.version();
                    (row.into_record(), version)
                }),
                Err(error) => panic!(
                    "{}: the observer's read of {key:?} failed: {error:?}",
                    self.run
                ),
            }
        }

        /// Every stored record with its store version, by kind and then by key.
        fn snapshot(&self) -> Vec<(Record, u64)> {
            RecordKind::ALL
                .into_iter()
                .flat_map(|kind| self.rows(kind))
                .collect()
        }

        #[track_caller]
        fn task(&self, id: TaskId) -> Task {
            let Some((Record::Task(task), _)) = self.row(&Key::Task(id)) else {
                panic!("{}: the store holds no task {id:?}", self.run);
            };
            task
        }

        #[track_caller]
        fn event(&self, id: EventId) -> Event {
            let Some((Record::Event(event), _)) = self.row(&Key::Event(id)) else {
                panic!("{}: the store holds no event {id:?}", self.run);
            };
            event
        }

        fn wait(&self, id: CorrelationId) -> Option<Wait> {
            let (record, _) = self.row(&Key::Wait(id))?;
            let Record::Wait(wait) = record else {
                panic!("{}: the wait key {id:?} holds {record:?}", self.run);
            };
            Some(wait)
        }

        #[track_caller]
        fn cursor(&self) -> SourceCursor {
            let key = Key::SourceCursor(self.source.clone());
            let Some((Record::SourceCursor(cursor), _)) = self.row(&key) else {
                panic!("{}: the store holds no cursor for the source", self.run);
            };
            cursor
        }

        /// The records of `kind`, each taken out of its `Record` by `pick`, in key order.
        #[track_caller]
        fn records<T>(&self, kind: RecordKind, pick: fn(Record) -> Option<T>) -> Vec<T> {
            let rows = self.rows(kind).into_iter();
            let picked = rows.map(|(record, _)| {
                let shown = format!("{record:?}");
                pick(record)
                    .unwrap_or_else(|| panic!("{}: a scan of {kind:?} read {shown}", self.run))
            });
            picked.collect()
        }

        fn events(&self) -> Vec<Event> {
            self.records(RecordKind::Event, |record| {
                if let Record::Event(event) = record {
                    Some(event)
                } else {
                    None
                }
            })
        }

        fn waits_of(&self, task: TaskId) -> Vec<Wait> {
            let mut waits = self.records(RecordKind::Wait, |record| {
                if let Record::Wait(wait) = record {
                    Some(wait)
                } else {
                    None
                }
            });
            waits.retain(|wait| wait.task == task);
            waits
        }

        fn operations_of(&self, task: TaskId) -> Vec<Operation> {
            let mut operations = self.records(RecordKind::Operation, |record| {
                if let Record::Operation(operation) = record {
                    Some(operation)
                } else {
                    None
                }
            });
            operations.retain(|operation| operation.task == task);
            operations
        }

        /// The one operation of `task` at the destination of index `to`.
        #[track_caller]
        fn operation_at(&self, task: TaskId, to: usize) -> Operation {
            let mut found = self.operations_of(task);
            found.retain(|operation| operation.destination == destination(to));
            let [operation] = &found[..] else {
                panic!(
                    "{}: task {task:?} holds {found:?} at {}",
                    self.run, DESTINATIONS[to]
                );
            };
            operation.clone()
        }

        /// The one task that serves the finding `subject`, found by the observer's scan.
        #[track_caller]
        fn task_serving(&self, subject: SubjectId) -> TaskId {
            let tasks = self.records(RecordKind::Task, |record| {
                if let Record::Task(task) = record {
                    Some(task)
                } else {
                    None
                }
            });
            let found: Vec<TaskId> = tasks
                .into_iter()
                .filter(|task| task.serves == Serves::Finding(subject))
                .map(|task| task.id)
                .collect();
            let [task] = found[..] else {
                panic!(
                    "{}: the tasks {found:?} serve finding {subject:?}",
                    self.run
                );
            };
            task
        }

        /// The one event of the delivery keyed `key`, found by the observer's scan.
        #[track_caller]
        fn event_keyed(&self, key: &str) -> Event {
            let mut found = self.events();
            found.retain(|event| event.delivery_id.key().as_str() == key);
            let [event] = &found[..] else {
                panic!("{}: delivery {key} has the events {found:?}", self.run);
            };
            event.clone()
        }
    }

    /// A worker: its own ports over the shared store, blob store, intake and destination, its own clock and its
    /// own kernel handle.
    struct Worker {
        ports: InMemoryPorts,
        kernel: Kernel,
        id: WorkerId,
        run: Run,
    }

    impl Worker {
        /// One call of a killable worker. Outside a kill run the call is asserted, against `want` or, where
        /// `want` is `None`, as a success. In a kill run the result stands unasserted and the worker stops at its
        /// first error.
        #[track_caller]
        fn call<T: Debug + PartialEq>(
            &self,
            call: &str,
            got: Result<T, KernelError>,
            want: Option<T>,
        ) -> Option<T> {
            if self.run.kill.is_some() {
                return got.ok();
            }
            let call = self.run.call(call, got);
            Some(match want {
                Some(want) => call.is(want),
                None => call.ok(),
            })
        }

        /// What this worker's run reports to the kill sweep.
        fn swept(&self, writing_calls: u64) -> Swept {
            Swept {
                commits: self.ports.record_store().commits(),
                killed: self.ports.record_store().killed(),
                writing_calls,
            }
        }
    }

    /// The killable worker's commits applied, whether a kill refused one, and its calls of writing verbs.
    struct Swept {
        commits: u64,
        killed: bool,
        writing_calls: u64,
    }

    /// The kill sweep. `body` builds a run from fresh ports and reports its killable worker. The clean run
    /// counts that worker's commits `n` and asserts at least one commit for each writing verb call; then `body`
    /// runs once for each kill point `k` in `0..n`, and each kill run asserts that the kill refused a commit.
    #[track_caller]
    fn kill_sweep(clean: Run, body: impl Fn(Run) -> Swept) {
        let swept = body(clean);
        assert!(!swept.killed, "{clean}: the clean run refused a commit");
        assert!(
            swept.commits >= swept.writing_calls,
            "{clean}: the killable worker applied {} commits for {} writing verb calls",
            swept.commits,
            swept.writing_calls
        );
        for commits in 0..swept.commits {
            let run = clean.killed_after(commits);
            assert!(body(run).killed, "{run}: the kill refused no commit");
        }
    }

    /// The takeover. Where the observer reads a holder on `task`, the store's clock moves one millisecond past
    /// the stored expiry; then `worker` claims the task.
    #[track_caller]
    fn takeover(fx: &Fixture, worker: &Worker, task: TaskId) -> Lease {
        let held = fx.task(task);
        if held.lease_holder.is_some() {
            let Some(expiry) = held.lease_expires_at else {
                panic!("{}: task {task:?} has a holder and no lease expiry", fx.run);
            };
            fx.set_store_clock(Timestamp::from_millis(expiry.as_millis().wrapping_add(1)));
        }
        let call = format!("claim({task:?}) in a takeover");
        let lease = fx.run.call(&call, worker.kernel.claim(task)).ok();
        assert_eq!(lease.task, task, "{}: {call} leases the task", fx.run);
        lease
    }

    mod i1 {
        use std::collections::BTreeSet;

        use tod_core::ports::intake::COMMIT_BOUND;
        use tod_core::records::{
            ContentHash, CorrelationId, DeliveryKey, EventId, EventStatus, OperationState, Serves,
            SubjectId, TaskId, TaskState, WaitState,
        };
        use tod_core::verbs::{Step, StepEnd};

        use super::{
            Fixture, OFFSET_MAX_MS, Run, Stream, Worker, arrival, destination, effect, kill_sweep,
            takeover, tod_seed, wait_on,
        };

        const CURSOR: &str = "invariant::i1::cursor_after_durable_intake";
        const HANDLED: &str = "invariant::i1::handled_mark_shares_transaction";

        fn delivery_key(n: usize) -> DeliveryKey {
            DeliveryKey::new(&format!("delivery-{n}")).expect("a valid delivery key")
        }

        fn delivery_payload(n: usize) -> Vec<u8> {
            format!("the payload of delivery {n}").into_bytes()
        }

        #[test]
        fn cursor_after_durable_intake() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, CURSOR);
            let distinct = 3 + stream.index(6);
            let batch = 2 + stream.index(3);
            let mut pushes: Vec<usize> = (0..distinct).collect();
            stream.shuffle(&mut pushes);
            // A repeat inside the first read, and a repeat of a first-read delivery in a later read.
            let inside = stream.index(batch - 1);
            pushes.insert(inside + 1, pushes[inside]);
            let across = pushes[stream.index(batch)];
            let later = batch + stream.index(pushes.len() + 1 - batch);
            pushes.insert(later, across);
            let skew = stream.between(1, OFFSET_MAX_MS);
            kill_sweep(Run::new(CURSOR, seed, "kill sweep, clean run"), |run| {
                let fx = Fixture::new(run, skew);
                for &n in &pushes {
                    let key = delivery_key(n);
                    fx.push(arrival(key.as_str(), "build", vec![], &delivery_payload(n)));
                }
                let first = fx.killable();
                let calls = take_in(&fx, &first, batch);
                each_covered_delivery_has_one_event(&fx);
                let next = fx.worker();
                fx.intake_settled(&next.kernel, batch);
                let events = fx.events();
                let mut held: Vec<DeliveryKey> = events
                    .iter()
                    .map(|event| event.delivery_id.key().clone())
                    .collect();
                held.sort();
                let distinct_keys: BTreeSet<DeliveryKey> =
                    pushes.iter().map(|&n| delivery_key(n)).collect();
                let want: Vec<DeliveryKey> = distinct_keys.into_iter().collect();
                assert_eq!(held, want, "{run}: one event for each distinct delivery");
                for event in &events {
                    let key = event.delivery_id.key();
                    assert_eq!(
                        event.delivery_id.source(),
                        &fx.source,
                        "{run}: {key:?}'s source"
                    );
                    let n = (0..distinct).find(|&n| &delivery_key(n) == key);
                    let bytes = fx
                        .base
                        .ports()
                        .blob_store
                        .get(event.compartment, &event.payload_hash);
                    assert_eq!(
                        bytes,
                        Ok(n.map(delivery_payload)),
                        "{run}: the blob store holds the pushed bytes of {key:?}"
                    );
                }
                let pushed: Vec<DeliveryKey> = pushes.iter().map(|&n| delivery_key(n)).collect();
                let intake = fx.base.intake();
                let positions = [
                    ("stored", fx.cursor().position),
                    ("acknowledged", intake.acked(&fx.source)),
                ];
                for (what, position) in positions {
                    let covered = intake.delivered_through(&fx.source, position);
                    assert_eq!(
                        covered, pushed,
                        "{run}: the {what} position covers every push"
                    );
                }
                first.swept(calls.unwrap_or(0))
            });
        }

        /// The killable worker calls `intake` with `max` set to `batch` until a call returns no stored event and
        /// no duplicate, and returns its count of calls. Outside a kill run each call is asserted against the
        /// deliveries it consumed, read through the intake's `delivered_through`.
        fn take_in(fx: &Fixture, first: &Worker, batch: usize) -> Option<u64> {
            let run = fx.run;
            let intake = fx.base.intake();
            let mut stored_keys: BTreeSet<DeliveryKey> = BTreeSet::new();
            let bound = fx.pushes.get() + 2;
            for call in 1..=bound {
                let before = intake
                    .delivered_through(&fx.source, fx.cursor().position)
                    .len();
                let name = format!("intake({}, {batch}), call {call}", fx.source.as_str());
                let outcome = first.call(&name, first.kernel.intake(&fx.source, batch), None)?;
                if run.kill.is_none() {
                    let through = intake.delivered_through(&fx.source, outcome.position);
                    assert!(
                        through.len() >= before && through.len() - before <= batch,
                        "{run}: {name} reached {} deliveries from {before}",
                        through.len()
                    );
                    let consumed = &through[before..];
                    let new: BTreeSet<DeliveryKey> = consumed
                        .iter()
                        .filter(|key| !stored_keys.contains(*key))
                        .cloned()
                        .collect();
                    let stored: BTreeSet<DeliveryKey> = outcome
                        .stored
                        .iter()
                        .map(|&id| fx.event(id).delivery_id.key().clone())
                        .collect();
                    assert_eq!(
                        outcome.stored.len(),
                        new.len(),
                        "{run}: {name} stores each new key once"
                    );
                    assert_eq!(
                        stored, new,
                        "{run}: {name} stores the new delivery keys it consumed"
                    );
                    assert_eq!(
                        outcome.stored.len() + outcome.duplicates,
                        consumed.len(),
                        "{run}: {name} counts every other delivery it consumed as a duplicate"
                    );
                    assert_eq!(
                        fx.cursor().position,
                        outcome.position,
                        "{run}: {name} stores its position"
                    );
                    assert_eq!(
                        intake.acked(&fx.source),
                        outcome.position,
                        "{run}: {name} acknowledges it"
                    );
                    stored_keys.extend(new);
                }
                if outcome.stored.is_empty() && outcome.duplicates == 0 {
                    return Some(call as u64);
                }
            }
            panic!("{run}: intake stored or skipped deliveries on each of {bound} calls");
        }

        /// Every delivery at or before the stored position, and every one at or before the acknowledged
        /// position, has exactly one event.
        fn each_covered_delivery_has_one_event(fx: &Fixture) {
            let events = fx.events();
            let intake = fx.base.intake();
            let positions = [
                ("stored", fx.cursor().position),
                ("acknowledged", intake.acked(&fx.source)),
            ];
            for (what, position) in positions {
                for key in intake.delivered_through(&fx.source, position) {
                    let count = events
                        .iter()
                        .filter(|event| event.delivery_id.key() == &key)
                        .count();
                    assert_eq!(
                        count, 1,
                        "{}: delivery {key:?} at or before the {what} position has {count} events",
                        fx.run
                    );
                }
            }
        }

        fn comment(n: usize) -> Vec<u8> {
            format!("the comment that continues event {n}").into_bytes()
        }

        #[test]
        fn handled_mark_shares_transaction() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, HANDLED);
            let count = 2 + stream.index(5);
            let waits: Vec<bool> = (0..count).map(|_| stream.chance()).collect();
            let mut order: Vec<usize> = (0..count).collect();
            stream.shuffle(&mut order);
            let skew = stream.between(1, OFFSET_MAX_MS);
            kill_sweep(Run::new(HANDLED, seed, "kill sweep, clean run"), |run| {
                let fx = Fixture::new(run, skew);
                let findings: Vec<SubjectId> = (0..count).map(|_| fx.subject()).collect();
                let correlations: Vec<CorrelationId> =
                    (0..count).map(|_| fx.correlation()).collect();
                for (n, &finding) in findings.iter().enumerate() {
                    let key = format!("event-{n}");
                    fx.push(arrival(&key, "finding", vec![finding], key.as_bytes()));
                }
                let stored = fx.intake_settled(&fx.host, COMMIT_BOUND);
                assert_eq!(
                    stored.len(),
                    count,
                    "{run}: intake stores one event for each arrival"
                );
                let mut bound: Vec<(usize, EventId, TaskId)> = Vec::new();
                for (n, &finding) in findings.iter().enumerate() {
                    let read = fx.event_keyed(&format!("event-{n}"));
                    let event = read.id;
                    assert!(
                        stored.contains(&event),
                        "{run}: intake returned event {n} as stored"
                    );
                    let call = format!("bind({event:?}) of event {n}");
                    let Some(task) = run.call(&call, fx.host.bind(event)).ok() else {
                        panic!("{run}: {call} left the event unbound");
                    };
                    let made = fx.task(task);
                    assert_eq!(
                        made.serves,
                        Serves::Finding(finding),
                        "{run}: {call} serves the finding"
                    );
                    assert_eq!(
                        made.state,
                        TaskState::Pending,
                        "{run}: {call} makes a pending task"
                    );
                    assert_eq!(
                        made.scope, read.scope,
                        "{run}: {call} takes the event's scope"
                    );
                    assert_eq!(
                        made.compartment, read.compartment,
                        "{run}: {call} takes its compartment"
                    );
                    assert_eq!(
                        fx.event(event).task,
                        Some(task),
                        "{run}: {call} stores the task on it"
                    );
                    bound.push((n, event, task));
                }
                let step = |n: usize, event: EventId| {
                    if waits[n] {
                        Step::new(
                            vec![event],
                            vec![wait_on(correlations[n])],
                            vec![],
                            StepEnd::Park,
                        )
                    } else {
                        Step::new(
                            vec![event],
                            vec![],
                            vec![effect(n, &comment(n))],
                            StepEnd::Continue,
                        )
                    }
                };
                let first = fx.killable();
                continue_each(&first, &order, &bound, &step);
                for &(n, event, task) in &bound {
                    let handled = fx.event(event).status == EventStatus::Handled;
                    let continued =
                        fx.wait(correlations[n]).is_some() || !fx.operations_of(task).is_empty();
                    assert_eq!(
                        handled, continued,
                        "{run}: event {n} is handled exactly when its continuation exists"
                    );
                }
                let next = fx.worker();
                for n in 0..count {
                    let read = fx.event_keyed(&format!("event-{n}"));
                    if read.status != EventStatus::Pending {
                        continue;
                    }
                    let Some(task) = read.task else {
                        panic!("{run}: event {n} lost its task");
                    };
                    let lease = takeover(&fx, &next, task);
                    let call = format!("commit_step for event {n} after the takeover");
                    run.call(&call, next.kernel.commit_step(&lease, step(n, read.id)))
                        .is(());
                }
                for &(n, event, task) in &bound {
                    let read = fx.event(event);
                    assert_eq!(
                        read.status,
                        EventStatus::Handled,
                        "{run}: event {n} ends handled"
                    );
                    assert_eq!(read.task, Some(task), "{run}: event {n} keeps its task");
                    one_continuation(&fx, n, task, waits[n].then_some(correlations[n]));
                }
                first.swept(2 * count as u64)
            });
        }

        /// The killable worker claims the task of each event in `order` and commits the event's step.
        fn continue_each(
            first: &Worker,
            order: &[usize],
            bound: &[(usize, EventId, TaskId)],
            step: &dyn Fn(usize, EventId) -> Step,
        ) -> Option<()> {
            for &n in order {
                let (_, event, task) = bound[n];
                let lease = first.call(
                    &format!("claim({task:?}) of event {n}"),
                    first.kernel.claim(task),
                    None,
                )?;
                let call = format!("commit_step for event {n}");
                first.call(
                    &call,
                    first.kernel.commit_step(&lease, step(n, event)),
                    Some(()),
                )?;
            }
            Some(())
        }

        /// Task `task` of event `n` holds exactly one continuation: the open wait on `wait`, or, where `wait` is
        /// `None`, the intended operation at the event's destination with the event's comment.
        #[track_caller]
        fn one_continuation(fx: &Fixture, n: usize, task: TaskId, wait: Option<CorrelationId>) {
            let run = fx.run;
            let waits = fx.waits_of(task);
            let operations = fx.operations_of(task);
            if let Some(correlation) = wait {
                let [held] = &waits[..] else {
                    panic!("{run}: event {n}'s task holds the waits {waits:?}");
                };
                assert_eq!(
                    held.correlation_id, correlation,
                    "{run}: event {n}'s wait is its own"
                );
                assert_eq!(
                    held.state,
                    WaitState::Open,
                    "{run}: event {n}'s wait is open"
                );
                assert_eq!(
                    operations,
                    vec![],
                    "{run}: event {n}'s task holds no operation"
                );
            } else {
                let [held] = &operations[..] else {
                    panic!("{run}: event {n}'s task holds the operations {operations:?}");
                };
                assert_eq!(
                    held.destination,
                    destination(n),
                    "{run}: event {n}'s operation destination"
                );
                assert_eq!(
                    held.state,
                    OperationState::Intended,
                    "{run}: event {n}'s operation is intended"
                );
                assert_eq!(
                    held.payload_hash,
                    ContentHash::of(&comment(n)),
                    "{run}: event {n}'s payload"
                );
                assert_eq!(waits, vec![], "{run}: event {n}'s task holds no wait");
            }
        }
    }

    mod i2 {
        use std::cell::Cell;

        use tod_core::records::{
            ContentHash, OperationId, OperationState, SubjectId, TaskId, TaskState,
        };
        use tod_core::verbs::Lease;
        use tod_kernel::KernelError;

        use super::{
            Fixture, OFFSET_MAX_MS, Run, Stream, Worker, destination, effect, kill_sweep, takeover,
            tod_seed,
        };

        const KILL: &str = "invariant::i2::kill_around_accept_never_duplicates";
        const LATE: &str = "invariant::i2::late_receipt_settles_after_cancel";
        const DISTINCT: &str = "invariant::i2::distinct_actions_keep_distinct_ids";

        const FIRST_WORDING: &[u8] = b"Build 41 fails in the parser tests.";
        const NEW_WORDING: &[u8] = b"The parser tests fail on build 41.";
        const LAST_WORDING: &[u8] = b"Parser tests: build 41 is red.";

        /// The fault the first worker's dispatch meets in the run with no kill.
        #[derive(Clone, Copy)]
        enum Fault {
            LostResponse,
            DroppedRequest,
        }

        /// What the successor expects, by what the observer shows it before its takeover.
        struct Found {
            what: &'static str,
            /// The first `dispatch` of the script that requests first.
            dispatch_first: Result<OperationState, KernelError>,
            /// `reconcile` where it runs before the request; `None` where no record stands.
            reconcile_before_request: Option<OperationState>,
            /// `reconcile` where it runs after the first `dispatch`; `None` where no record stands.
            reconcile_after_dispatch: Option<OperationState>,
            /// The `dispatch` that follows the reconcile.
            dispatch_last: Result<OperationState, KernelError>,
            end: OperationState,
            /// The bytes of the destination's one write at the end, or `None` where it holds no write.
            held: Option<&'static [u8]>,
        }

        /// The row of the successor's table for what the observer reads before the takeover.
        #[track_caller]
        fn found(run: Run, state: Option<OperationState>, writes_held: usize) -> Found {
            use OperationState::{Confirmed, Dispatched, Intended, Unknown};
            let unknown = Err(KernelError::OutcomeUnknown);
            if state.is_none() && writes_held == 0 {
                Found {
                    what: "no record",
                    dispatch_first: Ok(Confirmed),
                    reconcile_before_request: None,
                    reconcile_after_dispatch: None,
                    dispatch_last: Ok(Confirmed),
                    end: Confirmed,
                    held: Some(NEW_WORDING),
                }
            } else if state == Some(Intended) && writes_held == 0 {
                Found {
                    what: "Intended",
                    dispatch_first: Ok(Confirmed),
                    reconcile_before_request: Some(Intended),
                    reconcile_after_dispatch: Some(Confirmed),
                    dispatch_last: Ok(Confirmed),
                    end: Confirmed,
                    held: Some(NEW_WORDING),
                }
            } else if state == Some(Dispatched) && writes_held == 1 {
                Found {
                    what: "Dispatched, write held",
                    dispatch_first: Ok(Confirmed),
                    reconcile_before_request: Some(Confirmed),
                    reconcile_after_dispatch: Some(Confirmed),
                    dispatch_last: Ok(Confirmed),
                    end: Confirmed,
                    held: Some(FIRST_WORDING),
                }
            } else if state == Some(Unknown) && writes_held == 1 {
                Found {
                    what: "Unknown, write held",
                    dispatch_first: unknown,
                    reconcile_before_request: Some(Confirmed),
                    reconcile_after_dispatch: Some(Confirmed),
                    dispatch_last: Ok(Confirmed),
                    end: Confirmed,
                    held: Some(FIRST_WORDING),
                }
            } else if state == Some(Unknown) && writes_held == 0 {
                Found {
                    what: "Unknown, write absent",
                    dispatch_first: unknown.clone(),
                    reconcile_before_request: Some(Unknown),
                    reconcile_after_dispatch: Some(Unknown),
                    dispatch_last: unknown,
                    end: Unknown,
                    held: None,
                }
            } else if state == Some(Confirmed) && writes_held == 1 {
                Found {
                    what: "Confirmed",
                    dispatch_first: Ok(Confirmed),
                    reconcile_before_request: Some(Confirmed),
                    reconcile_after_dispatch: Some(Confirmed),
                    dispatch_last: Ok(Confirmed),
                    end: Confirmed,
                    held: Some(FIRST_WORDING),
                }
            } else {
                panic!(
                    "{run}: the first worker left the operation {state:?} with {writes_held} writes held"
                );
            }
        }

        /// The first worker claims the task, requests the effect in the first wording and dispatches it. Where
        /// `fault` is set the dispatch meets it: the call is the one that first meets the unknown outcome, and its
        /// result stands unasserted.
        fn first_attempt(
            fx: &Fixture,
            first: &Worker,
            task: TaskId,
            fault: Option<Fault>,
        ) -> Option<()> {
            let lease = first.call(&format!("claim({task:?})"), first.kernel.claim(task), None)?;
            let request = effect(0, FIRST_WORDING);
            let call = "request_effect in the first wording";
            let operation = first.call(call, first.kernel.request_effect(&lease, request), None)?;
            let to = fx.base.destination();
            match fault {
                None => {
                    let dispatched = first.kernel.dispatch(&lease, operation);
                    first.call(
                        "dispatch of the first attempt",
                        dispatched,
                        Some(OperationState::Confirmed),
                    )?;
                }
                Some(fault) => {
                    match fault {
                        Fault::LostResponse => to.lose_next_response(),
                        Fault::DroppedRequest => to.drop_next_request(),
                    }
                    let _unasserted = first.kernel.dispatch(&lease, operation);
                }
            }
            Some(())
        }

        /// The successor: a fresh worker with a fresh kernel, given only ids the observer reads. It takes the task
        /// over and runs the script the seed picked, in its own wordings; then the case judges the end state.
        #[track_caller]
        fn succeed(fx: &Fixture, finding: SubjectId, request_first: bool) {
            let run = fx.run;
            let task = fx.task_serving(finding);
            let records = fx.operations_of(task);
            assert!(
                records.len() <= 1,
                "{run}: the first worker left the operations {records:?}"
            );
            let record = records.first().cloned();
            let to = fx.base.destination();
            let found = found(
                run,
                record.as_ref().map(|operation| operation.state),
                to.writes(&destination(0)).len(),
            );
            let next = fx.worker();
            let lease = takeover(fx, &next, task);
            let request = |wording: &'static [u8], what: &str| {
                let call = format!("request_effect in {what} after finding {}", found.what);
                run.call(
                    &call,
                    next.kernel.request_effect(&lease, effect(0, wording)),
                )
                .ok()
            };
            let dispatch =
                |operation: OperationId, what: &str, want: &Result<OperationState, KernelError>| {
                    let call = format!("{what} dispatch after finding {}", found.what);
                    run.call(&call, next.kernel.dispatch(&lease, operation))
                        .gives(want.clone());
                };
            let reconcile = |operation: OperationId, want: OperationState| {
                let call = format!("reconcile after finding {}", found.what);
                run.call(&call, next.kernel.reconcile(operation)).is(want);
            };
            let id = if request_first {
                let id = request(NEW_WORDING, "the successor's wording");
                dispatch(id, "the first", &found.dispatch_first);
                if let Some(after_dispatch) = found.reconcile_after_dispatch {
                    reconcile(id, after_dispatch);
                }
                dispatch(id, "the last", &found.dispatch_last);
                id
            } else {
                if let (Some(stored), Some(before_request)) =
                    (&record, found.reconcile_before_request)
                {
                    reconcile(stored.id, before_request);
                }
                let id = request(NEW_WORDING, "the successor's wording");
                dispatch(id, "the last", &found.dispatch_last);
                id
            };
            if let Some(stored) = &record {
                assert_eq!(
                    id, stored.id,
                    "{run}: the successor's wording returns the stored operation's id"
                );
            }
            let again = request(LAST_WORDING, "a third wording");
            assert_eq!(
                again, id,
                "{run}: a second request by the successor returns the same id"
            );
            let records = fx.operations_of(task);
            let [operation] = &records[..] else {
                panic!(
                    "{run}: the task holds the operations {records:?} after finding {}",
                    found.what
                );
            };
            assert_eq!(
                operation.id, id,
                "{run}: the task's one operation keeps the id"
            );
            assert_eq!(
                operation.state, found.end,
                "{run}: the end state after finding {}",
                found.what
            );
            let writes = to.writes(&destination(0));
            assert_eq!(
                writes.len(),
                usize::from(found.held.is_some()),
                "{run}: the destination's writes after finding {}",
                found.what
            );
            assert_eq!(
                to.sends(&destination(0)),
                vec![id],
                "{run}: one send under the id after finding {}",
                found.what
            );
            if let (Some(bytes), [write]) = (found.held, &writes[..]) {
                assert_eq!(
                    write.operation_id(),
                    id,
                    "{run}: the write is held under the id"
                );
                assert_eq!(
                    write.payload(),
                    bytes,
                    "{run}: the destination holds the bytes after finding {}",
                    found.what
                );
                let named = ContentHash::of(write.payload());
                assert_eq!(
                    named, operation.payload_hash,
                    "{run}: the held bytes are the ones the record names"
                );
                assert_eq!(
                    operation.receipt.as_ref(),
                    Some(write.receipt()),
                    "{run}: the record holds the receipt"
                );
            } else {
                assert_eq!(
                    operation.receipt, None,
                    "{run}: an unknown outcome holds no receipt"
                );
            }
        }

        #[test]
        fn kill_around_accept_never_duplicates() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, KILL);
            let request_first = stream.chance();
            let fault = if stream.chance() {
                Fault::LostResponse
            } else {
                Fault::DroppedRequest
            };
            let skew = stream.between(1, OFFSET_MAX_MS);
            kill_sweep(Run::new(KILL, seed, "kill sweep, clean run"), |run| {
                let fx = Fixture::new(run, skew);
                let (finding, task, _) = fx.finding_task();
                let first = fx.killable();
                first_attempt(&fx, &first, task, None);
                succeed(&fx, finding, request_first);
                first.swept(3)
            });
            let variant = match fault {
                Fault::LostResponse => "a lost response",
                Fault::DroppedRequest => "a dropped request",
            };
            let run = Run::new(KILL, seed, variant);
            let fx = Fixture::new(run, skew);
            let (finding, task, _) = fx.finding_task();
            let first = fx.worker();
            first_attempt(&fx, &first, task, Some(fault));
            let records = fx.operations_of(task);
            let [record] = &records[..] else {
                panic!("{run}: the first attempt left the operations {records:?}");
            };
            assert_eq!(
                record.state,
                OperationState::Unknown,
                "{run}: the first dispatch stores Unknown"
            );
            succeed(&fx, finding, request_first);
        }

        /// The first worker claims the task, requests one effect at each of the first two destinations and
        /// dispatches the first. With `lose` set, that dispatch meets a lost response and its result stands
        /// unasserted.
        fn open_two(fx: &Fixture, first: &Worker, task: TaskId, lose: bool) -> Option<Lease> {
            let lease = first.call(&format!("claim({task:?})"), first.kernel.claim(task), None)?;
            let sent = first
                .kernel
                .request_effect(&lease, effect(0, FIRST_WORDING));
            let sent = first.call("request_effect at the first destination", sent, None)?;
            let unsent = first.kernel.request_effect(&lease, effect(1, NEW_WORDING));
            first.call("request_effect at the second destination", unsent, None)?;
            if lose {
                fx.base.destination().lose_next_response();
                let _unasserted = first.kernel.dispatch(&lease, sent);
            } else {
                let dispatched = first.kernel.dispatch(&lease, sent);
                first.call(
                    "dispatch at the first destination",
                    dispatched,
                    Some(OperationState::Confirmed),
                )?;
            }
            Some(lease)
        }

        /// From the open state: the task is cancelled, the receipt from the destination's lookup moves the first
        /// operation to `Confirmed`, and `holder`'s dispatch of the second operation, under `lease` from before
        /// the cancel, is refused with `TaskCancelled` and sends nothing.
        #[track_caller]
        fn settle_after_cancel(fx: &Fixture, finding: SubjectId, holder: &Worker, lease: &Lease) {
            let run = fx.run;
            let task = fx.task_serving(finding);
            let to = fx.base.destination();
            let sent = fx.operation_at(task, 0);
            let unsent = fx.operation_at(task, 1);
            let open = [OperationState::Dispatched, OperationState::Unknown];
            assert!(
                open.contains(&sent.state),
                "{run}: the first operation is open, not {:?}",
                sent.state
            );
            assert_eq!(
                sent.receipt, None,
                "{run}: the open operation holds no receipt"
            );
            let writes = to.writes(&destination(0));
            let [write] = &writes[..] else {
                panic!("{run}: the first destination holds {writes:?} in the open state");
            };
            assert_eq!(
                write.operation_id(),
                sent.id,
                "{run}: the held write is the first operation's"
            );
            assert_eq!(
                unsent.state,
                OperationState::Intended,
                "{run}: the second operation is intended"
            );
            run.call(&format!("cancel_task({task:?})"), fx.host.cancel_task(task))
                .is(());
            assert_eq!(
                fx.task(task).state,
                TaskState::Cancelled,
                "{run}: the task is cancelled"
            );
            let looked = fx.base.ports().destination.lookup(&sent);
            let Ok(Some(receipt)) = looked.clone() else {
                panic!(
                    "{run}: the destination's lookup of the first operation returned {looked:?}"
                );
            };
            assert_eq!(
                &receipt,
                write.receipt(),
                "{run}: lookup returns the held write's receipt"
            );
            let call = "record_receipt after the cancel";
            run.call(call, fx.host.record_receipt(sent.id, receipt.clone()))
                .is(OperationState::Confirmed);
            let settled = fx.operation_at(task, 0);
            assert_eq!(
                settled.state,
                OperationState::Confirmed,
                "{run}: the late receipt confirms"
            );
            assert_eq!(
                settled.receipt,
                Some(receipt),
                "{run}: the operation holds the late receipt"
            );
            let call = "dispatch of the second operation after the cancel";
            run.call(call, holder.kernel.dispatch(lease, unsent.id))
                .refused(KernelError::TaskCancelled);
            assert_eq!(
                fx.operation_at(task, 1).state,
                OperationState::Intended,
                "{run}: it stays intended"
            );
            assert_eq!(
                to.sends(&destination(1)),
                vec![],
                "{run}: the second destination sees no send"
            );
            assert_eq!(
                to.sends(&destination(0)),
                vec![sent.id],
                "{run}: the first destination saw one send"
            );
        }

        #[test]
        fn late_receipt_settles_after_cancel() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, LATE);
            let variant = stream.index(3);
            let skew = stream.between(1, OFFSET_MAX_MS);
            if variant < 2 {
                let take_over = variant == 1;
                let name = if take_over {
                    "Unknown, then a takeover"
                } else {
                    "Unknown, the first holder stays"
                };
                let run = Run::new(LATE, seed, name);
                let fx = Fixture::new(run, skew);
                let (finding, task, _) = fx.finding_task();
                let first = fx.worker();
                let Some(lease) = open_two(&fx, &first, task, true) else {
                    panic!("{run}: the first worker stopped before its dispatch");
                };
                let sent = fx.operation_at(task, 0);
                assert_eq!(
                    sent.state,
                    OperationState::Unknown,
                    "{run}: the lost response stores Unknown"
                );
                if take_over {
                    let next = fx.worker();
                    let lease = takeover(&fx, &next, task);
                    settle_after_cancel(&fx, finding, &next, &lease);
                } else {
                    settle_after_cancel(&fx, finding, &first, &lease);
                }
                return;
            }
            // Dispatched comes from the kill points where the observer reads it with one write held.
            let reached = Cell::new(0_u64);
            let clean = Run::new(LATE, seed, "Dispatched after a kill, clean run");
            kill_sweep(clean, |run| {
                let fx = Fixture::new(run, skew);
                let (finding, task, _) = fx.finding_task();
                let first = fx.killable();
                open_two(&fx, &first, task, false);
                let swept = first.swept(4);
                let writes = fx.base.destination().writes(&destination(0)).len();
                let sent = fx
                    .operations_of(task)
                    .into_iter()
                    .find(|operation| operation.destination == destination(0));
                let state = sent.map(|operation| operation.state);
                if run.kill.is_none() {
                    assert_eq!(
                        state,
                        Some(OperationState::Confirmed),
                        "{run}: the clean run confirms the first operation"
                    );
                    assert_eq!(writes, 1, "{run}: the clean run holds one write");
                    let unsent = fx.operation_at(task, 1).state;
                    assert_eq!(
                        unsent,
                        OperationState::Intended,
                        "{run}: the second operation stays intended"
                    );
                } else if state == Some(OperationState::Dispatched) && writes == 1 {
                    reached.set(reached.get() + 1);
                    let next = fx.worker();
                    let lease = takeover(&fx, &next, task);
                    settle_after_cancel(&fx, finding, &next, &lease);
                }
                swept
            });
            assert!(
                reached.get() > 0,
                "{clean}: no kill point left the first operation Dispatched with one write held"
            );
        }

        #[test]
        fn distinct_actions_keep_distinct_ids() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, DISTINCT);
            let mut order = [0, 1, 2];
            stream.shuffle(&mut order);
            let skew = stream.between(1, OFFSET_MAX_MS);
            let run = Run::new(DISTINCT, seed, "three requests");
            let fx = Fixture::new(run, skew);
            let (_, one, _) = fx.finding_task();
            let (_, two, _) = fx.finding_task();
            let worker = fx.worker();
            let first_lease = run
                .call(
                    "claim of the first finding's task",
                    worker.kernel.claim(one),
                )
                .ok();
            let second_lease = run
                .call(
                    "claim of the second finding's task",
                    worker.kernel.claim(two),
                )
                .ok();
            // Equal payload bytes; the requests differ in their finding or their destination.
            let requests = [
                (
                    &first_lease,
                    0,
                    "the first finding at the first destination",
                ),
                (
                    &second_lease,
                    0,
                    "the second finding at the first destination",
                ),
                (
                    &first_lease,
                    1,
                    "the first finding at the second destination",
                ),
            ];
            let mut made: Vec<(usize, OperationId)> = order
                .iter()
                .map(|&n| {
                    let (lease, to, what) = requests[n];
                    let call = format!("request_effect for {what}");
                    (
                        n,
                        run.call(
                            &call,
                            worker
                                .kernel
                                .request_effect(lease, effect(to, FIRST_WORDING)),
                        )
                        .ok(),
                    )
                })
                .collect();
            made.sort();
            let ids: Vec<OperationId> = made.into_iter().map(|(_, id)| id).collect();
            assert_ne!(ids[0], ids[1], "{run}: a second finding takes a second id");
            assert_ne!(
                ids[0], ids[2],
                "{run}: a second destination takes a second id"
            );
            assert_ne!(
                ids[1], ids[2],
                "{run}: a second finding at a second destination takes a third id"
            );
            let (lease, to, what) = requests[order[0]];
            let call = format!("a repeated request_effect for {what}");
            run.call(
                &call,
                worker
                    .kernel
                    .request_effect(lease, effect(to, FIRST_WORDING)),
            )
            .is(ids[order[0]]);
            for (n, &(lease, _, what)) in requests.iter().enumerate() {
                let call = format!("dispatch for {what}");
                run.call(&call, worker.kernel.dispatch(lease, ids[n]))
                    .is(OperationState::Confirmed);
            }
            assert_eq!(
                fx.operation_at(one, 0).id,
                ids[0],
                "{run}: the first operation's record"
            );
            assert_eq!(
                fx.operation_at(two, 0).id,
                ids[1],
                "{run}: the second operation's record"
            );
            assert_eq!(
                fx.operation_at(one, 1).id,
                ids[2],
                "{run}: the third operation's record"
            );
            let to = fx.base.destination();
            let mut first_writes: Vec<OperationId> = to
                .writes(&destination(0))
                .iter()
                .map(|write| write.operation_id())
                .collect();
            first_writes.sort();
            let mut want = vec![ids[0], ids[1]];
            want.sort();
            assert_eq!(
                first_writes, want,
                "{run}: the first destination holds one write for each of two ids"
            );
            let second_writes: Vec<OperationId> = to
                .writes(&destination(1))
                .iter()
                .map(|write| write.operation_id())
                .collect();
            assert_eq!(
                second_writes,
                vec![ids[2]],
                "{run}: the second destination holds one write"
            );
        }
    }

    mod i6 {
        use tod_core::ports::intake::COMMIT_BOUND;
        use tod_core::records::{
            CorrelationId, EventId, EventStatus, Key, OperationState, TaskId, TaskState, Timestamp,
            WaitState,
        };
        use tod_core::verbs::{LEASE_TERM_MS, SettleOutcome, Settlement, Step, StepEnd};
        use tod_kernel::KernelError;

        use super::{
            Fixture, OFFSET_MAX_MS, Run, STORE_START_MS, Stream, Worker, arrival, destination,
            effect, kill_sweep, takeover, tod_seed, wait_on,
        };

        const TWO_WORKERS: &str = "invariant::i6::two_workers_kill_one_other_finishes";
        const STALE: &str = "invariant::i6::stale_fence_refused";
        const EXPIRY: &str = "invariant::i6::expiry_judged_by_store_clock";

        fn work(n: usize) -> Vec<u8> {
            format!("the comment of step {n}").into_bytes()
        }

        /// The first worker claims the task and commits each step in order.
        fn work_steps(
            first: &Worker,
            task: TaskId,
            steps: usize,
            event_of: &dyn Fn(usize) -> EventId,
            step: &dyn Fn(usize, EventId) -> Step,
        ) -> Option<()> {
            let lease = first.call(
                &format!("claim({task:?}) by the first worker"),
                first.kernel.claim(task),
                None,
            )?;
            for n in 0..steps {
                let call = format!("commit_step {n} by the first worker");
                first.call(
                    &call,
                    first.kernel.commit_step(&lease, step(n, event_of(n))),
                    Some(()),
                )?;
            }
            Some(())
        }

        #[test]
        fn two_workers_kill_one_other_finishes() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, TWO_WORKERS);
            let steps = 2 + stream.index(4);
            let waits: Vec<bool> = (0..steps).map(|_| stream.chance()).collect();
            let jitter = stream.between(1, LEASE_TERM_MS - 1);
            let skew = stream.between(1, OFFSET_MAX_MS);
            kill_sweep(
                Run::new(TWO_WORKERS, seed, "kill sweep, clean run"),
                |run| {
                    let fx = Fixture::new(run, skew);
                    let (finding, task, first_event) = fx.finding_task();
                    for n in 1..steps {
                        let key = format!("step-{n}");
                        fx.push(
                            arrival(&key, "finding", vec![finding], key.as_bytes()).with_task(task),
                        );
                    }
                    let stored = fx.intake_settled(&fx.host, COMMIT_BOUND);
                    assert_eq!(
                        stored.len(),
                        steps - 1,
                        "{run}: intake stores one event for each step after the first"
                    );
                    for &event in &stored {
                        run.call(&format!("bind({event:?})"), fx.host.bind(event))
                            .is(Some(task));
                    }
                    let correlations: Vec<CorrelationId> =
                        (0..steps).map(|_| fx.correlation()).collect();
                    let event_of = |n: usize| {
                        if n == 0 {
                            first_event
                        } else {
                            fx.event_keyed(&format!("step-{n}")).id
                        }
                    };
                    let step = |n: usize, event: EventId| {
                        if waits[n] {
                            Step::new(
                                vec![event],
                                vec![wait_on(correlations[n])],
                                vec![],
                                StepEnd::Continue,
                            )
                        } else {
                            Step::new(
                                vec![event],
                                vec![],
                                vec![effect(n, &work(n))],
                                StepEnd::Continue,
                            )
                        }
                    };
                    let first = fx.killable();
                    work_steps(&first, task, steps, &event_of, &step);
                    let task = fx.task_serving(finding);
                    let held = fx.task(task);
                    let next = fx.worker();
                    if held.lease_holder.is_some() {
                        let Some(expiry) = held.lease_expires_at else {
                            panic!("{run}: the first worker's claim left a holder and no expiry");
                        };
                        fx.set_store_clock(Timestamp::from_millis(
                            expiry.as_millis().wrapping_sub(jitter),
                        ));
                        let call = "claim by the second worker before the stored expiry";
                        run.call(call, next.kernel.claim(task))
                            .refused(KernelError::LeaseHeld);
                    }
                    let lease = takeover(&fx, &next, task);
                    if held.lease_holder.is_some() {
                        assert!(
                            lease.token > held.fencing_token,
                            "{run}: the grant after the expiry raises the token"
                        );
                    }
                    for n in 0..steps {
                        let event = event_of(n);
                        if fx.event(event).status == EventStatus::Pending {
                            let call = format!("commit_step {n} by the second worker");
                            run.call(&call, next.kernel.commit_step(&lease, step(n, event)))
                                .is(());
                        }
                    }
                    for n in (0..steps).filter(|&n| waits[n]) {
                        let key = format!("done-{n}");
                        fx.push(
                            arrival(&key, "completion", vec![], key.as_bytes())
                                .with_correlation_id(correlations[n]),
                        );
                    }
                    fx.intake_settled(&fx.host, COMMIT_BOUND);
                    for n in 0..steps {
                        if waits[n] {
                            let completion =
                                Settlement::Completion(fx.event_keyed(&format!("done-{n}")).id);
                            let call = format!("settle_wait of step {n}");
                            let settled = fx.host.settle_wait(correlations[n], completion);
                            run.call(&call, settled).is(SettleOutcome::Settled);
                        } else {
                            let operation = fx.operation_at(task, n).id;
                            let call = format!("dispatch of step {n}");
                            run.call(&call, next.kernel.dispatch(&lease, operation))
                                .is(OperationState::Confirmed);
                        }
                    }
                    let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
                    run.call(
                        "the finishing commit_step",
                        next.kernel.commit_step(&lease, finish),
                    )
                    .is(());
                    assert_eq!(
                        fx.task(task).state,
                        TaskState::Done,
                        "{run}: the second worker finishes the task"
                    );
                    let wait_steps = waits.iter().filter(|&&wait| wait).count();
                    assert_eq!(
                        fx.waits_of(task).len(),
                        wait_steps,
                        "{run}: each wait step's wait stands once"
                    );
                    let effect_steps = steps - wait_steps;
                    assert_eq!(
                        fx.operations_of(task).len(),
                        effect_steps,
                        "{run}: each effect step's operation once"
                    );
                    for n in 0..steps {
                        let event = fx.event(event_of(n));
                        assert_eq!(
                            event.status,
                            EventStatus::Handled,
                            "{run}: step {n}'s event is handled"
                        );
                        assert_eq!(
                            event.task,
                            Some(task),
                            "{run}: step {n}'s event keeps its task"
                        );
                        if waits[n] {
                            let wait = fx.wait(correlations[n]).map(|wait| (wait.task, wait.state));
                            let want = Some((task, WaitState::Completed));
                            assert_eq!(
                                wait, want,
                                "{run}: step {n}'s wait is the task's and completed"
                            );
                        } else {
                            let state = fx.operation_at(task, n).state;
                            assert_eq!(
                                state,
                                OperationState::Confirmed,
                                "{run}: step {n}'s operation is confirmed"
                            );
                        }
                    }
                    first.swept(1 + steps as u64)
                },
            );
        }

        #[test]
        fn stale_fence_refused() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, STALE);
            let stale_first = stream.chance();
            let skew = stream.between(1, OFFSET_MAX_MS);
            let variant = if stale_first {
                "stale calls before the new holder's first step"
            } else {
                "stale calls after the new holder's first step"
            };
            let run = Run::new(STALE, seed, variant);
            let fx = Fixture::new(run, skew);
            let (_, task, event) = fx.finding_task();
            let first = fx.worker();
            let stale = run
                .call("claim by the first holder", first.kernel.claim(task))
                .ok();
            let request = first
                .kernel
                .request_effect(&stale, effect(0, b"the first holder's comment"));
            let operation = run.call("request_effect by the first holder", request).ok();
            let next = fx.worker();
            let lease = takeover(&fx, &next, task);
            assert!(
                lease.token > stale.token,
                "{run}: the new holder's grant raises the token"
            );
            let own = fx.correlation();
            let own_step = Step::new(vec![event], vec![wait_on(own)], vec![], StepEnd::Continue);
            let first_step = || {
                let call = "the new holder's first commit_step";
                run.call(call, next.kernel.commit_step(&lease, own_step.clone()))
                    .is(());
            };
            let held = fx.task(task);
            assert_eq!(
                held.lease_holder,
                Some(next.id),
                "{run}: the new holder holds the task"
            );
            assert_eq!(
                held.fencing_token, lease.token,
                "{run}: the task carries the new holder's token"
            );
            assert_eq!(
                held.lease_expires_at,
                Some(lease.expires_at),
                "{run}: the task carries the new expiry"
            );
            assert_eq!(
                held.state,
                TaskState::Running,
                "{run}: the task runs under the new holder"
            );
            if !stale_first {
                first_step();
            }
            let intended = fx.operation_at(task, 0);
            assert_eq!(
                intended.id, operation,
                "{run}: the first holder's operation stands"
            );
            assert_eq!(
                intended.state,
                OperationState::Intended,
                "{run}: the first holder's operation is intended"
            );
            let status = if stale_first {
                EventStatus::Pending
            } else {
                EventStatus::Handled
            };
            assert_eq!(
                fx.event(event).status,
                status,
                "{run}: the event's status before the stale calls"
            );
            let own_wait = fx.wait(own).map(|wait| wait.state);
            assert_eq!(
                own_wait,
                (!stale_first).then_some(WaitState::Open),
                "{run}: the new holder's wait"
            );
            let before = fx.snapshot();
            let (in_step, alone) = (fx.correlation(), fx.correlation());
            let stale_step = Step::new(
                vec![],
                vec![wait_on(in_step)],
                vec![effect(1, b"a stale step")],
                StepEnd::Continue,
            );
            let refused = KernelError::LeaseLost;
            let call = "commit_step by the stale holder";
            run.call(call, first.kernel.commit_step(&stale, stale_step))
                .refused(refused.clone());
            let call = "register_wait by the stale holder";
            run.call(call, first.kernel.register_wait(&stale, wait_on(alone)))
                .refused(refused.clone());
            let call = "request_effect by the stale holder";
            let request = first
                .kernel
                .request_effect(&stale, effect(2, b"a stale request"));
            run.call(call, request).refused(refused.clone());
            let call = "dispatch by the stale holder";
            run.call(call, first.kernel.dispatch(&stale, operation))
                .refused(refused);
            assert_eq!(
                fx.snapshot(),
                before,
                "{run}: the stale calls change no record and no store version"
            );
            assert_eq!(
                fx.row(&Key::Wait(in_step)),
                None,
                "{run}: the stale step's wait is absent"
            );
            assert_eq!(
                fx.row(&Key::Wait(alone)),
                None,
                "{run}: the stale registration's wait is absent"
            );
            let destinations: Vec<_> = fx
                .operations_of(task)
                .into_iter()
                .map(|held| held.destination)
                .collect();
            assert_eq!(
                destinations,
                vec![destination(0)],
                "{run}: the stale effects' operations are absent"
            );
            for to in 0..3 {
                assert_eq!(
                    fx.base.destination().sends(&destination(to)),
                    vec![],
                    "{run}: destination {to} sees no send"
                );
            }
            if stale_first {
                first_step();
            }
            let handled = fx.event(event);
            assert_eq!(
                handled.status,
                EventStatus::Handled,
                "{run}: the new holder's step handles the event"
            );
            assert_eq!(handled.task, Some(task), "{run}: the event keeps its task");
            let wait = fx.wait(own).map(|wait| (wait.task, wait.state));
            assert_eq!(
                wait,
                Some((task, WaitState::Open)),
                "{run}: the new holder's wait stands open"
            );
            let held = fx.task(task);
            assert_eq!(
                held.lease_holder,
                Some(next.id),
                "{run}: the new holder still holds the task"
            );
            assert_eq!(
                held.fencing_token, lease.token,
                "{run}: the task still carries the new holder's token"
            );
        }

        #[test]
        fn expiry_judged_by_store_clock() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, EXPIRY);
            let set_after = stream.between(1, OFFSET_MAX_MS);
            let ahead = stream.between(1, OFFSET_MAX_MS);
            let behind = stream.between(1, OFFSET_MAX_MS);
            let skew = stream.between(1, OFFSET_MAX_MS);
            let run = Run::new(
                EXPIRY,
                seed,
                "workers' clocks ahead of and behind the stored expiry",
            );
            let fx = Fixture::new(run, skew);
            let (_, task, _) = fx.finding_task();
            let set = Timestamp::from_millis(STORE_START_MS.wrapping_add(set_after));
            fx.set_store_clock(set);
            let first = fx.worker();
            let lease = run
                .call("claim by the first worker", first.kernel.claim(task))
                .ok();
            let held = fx.task(task);
            let Some(expiry) = held.lease_expires_at else {
                panic!("{run}: the granted claim stores no expiry");
            };
            let latest = set.as_millis().wrapping_add(LEASE_TERM_MS);
            assert!(
                expiry > set && expiry.as_millis() <= latest,
                "{run}: the stored expiry {expiry:?} lies after the store time {set:?} and within the lease term"
            );
            assert_eq!(
                lease.expires_at, expiry,
                "{run}: the lease carries the stored expiry"
            );
            assert_eq!(
                held.lease_holder,
                Some(first.id),
                "{run}: the first worker holds the task"
            );
            let early = fx.worker_clocked(Timestamp::from_millis(
                expiry.as_millis().wrapping_add(ahead),
            ));
            fx.set_store_clock(Timestamp::from_millis(expiry.as_millis().wrapping_sub(1)));
            let unrefused = fx.row(&Key::Task(task));
            let call =
                "claim one millisecond before the stored expiry by a worker whose clock is past it";
            run.call(call, early.kernel.claim(task))
                .refused(KernelError::LeaseHeld);
            assert_eq!(
                fx.row(&Key::Task(task)),
                unrefused,
                "{run}: the refused claim leaves the task as it was"
            );
            let late = fx.worker_clocked(Timestamp::from_millis(
                expiry.as_millis().wrapping_sub(behind),
            ));
            let granted = takeover(&fx, &late, task);
            assert!(
                granted.token > lease.token,
                "{run}: the grant raises the token"
            );
            assert!(
                granted.expires_at > expiry,
                "{run}: the grant's expiry lies past the old one"
            );
            let taken = fx.task(task);
            assert_eq!(
                taken.lease_holder,
                Some(late.id),
                "{run}: the worker whose clock is behind holds the task"
            );
            assert_eq!(
                taken.lease_expires_at,
                Some(granted.expires_at),
                "{run}: the task carries the new expiry"
            );
        }
    }
}
