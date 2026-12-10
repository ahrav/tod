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
    use std::cell::{Cell, RefCell};
    use std::fmt::{self, Debug};

    use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
    use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{
        Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost,
        DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, Key, Operation,
        OperationId, OperationState, Position, Scope, ScopeId, Serves, SourceCursor, SourceId,
        Subject, SubjectId, SubjectKind, Task, TaskId, TaskState, Timestamp, Trigger, Wait,
        WorkerId,
    };
    use tod_core::verbs::{EffectRequest, IntakeOutcome, LEASE_TERM_MS, Lease, WaitRequest};
    use tod_kernel::{Kernel, KernelError};

    /// `TOD_SEED` as a decimal unsigned 64-bit value, 0 when unset. Every case reads it first, so a set value
    /// that does not parse fails every case.
    fn tod_seed() -> u64 {
        let Some(text) = std::env::var_os("TOD_SEED") else {
            return 0;
        };
        let text = text.to_string_lossy();
        let digits = text.bytes().all(|byte| byte.is_ascii_digit());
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

        /// A value in `low..=high`, from one draw. The full range `0..=u64::MAX` returns the draw itself.
        fn between(&mut self, low: u64, high: u64) -> u64 {
            assert!(low <= high, "the range {low}..={high} is inverted");
            let draw = self.draw();
            match (high - low).checked_add(1) {
                Some(span) => low + draw % span,
                None => draw,
            }
        }

        /// An index below `len`, from one draw.
        #[track_caller]
        fn index(&mut self, len: usize) -> usize {
            assert!(len > 0, "an index below 0 was drawn");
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
        fn call<T>(self, call: &str, got: Result<T, KernelError>) -> Call<'_, T> {
            Call {
                run: self,
                call,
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
    #[must_use = "a verb result is asserted where the call is made"]
    struct Call<'a, T> {
        run: Run,
        call: &'a str,
        got: Result<T, KernelError>,
    }

    impl<T: Debug + PartialEq> Call<'_, T> {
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

    /// `task` and `to` identify an expected operation by task and destination index.
    #[derive(Debug)]
    struct Intent {
        task: TaskId,
        to: usize,
        hash: ContentHash,
        id: Option<OperationId>,
        started: bool,
        stored: bool,
        state: Option<OperationState>,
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
        intents: RefCell<Vec<Intent>>,
    }

    impl Fixture {
        /// Fresh in-memory ports from the run's seed with the store's clock at `STORE_START_MS`, each default
        /// worker's clock set `skew` milliseconds or more from `STORE_START_MS`, and one scope with its registered
        /// source. The scope reads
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
                intents: RefCell::new(Vec::new()),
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

        /// Each worker shares the store and initializes its own clock relative to `STORE_START_MS`: later for odd
        /// ordinals, earlier for even ones.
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
                armed: false,
                writing_calls: Cell::new(0),
            }
        }

        /// The worker the kill sweep kills: in a kill run its store handle refuses every commit after the run's
        /// kill point.
        fn killable(&self) -> Worker {
            let mut worker = self.worker();
            if let Some(commits) = self.run.kill {
                worker.ports.record_store().kill_after(commits);
                worker.armed = true;
            }
            worker
        }

        fn push(&self, arrival: Arrival) -> Position {
            self.pushes.set(self.pushes.get() + 1);
            self.base.intake().push(&self.source, arrival)
        }

        /// Calls `intake` on `kernel` until a call returns no stored event and no duplicate, and returns the
        /// events the calls stored, in order. Each call is asserted to succeed.
        #[track_caller]
        fn intake_settled(&self, kernel: &Kernel, max: usize) -> Vec<EventId> {
            let drained = self.drain(max, |name| {
                Some(self.run.call(name, kernel.intake(&self.source, max)).ok())
            });
            drained.unwrap_or_default()
        }

        /// The bounded loop of `intake` calls with `max` set to `max`: `one` makes one named call, and the loop
        /// stops after a call that stores no event and counts no duplicate, returning the events the calls stored,
        /// or where `one` returns `None`.
        #[track_caller]
        fn drain(
            &self,
            max: usize,
            mut one: impl FnMut(&str) -> Option<IntakeOutcome>,
        ) -> Option<Vec<EventId>> {
            let bound = self.pushes.get() + 2;
            let mut stored = Vec::new();
            for call in 1..=bound {
                let name = format!("intake({}, {max}), call {call}", self.source.as_str());
                let outcome = one(&name)?;
                if outcome.stored.is_empty() && outcome.duplicates == 0 {
                    return Some(stored);
                }
                stored.extend(outcome.stored);
            }
            panic!(
                "{}: intake stored or skipped deliveries on each of {bound} calls",
                self.run
            );
        }

        /// A task made through intake and bind from one arrival, keyed `key`, whose first subject is a new
        /// finding, with the arrival's event bound to it.
        #[track_caller]
        fn finding_task(&self, key: &str) -> (SubjectId, TaskId, EventId) {
            let subject = self.subject();
            self.push(arrival(key, "finding", vec![subject], key.as_bytes()));
            let stored = self.intake_settled(&self.host, COMMIT_BOUND);
            let read = self.event_keyed(key);
            assert_eq!(
                stored,
                vec![read.id],
                "{}: intake stores the one event of {key}",
                self.run
            );
            let task = self.bind_finding(&read, subject, "");
            (subject, task, read.id)
        }

        /// The stored event `read` came from the registered source and took its scope and compartment.
        #[track_caller]
        fn placed(&self, read: &Event, what: &str) {
            assert_eq!(
                (read.delivery_id.source(), read.scope, read.compartment),
                (&self.source, self.scope, self.compartment),
                "{}: {what} holds the registered source, its scope and its compartment",
                self.run
            );
        }

        /// `read` is the observer's read of the event before the bind; `what` names the event in the messages.
        #[track_caller]
        fn bind_finding(&self, read: &Event, finding: SubjectId, what: &str) -> TaskId {
            let run = self.run;
            let event = read.id;
            self.placed(read, &format!("the event to bind{what}"));
            let call = format!("bind({event:?}){what}");
            let Some(task) = run.call(&call, self.host.bind(event)).ok() else {
                panic!("{run}: {call} left the finding's event unbound");
            };
            let made = self.task(task);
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
                (made.scope, made.compartment),
                (read.scope, read.compartment),
                "{run}: {call} takes the event's scope and compartment"
            );
            assert_eq!(
                self.event(event).task,
                Some(task),
                "{run}: {call} stores the task on the event"
            );
            made.id
        }

        fn set_store_clock(&self, at: Timestamp) {
            self.observer.record_store().set(at);
        }

        /// The store's clock, read by the observer to bound an assertion.
        fn store_now(&self) -> Timestamp {
            match self.observer.ports().record_store.now() {
                Ok(now) => now,
                Err(error) => panic!("{}: the store's clock failed: {error:?}", self.run),
            }
        }

        /// The records of `kind` with their store versions, in key order, read by the observer.
        #[track_caller]
        fn rows(&self, kind: RecordKind) -> Vec<(Record, u64)> {
            let rows = self.scanned(kind);
            if matches!(kind, RecordKind::Operation) {
                self.judge_operations(&rows);
            }
            rows
        }

        fn scanned(&self, kind: RecordKind) -> Vec<(Record, u64)> {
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
        #[track_caller]
        fn row(&self, key: &Key) -> Option<(Record, u64)> {
            if matches!(key, Key::Operation(_)) {
                self.judge_operations(&self.scanned(RecordKind::Operation));
            }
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

        #[track_caller]
        fn judge_operations(&self, rows: &[(Record, u64)]) {
            let run = self.run;
            let mut intents = self.intents.borrow_mut();
            if intents.is_empty() {
                return;
            }
            let mut seen = vec![false; intents.len()];
            for (record, _) in rows {
                let Record::Operation(operation) = record else {
                    panic!("{run}: a scan of operations read {record:?}");
                };
                let by_id = intents
                    .iter()
                    .position(|intent| intent.id == Some(operation.id));
                let by_place = || {
                    intents.iter().position(|intent| {
                        intent.started
                            && intent.id.is_none()
                            && intent.task == operation.task
                            && destination(intent.to) == operation.destination
                    })
                };
                let Some(n) = by_id.or_else(by_place) else {
                    panic!(
                        "{run}: the stored operation {operation:?} is none of the expected operations whose call has started {intents:?}"
                    );
                };
                assert!(
                    !seen[n],
                    "{run}: a second row {operation:?} stands for the expected operation {:?}",
                    intents[n]
                );
                seen[n] = true;
                let intent = &mut intents[n];
                intent.id = Some(operation.id);
                intent.stored = true;
                assert_eq!(
                    (
                        operation.task,
                        &operation.destination,
                        operation.payload_hash,
                        operation.scope,
                        operation.compartment,
                    ),
                    (
                        intent.task,
                        &destination(intent.to),
                        intent.hash,
                        self.scope,
                        self.compartment,
                    ),
                    "{run}: the operation {:?} names the task, destination, hash, scope and compartment of its request",
                    operation.id
                );
                if let Some(state) = intent.state {
                    assert_eq!(
                        operation.state, state,
                        "{run}: the operation {:?} stands in the state the case fixes",
                        operation.id
                    );
                    self.holds_receipt_of(operation, state, "at an observer read");
                }
            }
            for (intent, seen) in intents.iter_mut().zip(seen) {
                assert!(
                    seen || !intent.stored,
                    "{run}: the expected operation {intent:?} stood at an earlier read and is gone"
                );
                if !seen && intent.id.is_none() {
                    intent.started = false;
                }
            }
        }

        #[track_caller]
        fn holds_receipt_of(&self, operation: &Operation, state: OperationState, when: &str) {
            let to = self.base.destination();
            let writes = to.writes(&operation.destination);
            let mut under = writes
                .iter()
                .filter(|write| write.operation_id() == operation.id);
            if state == OperationState::Intended {
                let sends = to.sends(&operation.destination);
                assert!(
                    !sends.contains(&operation.id) && under.clone().next().is_none(),
                    "{}: {when}, the intended operation {:?} has no send and no write, where the destination holds the sends {sends:?} and the writes {writes:?}",
                    self.run,
                    operation.id
                );
            }
            let receipt = if state == OperationState::Confirmed {
                let (Some(write), None) = (under.next(), under.next()) else {
                    panic!(
                        "{}: {when}, the destination holds {writes:?} for the confirmed operation {:?}",
                        self.run, operation.id
                    );
                };
                Some(write.receipt())
            } else {
                None
            };
            assert_eq!(
                operation.receipt.as_ref(),
                receipt,
                "{}: {when}, the operation {:?} holds the receipt of its state {state:?}",
                self.run,
                operation.id
            );
        }

        fn intend(&self, task: TaskId, to: usize, wording: &[u8]) {
            let mut intents = self.intents.borrow_mut();
            assert!(
                !intents
                    .iter()
                    .any(|intent| (intent.task, intent.to) == (task, to)),
                "{}: the case declares task {task:?} at {} twice",
                self.run,
                DESTINATIONS[to]
            );
            intents.push(Intent {
                task,
                to,
                hash: ContentHash::of(wording),
                id: None,
                started: false,
                stored: false,
                state: Some(OperationState::Intended),
            });
        }

        #[track_caller]
        fn intent<T>(&self, task: TaskId, to: usize, change: impl FnOnce(&mut Intent) -> T) -> T {
            let mut intents = self.intents.borrow_mut();
            let found = intents
                .iter_mut()
                .find(|intent| (intent.task, intent.to) == (task, to));
            let Some(intent) = found else {
                panic!(
                    "{}: the case declares no operation of task {task:?} at {}",
                    self.run, DESTINATIONS[to]
                );
            };
            change(intent)
        }

        /// The call that may create the operation of `task` at `to` runs next: from here a read takes a row of
        /// that task and destination for it, and before it such a row matches no expected operation. The stored
        /// operations are judged before the mark is set, and a read that finds no row for an operation whose id
        /// is still unknown clears its mark, so a retried call is marked again.
        #[track_caller]
        fn starts(&self, task: TaskId, to: usize) {
            self.judge_operations(&self.scanned(RecordKind::Operation));
            self.intent(task, to, |intent| intent.started = true);
        }

        #[track_caller]
        fn requested(&self, task: TaskId, to: usize, wording: &[u8], id: OperationId, what: &str) {
            let run = self.run;
            self.intent(task, to, |intent| {
                assert!(intent.started, "{run}: the case starts {what} before it");
                if let Some(known) = intent.id {
                    assert_eq!(
                        id, known,
                        "{run}: {what} returns the id the case holds for its task and destination"
                    );
                }
                intent.id = Some(id);
                match (intent.stored, intent.state) {
                    (false, _) | (true, Some(OperationState::Intended)) => {
                        intent.hash = ContentHash::of(wording);
                        intent.state = Some(OperationState::Intended);
                    }
                    (true, Some(_)) => {}
                    (true, None) => {
                        panic!("{run}: the case fixes the operation's state before {what}")
                    }
                }
                intent.stored = true;
            });
            self.operations();
        }

        #[track_caller]
        fn stepped(&self, task: TaskId, to: usize) {
            let run = self.run;
            self.intent(task, to, |intent| {
                assert!(
                    intent.started,
                    "{run}: the case starts the step before it commits"
                );
                intent.stored = true;
            });
            self.operations();
        }

        fn fix(&self, id: OperationId, state: Option<OperationState>) {
            let mut intents = self.intents.borrow_mut();
            if let Some(intent) = intents.iter_mut().find(|intent| intent.id == Some(id)) {
                intent.state = state;
            }
        }

        /// Every stored record with its store version, by kind and then by key.
        fn snapshot(&self) -> Vec<(Record, u64)> {
            RecordKind::ALL
                .into_iter()
                .flat_map(|kind| self.rows(kind))
                .collect()
        }

        /// The task `id`, whose two lease fields are both set or both empty (decision 3).
        #[track_caller]
        fn task(&self, id: TaskId) -> Task {
            let Some((Record::Task(task), _)) = self.row(&Key::Task(id)) else {
                panic!("{}: the store holds no task {id:?}", self.run);
            };
            assert_eq!(
                task.lease_holder.is_some(),
                task.lease_expires_at.is_some(),
                "{}: task {id:?} holds half a lease: {task:?}",
                self.run
            );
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
        fn records<T>(
            &self,
            kind: RecordKind,
            pick: fn(Record) -> Result<T, Box<Record>>,
        ) -> Vec<T> {
            let rows = self.rows(kind).into_iter();
            let picked = rows.map(|(record, _)| {
                pick(record).unwrap_or_else(|other| {
                    panic!("{}: a scan of {kind:?} read {other:?}", self.run)
                })
            });
            picked.collect()
        }

        fn events(&self) -> Vec<Event> {
            self.records(RecordKind::Event, |record| {
                if let Record::Event(event) = record {
                    Ok(event)
                } else {
                    Err(Box::new(record))
                }
            })
        }

        fn waits_of(&self, task: TaskId) -> Vec<Wait> {
            let mut waits = self.records(RecordKind::Wait, |record| {
                if let Record::Wait(wait) = record {
                    Ok(wait)
                } else {
                    Err(Box::new(record))
                }
            });
            waits.retain(|wait| wait.task == task);
            waits
        }

        fn operations(&self) -> Vec<Operation> {
            self.records(RecordKind::Operation, |record| {
                if let Record::Operation(operation) = record {
                    Ok(operation)
                } else {
                    Err(Box::new(record))
                }
            })
        }

        fn operations_of(&self, task: TaskId) -> Vec<Operation> {
            let mut operations = self.operations();
            operations.retain(|operation| operation.task == task);
            operations
        }

        /// Step `n` has a continuation if `wait` identifies a stored wait or, when `wait` is `None`, an
        /// operation exists at the destination of index `n`. Every continuation found names `task`.
        #[track_caller]
        fn continued(
            &self,
            task: TaskId,
            n: usize,
            wait: Option<CorrelationId>,
            what: &str,
        ) -> bool {
            let run = self.run;
            if let Some(correlation) = wait {
                let held = self.wait(correlation);
                if let Some(held) = &held {
                    assert_eq!(held.task, task, "{run}: {what}'s wait names its task");
                }
                return held.is_some();
            }
            let mut found = self.operations();
            found.retain(|operation| operation.destination == destination(n));
            for held in &found {
                assert_eq!(held.task, task, "{run}: {what}'s operation names its task");
            }
            !found.is_empty()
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

        /// At a kill cut, each stored operation stands at the destination of a step in `effects` and names that
        /// step's task. Each such destination holds at most one operation.
        #[track_caller]
        fn operations_placed(&self, effects: &[(usize, TaskId)]) {
            let run = self.run;
            let operations = self.operations();
            for operation in &operations {
                let step = effects
                    .iter()
                    .find(|&&(n, _)| operation.destination == destination(n));
                let Some(&(n, task)) = step else {
                    panic!(
                        "{run}: the operation {operation:?} stands at no effect step's destination"
                    );
                };
                assert_eq!(
                    operation.task, task,
                    "{run}: the operation at step {n}'s destination names its task"
                );
            }
            for &(n, _) in effects {
                let here = operations
                    .iter()
                    .filter(|operation| operation.destination == destination(n))
                    .count();
                assert!(
                    here <= 1,
                    "{run}: step {n}'s destination holds {here} operations"
                );
            }
        }

        /// The one task that serves the finding `subject`, found by the observer's scan.
        #[track_caller]
        fn task_serving(&self, subject: SubjectId) -> TaskId {
            let tasks = self.records(RecordKind::Task, |record| {
                if let Record::Task(task) = record {
                    Ok(task)
                } else {
                    Err(Box::new(record))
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

        /// The operation `id` stands in `state` after `what`, read through the observer: `Confirmed` with the
        /// receipt of the destination's one write under the id, `Intended` with no receipt and no send or write
        /// under the id, any other state with no receipt.
        #[track_caller]
        fn stands(&self, id: OperationId, state: OperationState, what: &str) {
            let run = self.run;
            self.fix(id, Some(state));
            let Some((Record::Operation(operation), _)) = self.row(&Key::Operation(id)) else {
                panic!("{run}: no operation {id:?} stands after {what}");
            };
            assert_eq!(
                operation.state, state,
                "{run}: the operation's state after {what}"
            );
            self.holds_receipt_of(&operation, state, &format!("after {what}"));
        }

        /// Destinations outside `used` have empty send and write histories.
        #[track_caller]
        fn quiet_beyond(&self, used: &[usize]) {
            let to = self.base.destination();
            for index in (0..DESTINATIONS.len()).filter(|index| !used.contains(index)) {
                let quiet = (
                    to.sends(&destination(index)),
                    to.writes(&destination(index)),
                );
                assert_eq!(
                    quiet,
                    (vec![], vec![]),
                    "{}: {} sees no send and holds no write",
                    self.run,
                    DESTINATIONS[index]
                );
            }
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
        /// Set on the killable worker of a kill run.
        armed: bool,
        writing_calls: Cell<u64>,
    }

    impl Worker {
        /// One call of a writing verb. The call is asserted against `want` or, where `want` is `None`, as a
        /// success; on the armed worker of a kill run the result stands unasserted and the worker stops at its
        /// first error.
        #[track_caller]
        #[must_use]
        fn call<T: Debug + PartialEq>(
            &self,
            call: &str,
            got: Result<T, KernelError>,
            want: Option<T>,
        ) -> Option<T> {
            self.writing_calls.set(self.writing_calls.get() + 1);
            if self.armed {
                return got.ok();
            }
            let call = self.run.call(call, got);
            Some(match want {
                Some(want) => call.is(want),
                None => call.ok(),
            })
        }

        /// What this worker's run reports to the kill sweep.
        fn swept(&self) -> Swept {
            Swept {
                commits: self.ports.record_store().commits(),
                killed: self.ports.record_store().killed(),
                writing_calls: self.writing_calls.get(),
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
    /// counts that worker's commits `n` and asserts at least as many commits as writing verb calls; then `body`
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

    /// `expiry` lies after `at`, the store time at which a claim ran, and at most one lease term past it.
    #[track_caller]
    fn expiry_within_term(fx: &Fixture, call: &str, at: Timestamp, expiry: Timestamp) {
        let latest = at.as_millis().wrapping_add(LEASE_TERM_MS);
        assert!(
            expiry > at && expiry.as_millis() <= latest,
            "{}: {call} at {at:?} sets the expiry {expiry:?} within the lease term",
            fx.run
        );
    }

    /// The takeover. Where the observer reads a holder on `task`, the store's clock moves to at least one
    /// millisecond past the stored expiry; then `worker` claims the task. On both paths the grant's token lies
    /// above the token read before the claim, the task stores the grant's holder, token and expiry, and the
    /// expiry lies within one lease term of the store time at which the claim ran. The claim commits one put on
    /// the task: every other record and its version, and every destination's sends and writes, read just before
    /// the claim, stand unchanged after it.
    #[track_caller]
    fn takeover(fx: &Fixture, worker: &Worker, task: TaskId) -> Lease {
        let run = fx.run;
        let held = fx.task(task);
        if let (Some(_), Some(expiry)) = (held.lease_holder, held.lease_expires_at) {
            fx.set_store_clock(Timestamp::from_millis(expiry.as_millis().wrapping_add(1)));
        }
        let at = fx.store_now();
        let call = format!("claim({task:?}) in a takeover");
        let others = || {
            let mut rows = fx.snapshot();
            rows.retain(|(record, _)| !matches!(record, Record::Task(stored) if stored.id == task));
            let to = fx.base.destination();
            let histories: Vec<_> = (0..DESTINATIONS.len())
                .map(|index| {
                    (
                        to.sends(&destination(index)),
                        to.writes(&destination(index)),
                    )
                })
                .collect();
            (rows, histories)
        };
        let before = others();
        let lease = run.call(&call, worker.kernel.claim(task)).ok();
        assert!(
            others() == before,
            "{run}: {call} changes no record but the task and reaches no destination"
        );
        assert_eq!(lease.task, task, "{run}: {call} leases the task");
        assert!(
            lease.token > held.fencing_token,
            "{run}: {call} raises the token above the stored one"
        );
        let taken = fx.task(task);
        assert_eq!(
            (
                taken.lease_holder,
                taken.fencing_token,
                taken.lease_expires_at
            ),
            (Some(worker.id), lease.token, Some(lease.expires_at)),
            "{run}: the task stores the lease of {call}"
        );
        expiry_within_term(fx, &call, at, lease.expires_at);
        lease
    }

    /// I1: a source cursor and a source acknowledgement advance only after durable intake, and an inbox event is
    /// marked handled in the same commit as the wait or the operation intent that continues it.
    mod i1 {
        use std::collections::BTreeSet;

        use tod_core::ports::intake::COMMIT_BOUND;
        use tod_core::records::{
            ContentHash, CorrelationId, DeliveryKey, Event, EventId, EventStatus, OperationState,
            Position, SubjectId, TaskId, TaskState, WaitState,
        };
        use tod_core::verbs::{Step, StepEnd};

        use super::{
            Fixture, OFFSET_MAX_MS, Run, Stream, WAIT_DEADLINE_MS, Worker, arrival, destination,
            effect, kill_sweep, takeover, tod_seed, wait_on,
        };

        const CURSOR: &str = "invariant::i1::cursor_after_durable_intake";
        const HANDLED: &str = "invariant::i1::handled_mark_shares_transaction";

        const FINDING_PAYLOAD: &[u8] = b"a finding that needs a continuation";

        fn delivery_key(n: usize) -> DeliveryKey {
            DeliveryKey::new(&format!("delivery-{n}")).expect("a valid delivery key")
        }

        /// Deliveries 0 and 1 carry equal bytes, so on a schedule of four or more deliveries, which pushes both,
        /// an intake that dedupes by payload drops a delivery.
        fn delivery_payload(n: usize) -> Vec<u8> {
            format!("the payload of delivery {}", n.max(1)).into_bytes()
        }

        #[test]
        fn cursor_after_durable_intake() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, CURSOR);
            let total = 3 + stream.index(6);
            let distinct = total - 2;
            let batch = 2 + stream.index(distinct.min(3));
            let mut pushes: Vec<usize> = (0..distinct).collect();
            stream.shuffle(&mut pushes);
            let original = stream.index(batch - 1);
            let copy = original + 1 + stream.index(batch - 1 - original);
            pushes.insert(copy, pushes[original]);
            let across = pushes[stream.index(batch)];
            let later = batch + stream.index(pushes.len() + 1 - batch);
            pushes.insert(later, across);
            let skew = stream.between(1, OFFSET_MAX_MS);
            let first_bytes = |key: &DeliveryKey| {
                let n = (0..distinct).find(|&n| &delivery_key(n) == key);
                n.map(delivery_payload)
            };
            kill_sweep(Run::new(CURSOR, seed, "kill sweep, clean run"), |run| {
                let fx = Fixture::new(run, skew);
                let mut issued = vec![fx.cursor().position];
                for (index, &n) in pushes.iter().enumerate() {
                    let key = delivery_key(n);
                    let bytes = if index == copy || index == later {
                        format!("repeat of delivery {n} at push {index}").into_bytes()
                    } else {
                        delivery_payload(n)
                    };
                    issued.push(fx.push(arrival(key.as_str(), "build", vec![], &bytes)));
                }
                let first = fx.killable();
                take_in(&fx, &first, batch, &issued);
                covered_deliveries_are_durable(&fx, &issued, &first_bytes);
                let next = fx.worker();
                take_in(&fx, &next, batch, &issued);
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
                    pending_with_first_payload(&fx, event, &first_bytes);
                }
                let pushed: Vec<DeliveryKey> = pushes.iter().map(|&n| delivery_key(n)).collect();
                let intake = fx.base.intake();
                let positions = [
                    ("stored", fx.cursor().position),
                    ("acknowledged", intake.acked(&fx.source)),
                ];
                let tail = issued.last().copied();
                for (what, position) in positions {
                    assert_eq!(
                        Some(position),
                        tail,
                        "{run}: the {what} position is the last push's"
                    );
                    let covered = intake.delivered_through(&fx.source, position);
                    assert_eq!(
                        covered, pushed,
                        "{run}: the {what} position covers every push"
                    );
                }
                fx.quiet_beyond(&[]);
                first.swept()
            });
        }

        /// `position` is one the intake issued: the registered start where it covers no delivery, else the
        /// position the push of the last delivery it covers returned.
        #[track_caller]
        fn issued_position(fx: &Fixture, issued: &[Position], what: &str, position: Position) {
            let covered = fx
                .base
                .intake()
                .delivered_through(&fx.source, position)
                .len();
            assert_eq!(
                issued.get(covered),
                Some(&position),
                "{}: the {what} position {position:?} covers {covered} deliveries",
                fx.run
            );
        }

        /// `worker` calls `intake` with `max` set to `batch` until a call returns no stored event and no
        /// duplicate. Unless the worker is the armed one of a kill run, each call is asserted against the
        /// deliveries it consumed from the stored position, read through the intake's `delivered_through`, with
        /// the keys of the events the observer reads at the start counted as stored.
        fn take_in(fx: &Fixture, worker: &Worker, batch: usize, issued: &[Position]) -> Option<()> {
            let run = fx.run;
            let intake = fx.base.intake();
            let source = fx.cursor().source;
            let mut stored_keys: BTreeSet<DeliveryKey> = fx
                .events()
                .into_iter()
                .map(|event| event.delivery_id.key().clone())
                .collect();
            let drained = fx.drain(batch, |name| {
                let before = intake
                    .delivered_through(&fx.source, fx.cursor().position)
                    .len();
                let outcome = worker.call(name, worker.kernel.intake(&source, batch), None)?;
                if !worker.armed {
                    issued_position(fx, issued, name, outcome.position);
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
                        outcome.duplicates,
                        consumed.len() - new.len(),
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
                    if outcome.stored.is_empty() && outcome.duplicates == 0 {
                        assert_eq!(
                            Some(&outcome.position),
                            issued.last(),
                            "{run}: {name} reports drained only after the final push"
                        );
                    }
                    stored_keys.extend(new);
                }
                Some(outcome)
            });
            drained.map(|_| ())
        }

        /// At a cut: the stored and the acknowledged positions are positions the intake issued, the
        /// acknowledgement covers no more than the stored position, the events are exactly one for each distinct
        /// delivery at or before the stored position, and each event's blob holds the first pushed bytes of its
        /// delivery under the registered compartment.
        fn covered_deliveries_are_durable(
            fx: &Fixture,
            issued: &[Position],
            first_bytes: &dyn Fn(&DeliveryKey) -> Option<Vec<u8>>,
        ) {
            let run = fx.run;
            let intake = fx.base.intake();
            let stored = fx.cursor().position;
            let acked = intake.acked(&fx.source);
            issued_position(fx, issued, "stored", stored);
            issued_position(fx, issued, "acknowledged", acked);
            let through_stored = intake.delivered_through(&fx.source, stored);
            let through_acked = intake.delivered_through(&fx.source, acked);
            assert!(
                through_acked.len() <= through_stored.len(),
                "{run}: the acknowledgement covers {} deliveries and the stored position {}",
                through_acked.len(),
                through_stored.len()
            );
            let events = fx.events();
            let mut held: Vec<DeliveryKey> = events
                .iter()
                .map(|event| event.delivery_id.key().clone())
                .collect();
            held.sort();
            let covered: BTreeSet<DeliveryKey> = through_stored.into_iter().collect();
            let want: Vec<DeliveryKey> = covered.into_iter().collect();
            assert_eq!(
                held, want,
                "{run}: the events are one for each delivery at or before the stored position"
            );
            for event in &events {
                pending_with_first_payload(fx, event, first_bytes);
            }
        }

        fn pending_with_first_payload(
            fx: &Fixture,
            event: &Event,
            first_bytes: &dyn Fn(&DeliveryKey) -> Option<Vec<u8>>,
        ) {
            let key = event.delivery_id.key();
            fx.placed(event, &format!("the event of {key:?}"));
            assert_eq!(
                event.status,
                EventStatus::Pending,
                "{}: intake leaves delivery {key:?} pending",
                fx.run
            );
            let bytes = fx
                .base
                .ports()
                .blob_store
                .get(fx.compartment, &event.payload_hash);
            assert_eq!(
                bytes,
                Ok(first_bytes(key)),
                "{}: the blob store holds the first pushed bytes of {key:?}",
                fx.run
            );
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
                    fx.push(arrival(&key, "finding", vec![finding], FINDING_PAYLOAD));
                }
                let stored = fx.intake_settled(&fx.host, COMMIT_BOUND);
                assert_eq!(
                    stored.len(),
                    count,
                    "{run}: intake stores one event for each arrival"
                );
                events_are_pushed(&fx, &findings, "after intake");
                let mut bound: Vec<(usize, EventId, TaskId)> = Vec::new();
                for (n, &finding) in findings.iter().enumerate() {
                    let read = event_of(&fx, &findings, n);
                    assert!(
                        stored.contains(&read.id),
                        "{run}: intake returned event {n} as stored"
                    );
                    let task = fx.bind_finding(&read, finding, &format!(" of event {n}"));
                    let after = event_of(&fx, &findings, n);
                    assert_eq!(
                        (after.id, after.task),
                        (read.id, Some(task)),
                        "{run}: the bind of event {n} keeps its event and stores its task"
                    );
                    if !waits[n] {
                        fx.intend(task, n, &comment(n));
                    }
                    bound.push((n, read.id, task));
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
                        fx.starts(bound[n].2, n);
                        Step::new(
                            vec![event],
                            vec![],
                            vec![effect(n, &comment(n))],
                            StepEnd::Continue,
                        )
                    }
                };
                let first = fx.killable();
                let committed = |n: usize, task: TaskId| {
                    if !waits[n] {
                        fx.stepped(task, n);
                    }
                };
                continue_each(&first, &order, &bound, &step, &committed);
                events_are_pushed(&fx, &findings, "at the cut");
                let effects: Vec<(usize, TaskId)> = bound
                    .iter()
                    .filter(|&&(n, _, _)| !waits[n])
                    .map(|&(n, _, task)| (n, task))
                    .collect();
                fx.operations_placed(&effects);
                for &(n, event, task) in &bound {
                    let read = fx.event(event);
                    names_its_finding(&fx, &findings, n, &read);
                    let handled = read.status == EventStatus::Handled;
                    assert!(
                        handled || run.kill.is_some(),
                        "{run}: the clean run handles event {n} before any takeover"
                    );
                    let continued = fx.continued(
                        task,
                        n,
                        waits[n].then_some(correlations[n]),
                        &format!("event {n}"),
                    );
                    assert_eq!(
                        handled, continued,
                        "{run}: event {n} is handled exactly when its continuation exists"
                    );
                    if handled {
                        one_continuation(&fx, n, task, waits[n].then_some(correlations[n]));
                    } else {
                        assert_eq!(
                            (fx.waits_of(task), fx.operations_of(task)),
                            (vec![], vec![]),
                            "{run}: pending event {n}'s task has no continuation"
                        );
                        assert_ne!(
                            fx.task(task).state,
                            TaskState::Waiting,
                            "{run}: event {n}'s task cannot park before its wait exists"
                        );
                    }
                }
                let next = fx.worker();
                for n in 0..count {
                    let read = event_of(&fx, &findings, n);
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
                    committed(n, task);
                    events_are_pushed(&fx, &findings, &format!("after {call}"));
                }
                events_are_pushed(&fx, &findings, "after recovery");
                for &(n, event, task) in &bound {
                    let read = event_of(&fx, &findings, n);
                    assert_eq!(read.id, event, "{run}: event {n} keeps one event");
                    assert_eq!(
                        read.status,
                        EventStatus::Handled,
                        "{run}: event {n} ends handled"
                    );
                    assert_eq!(read.task, Some(task), "{run}: event {n} keeps its task");
                    one_continuation(&fx, n, task, waits[n].then_some(correlations[n]));
                }
                fx.quiet_beyond(&[]);
                first.swept()
            });
        }

        /// The killable worker claims the task of each event in `order` and commits the event's step.
        fn continue_each(
            first: &Worker,
            order: &[usize],
            bound: &[(usize, EventId, TaskId)],
            step: &dyn Fn(usize, EventId) -> Step,
            committed: &dyn Fn(usize, TaskId),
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
                committed(n, task);
            }
            Some(())
        }

        #[track_caller]
        fn names_its_finding(fx: &Fixture, findings: &[SubjectId], n: usize, read: &Event) {
            assert_eq!(
                (read.delivery_id.key().as_str(), read.subjects.first()),
                (format!("event-{n}").as_str(), Some(&findings[n])),
                "{}: the stored event {:?} of event {n} names the finding of its delivery key first",
                fx.run,
                read.id
            );
        }

        #[track_caller]
        fn event_of(fx: &Fixture, findings: &[SubjectId], n: usize) -> Event {
            let read = fx.event_keyed(&format!("event-{n}"));
            names_its_finding(fx, findings, n, &read);
            read
        }

        #[track_caller]
        fn events_are_pushed(fx: &Fixture, findings: &[SubjectId], when: &str) {
            let mut held: Vec<String> = fx
                .events()
                .iter()
                .map(|event| event.delivery_id.key().as_str().to_owned())
                .collect();
            held.sort();
            let mut want: Vec<String> = (0..findings.len()).map(|n| format!("event-{n}")).collect();
            want.sort();
            assert_eq!(
                held, want,
                "{}: {when}, the stored events are one for each pushed delivery key and no other",
                fx.run
            );
            for n in 0..findings.len() {
                event_of(fx, findings, n);
            }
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
                    held.deadline.as_millis(),
                    WAIT_DEADLINE_MS,
                    "{run}: event {n}'s wait keeps the requested deadline"
                );
                assert_eq!(
                    fx.task(task).state,
                    TaskState::Waiting,
                    "{run}: event {n}'s task parks on its open wait"
                );
                assert_eq!(
                    operations,
                    vec![],
                    "{run}: event {n}'s task holds no operation"
                );
            } else {
                assert!(
                    matches!(fx.task(task).state, TaskState::Pending | TaskState::Running),
                    "{run}: event {n}'s continued task stays runnable"
                );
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
                assert_eq!(
                    fx.base.destination().sends(&destination(n)),
                    vec![],
                    "{run}: event {n}'s destination sees no send before a dispatch"
                );
            }
        }
    }

    /// I2: one logical action keeps one operation id across attempts, replacement workers and new wording, and
    /// the destination holds at most one write for it. An outcome that is not established is `Unknown`, never
    /// `Failed`, and is never resent blindly. A late receipt settles the operation after its task was cancelled.
    mod i2 {
        use std::cell::Cell;

        use tod_core::ports::record_store::{Record, RecordKind};
        use tod_core::records::{
            ContentHash, Key, Operation, OperationId, OperationState, SubjectId, TaskId, TaskState,
        };
        use tod_core::verbs::Lease;
        use tod_kernel::KernelError;

        use super::{
            DESTINATIONS, Fixture, OFFSET_MAX_MS, Run, Stream, Worker, destination, effect,
            kill_sweep, takeover, tod_seed,
        };

        const KILL: &str = "invariant::i2::kill_around_accept_never_duplicates";
        const LATE: &str = "invariant::i2::late_receipt_settles_after_cancel";
        const DISTINCT: &str = "invariant::i2::distinct_actions_keep_distinct_ids";

        const FIRST_WORDING: &[u8] = b"Build 41 fails in the parser tests.";
        const NEW_WORDING: &[u8] = b"The parser tests fail on build 41.";
        const LAST_WORDING: &[u8] = b"Parser tests: build 41 is red.";

        /// Fields that both a new wording after dispatch and a late receipt preserve.
        fn marked_fields(operation: &Operation) -> impl PartialEq + std::fmt::Debug + '_ {
            (
                operation.id,
                operation.task,
                &operation.destination,
                operation.payload_hash,
                operation.scope,
                operation.compartment,
                operation.created_at,
                operation.schema_version,
            )
        }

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
            /// `reconcile` where it runs before the request; `None` where the successor found no record.
            reconcile_before_request: Option<OperationState>,
            /// `reconcile` where it runs after the first `dispatch`; `None` where the successor found no record.
            reconcile_after_dispatch: Option<OperationState>,
            /// The last `dispatch` of either script.
            dispatch_last: Result<OperationState, KernelError>,
            end: OperationState,
            /// The bytes the stored operation names at the end.
            named: &'static [u8],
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
                    named: NEW_WORDING,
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
                    named: NEW_WORDING,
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
                    named: FIRST_WORDING,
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
                    named: FIRST_WORDING,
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
                    named: FIRST_WORDING,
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
                    named: FIRST_WORDING,
                    held: Some(FIRST_WORDING),
                }
            } else {
                panic!(
                    "{run}: the first worker left the operation {state:?} with {writes_held} writes held"
                );
            }
        }

        /// Single-task cases require every stored operation to name `task`.
        #[track_caller]
        fn one_task_operations(fx: &Fixture, task: TaskId) -> Vec<Operation> {
            let operations = fx.operations();
            for operation in &operations {
                assert_eq!(
                    operation.task, task,
                    "{}: every stored operation names the case's one task: {operation:?}",
                    fx.run
                );
            }
            operations
        }

        #[track_caller]
        fn one_task_operation_at(fx: &Fixture, task: TaskId, to: usize) -> Operation {
            one_task_operations(fx, task);
            fx.operation_at(task, to)
        }

        /// The first worker claims the task, requests the effect at the first destination in the first wording,
        /// then `also` where it is set, and dispatches the first. Where `fault` is set the dispatch meets it: the
        /// call is the one that first meets the unknown outcome, and its result stands unasserted.
        fn first_attempt(
            fx: &Fixture,
            first: &Worker,
            task: TaskId,
            also: Option<(usize, &[u8])>,
            fault: Option<Fault>,
        ) -> Option<Lease> {
            fx.intend(task, 0, FIRST_WORDING);
            if let Some((to, wording)) = also {
                fx.intend(task, to, wording);
            }
            let lease = first.call(&format!("claim({task:?})"), first.kernel.claim(task), None)?;
            let request = effect(0, FIRST_WORDING);
            let call = "request_effect in the first wording";
            fx.starts(task, 0);
            let operation = first.call(call, first.kernel.request_effect(&lease, request), None)?;
            fx.requested(task, 0, FIRST_WORDING, operation, call);
            if let Some((to, wording)) = also {
                let call = "request_effect at the second destination";
                fx.starts(task, to);
                let request = first.kernel.request_effect(&lease, effect(to, wording));
                let second = first.call(call, request, None)?;
                fx.requested(task, to, wording, second, call);
            }
            let to = fx.base.destination();
            fx.fix(operation, None);
            match fault {
                None => {
                    let dispatched = first.kernel.dispatch(&lease, operation);
                    first.call(
                        "dispatch of the first attempt",
                        dispatched,
                        Some(OperationState::Confirmed),
                    )?;
                    if !first.armed {
                        fx.fix(operation, Some(OperationState::Confirmed));
                    }
                }
                Some(fault) => {
                    match fault {
                        Fault::LostResponse => to.lose_next_response(),
                        Fault::DroppedRequest => to.drop_next_request(),
                    }
                    let _unasserted = first.kernel.dispatch(&lease, operation);
                }
            }
            Some(lease)
        }

        /// The successor: a fresh worker with a fresh kernel, given only ids the observer reads. It runs the script
        /// the seed picked in its own wordings, taking the task over before its first fenced call, and the observer
        /// judges the stored operation after each `dispatch` and `reconcile`; then the case judges the end state.
        #[track_caller]
        fn succeed(fx: &Fixture, finding: SubjectId, request_first: bool) {
            let run = fx.run;
            let task = fx.task_serving(finding);
            let records = one_task_operations(fx, task);
            assert!(
                records.len() <= 1,
                "{run}: the first worker left the operations {records:?}"
            );
            let record = records.first().cloned();
            if let Some(stored) = &record {
                fx.fix(stored.id, Some(stored.state));
            }
            let to = fx.base.destination();
            let found = found(
                run,
                record.as_ref().map(|operation| operation.state),
                to.writes(&destination(0)).len(),
            );
            let next = fx.worker();
            let reconcile = |operation: OperationId, want: OperationState| {
                let call = format!("reconcile after finding {}", found.what);
                let before = fx.row(&Key::Operation(operation));
                let kept = matches!(
                    &before,
                    Some((Record::Operation(stored), _)) if stored.state == want
                );
                let whole = kept.then(|| fx.snapshot());
                run.call(&call, next.kernel.reconcile(operation)).is(want);
                if let Some(whole) = whole {
                    assert_eq!(
                        fx.snapshot(),
                        whole,
                        "{run}: {call} on an operation already {want:?} changes nothing"
                    );
                }
                fx.stands(operation, want, &call);
            };
            if !request_first
                && let (Some(stored), Some(before_request)) =
                    (&record, found.reconcile_before_request)
            {
                reconcile(stored.id, before_request);
            }
            let lease = takeover(fx, &next, task);
            let request = |wording: &'static [u8], what: &str| {
                let call = format!("request_effect in {what} after finding {}", found.what);
                let before = one_task_operations(fx, task);
                fx.starts(task, 0);
                let sends = to.sends(&destination(0));
                let id = run
                    .call(
                        &call,
                        next.kernel.request_effect(&lease, effect(0, wording)),
                    )
                    .ok();
                fx.requested(task, 0, wording, id, &call);
                assert_eq!(
                    to.sends(&destination(0)),
                    sends,
                    "{run}: {call} sends nothing"
                );
                let after = one_task_operations(fx, task);
                let [now] = &after[..] else {
                    panic!("{run}: {call} leaves the operations {after:?}");
                };
                assert_eq!(
                    (&now.destination, now.compartment),
                    (&destination(0), fx.compartment),
                    "{run}: {call} names the requested destination and compartment"
                );
                match before.first() {
                    Some(was) if was.state != OperationState::Intended => assert_eq!(
                        (marked_fields(now), now.state, &now.receipt),
                        (marked_fields(was), was.state, &was.receipt),
                        "{run}: {call} leaves the marked operation as it was"
                    ),
                    _ => assert_eq!(
                        (now.id, now.state, &now.receipt, now.payload_hash),
                        (
                            id,
                            OperationState::Intended,
                            &None,
                            ContentHash::of(wording)
                        ),
                        "{run}: {call} leaves the operation intended in its wording"
                    ),
                }
                id
            };
            let dispatch = |operation: OperationId,
                            what: &str,
                            want: &Result<OperationState, KernelError>| {
                let call = format!("{what} dispatch after finding {}", found.what);
                let before = fx.row(&Key::Operation(operation));
                let kept = matches!(
                    &before,
                    Some((Record::Operation(stored), _))
                        if matches!(stored.state, OperationState::Unknown | OperationState::Confirmed)
                );
                let whole = kept.then(|| fx.snapshot());
                run.call(&call, next.kernel.dispatch(&lease, operation))
                    .gives(want.clone());
                if let Some(whole) = whole {
                    assert_eq!(
                        fx.snapshot(),
                        whole,
                        "{run}: {call} on an operation already Unknown or Confirmed writes nothing"
                    );
                }
                let stored = want.clone().unwrap_or(OperationState::Unknown);
                fx.stands(operation, stored, &call);
            };
            let id = request(NEW_WORDING, "the successor's wording");
            if request_first {
                dispatch(id, "the first", &found.dispatch_first);
                if let Some(after_dispatch) = found.reconcile_after_dispatch {
                    reconcile(id, after_dispatch);
                }
            }
            dispatch(id, "the last", &found.dispatch_last);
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
            let records = one_task_operations(fx, task);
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
            assert_eq!(
                operation.payload_hash,
                ContentHash::of(found.named),
                "{run}: the operation names its bytes after finding {}",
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
            fx.quiet_beyond(&[0]);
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

        /// The first attempt as the observer reads it before any successor runs: the one operation of `task`,
        /// its state and the destination's writes, each held under the operation's id.
        #[track_caller]
        fn first_outcome(fx: &Fixture, task: TaskId) -> (OperationId, OperationState, usize) {
            let run = fx.run;
            let records = one_task_operations(fx, task);
            let [record] = &records[..] else {
                panic!("{run}: the first attempt left the operations {records:?}");
            };
            assert_eq!(
                (&record.destination, record.compartment, record.payload_hash),
                (
                    &destination(0),
                    fx.compartment,
                    ContentHash::of(FIRST_WORDING)
                ),
                "{run}: the first attempt's operation names the first destination, the case's compartment and the first wording"
            );
            let writes = fx.base.destination().writes(&destination(0));
            for write in &writes {
                assert_eq!(
                    (write.operation_id(), write.payload()),
                    (record.id, FIRST_WORDING),
                    "{run}: the first attempt's write is its operation's, in the first wording"
                );
            }
            fx.stands(record.id, record.state, "the first attempt");
            (record.id, record.state, writes.len())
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
            let accepted = Cell::new(0_u64);
            let clean = Run::new(KILL, seed, "kill sweep, clean run");
            kill_sweep(clean, |run| {
                let fx = Fixture::new(run, skew);
                let (finding, task, _) = fx.finding_task("finding");
                let first = fx.killable();
                first_attempt(&fx, &first, task, None, None);
                if run.kill.is_none() {
                    let (id, state, writes) = first_outcome(&fx, task);
                    assert_eq!(
                        (state, writes),
                        (OperationState::Confirmed, 1),
                        "{run}: the clean attempt confirms one write"
                    );
                    let sends = fx.base.destination().sends(&destination(0));
                    assert_eq!(sends, vec![id], "{run}: the clean attempt sends once");
                } else if one_task_operations(&fx, task).len() == 1 {
                    let (_, state, writes) = first_outcome(&fx, task);
                    assert_ne!(
                        state,
                        OperationState::Unknown,
                        "{run}: a kill with no destination fault leaves no Unknown"
                    );
                    if (state, writes) == (OperationState::Dispatched, 1) {
                        accepted.set(accepted.get() + 1);
                    }
                }
                succeed(&fx, finding, request_first);
                first.swept()
            });
            assert!(
                accepted.get() > 0,
                "{clean}: no kill point fell after the destination accepted the write"
            );
            let (variant, writes_left) = match fault {
                Fault::LostResponse => ("a lost response", 1),
                Fault::DroppedRequest => ("a dropped request", 0),
            };
            let run = Run::new(KILL, seed, variant);
            let fx = Fixture::new(run, skew);
            let (finding, task, _) = fx.finding_task("finding");
            let first = fx.worker();
            first_attempt(&fx, &first, task, None, Some(fault));
            let (id, state, writes) = first_outcome(&fx, task);
            assert_eq!(
                (state, writes),
                (OperationState::Unknown, writes_left),
                "{run}: the first dispatch stores Unknown and leaves {writes_left} writes"
            );
            let sends = fx.base.destination().sends(&destination(0));
            assert_eq!(sends, vec![id], "{run}: the first dispatch sends once");
            succeed(&fx, finding, request_first);
        }

        /// From the open state: the task is cancelled, which leaves every operation as it was and raises the
        /// stored token; the receipt from the destination's lookup moves the first operation to `Confirmed` and
        /// changes nothing else of it; and `holder`'s dispatch of the second operation, under `lease` from before
        /// the cancel, is refused with `TaskCancelled`, leaves that operation as it was and sends nothing.
        #[track_caller]
        fn settle_after_cancel(
            fx: &Fixture,
            finding: SubjectId,
            holder: &Worker,
            lease: &Lease,
            open: OperationState,
        ) {
            let run = fx.run;
            let task = fx.task_serving(finding);
            let to = fx.base.destination();
            let sent = one_task_operation_at(fx, task, 0);
            let unsent = one_task_operation_at(fx, task, 1);
            assert_eq!(
                sent.state, open,
                "{run}: the first operation still has the selected open state before cancellation"
            );
            assert_eq!(
                sent.receipt, None,
                "{run}: the open operation holds no receipt"
            );
            fx.fix(sent.id, Some(open));
            let writes = to.writes(&destination(0));
            let [write] = &writes[..] else {
                panic!("{run}: the first destination holds {writes:?} in the open state");
            };
            assert_eq!(
                (write.operation_id(), write.payload()),
                (sent.id, FIRST_WORDING),
                "{run}: the held write is the first operation's, in the first wording"
            );
            assert_eq!(
                sent.payload_hash,
                ContentHash::of(write.payload()),
                "{run}: the open operation names the held bytes"
            );
            assert_eq!(
                (unsent.state, &unsent.receipt),
                (OperationState::Intended, &None),
                "{run}: the second operation is intended with no receipt"
            );
            let unsent_row = fx.row(&Key::Operation(unsent.id));
            let operations = fx.rows(RecordKind::Operation);
            let token = fx.task(task).fencing_token;
            run.call(&format!("cancel_task({task:?})"), fx.host.cancel_task(task))
                .is(());
            let cancelled = fx.task(task);
            assert_eq!(
                cancelled.state,
                TaskState::Cancelled,
                "{run}: the task is cancelled"
            );
            assert!(
                cancelled.fencing_token > token && cancelled.fencing_token > lease.token,
                "{run}: the cancel raises the stored token past the lease of the last dispatch"
            );
            assert_eq!(
                fx.rows(RecordKind::Operation),
                operations,
                "{run}: the cancel leaves every operation as it was"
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
            fx.stands(sent.id, OperationState::Confirmed, call);
            let settled = one_task_operation_at(fx, task, 0);
            assert_eq!(
                marked_fields(&settled),
                marked_fields(&sent),
                "{run}: {call} changes only the state and the receipt"
            );
            assert_eq!(
                settled.receipt,
                Some(receipt),
                "{run}: {call} stores the late receipt"
            );
            assert_eq!(
                fx.row(&Key::Operation(unsent.id)),
                unsent_row,
                "{run}: {call} leaves the second operation as it was"
            );
            let call = "dispatch of the second operation after the cancel";
            let before = fx.snapshot();
            run.call(call, holder.kernel.dispatch(lease, unsent.id))
                .refused(KernelError::TaskCancelled);
            assert_eq!(
                fx.snapshot(),
                before,
                "{run}: the refused dispatch leaves every record and version unchanged"
            );
            let task = fx.task(task);
            assert_eq!(
                (task.state, task.fencing_token),
                (TaskState::Cancelled, cancelled.fencing_token),
                "{run}: the task stays cancelled with its post-cancel token"
            );
            assert_eq!(
                to.writes(&destination(0)),
                writes,
                "{run}: the first destination retains its write"
            );
            assert_eq!(
                to.sends(&destination(0)),
                vec![sent.id],
                "{run}: the first destination saw one send"
            );
            fx.quiet_beyond(&[0]);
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
                let (finding, task, _) = fx.finding_task("finding");
                let first = fx.worker();
                let also = Some((1, NEW_WORDING));
                let lost = Some(Fault::LostResponse);
                let Some(lease) = first_attempt(&fx, &first, task, also, lost) else {
                    panic!("{run}: the first worker stopped before its dispatch");
                };
                let sent = one_task_operation_at(&fx, task, 0);
                assert_eq!(
                    sent.state,
                    OperationState::Unknown,
                    "{run}: the lost response stores Unknown"
                );
                if take_over {
                    let next = fx.worker();
                    let lease = takeover(&fx, &next, task);
                    settle_after_cancel(&fx, finding, &next, &lease, OperationState::Unknown);
                } else {
                    settle_after_cancel(&fx, finding, &first, &lease, OperationState::Unknown);
                }
                return;
            }
            // Dispatched comes from the kill points where the observer reads it with one write held.
            let reached = Cell::new(0_u64);
            let clean = Run::new(LATE, seed, "Dispatched after a kill, clean run");
            kill_sweep(clean, |run| {
                let fx = Fixture::new(run, skew);
                let (finding, task, _) = fx.finding_task("finding");
                let first = fx.killable();
                first_attempt(&fx, &first, task, Some((1, NEW_WORDING)), None);
                let swept = first.swept();
                let to = fx.base.destination();
                let writes = to.writes(&destination(0));
                let written: Vec<OperationId> =
                    writes.iter().map(|write| write.operation_id()).collect();
                assert_eq!(
                    to.sends(&destination(0)),
                    written,
                    "{run}: with no destination fault every send at the first destination is a held write"
                );
                fx.quiet_beyond(&[0]);
                let operations = one_task_operations(&fx, task);
                let at = |to: usize| {
                    let mut found = operations.clone();
                    found.retain(|operation| operation.destination == destination(to));
                    assert!(
                        found.len() <= 1,
                        "{run}: the task holds {found:?} at {}",
                        DESTINATIONS[to]
                    );
                    found.pop()
                };
                let (sent, second) = (at(0), at(1));
                assert_eq!(
                    operations.len(),
                    usize::from(sent.is_some()) + usize::from(second.is_some()),
                    "{run}: the task's operations stand at the two requested destinations: {operations:?}"
                );
                for (held, to, wording) in [(&sent, 0, FIRST_WORDING), (&second, 1, NEW_WORDING)] {
                    if let Some(held) = held {
                        assert_eq!(
                            (held.compartment, held.payload_hash),
                            (fx.compartment, ContentHash::of(wording)),
                            "{run}: the operation at {} names the case's compartment and its requested wording",
                            DESTINATIONS[to]
                        );
                    }
                }
                assert!(
                    sent.is_some() || second.is_none(),
                    "{run}: the second operation stands only after the first: {operations:?}"
                );
                let state = sent.as_ref().map(|operation| operation.state);
                match &sent {
                    Some(sent)
                        if matches!(
                            sent.state,
                            OperationState::Dispatched | OperationState::Confirmed
                        ) =>
                    {
                        assert!(
                            writes.len() <= 1,
                            "{run}: the marked first operation has the writes {writes:?}"
                        );
                        for write in &writes {
                            assert_eq!(
                                (write.operation_id(), write.payload()),
                                (sent.id, FIRST_WORDING),
                                "{run}: the held write is the first operation's, in the first wording"
                            );
                        }
                        fx.stands(sent.id, sent.state, "the first attempt");
                    }
                    None => assert_eq!(
                        written,
                        vec![],
                        "{run}: with no first operation stored, the first destination holds no write"
                    ),
                    Some(sent) if sent.state == OperationState::Intended => {
                        assert_eq!(
                            written,
                            vec![],
                            "{run}: an intended first operation has no write before its dispatch mark"
                        );
                        fx.stands(sent.id, sent.state, "the first attempt");
                    }
                    Some(sent) => panic!(
                        "{run}: a run with no destination fault leaves the first operation {:?}",
                        sent.state
                    ),
                }
                if let Some(second) = &second {
                    assert_eq!(
                        (second.state, &second.receipt),
                        (OperationState::Intended, &None),
                        "{run}: the second operation is intended with no receipt"
                    );
                }
                if run.kill.is_none() {
                    let Some(sent) = &sent else {
                        panic!("{run}: the clean run stores no first operation");
                    };
                    fx.stands(
                        sent.id,
                        OperationState::Confirmed,
                        "the clean first attempt",
                    );
                    assert_eq!(
                        written,
                        vec![sent.id],
                        "{run}: the clean run holds one write"
                    );
                    let unsent = one_task_operation_at(&fx, task, 1);
                    assert_eq!(
                        (unsent.state, &unsent.receipt),
                        (OperationState::Intended, &None),
                        "{run}: the second operation stays intended with no receipt"
                    );
                } else if state == Some(OperationState::Dispatched) && writes.len() == 1 {
                    reached.set(reached.get() + 1);
                    let next = fx.worker();
                    let lease = takeover(&fx, &next, task);
                    settle_after_cancel(&fx, finding, &next, &lease, OperationState::Dispatched);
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
            let (_, one, _) = fx.finding_task("the first finding");
            let (_, two, _) = fx.finding_task("the second finding");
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
            let tasks = [one, two, one];
            for (n, &(_, to, _)) in requests.iter().enumerate() {
                fx.intend(tasks[n], to, FIRST_WORDING);
            }
            let mut made: Vec<(usize, OperationId)> = order
                .iter()
                .map(|&n| {
                    let (lease, to, what) = requests[n];
                    let call = format!("request_effect for {what}");
                    fx.starts(tasks[n], to);
                    let id = run
                        .call(
                            &call,
                            worker
                                .kernel
                                .request_effect(lease, effect(to, FIRST_WORDING)),
                        )
                        .ok();
                    fx.requested(tasks[n], to, FIRST_WORDING, id, &call);
                    fx.stands(id, OperationState::Intended, &call);
                    fx.quiet_beyond(&[]);
                    (n, id)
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
                "{run}: the second finding at the first destination and the first finding at the second destination take distinct ids"
            );
            let (lease, to, what) = requests[order[0]];
            let call = format!("a repeated request_effect for {what}");
            let repeated = run
                .call(
                    &call,
                    worker
                        .kernel
                        .request_effect(lease, effect(to, FIRST_WORDING)),
                )
                .is(ids[order[0]]);
            fx.requested(tasks[order[0]], to, FIRST_WORDING, repeated, &call);
            fx.quiet_beyond(&[]);
            for &id in &ids {
                fx.stands(
                    id,
                    OperationState::Intended,
                    "the requests before any dispatch",
                );
                let Some((Record::Operation(intended), _)) = fx.row(&Key::Operation(id)) else {
                    panic!("{run}: no operation {id:?} stands before any dispatch");
                };
                assert_eq!(
                    intended.payload_hash,
                    ContentHash::of(FIRST_WORDING),
                    "{run}: the intended operation names the requested bytes"
                );
            }
            let to = fx.base.destination();
            let mut prefix = [Vec::new(), Vec::new()];
            for (n, &(lease, target, what)) in requests.iter().enumerate() {
                let call = format!("dispatch for {what}");
                run.call(&call, worker.kernel.dispatch(lease, ids[n]))
                    .is(OperationState::Confirmed);
                fx.fix(ids[n], Some(OperationState::Confirmed));
                prefix[target].push(ids[n]);
                assert_eq!(
                    [to.sends(&destination(0)), to.sends(&destination(1))],
                    prefix,
                    "{run}: {call} adds only its own send"
                );
                for (i, &id) in ids.iter().enumerate() {
                    let state = if i <= n {
                        OperationState::Confirmed
                    } else {
                        OperationState::Intended
                    };
                    fx.stands(id, state, &call);
                }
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
            fx.quiet_beyond(&[0, 1]);
        }
    }

    /// I6: workers share the record store and nothing else. One holder at a time has the lease, each grant raises
    /// the fencing token, the store's clock judges expiry, a stale holder's fenced commit applies nothing, and a
    /// killed worker's task is finished by another with each step's records present once.
    mod i6 {
        use tod_core::ports::intake::COMMIT_BOUND;
        use tod_core::records::{
            ContentHash, CorrelationId, EventId, EventStatus, Key, OperationState, TaskId,
            TaskState, Timestamp, WaitState,
        };
        use tod_core::verbs::{LEASE_TERM_MS, SettleOutcome, Settlement, Step, StepEnd};
        use tod_kernel::KernelError;

        use super::{
            Fixture, OFFSET_MAX_MS, Run, STORE_START_MS, Stream, Worker, arrival, destination,
            effect, expiry_within_term, kill_sweep, takeover, tod_seed, wait_on,
        };

        const TWO_WORKERS: &str = "invariant::i6::two_workers_kill_one_other_finishes";
        const STALE: &str = "invariant::i6::stale_fence_refused";
        const EXPIRY: &str = "invariant::i6::expiry_judged_by_store_clock";

        const STEP_PAYLOAD: &[u8] = b"a further step of the finding";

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
            committed: &dyn Fn(usize),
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
                committed(n);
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
                    let (finding, task, _) = fx.finding_task("step-0");
                    let key_of = |n: usize| format!("step-{n}");
                    for n in 1..steps {
                        let pushed = arrival(&key_of(n), "finding", vec![finding], STEP_PAYLOAD);
                        fx.push(pushed.with_task(task));
                    }
                    let stored = fx.intake_settled(&fx.host, COMMIT_BOUND);
                    assert_eq!(
                        stored.len(),
                        steps - 1,
                        "{run}: intake stores one event for each step after the first"
                    );
                    for &event in &stored {
                        let read = fx.event(event);
                        fx.placed(&read, &format!("the step event {event:?}"));
                        assert_eq!(
                            (read.status, read.task),
                            (EventStatus::Pending, Some(task)),
                            "{run}: the step event {event:?} is pending and names its task"
                        );
                        run.call(&format!("bind({event:?})"), fx.host.bind(event))
                            .is(Some(task));
                    }
                    let correlations: Vec<CorrelationId> =
                        (0..steps).map(|_| fx.correlation()).collect();
                    let event_of = |n: usize| fx.event_keyed(&key_of(n)).id;
                    let step = |n: usize, event: EventId| {
                        if waits[n] {
                            Step::new(
                                vec![event],
                                vec![wait_on(correlations[n])],
                                vec![],
                                StepEnd::Continue,
                            )
                        } else {
                            fx.starts(task, n);
                            Step::new(
                                vec![event],
                                vec![],
                                vec![effect(n, &work(n))],
                                StepEnd::Continue,
                            )
                        }
                    };
                    let unclaimed = fx.row(&Key::Task(task));
                    let before = fx.task(task);
                    for n in (0..steps).filter(|&n| !waits[n]) {
                        fx.intend(task, n, &work(n));
                    }
                    let committed = |n: usize| {
                        if !waits[n] {
                            fx.stepped(task, n);
                        }
                    };
                    let claimed_at = fx.store_now();
                    let first = fx.killable();
                    work_steps(&first, task, steps, &event_of, &step, &committed);
                    let task = fx.task_serving(finding);
                    let effects: Vec<(usize, TaskId)> = (0..steps)
                        .filter(|&n| !waits[n])
                        .map(|n| (n, task))
                        .collect();
                    fx.operations_placed(&effects);
                    let continued = |n: usize| {
                        let wait = waits[n].then_some(correlations[n]);
                        fx.continued(task, n, wait, &format!("step {n}"))
                    };
                    let closed = |n: usize, when: &str| {
                        if waits[n] {
                            let wait = fx.wait(correlations[n]).map(|wait| (wait.task, wait.state));
                            let want = Some((task, WaitState::Completed));
                            assert_eq!(
                                wait, want,
                                "{run}: {when}, step {n}'s wait is the task's and completed"
                            );
                            let done = fx.event_keyed(&format!("done-{n}"));
                            assert_eq!(
                                (done.status, done.correlation_id),
                                (EventStatus::Handled, Some(correlations[n])),
                                "{run}: {when}, step {n}'s completion is handled"
                            );
                        } else {
                            let operation = fx.operation_at(task, n).id;
                            let what = format!("{when}, step {n}'s operation");
                            fx.stands(operation, OperationState::Confirmed, &what);
                        }
                    };
                    for (n, &wait_step) in waits.iter().enumerate() {
                        let handled = fx.event(event_of(n)).status == EventStatus::Handled;
                        assert!(
                            handled || run.kill.is_some(),
                            "{run}: the clean run handles step {n} before any takeover"
                        );
                        assert_eq!(
                            handled,
                            continued(n),
                            "{run}: step {n}'s event is handled exactly when its continuation exists"
                        );
                        if handled && !wait_step {
                            assert_eq!(
                                fx.operation_at(task, n).payload_hash,
                                ContentHash::of(&work(n)),
                                "{run}: at the cut, step {n}'s operation names the hash of its own bytes"
                            );
                        }
                    }
                    let held = fx.task(task);
                    let next = fx.worker();
                    if let Some(expiry) = held.lease_expires_at {
                        assert_eq!(
                            (held.lease_holder, held.state),
                            (Some(first.id), TaskState::Running),
                            "{run}: the first worker's claim names it and runs the task"
                        );
                        assert!(
                            held.fencing_token > before.fencing_token,
                            "{run}: the first worker's claim raises the token"
                        );
                        let call = "the first worker's claim";
                        expiry_within_term(&fx, call, claimed_at, expiry);
                        fx.set_store_clock(Timestamp::from_millis(
                            expiry.as_millis().wrapping_sub(jitter),
                        ));
                        let live = fx.row(&Key::Task(task));
                        let call = "claim by the second worker before the stored expiry";
                        run.call(call, next.kernel.claim(task))
                            .refused(KernelError::LeaseHeld);
                        assert_eq!(
                            fx.row(&Key::Task(task)),
                            live,
                            "{run}: the refused claim leaves the task as it was"
                        );
                    } else {
                        assert!(
                            run.kill.is_some(),
                            "{run}: the first worker holds the task after its steps"
                        );
                        assert_eq!(
                            fx.row(&Key::Task(task)),
                            unclaimed,
                            "{run}: an unheld task is as it was before the first claim"
                        );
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
                            committed(n);
                        }
                    }
                    let to = fx.base.destination();
                    for n in (0..steps).filter(|&n| !waits[n]) {
                        assert_eq!(
                            to.sends(&destination(n)),
                            vec![],
                            "{run}: step {n}'s destination sees no send before its dispatch"
                        );
                    }
                    for n in (0..steps).filter(|&n| waits[n]) {
                        let key = format!("done-{n}");
                        fx.push(
                            arrival(&key, "completion", vec![], key.as_bytes())
                                .with_correlation_id(correlations[n]),
                        );
                    }
                    fx.intake_settled(&fx.host, COMMIT_BOUND);
                    let mut sent = vec![Vec::new(); steps];
                    let routes = |sent: &[Vec<_>], call: &str| {
                        for n in (0..steps).filter(|&n| !waits[n]) {
                            assert_eq!(
                                to.sends(&destination(n)),
                                sent[n],
                                "{run}: after {call}, step {n}'s destination holds the sends of its own dispatch"
                            );
                        }
                    };
                    routes(&sent, "the completions' intake");
                    for n in 0..steps {
                        if waits[n] {
                            let done = fx.event_keyed(&format!("done-{n}"));
                            fx.placed(&done, &format!("the completion of step {n}"));
                            let completion = Settlement::Completion(done.id);
                            let call = format!("settle_wait of step {n}");
                            let settled = fx.host.settle_wait(correlations[n], completion);
                            run.call(&call, settled).is(SettleOutcome::Settled);
                            assert_eq!(
                                fx.event(done.id).status,
                                EventStatus::Handled,
                                "{run}: {call} handles its completion event"
                            );
                            routes(&sent, &call);
                        } else {
                            let intended = fx.operation_at(task, n);
                            let bytes = work(n);
                            let what = format!("commit_step {n}, before dispatch");
                            fx.stands(intended.id, OperationState::Intended, &what);
                            assert_eq!(
                                intended.payload_hash,
                                ContentHash::of(&bytes),
                                "{run}: {what} stores the hash of the requested bytes"
                            );
                            let operation = intended.id;
                            let call = format!("dispatch of step {n}");
                            run.call(&call, next.kernel.dispatch(&lease, operation))
                                .is(OperationState::Confirmed);
                            fx.fix(operation, Some(OperationState::Confirmed));
                            assert_eq!(
                                to.sends(&destination(n)),
                                vec![operation],
                                "{run}: {call} sends once under the operation's id"
                            );
                            sent[n].push(operation);
                            routes(&sent, &call);
                            let held = to.writes(&destination(n));
                            let [write] = held.as_slice() else {
                                panic!("{run}: {call} left {held:?} at the destination");
                            };
                            assert_eq!(
                                (write.operation_id(), write.payload()),
                                (operation, bytes.as_slice()),
                                "{run}: {call} delivers the requested bytes"
                            );
                        }
                    }
                    let all_closed = |when: &str| {
                        let wait_steps = waits.iter().filter(|&&wait| wait).count();
                        assert_eq!(
                            fx.waits_of(task).len(),
                            wait_steps,
                            "{run}: {when}, each wait step has one wait"
                        );
                        assert_eq!(
                            fx.operations_of(task).len(),
                            steps - wait_steps,
                            "{run}: {when}, each effect step has one operation"
                        );
                        for n in 0..steps {
                            closed(n, when);
                        }
                    };
                    all_closed("before the finishing step");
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
                    all_closed("after the finishing step");
                    for n in 0..steps {
                        let event = fx.event_keyed(&key_of(n));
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
                    }
                    let used: Vec<usize> = (0..steps).filter(|&n| !waits[n]).collect();
                    for &n in &used {
                        assert_eq!(
                            to.sends(&destination(n)),
                            vec![fx.operation_at(task, n).id],
                            "{run}: step {n}'s destination saw one send under its operation's id"
                        );
                    }
                    fx.quiet_beyond(&used);
                    first.swept()
                },
            );
        }

        #[test]
        fn stale_fence_refused() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, STALE);
            let stale_first = stream.chance();
            // Every worker's clock lies more than three lease terms from the store's start, past each store time
            // the case sets, so no worker's clock equals the store's during the stale calls.
            let skew = 3 * LEASE_TERM_MS + stream.between(1, OFFSET_MAX_MS);
            let variant = if stale_first {
                "stale calls before the new holder's first step"
            } else {
                "stale calls after the new holder's first step"
            };
            let run = Run::new(STALE, seed, variant);
            let fx = Fixture::new(run, skew);
            let (_, task, event) = fx.finding_task("finding");
            let unclaimed = fx.task(task).fencing_token;
            let first = fx.worker();
            let claimed_at = fx.store_now();
            let call = "claim by the first holder";
            let stale = run.call(call, first.kernel.claim(task)).ok();
            assert!(
                stale.token > unclaimed,
                "{run}: the first grant raises the token"
            );
            let granted = fx.task(task);
            assert_eq!(
                (granted.fencing_token, granted.state),
                (stale.token, TaskState::Running),
                "{run}: the task carries the first grant's token and runs"
            );
            expiry_within_term(&fx, call, claimed_at, stale.expires_at);
            let first_comment: &[u8] = b"the first holder's comment";
            let own_comment: &[u8] = b"the new holder's comment";
            fx.intend(task, 0, first_comment);
            fx.intend(task, 3, own_comment);
            fx.starts(task, 0);
            let request = first
                .kernel
                .request_effect(&stale, effect(0, first_comment));
            let call = "request_effect by the first holder";
            let operation = run.call(call, request).ok();
            fx.requested(task, 0, first_comment, operation, call);
            let next = fx.worker();
            let lease = takeover(&fx, &next, task);
            assert!(
                lease.token > stale.token,
                "{run}: the new holder's grant raises the token"
            );
            let own = fx.correlation();
            let own_step = Step::new(vec![event], vec![wait_on(own)], vec![], StepEnd::Continue);
            // The new holder's lease has expired by the store's clock and no claim has replaced it, so its token
            // is current and its step commits.
            let first_step = || {
                let past = lease.expires_at.as_millis().wrapping_add(1);
                fx.set_store_clock(Timestamp::from_millis(past));
                next.ports.clock().set(Timestamp::from_millis(past + 1));
                let call = "the new holder's first commit_step, past its own expiry";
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
            let early = fx.correlation();
            fx.push(
                arrival("early", "completion", vec![], b"an early completion")
                    .with_correlation_id(early),
            );
            let stored = fx.intake_settled(&fx.host, COMMIT_BOUND);
            let [completion] = stored[..] else {
                panic!("{run}: intake stored {stored:?} for the early completion");
            };
            let pending = fx.event(completion);
            assert_eq!(
                (pending.status, pending.correlation_id),
                (EventStatus::Pending, Some(early)),
                "{run}: the early completion is pending with its correlation id"
            );
            assert_eq!(
                fx.row(&Key::Wait(early)),
                None,
                "{run}: no wait awaits the early completion"
            );
            fx.placed(&pending, "the early completion");
            fx.push(arrival("extra", "finding", vec![], b"a further event").with_task(task));
            let stored = fx.intake_settled(&fx.host, COMMIT_BOUND);
            let extra = fx.event_keyed("extra");
            assert_eq!(
                (stored, extra.status, extra.task),
                (vec![extra.id], EventStatus::Pending, Some(task)),
                "{run}: a further event is stored pending and bound to the task"
            );
            fx.placed(&extra, "the further event");
            let before = fx.snapshot();
            let (in_step, alone) = (fx.correlation(), fx.correlation());
            let stale_step = Step::new(
                vec![extra.id],
                vec![wait_on(in_step), wait_on(early)],
                vec![effect(1, b"a stale step")],
                StepEnd::Continue,
            );
            for (handle, kernel) in [("old", &first.kernel), ("current", &next.kernel)] {
                let call =
                    |verb: &str| format!("{verb} with the stale lease through the {handle} holder");
                run.call(
                    &call("commit_step"),
                    kernel.commit_step(&stale, stale_step.clone()),
                )
                .refused(KernelError::LeaseLost);
                run.call(
                    &call("register_wait"),
                    kernel.register_wait(&stale, wait_on(alone)),
                )
                .refused(KernelError::LeaseLost);
                run.call(
                    &call("register_wait for the early completion"),
                    kernel.register_wait(&stale, wait_on(early)),
                )
                .refused(KernelError::LeaseLost);
                let request = kernel.request_effect(&stale, effect(2, b"a stale request"));
                run.call(&call("request_effect"), request)
                    .refused(KernelError::LeaseLost);
                let request = kernel.request_effect(&stale, effect(0, b"a stale rewording"));
                run.call(&call("request_effect rewording the intent"), request)
                    .refused(KernelError::LeaseLost);
                run.call(&call("dispatch"), kernel.dispatch(&stale, operation))
                    .refused(KernelError::LeaseLost);
            }
            assert_eq!(
                fx.snapshot(),
                before,
                "{run}: the stale calls change no record and no store version"
            );
            for (what, correlation) in [
                ("the stale step's wait", in_step),
                ("the stale registration's wait", alone),
                ("the early completion's wait", early),
            ] {
                assert_eq!(
                    fx.row(&Key::Wait(correlation)),
                    None,
                    "{run}: {what} is absent"
                );
            }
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
            fx.quiet_beyond(&[]);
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
            // Past its own expiry, with no later claim, the new holder's token is current for every fenced verb.
            let late = fx.correlation();
            let call = "register_wait by the new holder past its own expiry";
            run.call(call, next.kernel.register_wait(&lease, wait_on(late)))
                .is(WaitState::Open);
            let wait = fx.wait(late).map(|wait| (wait.task, wait.state));
            assert_eq!(
                wait,
                Some((task, WaitState::Open)),
                "{run}: {call} stores the wait open"
            );
            let call = "request_effect by the new holder past its own expiry";
            fx.starts(task, 3);
            let request = next.kernel.request_effect(&lease, effect(3, own_comment));
            let own_operation = run.call(call, request).ok();
            fx.requested(task, 3, own_comment, own_operation, call);
            fx.stands(own_operation, OperationState::Intended, call);
            let call = "dispatch by the new holder past its own expiry";
            run.call(call, next.kernel.dispatch(&lease, own_operation))
                .is(OperationState::Confirmed);
            fx.fix(own_operation, Some(OperationState::Confirmed));
            fx.stands(own_operation, OperationState::Confirmed, call);
            assert_eq!(
                fx.base.destination().sends(&destination(3)),
                vec![own_operation],
                "{run}: {call} sends once"
            );
            fx.quiet_beyond(&[3]);
        }

        #[test]
        fn expiry_judged_by_store_clock() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, EXPIRY);
            let set_after = stream.between(1, OFFSET_MAX_MS);
            let ahead = stream.between(1, OFFSET_MAX_MS);
            let behind = stream.between(1, OFFSET_MAX_MS);
            let skew = stream.between(1, OFFSET_MAX_MS);
            // The first claimant's clock lies more than a lease term from the store time the case sets, so an
            // expiry stamped from it falls outside the bound the case asserts.
            let claimant_apart = LEASE_TERM_MS + stream.between(1, OFFSET_MAX_MS);
            let claimant_ahead = stream.chance();
            let run = Run::new(
                EXPIRY,
                seed,
                "workers' clocks ahead of and behind the stored expiry",
            );
            let fx = Fixture::new(run, skew);
            let (_, task, _) = fx.finding_task("finding");
            let set = Timestamp::from_millis(STORE_START_MS.wrapping_add(set_after));
            fx.set_store_clock(set);
            let claimant_clock = if claimant_ahead {
                set.as_millis().wrapping_add(claimant_apart)
            } else {
                set.as_millis().wrapping_sub(claimant_apart)
            };
            let first = fx.worker_clocked(Timestamp::from_millis(claimant_clock));
            let unclaimed = fx.task(task).fencing_token;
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
                (held.lease_holder, held.state),
                (Some(first.id), TaskState::Running),
                "{run}: the first worker holds the task and runs it"
            );
            assert!(
                lease.token > unclaimed && held.fencing_token == lease.token,
                "{run}: the first grant raises the stored token to the lease's"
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
