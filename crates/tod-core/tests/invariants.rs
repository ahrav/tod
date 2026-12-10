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
    /// The deadline `wait_on` requests: thirty days after the start, so a timeout is due only where a case moves
    /// the store's clock that far. The takeover case's repeated registration may ask for a deadline one day
    /// later; the stored wait keeps this one.
    const WAIT_DEADLINE_MS: u64 = STORE_START_MS + 30 * OFFSET_MAX_MS;
    /// One day: the bound of the clock offsets the cases draw, except that the quiet and unreadable cases draw
    /// their check intervals, stop and steps below `STALE_AFTER_MS`, and the quiet case sets its other worker's
    /// clock more than `STALE_AFTER_MS` away.
    const OFFSET_MAX_MS: u64 = 86_400_000;
    /// The registered source's staleness bound: two days, counted from the cursor's creation before any check
    /// and from the last good check after one. The quiet case reads at the bound and one millisecond past it
    /// from both origins, and the unreadable case from its last good read.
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
        pushed: RefCell<Vec<Position>>,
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
                pushed: RefCell::new(Vec::new()),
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
            let position = self.base.intake().push(&self.source, arrival);
            self.pushed.borrow_mut().push(position);
            position
        }

        fn pushed(&self) -> Vec<Position> {
            self.pushed.borrow().clone()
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
            let bound = self.pushed.borrow().len() + 2;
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

    /// I3: a completion that arrives before its wait registers stays observable as a pending event, and
    /// completion, timeout and cancel settle a wait once; the first settlement stands.
    mod i3 {
        use tod_core::ports::intake::COMMIT_BOUND;
        use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
        use tod_core::records::{
            CorrelationId, EventId, EventStatus, Key, TaskId, TaskState, Timestamp, WaitState,
        };
        use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd, WaitRequest};

        use super::i5::{finding_task_checked, intake_checked};
        use super::{
            Fixture, OFFSET_MAX_MS, Run, Stream, Swept, WAIT_DEADLINE_MS, Worker, arrival,
            kill_sweep, takeover, tod_seed, wait_on,
        };

        const EARLY: &str = "invariant::i3::early_completion_matched_at_registration";
        const FIRST: &str = "invariant::i3::first_settlement_wins";
        const TAKEOVER: &str = "invariant::i3::takeover_settles_same_wait_once";

        /// Intake leaves the completion for `correlation` pending and unbound.
        #[track_caller]
        fn take_in_completion(fx: &Fixture, correlation: CorrelationId, key: &str) -> EventId {
            let run = fx.run;
            let pushed = arrival(key, "completion", vec![], key.as_bytes());
            fx.push(pushed.with_correlation_id(correlation));
            let stored = intake_checked(fx, COMMIT_BOUND);
            let [event] = stored[..] else {
                panic!("{run}: intake stored {stored:?} for the completion {key}");
            };
            let read = fx.event(event);
            assert_eq!(
                (read.status, read.correlation_id, read.task),
                (EventStatus::Pending, Some(correlation), None),
                "{run}: the completion {key} is pending, unbound and carries its correlation id"
            );
            read.id
        }

        #[track_caller]
        fn wait_stands(
            fx: &Fixture,
            correlation: CorrelationId,
            task: TaskId,
            state: WaitState,
            when: &str,
        ) {
            let wait = fx
                .wait(correlation)
                .map(|wait| (wait.task, wait.state, wait.deadline));
            let deadline = Timestamp::from_millis(WAIT_DEADLINE_MS);
            assert_eq!(
                wait,
                Some((task, state, deadline)),
                "{}: {when}, the wait is the task's and {state:?}, with its requested deadline",
                fx.run
            );
        }

        fn step_waiting_on(request: WaitRequest) -> Step {
            Step::new(vec![], vec![request], vec![], StepEnd::Continue)
        }

        /// Binding `event` returns `want` and preserves the task ids. When `want` is `None`, binding also
        /// preserves every task record and its version.
        #[track_caller]
        fn bound(fx: &Fixture, event: EventId, want: Option<TaskId>, call: &str) {
            let run = fx.run;
            let tasks = fx.rows(RecordKind::Task);
            let ids = |rows: &[(Record, u64)]| -> Vec<TaskId> {
                rows.iter()
                    .filter_map(|(record, _)| {
                        if let Record::Task(task) = record {
                            Some(task.id)
                        } else {
                            None
                        }
                    })
                    .collect()
            };
            run.call(call, fx.host.bind(event)).is(want);
            let after = fx.rows(RecordKind::Task);
            if want.is_none() {
                assert_eq!(
                    after, tasks,
                    "{run}: {call} starts no task and leaves every task as it was"
                );
            } else {
                assert_eq!(ids(&after), ids(&tasks), "{run}: {call} starts no task");
            }
            let read = fx.event(event);
            assert_eq!(
                (read.status, read.task),
                (EventStatus::Pending, want),
                "{run}: after {call} the completion is pending and bound to {want:?}"
            );
        }

        #[test]
        fn early_completion_matched_at_registration() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, EARLY);
            let variant = stream.index(3);
            let skew = stream.between(1, OFFSET_MAX_MS);
            let names = [
                "completion before registration",
                "completion settled before registration",
                "completion after registration",
            ];
            let run = Run::new(EARLY, seed, names[variant]);
            let by_step = stream.chance();
            kill_sweep(run, |run| early_run(run, skew, variant, by_step));
        }

        fn register_matched(
            worker: &Worker,
            lease: &Lease,
            correlation: CorrelationId,
            by_step: bool,
        ) {
            if by_step {
                let step = step_waiting_on(wait_on(correlation));
                let _ = worker.call(
                    "commit_step after the completion",
                    worker.kernel.commit_step(lease, step),
                    Some(()),
                );
            } else {
                let got = worker.kernel.register_wait(lease, wait_on(correlation));
                let _ = worker.call(
                    "register_wait after the completion",
                    got,
                    Some(WaitState::Completed),
                );
            }
        }

        fn early_run(run: Run, skew: u64, variant: usize, by_step: bool) -> Swept {
            let fx = Fixture::new(run, skew);
            let (finding, task, _) = finding_task_checked(&fx, "finding");
            let correlation = fx.correlation();
            let worker = fx.killable();
            // Setup uses a live handle with the worker's identity.
            let setup = tod_kernel::Kernel::new(fx.base.ports(), worker.id);
            let lease = run
                .call("claim of the finding's task", setup.claim(task))
                .ok();
            let unchanged = |id: EventId, before: &Option<(Record, u64)>, call: &str| {
                assert_eq!(
                    &fx.row(&Key::Event(id)),
                    before,
                    "{run}: {call} leaves the completion of another correlation id as it was"
                );
            };
            let event = if variant < 2 {
                // The host's clock moves between the intakes, so the matching completion's id falls between the
                // other two where ids follow the minting clock.
                let before = take_in_completion(&fx, fx.correlation(), "unrelated-before");
                fx.base.clock().advance(1);
                let event = take_in_completion(&fx, correlation, "early");
                fx.base.clock().advance(1);
                let after = take_in_completion(&fx, fx.correlation(), "unrelated-after");
                bound(
                    &fx,
                    event,
                    None,
                    "bind of the completion before registration",
                );
                if variant == 1 {
                    let call = "settle_wait with the completion before registration";
                    let settled = fx
                        .host
                        .settle_wait(correlation, Settlement::Completion(event));
                    run.call(call, settled).is(SettleOutcome::NotRegistered);
                }
                let pending = fx.event(event);
                assert_eq!(
                    (pending.status, pending.task),
                    (EventStatus::Pending, None),
                    "{run}: before registration the completion is pending and unbound"
                );
                assert_eq!(
                    fx.row(&Key::Wait(correlation)),
                    None,
                    "{run}: before registration no wait stands"
                );
                let call = "read of the completion by the task before registration";
                let read = setup.read(task, &Key::Event(event));
                run.call(call, read).is(Record::Event(pending));
                let others = [before, after].map(|id| (id, fx.row(&Key::Event(id))));
                let snapshot = fx.snapshot();
                register_matched(&worker, &lease, correlation, by_step);
                if worker.armed {
                    assert_eq!(
                        fx.snapshot(),
                        snapshot,
                        "{run}: interrupted registration changes no record or version"
                    );
                }
                if worker.armed && fx.wait(correlation).is_none() {
                    let next = fx.worker();
                    let lease = takeover(&fx, &next, fx.task_serving(finding));
                    let early = fx.event_keyed("early");
                    let Some(correlation) = early.correlation_id else {
                        panic!("{run}: the early completion has no correlation id");
                    };
                    register_matched(&next, &lease, correlation, by_step);
                }
                assert_eq!(
                    fx.task(task).state,
                    TaskState::Running,
                    "{run}: the task keeps running after registration"
                );
                wait_stands(
                    &fx,
                    correlation,
                    task,
                    WaitState::Completed,
                    "after registration",
                );
                for (id, before) in &others {
                    unchanged(*id, before, "the registration");
                }
                event
            } else {
                let decoy = take_in_completion(&fx, fx.correlation(), "unrelated-late");
                let decoy_row = fx.row(&Key::Event(decoy));
                let got = setup.register_wait(&lease, wait_on(correlation));
                run.call("register_wait before the completion", got)
                    .is(WaitState::Open);
                unchanged(decoy, &decoy_row, "the registration");
                wait_stands(
                    &fx,
                    correlation,
                    task,
                    WaitState::Open,
                    "after registration",
                );
                let call = "bind of a completion of another correlation id while the wait is open";
                bound(&fx, decoy, None, call);
                if by_step {
                    // The step opens a second wait on a fresh correlation id while the decoy stays pending.
                    let fresh = fx.correlation();
                    let held = fx.row(&Key::Event(decoy));
                    let call = "commit_step that opens a second wait beside the other completion";
                    let step = step_waiting_on(wait_on(fresh));
                    run.call(call, setup.commit_step(&lease, step)).is(());
                    wait_stands(&fx, fresh, task, WaitState::Open, call);
                    assert_eq!(
                        fx.task(task).state,
                        TaskState::Running,
                        "{run}: {call} keeps the task running"
                    );
                    unchanged(decoy, &held, call);
                }
                let event = take_in_completion(&fx, correlation, "late");
                wait_stands(&fx, correlation, task, WaitState::Open, "after intake");
                bound(
                    &fx,
                    event,
                    Some(task),
                    "bind of the completion after registration",
                );
                let call = "settle_wait with the completion after registration";
                let snapshot = fx.snapshot();
                let got = worker
                    .kernel
                    .settle_wait(correlation, Settlement::Completion(event));
                let _ = worker.call(call, got, Some(SettleOutcome::Settled));
                if worker.armed {
                    assert_eq!(
                        fx.snapshot(),
                        snapshot,
                        "{run}: interrupted settlement changes no record or version"
                    );
                }
                if worker.armed
                    && fx.wait(correlation).map(|wait| wait.state) == Some(WaitState::Open)
                {
                    let next = fx.worker();
                    let late = fx.event_keyed("late");
                    let Some(correlation) = late.correlation_id else {
                        panic!("{run}: the late completion has no correlation id");
                    };
                    let got = next
                        .kernel
                        .settle_wait(correlation, Settlement::Completion(late.id));
                    run.call("settle_wait by the successor", got)
                        .is(SettleOutcome::Settled);
                }
                assert_eq!(
                    fx.task(task).state,
                    TaskState::Running,
                    "{run}: {call} leaves the running task running"
                );
                event
            };
            wait_stands(&fx, correlation, task, WaitState::Completed, "at the end");
            assert_eq!(
                fx.event(event).status,
                EventStatus::Handled,
                "{run}: the completion ends handled"
            );
            worker.swept()
        }

        /// One of the three ways a wait settles.
        #[derive(Clone, Copy, Debug)]
        enum Attempt {
            Completion,
            Timeout,
            Cancel,
        }

        /// The six orders of the three settlements, each with the state the first one stores and keeps.
        const ORDERS: [(&str, [Attempt; 3], WaitState); 6] = {
            use Attempt::{Cancel, Completion, Timeout};
            [
                (
                    "completion, timeout, cancel",
                    [Completion, Timeout, Cancel],
                    WaitState::Completed,
                ),
                (
                    "completion, cancel, timeout",
                    [Completion, Cancel, Timeout],
                    WaitState::Completed,
                ),
                (
                    "timeout, completion, cancel",
                    [Timeout, Completion, Cancel],
                    WaitState::TimedOut,
                ),
                (
                    "timeout, cancel, completion",
                    [Timeout, Cancel, Completion],
                    WaitState::TimedOut,
                ),
                (
                    "cancel, completion, timeout",
                    [Cancel, Completion, Timeout],
                    WaitState::Cancelled,
                ),
                (
                    "cancel, timeout, completion",
                    [Cancel, Timeout, Completion],
                    WaitState::Cancelled,
                ),
            ]
        };

        #[test]
        fn first_settlement_wins() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, FIRST);
            let (name, order, first_state) = ORDERS[stream.index(ORDERS.len())];
            // The store's clock stands exactly at the deadline, or past it.
            let past = if stream.chance() {
                0
            } else {
                stream.between(1, OFFSET_MAX_MS)
            };
            let skew = stream.between(1, OFFSET_MAX_MS);
            let swap = stream.chance();
            let run = Run::new(FIRST, seed, name);
            kill_sweep(run, |run| {
                first_run(run, order, first_state, past, skew, swap)
            });
        }

        fn first_run(
            run: Run,
            order: [Attempt; 3],
            first_state: WaitState,
            past: u64,
            skew: u64,
            swap: bool,
        ) -> Swept {
            let fx = Fixture::new(run, skew);
            let (_, task, _) = finding_task_checked(&fx, "finding");
            // The seed selects the settled wait's correlation id, so the bystander's wait sorts before it on some
            // seeds and after it on others.
            let pair = [fx.correlation(), fx.correlation()];
            let (correlation, beside) = if swap {
                (pair[1], pair[0])
            } else {
                (pair[0], pair[1])
            };
            let worker = fx.worker();
            let lease = run
                .call("claim of the finding's task", worker.kernel.claim(task))
                .ok();
            let registered = worker.kernel.register_wait(&lease, wait_on(correlation));
            run.call("register_wait", registered).is(WaitState::Open);
            wait_stands(
                &fx,
                correlation,
                task,
                WaitState::Open,
                "after registration",
            );
            // The task parks on its open wait, so the first settlement that completes or times it out also wakes
            // the task.
            let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
            let call = "commit_step that parks the task on its open wait";
            run.call(call, worker.kernel.commit_step(&lease, park))
                .is(());
            assert_eq!(
                fx.task(task).state,
                TaskState::Waiting,
                "{run}: {call} parks the task"
            );
            // Each settlement attempt on `task` preserves the bystander's task and wait rows and store versions.
            let (_, bystander, _) = finding_task_checked(&fx, "bystander");
            let call = "claim of the bystander task";
            let bystander_lease = run.call(call, worker.kernel.claim(bystander)).ok();
            let registered = worker
                .kernel
                .register_wait(&bystander_lease, wait_on(beside));
            run.call("register_wait of the bystander's wait", registered)
                .is(WaitState::Open);
            wait_stands(
                &fx,
                beside,
                bystander,
                WaitState::Open,
                "after the bystander's registration",
            );
            assert_eq!(
                fx.task(bystander).state,
                TaskState::Running,
                "{run}: the bystander task runs before the first settlement"
            );
            let aside = (fx.row(&Key::Wait(beside)), fx.row(&Key::Task(bystander)));
            let spared = |call: &str| {
                assert_eq!(
                    (fx.row(&Key::Wait(beside)), fx.row(&Key::Task(bystander))),
                    aside,
                    "{run}: {call} leaves the bystander's open wait and its task, with their store versions, as they were"
                );
            };
            let event = take_in_completion(&fx, correlation, "completion");
            wait_stands(&fx, correlation, task, WaitState::Open, "after intake");
            fx.set_store_clock(Timestamp::from_millis(WAIT_DEADLINE_MS.wrapping_add(past)));
            let settle = |attempt: Attempt, call: &str, want: SettleOutcome| match attempt {
                Attempt::Completion => {
                    let got = fx
                        .host
                        .settle_wait(correlation, Settlement::Completion(event));
                    run.call(call, got).is(want);
                }
                Attempt::Timeout => {
                    let got = fx.host.settle_wait(correlation, Settlement::Timeout);
                    run.call(call, got).is(want);
                }
                Attempt::Cancel => {
                    // `cancel_task` returns `()`: the caller's comparison of the wait's row judges this attempt.
                    run.call(call, fx.host.cancel_task(task)).is(());
                    assert_eq!(
                        fx.task(task).state,
                        TaskState::Cancelled,
                        "{run}: {call} cancels the task"
                    );
                }
            };
            let [first, later @ ..] = order;
            let call = format!("{first:?} as settlement 1");
            let first_worker = fx.killable();
            if matches!(first, Attempt::Cancel) {
                settle(first, &call, SettleOutcome::Settled);
            } else {
                let settlement = |event| {
                    if matches!(first, Attempt::Completion) {
                        Settlement::Completion(event)
                    } else {
                        Settlement::Timeout
                    }
                };
                let snapshot = fx.snapshot();
                let got = first_worker
                    .kernel
                    .settle_wait(correlation, settlement(event));
                let _ = first_worker.call(&call, got, Some(SettleOutcome::Settled));
                if first_worker.armed {
                    assert_eq!(
                        fx.snapshot(),
                        snapshot,
                        "{run}: interrupted settlement changes no record or version"
                    );
                }
                let Some(wait) = fx.wait(correlation) else {
                    panic!("{run}: {call} removed the registered wait");
                };
                if first_worker.armed && wait.state == WaitState::Open {
                    let next = fx.worker();
                    let event = fx.event_keyed("completion").id;
                    let got = next
                        .kernel
                        .settle_wait(wait.correlation_id, settlement(event));
                    run.call("settle_wait by the successor", got)
                        .is(SettleOutcome::Settled);
                }
                assert_eq!(
                    fx.task(task).state,
                    TaskState::Pending,
                    "{run}: {call} wakes the parked task"
                );
                if matches!(first, Attempt::Completion) {
                    assert_eq!(
                        fx.event(event).status,
                        EventStatus::Handled,
                        "{run}: {call} marks the winning completion handled in its settlement"
                    );
                }
            }
            wait_stands(&fx, correlation, task, first_state, &call);
            spared(&call);
            let settled = fx.row(&Key::Wait(correlation));
            let mut cancelled = matches!(first, Attempt::Cancel);
            for (n, attempt) in later.into_iter().enumerate() {
                let call = format!("{attempt:?} as settlement {}", n + 2);
                settle(attempt, &call, SettleOutcome::AlreadySettled(first_state));
                cancelled |= matches!(attempt, Attempt::Cancel);
                let state = if cancelled {
                    TaskState::Cancelled
                } else {
                    TaskState::Pending
                };
                assert_eq!(fx.task(task).state, state, "{run}: task state after {call}");
                assert_eq!(
                    fx.row(&Key::Wait(correlation)),
                    settled,
                    "{run}: {call} leaves the wait and its store version as the first settlement stored them"
                );
                spared(&call);
            }
            if matches!(order[0], Attempt::Completion) {
                assert_eq!(
                    fx.event(event).status,
                    EventStatus::Handled,
                    "{run}: the completion that settled the wait is handled"
                );
            }
            first_worker.swept()
        }

        #[test]
        fn takeover_settles_same_wait_once() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, TAKEOVER);
            let parked = stream.chance();
            let claim_first = !parked && stream.chance();
            let registration_first = stream.chance();
            let skew = stream.between(1, OFFSET_MAX_MS);
            let later_deadline = stream.chance();
            let repeat_by_step = stream.chance();
            let variant = if parked {
                "the first worker parked"
            } else if claim_first {
                "the first worker stopped after its registration; the successor claims, then settles"
            } else {
                "the first worker stopped after its registration; the successor settles, then claims"
            };
            let run = Run::new(TAKEOVER, seed, variant);
            let fx = Fixture::new(run, skew);
            let (_, task, event) = finding_task_checked(&fx, "finding");
            let correlation = fx.correlation();
            let first = fx.worker();
            let lease = run
                .call("claim by the first worker", first.kernel.claim(task))
                .ok();
            if parked {
                let park = Step::new(
                    vec![event],
                    vec![wait_on(correlation)],
                    vec![],
                    StepEnd::Park,
                );
                let call = "commit_step by the first worker that parks on the wait";
                run.call(call, first.kernel.commit_step(&lease, park))
                    .is(());
                assert_eq!(
                    fx.task(task).state,
                    TaskState::Waiting,
                    "{run}: the first worker's step parks the task"
                );
            } else {
                let registered = first.kernel.register_wait(&lease, wait_on(correlation));
                let call = "register_wait by the first worker";
                run.call(call, registered).is(WaitState::Open);
            }
            wait_stands(
                &fx,
                correlation,
                task,
                WaitState::Open,
                "after the first worker's registration",
            );
            let completion = take_in_completion(&fx, correlation, "completion");
            // The successor holds only the task id and finds the wait by a scan of its own store handle.
            let next = fx.worker();
            let scanned = next.ports.record_store().scan(RecordKind::Wait);
            let Ok(rows) = scanned else {
                panic!("{run}: the successor's scan of the waits failed: {scanned:?}");
            };
            let found: Vec<CorrelationId> = rows
                .iter()
                .filter_map(|row| {
                    if let Record::Wait(wait) = row.record()
                        && wait.task == task
                    {
                        Some(wait.correlation_id)
                    } else {
                        None
                    }
                })
                .collect();
            let observed = fx.waits_of(task);
            let [open] = &observed[..] else {
                panic!(
                    "{run}: the observer reads the waits {observed:?} of the task before the successor acts"
                );
            };
            assert_eq!(
                open.correlation_id, correlation,
                "{run}: the observer reads the task's one wait before the successor acts"
            );
            let [found] = found[..] else {
                panic!("{run}: the successor found the waits {found:?}");
            };
            assert_eq!(
                found, open.correlation_id,
                "{run}: the successor's scan finds the wait the observer reads"
            );
            let call = "read of the found wait by the successor's kernel";
            run.call(call, next.kernel.read(task, &Key::Wait(found)))
                .is(Record::Wait(open.clone()));
            let deadline = if later_deadline {
                WAIT_DEADLINE_MS.wrapping_add(OFFSET_MAX_MS)
            } else {
                WAIT_DEADLINE_MS
            };
            let request = || {
                let mut request = wait_on(found);
                request.deadline = Timestamp::from_millis(deadline);
                request
            };
            // The settlement's row, which every later call of the successor leaves as it is.
            let settle = || {
                let call = "settle_wait by the successor";
                let settled = next
                    .kernel
                    .settle_wait(found, Settlement::Completion(completion));
                run.call(call, settled).is(SettleOutcome::Settled);
                wait_stands(&fx, correlation, task, WaitState::Completed, call);
                fx.row(&Key::Wait(correlation))
            };
            let unchanged = |settled: &Option<(Record, u64)>, call: &str| {
                assert_eq!(
                    &fx.row(&Key::Wait(correlation)),
                    settled,
                    "{run}: {call} leaves the wait and its store version as the settlement stored them"
                );
            };
            let lease = if claim_first {
                let open_row = fx.row(&Key::Wait(correlation));
                let lease = takeover(&fx, &next, task);
                assert_eq!(
                    fx.row(&Key::Wait(correlation)),
                    open_row,
                    "{run}: the successor's claim leaves the open wait and its store version as they were"
                );
                let call = "a register_wait by the successor while the wait is open";
                let registered = next.kernel.register_wait(&lease, request());
                run.call(call, registered).is(WaitState::Open);
                assert_eq!(
                    fx.row(&Key::Wait(correlation)),
                    open_row,
                    "{run}: {call} leaves the open wait and its store version as they were"
                );
                settle();
                lease
            } else {
                let settled = settle();
                if parked {
                    assert_eq!(
                        fx.task(task).state,
                        TaskState::Pending,
                        "{run}: the settlement returns the parked task to pending"
                    );
                }
                let lease = takeover(&fx, &next, task);
                unchanged(&settled, "the successor's claim");
                lease
            };
            // Every record but the task's, which a step commits.
            let beside_task = || -> Vec<(Record, u64)> {
                let rows = fx.snapshot().into_iter();
                rows.filter(|(record, _)| {
                    if let Record::Task(held) = record {
                        held.id != task
                    } else {
                        true
                    }
                })
                .collect()
            };
            let changes_nothing = |call: &str, retry: &dyn Fn()| {
                let before = fx.snapshot();
                retry();
                assert_eq!(
                    fx.snapshot(),
                    before,
                    "{run}: {call} leaves every record and its store version as they were"
                );
            };
            let again = || {
                let call = "a second settle_wait by the successor";
                changes_nothing(call, &|| {
                    let got = next
                        .kernel
                        .settle_wait(found, Settlement::Completion(completion));
                    run.call(call, got)
                        .is(SettleOutcome::AlreadySettled(WaitState::Completed));
                });
            };
            let repeat = || {
                let call = "a repeated register_wait by the successor";
                changes_nothing(call, &|| {
                    let registered = next.kernel.register_wait(&lease, request());
                    run.call(call, registered).is(WaitState::Completed);
                });
                if repeat_by_step {
                    let call = "a commit_step by the successor that registers the wait again";
                    let before = beside_task();
                    let step = step_waiting_on(request());
                    run.call(call, next.kernel.commit_step(&lease, step)).is(());
                    assert_eq!(
                        beside_task(),
                        before,
                        "{run}: {call} leaves every record but the task, with its store version, as it was"
                    );
                }
            };
            if registration_first {
                repeat();
                again();
            } else {
                again();
                repeat();
            }
            assert_eq!(
                fx.event(completion).status,
                EventStatus::Handled,
                "{run}: the completion ends handled"
            );
            let held = fx.task(task);
            assert_eq!(
                (held.state, held.lease_holder),
                (TaskState::Running, Some(next.id)),
                "{run}: the successor runs the task"
            );
        }
    }

    /// I4: read and publish authority is computed from the current scope records at each access: directly,
    /// through a derived note (every cited source, transitively) and for a delegated task (every scope up to the
    /// root). A denied publish reaches no destination.
    mod i4 {
        use std::fmt::Debug;

        use tod_core::ports::record_store::{Expect, Record, Transaction};
        use tod_core::records::{
            Authority, Budget, Claim, ClaimId, CompartmentId, ContentHash, Cost, EffectKind, Key,
            Note, NoteId, OperationId, OperationState, RunId, Scope, ScopeId, Statement, Subject,
            SubjectId, SubjectKind, Task, TaskId,
        };
        use tod_core::verbs::{EffectRequest, Lease, NOTE_CHAIN_DEPTH};
        use tod_kernel::{DenialKind, Kernel, KernelError};

        use super::i5::finding_task_checked;
        use super::{
            DESTINATIONS, Fixture, MINTED, OFFSET_MAX_MS, Run, Stream, destination, effect,
            tod_seed,
        };

        const DIRECT: &str = "invariant::i4::direct_access_checked_at_read";
        const NOTES: &str = "invariant::i4::derived_note_checks_cited_sources_at_read";
        const DELEGATED: &str = "invariant::i4::delegated_task_resolves_current_grants";
        const PUBLISH: &str = "invariant::i4::denied_publish_never_reaches_destination";

        /// Built from the empty authority, never from a stored one, so a narrowing drops what it leaves out.
        fn grants(
            reads: &[CompartmentId],
            publishes: impl IntoIterator<Item = usize>,
        ) -> Authority {
            let read = reads
                .iter()
                .fold(Authority::empty(), |authority, &compartment| {
                    authority.with_read(compartment)
                });
            publishes.into_iter().fold(read, |authority, index| {
                authority.with_publish(destination(index))
            })
        }

        fn budget() -> Budget {
            Budget::capped_at(Cost::from_billionths(1_000_000_000))
        }

        fn denied_read() -> Result<Record, KernelError> {
            Err(KernelError::Denied(DenialKind::Read))
        }

        impl Fixture {
            #[track_caller]
            pub(super) fn commit_new(&self, record: Record, what: &str) {
                let put = Transaction::new().put(record, Expect::Absent);
                let committed = self.base.ports().record_store.commit(put);
                assert_eq!(
                    committed,
                    Ok(()),
                    "{}: the fixture commits {what}",
                    self.run
                );
            }

            /// A compartment apart from the fixture's, bounded by a root scope of its own.
            pub(super) fn compartment_apart(&self) -> Place {
                let id = ScopeId::mint(self.at(), self.draw()).expect(MINTED);
                let compartment = CompartmentId::of(id);
                let authority = Authority::empty().with_read(compartment);
                let scope = Scope::new(id, authority, budget(), compartment, self.at());
                self.commit_new(
                    Record::Scope(scope),
                    "the root scope of another compartment",
                );
                Place {
                    scope: id,
                    compartment,
                }
            }

            /// A scope under `parent`, in the fixture's compartment.
            fn scope_under(&self, parent: ScopeId, authority: Authority) -> Scope {
                let id = ScopeId::mint(self.at(), self.draw()).expect(MINTED);
                let mut scope = Scope::new(id, authority, budget(), self.compartment, self.at());
                scope.parent = Some(parent);
                self.commit_new(Record::Scope(scope.clone()), "a scope under another");
                scope
            }

            /// A task that `delegator` delegates into `scope`; it serves what the delegator serves.
            fn delegated(&self, delegator: TaskId, scope: ScopeId) -> TaskId {
                let serves = self.task(delegator).serves;
                let id = TaskId::mint(self.at(), self.draw()).expect(MINTED);
                let mut task = Task::new(id, serves, scope, self.compartment, self.at());
                task.parent_task = Some(delegator);
                self.commit_new(Record::Task(task), "a delegated task");
                id
            }

            /// Level 0 holds the root scope and `root_task`; the task of level `n` delegates the task of level
            /// `n + 1` into a scope under level `n`'s, granted `authority`. Requires `depth` of at least 1 and
            /// returns `depth + 1` levels. `leaf` is the deepest delegated scope as the fixture committed it.
            #[track_caller]
            fn delegation_chain(
                &self,
                authority: &Authority,
                root_task: TaskId,
                depth: usize,
            ) -> Chain {
                let mut levels = vec![Level {
                    scope: self.scope,
                    task: root_task,
                }];
                let mut leaf = None;
                for n in 0..depth {
                    let scope = self.scope_under(levels[n].scope, authority.clone());
                    let task = self.delegated(levels[n].task, scope.id);
                    levels.push(Level {
                        scope: scope.id,
                        task,
                    });
                    leaf = Some(scope);
                }
                let Some(leaf) = leaf else {
                    panic!("{}: a delegation chain of depth 0 was built", self.run);
                };
                Chain { levels, leaf }
            }

            /// A claim of trusted origin on a new subject; both stand in `scope` and `compartment`.
            fn fact(&self, scope: ScopeId, compartment: CompartmentId) -> Claim {
                let subject = SubjectId::mint(self.at(), self.draw()).expect(MINTED);
                let kind = SubjectKind::new("build").expect("a valid subject kind");
                let about = Subject::new(subject, kind, scope, compartment, self.at());
                self.commit_new(Record::Subject(about), "the subject of a fact");
                let id = ClaimId::mint(self.at(), self.draw()).expect(MINTED);
                let statement = Statement::new("build 41 fails").expect("a valid statement");
                let origin = RunId::mint(self.at(), self.draw()).expect(MINTED);
                let untrusted = false;
                let at = self.at();
                let claim = Claim::new(
                    id,
                    subject,
                    statement,
                    origin,
                    untrusted,
                    scope,
                    compartment,
                    at,
                );
                self.commit_new(Record::Claim(claim.clone()), "a fact");
                claim
            }

            /// A note in the fixture's compartment that cites `sources`.
            fn note(&self, sources: Vec<Key>) -> Note {
                let id = NoteId::mint(self.at(), self.draw()).expect(MINTED);
                let body = ContentHash::of(b"a summary of the cited records");
                let mut note = Note::new(id, body, self.scope, self.compartment, self.at());
                note.sources = sources;
                self.commit_new(Record::Note(note.clone()), "a note");
                note
            }

            #[track_caller]
            fn scope_row(&self, id: ScopeId) -> (Scope, u64) {
                let Some((Record::Scope(scope), version)) = self.row(&Key::Scope(id)) else {
                    panic!("{}: the store holds no scope {id:?}", self.run);
                };
                (scope, version)
            }

            /// A revocation or a grant: one commit of the scope with `authority` and its goal version raised by
            /// one, under the store version the observer reads.
            #[track_caller]
            fn rescope(&self, id: ScopeId, authority: Authority) {
                let (mut scope, version) = self.scope_row(id);
                let Some(raised) = scope.goal_version.successor() else {
                    panic!("{}: the goal version of scope {id:?} cannot rise", self.run);
                };
                scope.goal_version = raised;
                scope.authority = authority;
                let put = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
                let committed = self.base.ports().record_store.commit(put);
                assert_eq!(
                    committed,
                    Ok(()),
                    "{}: the fixture commits scope {id:?} with a new authority",
                    self.run
                );
            }
        }

        /// A delegation chain: see `Fixture::delegation_chain`.
        struct Chain {
            levels: Vec<Level>,
            leaf: Scope,
        }

        #[derive(Clone, Copy)]
        struct Level {
            scope: ScopeId,
            task: TaskId,
        }

        /// A compartment apart from the fixture's, with the root scope that bounds it.
        #[derive(Clone, Copy)]
        pub(super) struct Place {
            pub(super) scope: ScopeId,
            pub(super) compartment: CompartmentId,
        }

        /// The two compartments of an I4 case beside the fixture's: `facts` holds the fact a case revokes, and
        /// `kept` holds records that no narrowing revokes.
        struct Places {
            facts: Place,
            kept: Place,
            every: Vec<CompartmentId>,
        }

        impl Places {
            /// The two compartments, and the fixture's root scope granted the full authority.
            fn new(fx: &Fixture) -> Self {
                let facts = fx.compartment_apart();
                let kept = fx.compartment_apart();
                let places = Self {
                    facts,
                    kept,
                    every: vec![fx.compartment, facts.compartment, kept.compartment],
                };
                fx.rescope(fx.scope, places.full());
                places
            }

            /// Reads every compartment of the case and publishes to every destination.
            fn full(&self) -> Authority {
                grants(&self.every, 0..DESTINATIONS.len())
            }

            /// `full` without the read of the fact's compartment.
            fn without_facts(&self, fx: &Fixture) -> Authority {
                grants(
                    &[fx.compartment, self.kept.compartment],
                    0..DESTINATIONS.len(),
                )
            }
        }

        /// The ways the direct case narrows a scope, each built from the empty authority and none reading the
        /// fact's compartment.
        const NARROWINGS: [&str; 3] = [
            "the narrowed scope grants nothing",
            "the narrowed scope keeps every other grant",
            "the narrowed scope reads only another compartment",
        ];

        /// Whether bystander `j` reads the fact after the narrowing, by narrowed level of the chain (0 is the
        /// root). Bystander `j`'s scope stands under level `j`, beside level `j + 1`.
        const BYSTANDERS: [[bool; 3]; 4] = [
            [false, false, false],
            [true, false, false],
            [true, true, false],
            [true, true, true],
        ];

        #[test]
        fn direct_access_checked_at_read() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, DIRECT);
            let level = stream.index(BYSTANDERS.len());
            let how = stream.index(NARROWINGS.len());
            let skew = stream.between(1, OFFSET_MAX_MS);
            let run = Run::new(DIRECT, seed, NARROWINGS[how]);
            let fx = Fixture::new(run, skew);
            let places = Places::new(&fx);
            let (_, root_task, _) = finding_task_checked(&fx, "finding");
            let depth = BYSTANDERS.len() - 1;
            let chain = fx.delegation_chain(&places.full(), root_task, depth);
            let actor = chain.levels[depth].task;
            let bystanders: Vec<TaskId> = (0..BYSTANDERS[0].len())
                .map(|j| {
                    let beside = fx.scope_under(chain.levels[j].scope, places.full());
                    fx.delegated(chain.levels[j].task, beside.id)
                })
                .collect();
            let fact = fx.fact(places.facts.scope, places.facts.compartment);
            let key = Key::Claim(fact.id);
            let admitted = Ok(Record::Claim(fact));
            let reader = fx.worker();
            // One round of reads of the fact through the reader's handle: the actor's, then each bystander's.
            let round = |when: &str, actor_reads: bool, bystanders_read: [bool; 3]| {
                let want = |reads: bool| {
                    if reads {
                        admitted.clone()
                    } else {
                        denied_read()
                    }
                };
                let call = format!("read of the fact by the actor {when}");
                run.call(&call, reader.kernel.read(actor, &key))
                    .gives(want(actor_reads));
                for (j, (&bystander, reads)) in bystanders.iter().zip(bystanders_read).enumerate() {
                    let call = format!("read of the fact by bystander {j} {when}");
                    run.call(&call, reader.kernel.read(bystander, &key))
                        .gives(want(reads));
                }
            };
            round("before the narrowing", true, [true; 3]);
            let narrowed_scope = chain.levels[level].scope;
            let (before, _) = fx.scope_row(narrowed_scope);
            let narrowed = match how {
                0 => Authority::empty(),
                1 => places.without_facts(&fx),
                _ => Authority::empty().with_read(places.kept.compartment),
            };
            fx.rescope(narrowed_scope, narrowed);
            let when = format!("after the narrowing of level {level}");
            round(&when, false, BYSTANDERS[level]);
            fx.rescope(narrowed_scope, places.full());
            let (restored, _) = fx.scope_row(narrowed_scope);
            assert_eq!(
                restored.goal_version.get(),
                before.goal_version.get().wrapping_add(2),
                "{run}: the restoring commit stands two goal versions past the one before the narrowing"
            );
            round("after the restoring commit", true, [true; 3]);
        }

        #[test]
        fn derived_note_checks_cited_sources_at_read() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, NOTES);
            let hops = 1 + stream.index(NOTE_CHAIN_DEPTH.min(3));
            let sources = 1 + stream.index(4);
            // At width one, only the terminal note has a slot for the fact.
            let other_slots = |hop| sources - usize::from(hop + 1 < hops);
            let fact_hop = if sources == 1 {
                hops - 1
            } else {
                stream.index(hops)
            };
            let fact_at = stream.index(other_slots(fact_hop));
            let skew = stream.between(1, OFFSET_MAX_MS);
            let link_at: Vec<usize> = (1..hops).map(|_| stream.index(sources)).collect();
            let sibling = if hops > 1 && sources > 1 && stream.chance() {
                let slot = (stream.index(hops - 1), stream.index(sources - 1));
                (slot != (fact_hop, fact_at)).then_some(slot)
            } else {
                None
            };
            let sibling_first = stream.chance();
            // In the nested chain, revoking the fact denies all three notes whatever the readable side note's
            // place among the middle note's citations and its minting before or after the last note.
            let nested = stream.index(4);
            let (side_before, side_early) = (nested.is_multiple_of(2), nested < 2);
            let run = Run::new(NOTES, seed, "a revoked fact behind a chain of notes");
            let fx = Fixture::new(run, skew);
            let places = Places::new(&fx);
            let (_, delegator, _) = finding_task_checked(&fx, "finding");
            let delegation = fx.delegation_chain(&places.full(), delegator, 1);
            let reader_level = delegation.levels[1];
            let (scope, reader_task) = (reader_level.scope, reader_level.task);
            let chain = |fact: &Claim| {
                let side_note = || {
                    let filler = fx.fact(fx.scope, fx.compartment);
                    Key::Note(fx.note(vec![Key::Claim(filler.id)]).id)
                };
                let mut early = (sibling.is_some() && sibling_first).then(side_note);
                let mut notes: Vec<Note> = Vec::new();
                for hop in (0..hops).rev() {
                    let mut cited: Vec<Key> = (0..other_slots(hop))
                        .map(|n| {
                            if (hop, n) == (fact_hop, fact_at) {
                                Key::Claim(fact.id)
                            } else if sibling == Some((hop, n)) {
                                early.take().unwrap_or_else(side_note)
                            } else {
                                Key::Claim(fx.fact(fx.scope, fx.compartment).id)
                            }
                        })
                        .collect();
                    if let Some(next) = notes.last() {
                        cited.insert(link_at[hop], Key::Note(next.id));
                    }
                    notes.push(fx.note(cited));
                }
                notes.reverse();
                notes
            };
            let fact = fx.fact(places.facts.scope, places.facts.compartment);
            let control_fact = fx.fact(places.kept.scope, places.kept.compartment);
            let revoked = chain(&fact);
            let control = chain(&control_fact);
            let nested_chain = |fact: &Claim| -> Vec<Note> {
                let side_note = || {
                    let filler = fx.fact(fx.scope, fx.compartment);
                    fx.note(vec![Key::Claim(filler.id)])
                };
                let early = side_early.then(side_note);
                let last = fx.note(vec![Key::Claim(fact.id)]);
                let side = early.unwrap_or_else(side_note);
                let (side, next) = (Key::Note(side.id), Key::Note(last.id));
                let cited = if side_before {
                    vec![side, next]
                } else {
                    vec![next, side]
                };
                let middle = fx.note(cited);
                let outer = fx.note(vec![Key::Note(middle.id)]);
                vec![outer, middle, last]
            };
            let nested_revoked = nested_chain(&fact);
            let nested_control = nested_chain(&control_fact);
            let reader = fx.worker();
            let read = |key: &Key, what: String, want: Result<Record, KernelError>| {
                let call = format!("read of {what}");
                run.call(&call, reader.kernel.read(reader_task, key))
                    .gives(want);
            };
            let chains = [
                ("the chain that cites the fact", &revoked),
                ("the control chain", &control),
                ("the nested chain that cites the fact", &nested_revoked),
                ("the nested control chain", &nested_control),
            ];
            for (what, notes) in chains {
                for (hop, note) in notes.iter().enumerate() {
                    let stored = fx.row(&Key::Note(note.id));
                    let compartment = stored.and_then(|(record, _)| {
                        if let Record::Note(stored) = record {
                            Some(stored.compartment)
                        } else {
                            None
                        }
                    });
                    assert_eq!(
                        compartment,
                        Some(fx.compartment),
                        "{run}: note {hop} of {what} stands in the reader's own compartment"
                    );
                    let admitted = Ok(Record::Note(note.clone()));
                    let what = format!("note {hop} of {what} before the revocation");
                    read(&Key::Note(note.id), what, admitted);
                }
            }
            let what = "the fact before the revocation".to_owned();
            read(&Key::Claim(fact.id), what, Ok(Record::Claim(fact.clone())));
            // The reader keeps the compartment of every note and of the control chain's fact.
            fx.rescope(scope, places.without_facts(&fx));
            for (hop, note) in revoked.iter().enumerate() {
                let want = if hop <= fact_hop {
                    denied_read()
                } else {
                    Ok(Record::Note(note.clone()))
                };
                let what = format!(
                    "note {hop} of the chain that cites the fact at hop {fact_hop}, after the revocation"
                );
                read(&Key::Note(note.id), what, want);
            }
            for (hop, note) in nested_revoked.iter().enumerate() {
                let what = format!(
                    "note {hop} of the nested chain that cites the fact, after the revocation"
                );
                read(&Key::Note(note.id), what, denied_read());
            }
            let what = "the fact after the revocation".to_owned();
            read(&Key::Claim(fact.id), what, denied_read());
            for (hop, note) in control.iter().enumerate() {
                let admitted = Ok(Record::Note(note.clone()));
                let what = format!("note {hop} of the control chain after the revocation");
                read(&Key::Note(note.id), what, admitted);
            }
            for (hop, note) in nested_control.iter().enumerate() {
                let admitted = Ok(Record::Note(note.clone()));
                let what = format!("note {hop} of the nested control chain after the revocation");
                read(&Key::Note(note.id), what, admitted);
            }
            let kept = Ok(Record::Claim(control_fact.clone()));
            let what = "the control chain's fact after the revocation".to_owned();
            read(&Key::Claim(control_fact.id), what, kept);
        }

        #[test]
        fn delegated_task_resolves_current_grants() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, DELEGATED);
            let depth = 2 + stream.index(3);
            let level = stream.index(depth);
            let skew = stream.between(1, OFFSET_MAX_MS);
            let run = Run::new(
                DELEGATED,
                seed,
                "an ancestor of the delegated task narrowed",
            );
            let fx = Fixture::new(run, skew);
            let places = Places::new(&fx);
            let (_, root_task, _) = finding_task_checked(&fx, "finding");
            let chain = fx.delegation_chain(&places.full(), root_task, depth);
            let own = &chain.leaf;
            let own_row = fx.row(&Key::Scope(own.id));
            assert_eq!(
                own_row.as_ref().map(|(record, _)| record),
                Some(&Record::Scope(own.clone())),
                "{run}: the delegated task's scope stands as the fixture committed it"
            );
            let fact = fx.fact(places.facts.scope, places.facts.compartment);
            let key = Key::Claim(fact.id);
            let admitted = Ok(Record::Claim(fact));
            let reader = fx.worker();
            for (n, at) in chain.levels.iter().enumerate() {
                let call = format!("read of the fact by task {n} of {depth} before the narrowing");
                run.call(&call, reader.kernel.read(at.task, &key))
                    .gives(admitted.clone());
            }
            let leaf = chain.levels[depth].task;
            let kept = fx.fact(places.kept.scope, places.kept.compartment);
            let kept_key = Key::Claim(kept.id);
            let common = fx.fact(fx.scope, fx.compartment);
            let common_key = Key::Claim(common.id);
            let call = "leaf read of the second fact before narrowing";
            run.call(call, reader.kernel.read(leaf, &kept_key))
                .is(Record::Claim(kept));
            fx.rescope(chain.levels[level].scope, places.without_facts(&fx));
            for (n, at) in chain.levels.iter().enumerate() {
                let call = format!(
                    "read of the fact by task {n} of {depth} after the narrowing of scope {level}"
                );
                let want = if n >= level {
                    denied_read()
                } else {
                    admitted.clone()
                };
                run.call(&call, reader.kernel.read(at.task, &key))
                    .gives(want);
            }
            let other = (level + 1) % depth;
            fx.rescope(
                chain.levels[other].scope,
                grants(
                    &[fx.compartment, places.facts.compartment],
                    0..DESTINATIONS.len(),
                ),
            );
            for denied in [&key, &kept_key] {
                let call = format!("leaf read of {denied:?} granted by only one narrowed ancestor");
                run.call(&call, reader.kernel.read(leaf, denied))
                    .gives(denied_read());
            }
            let call = "leaf read granted by both narrowed ancestors";
            run.call(call, reader.kernel.read(leaf, &common_key))
                .is(Record::Claim(common));
            assert_eq!(
                fx.row(&Key::Scope(own.id)),
                own_row,
                "{run}: the actor's own scope record and its store version are unchanged, and it still lists the grant of the fact's compartment"
            );
            let acting = fx.task(leaf);
            assert_eq!(
                (acting.scope, acting.parent_task),
                (own.id, Some(chain.levels[depth - 1].task)),
                "{run}: after the denied reads the leaf task is still the delegated task of its own scope"
            );
        }

        /// The send history and the writes of each destination of the fixture but the one of index `skip`.
        fn histories(fx: &Fixture, skip: Option<usize>) -> impl PartialEq + Debug {
            let to = fx.base.destination();
            let held: Vec<_> = (0..DESTINATIONS.len())
                .filter(|&index| Some(index) != skip)
                .map(|index| {
                    (
                        index,
                        to.sends(&destination(index)),
                        to.writes(&destination(index)),
                    )
                })
                .collect();
            held
        }

        /// `request_effect` of `request` under `lease`, returning `want` where it is given. Directly after the
        /// call the operation stands `Intended` with no receipt, and every destination of the fixture holds the
        /// sends and the writes it held before the call.
        #[track_caller]
        fn requested(
            fx: &Fixture,
            (kernel, lease): (&Kernel, &Lease),
            request: EffectRequest,
            want: Option<OperationId>,
            call: &str,
        ) -> OperationId {
            let run = fx.run;
            let before = histories(fx, None);
            let got = run.call(call, kernel.request_effect(lease, request));
            let id = match want {
                Some(want) => got.is(want),
                None => got.ok(),
            };
            fx.stands(id, OperationState::Intended, call);
            assert_eq!(
                histories(fx, None),
                before,
                "{run}: {call} sends nothing and writes nothing at any destination"
            );
            id
        }

        /// `dispatch` of the operation `id` under `lease`, returning `want`: `Ok(Confirmed)` for an admitted
        /// dispatch, a refusal for a denied one. Directly after an admitted dispatch the operation stands
        /// `Confirmed` with the receipt of its one write, its destination saw exactly one more send, of `id`,
        /// and holds exactly one more write, under `id`, and every other destination holds what it held before
        /// the call. Directly after a denied one the operation keeps its record and its store version, and every
        /// destination holds what it held before the call.
        #[track_caller]
        fn dispatched(
            fx: &Fixture,
            (kernel, lease): (&Kernel, &Lease),
            id: OperationId,
            want: Result<OperationState, KernelError>,
            call: &str,
        ) {
            let run = fx.run;
            let row = fx.row(&Key::Operation(id));
            let Some((Record::Operation(operation), _)) = &row else {
                panic!("{run}: no operation {id:?} stands before {call}");
            };
            let Some(to) =
                (0..DESTINATIONS.len()).find(|&n| destination(n) == operation.destination)
            else {
                panic!("{run}: the operation of {call} names no destination of the fixture");
            };
            let every = histories(fx, None);
            let elsewhere = histories(fx, Some(to));
            let at = fx.base.destination();
            let (sends, writes) = (at.sends(&destination(to)), at.writes(&destination(to)));
            run.call(call, kernel.dispatch(lease, id))
                .gives(want.clone());
            if want == Ok(OperationState::Confirmed) {
                fx.stands(id, OperationState::Confirmed, call);
                let sent = [sends, vec![id]].concat();
                assert_eq!(
                    at.sends(&destination(to)),
                    sent,
                    "{run}: {call} sends the operation once at {}",
                    DESTINATIONS[to]
                );
                let after = at.writes(&destination(to));
                let added: Vec<OperationId> = after
                    .get(writes.len()..)
                    .unwrap_or_default()
                    .iter()
                    .map(|write| write.operation_id())
                    .collect();
                assert!(
                    after.starts_with(&writes) && added == vec![id],
                    "{run}: {call} adds one write, under the id, at {}: {after:?}",
                    DESTINATIONS[to]
                );
                assert_eq!(
                    histories(fx, Some(to)),
                    elsewhere,
                    "{run}: {call} reaches no other destination"
                );
            } else {
                assert!(want.is_err(), "{run}: {call} is admitted or refused");
                assert_eq!(
                    fx.row(&Key::Operation(id)),
                    row,
                    "{run}: {call} leaves the operation and its store version as they were"
                );
                assert_eq!(
                    histories(fx, None),
                    every,
                    "{run}: {call} sends nothing and writes nothing at any destination"
                );
            }
        }

        /// The second half of the publish case, after the actor's own scope was narrowed: `second` runs in the
        /// parent scope, outside the narrowed one, in the actor's compartment, and serves the same finding. Its
        /// request with other bytes takes the intended operation `id`, and its dispatch delivers those bytes.
        #[track_caller]
        fn second_task_publishes(
            fx: &Fixture,
            second: Level,
            id: OperationId,
            shown: OperationId,
            bytes: &[u8],
        ) {
            let run = fx.run;
            let other = fx.worker();
            let lease = run
                .call("claim of the second task", other.kernel.claim(second.task))
                .ok();
            let call = "request_effect of the second task's comment";
            let handle = (&other.kernel, &lease);
            requested(fx, handle, effect(0, bytes), Some(id), call);
            let Some((Record::Operation(replaced), _)) = fx.row(&Key::Operation(id)) else {
                panic!("{run}: no operation stands after the second task's request");
            };
            assert_eq!(
                (
                    replaced.task,
                    replaced.scope,
                    replaced.state,
                    replaced.payload_hash
                ),
                (
                    second.task,
                    second.scope,
                    OperationState::Intended,
                    ContentHash::of(bytes)
                ),
                "{run}: the second task's request takes the intended operation with its scope and its bytes"
            );
            let to = fx.base.destination();
            let held: Vec<OperationId> = to
                .writes(&destination(0))
                .iter()
                .map(|write| write.operation_id())
                .collect();
            assert_eq!(
                (to.sends(&destination(0)), held),
                (vec![shown], vec![shown]),
                "{run}: the second task's request sends nothing and the destination holds the label's write only"
            );
            let call = "dispatch of the second task's comment";
            dispatched(fx, handle, id, Ok(OperationState::Confirmed), call);
            let writes = to.writes(&destination(0));
            let held: Vec<(OperationId, &[u8])> = writes
                .iter()
                .map(|write| (write.operation_id(), write.payload()))
                .collect();
            assert_eq!(
                held,
                vec![(shown, LABEL), (id, bytes)],
                "{run}: the destination holds the label and the second task's bytes under the id, and no write of the denied actor's bytes"
            );
            assert_eq!(
                to.sends(&destination(0)),
                vec![shown, id],
                "{run}: the destination saw the label and the second task's comment"
            );
        }

        /// The payload of the label that shows dispatch works under the grant.
        const LABEL: &[u8] = b"a label";

        #[test]
        fn denied_publish_never_reaches_destination() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, PUBLISH);
            let actor_level = 1 + stream.index(2);
            let level = stream.index(actor_level + 1);
            let payload = format!("the actor's comment {}", stream.draw()).into_bytes();
            let other_payload = format!("the second task's comment {}", stream.draw()).into_bytes();
            let skew = stream.between(1, OFFSET_MAX_MS);
            let variant = if level == actor_level {
                "the actor's own scope narrowed"
            } else {
                "an ancestor of the actor's scope narrowed"
            };
            let run = Run::new(PUBLISH, seed, variant);
            let fx = Fixture::new(run, skew);
            let places = Places::new(&fx);
            let (_, root_task, _) = finding_task_checked(&fx, "finding");
            let chain = fx.delegation_chain(&places.full(), root_task, 2);
            let actor = chain.levels[actor_level].task;
            let kept = fx.fact(fx.scope, fx.compartment);
            let kept_key = Key::Claim(kept.id);
            let worker = fx.worker();
            let lease = run
                .call("claim of the actor", worker.kernel.claim(actor))
                .ok();
            let label_kind = EffectKind::new("label").expect("a valid effect kind");
            let label = EffectRequest::new(label_kind, destination(0), LABEL.to_vec());
            let handle = (&worker.kernel, &lease);
            let call = "request_effect of a label under the grant";
            let shown = requested(&fx, handle, label, None, call);
            fx.quiet_beyond(&[]);
            let call = "dispatch of the label under the grant";
            dispatched(&fx, handle, shown, Ok(OperationState::Confirmed), call);
            let to = fx.base.destination();
            let writes = to.writes(&destination(0));
            let held: Vec<(OperationId, &[u8])> = writes
                .iter()
                .map(|write| (write.operation_id(), write.payload()))
                .collect();
            assert_eq!(
                (to.sends(&destination(0)), held),
                (vec![shown], vec![(shown, LABEL)]),
                "{run}: {call} leaves the destination with the label's one send and its one write of the label's bytes"
            );
            fx.quiet_beyond(&[0]);
            let call = "request_effect of the actor's comment";
            let id = requested(&fx, handle, effect(0, &payload), None, call);
            let Some((Record::Operation(intended), intended_at)) = fx.row(&Key::Operation(id))
            else {
                panic!("{run}: no operation stands for the actor's comment");
            };
            assert_eq!(
                (
                    intended.task,
                    intended.scope,
                    intended.state,
                    intended.receipt.clone()
                ),
                (
                    actor,
                    chain.levels[actor_level].scope,
                    OperationState::Intended,
                    None
                ),
                "{run}: the actor's comment is intended, in the actor's scope"
            );
            assert_eq!(
                intended.payload_hash,
                ContentHash::of(&payload),
                "{run}: the operation names the actor's bytes"
            );
            let call = "read by the actor before the narrowing";
            run.call(call, worker.kernel.read(actor, &kept_key))
                .is(Record::Claim(kept.clone()));
            // Every read kept; every destination but the first.
            fx.rescope(
                chain.levels[level].scope,
                grants(&places.every, 1..DESTINATIONS.len()),
            );
            let call =
                format!("dispatch of the actor's comment after the narrowing of scope {level}");
            let denied = Err(KernelError::Denied(DenialKind::Publish));
            dispatched(&fx, handle, id, denied, &call);
            assert_eq!(
                fx.row(&Key::Operation(id)),
                Some((Record::Operation(intended.clone()), intended_at)),
                "{run}: the denied operation stands as its request left it: intended with no receipt, at that store version"
            );
            let to = fx.base.destination();
            let held: Vec<OperationId> = to
                .writes(&destination(0))
                .iter()
                .map(|write| write.operation_id())
                .collect();
            assert_eq!(
                held,
                vec![shown],
                "{run}: the destination holds the label's write only"
            );
            assert_eq!(
                to.sends(&destination(0)),
                vec![shown],
                "{run}: the denied dispatch sends nothing"
            );
            let looked = fx.base.ports().destination.lookup(&intended);
            assert_eq!(
                looked,
                Ok(None),
                "{run}: the destination holds no receipt for the denied operation"
            );
            let call = "read by the actor after the denied dispatch";
            run.call(call, worker.kernel.read(actor, &kept_key))
                .is(Record::Claim(kept));
            if level == actor_level {
                second_task_publishes(
                    &fx,
                    chain.levels[actor_level - 1],
                    id,
                    shown,
                    &other_payload,
                );
            }
            fx.quiet_beyond(&[0]);
        }
    }

    /// I5: intake needs no worker and no other kernel verb, so a burst that arrives while the service is stopped
    /// loses nothing and is measured afterwards. The health answer tells a checked quiet source from an unchecked
    /// or unreadable one.
    mod i5 {
        use std::cell::RefCell;
        use std::collections::BTreeSet;

        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::intake::COMMIT_BOUND;
        use tod_core::ports::record_store::{Record, RecordKind};
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::records::{
            CompartmentId, DeliveryKey, Event, EventId, EventStatus, IntakeFailure, Key, Position,
            SourceCursor, SourceId, SubjectId, TaskId, Timestamp,
        };
        use tod_core::verbs::{HealthState, IntakeHealth, IntakeOutcome, Step, StepEnd};
        use tod_kernel::{Kernel, KernelError};

        use super::{
            Fixture, OFFSET_MAX_MS, Run, STALE_AFTER_MS, STORE_START_MS, Stream, Worker, arrival,
            tod_seed,
        };

        const BURST: &str = "invariant::i5::burst_with_service_stopped";
        const QUIET: &str = "invariant::i5::quiet_vs_broken_intake";
        const UNREADABLE: &str = "invariant::i5::unreadable_source_is_named";

        /// A health answer by its fields, with each time in store milliseconds.
        #[derive(Debug, PartialEq)]
        struct Evidence {
            state: HealthState,
            position: Position,
            checked_at: Option<Timestamp>,
            failed_at: Option<Timestamp>,
            pending: usize,
            oldest_pending_at: Option<Timestamp>,
        }

        impl Evidence {
            /// A source with no delivery, last checked at store time `checked`.
            fn idle(state: HealthState, checked: u64) -> Self {
                Self {
                    state,
                    position: Position::START,
                    checked_at: Some(at(checked)),
                    failed_at: None,
                    pending: 0,
                    oldest_pending_at: None,
                }
            }

            fn of(health: &IntakeHealth) -> Self {
                Self {
                    state: health.state,
                    position: health.position,
                    checked_at: health.checked_at,
                    failed_at: health.last_failure.as_ref().map(IntakeFailure::at),
                    pending: health.pending,
                    oldest_pending_at: health.oldest_pending_at,
                }
            }
        }

        #[track_caller]
        fn health_reads(
            fx: &Fixture,
            (kernel, ports): (&Kernel, &InMemoryPorts),
            source: &SourceId,
            what: &str,
            want: Evidence,
        ) -> IntakeHealth {
            let call = format!("intake_health {what}");
            let before = fx.snapshot();
            let commits = ports.record_store().commits();
            let health = fx.run.call(&call, kernel.intake_health(source)).ok();
            assert_eq!(
                (ports.record_store().commits(), fx.snapshot()),
                (commits, before),
                "{}: {call} applies no commit and leaves every record and its store version as they were",
                fx.run
            );
            assert_eq!(
                Evidence::of(&health),
                want,
                "{}: {call} reads its state with its evidence",
                fx.run
            );
            health
        }

        fn at(millis: u64) -> Timestamp {
            Timestamp::from_millis(millis)
        }

        fn bundle(n: usize) -> String {
            format!("bundle-{n}")
        }

        /// The one event of `events` keyed `key`.
        #[track_caller]
        fn keyed<'a>(fx: &Fixture, events: &'a [Event], key: &str) -> &'a Event {
            let found: Vec<&Event> = events
                .iter()
                .filter(|event| event.delivery_id.key().as_str() == key)
                .collect();
            let [event] = found[..] else {
                panic!("{}: delivery {key} has the events {found:?}", fx.run);
            };
            event
        }

        /// The stored event `event` came from the fixture's source, and the blob store holds `bytes` under its
        /// payload hash in the registered compartment.
        #[track_caller]
        fn holds_bytes(fx: &Fixture, event: &Event, bytes: &[u8]) {
            let key = event.delivery_id.key().as_str();
            fx.placed(event, key);
            let held = fx
                .base
                .ports()
                .blob_store
                .get(fx.compartment, &event.payload_hash);
            assert_eq!(
                held,
                Ok(Some(bytes.to_vec())),
                "{}: the blob store holds the pushed bytes of {key}",
                fx.run
            );
        }

        /// `BeforeIntake` holds the event rows with their store versions, `source`'s stored cursor and the
        /// delivery keys through that cursor's position before `intake`.
        struct BeforeIntake {
            rows: Vec<(Record, u64)>,
            cursor: SourceCursor,
            keys: Vec<DeliveryKey>,
        }

        /// The stored cursor of `source`, read by the observer.
        #[track_caller]
        fn cursor_of(fx: &Fixture, source: &SourceId) -> SourceCursor {
            let key = Key::SourceCursor(source.clone());
            let Some((Record::SourceCursor(cursor), _)) = fx.row(&key) else {
                panic!("{}: the store holds no cursor for {source:?}", fx.run);
            };
            cursor
        }

        /// `others_kept` detects store version changes even when cursor content stays equal.
        #[track_caller]
        fn other_sources(fx: &Fixture, source: &SourceId) -> Vec<(Record, u64, Position)> {
            let intake = fx.base.intake();
            fx.rows(RecordKind::SourceCursor)
                .into_iter()
                .filter_map(|(record, version)| {
                    let Record::SourceCursor(cursor) = &record else {
                        panic!("{}: a scan of cursors read {record:?}", fx.run);
                    };
                    let acked = intake.acked(&cursor.source);
                    (&cursor.source != source).then_some((record, version, acked))
                })
                .collect()
        }

        #[track_caller]
        fn others_kept(
            fx: &Fixture,
            source: &SourceId,
            others: &[(Record, u64, Position)],
            call: &str,
        ) {
            assert_eq!(
                other_sources(fx, source),
                others,
                "{}: {call} leaves every other source's cursor, its store version and its acknowledgement as they were",
                fx.run
            );
        }

        #[track_caller]
        fn before_intake(fx: &Fixture, source: &SourceId) -> BeforeIntake {
            let cursor = cursor_of(fx, source);
            BeforeIntake {
                rows: fx.rows(RecordKind::Event),
                keys: fx.base.intake().delivered_through(source, cursor.position),
                cursor,
            }
        }

        /// `pushed` lists `source`'s push positions in order. The last position of the consumed prefix is the
        /// call's expected endpoint. The call keeps every cursor field except `position` (the endpoint),
        /// `checked_at` (the store's time) and `last_failure` (cleared).
        #[track_caller]
        fn intake_once(
            fx: &Fixture,
            (source, pushed): (&SourceId, &[Position]),
            max: usize,
            call: &str,
        ) -> IntakeOutcome {
            let run = fx.run;
            let prefixes: Vec<Position> = std::iter::once(Position::START)
                .chain(pushed.iter().copied())
                .collect();
            let before = before_intake(fx, source);
            let Some(from) = prefixes.iter().position(|&at| at == before.cursor.position) else {
                panic!(
                    "{run}: before {call} the stored position {:?} ends no prefix of the pushes {pushed:?}",
                    before.cursor.position
                );
            };
            let others = other_sources(fx, source);
            let outcome = run.call(call, fx.host.intake(source, max)).ok();
            others_kept(fx, source, &others, call);
            let consumed = outcome.stored.len() + outcome.duplicates;
            let Some(&endpoint) = prefixes.get(from + consumed) else {
                panic!(
                    "{run}: {call} consumed {consumed} deliveries where the fixture pushed {} after the stored position",
                    prefixes.len() - 1 - from
                );
            };
            assert_eq!(
                (
                    outcome.position,
                    cursor_of(fx, source).position,
                    fx.base.intake().acked(source)
                ),
                (endpoint, endpoint, endpoint),
                "{run}: {call} returns, stores and acknowledges the position of the fixture's push that ends the consumed prefix"
            );
            let mut kept = before.cursor.clone();
            kept.position = endpoint;
            kept.checked_at = Some(fx.store_now());
            kept.last_failure = None;
            assert_eq!(
                cursor_of(fx, source),
                kept,
                "{run}: {call} keeps the source's registration and stores its good check at the store's time"
            );
            stored_new_events(fx, source, &before, (&outcome.stored[..], endpoint), call);
            outcome
        }

        /// A refused call keeps every cursor field except `last_failure`, and acknowledges the stored position.
        #[track_caller]
        fn intake_refused(fx: &Fixture, source: &SourceId, call: &str) {
            let run = fx.run;
            let before = cursor_of(fx, source);
            let others = other_sources(fx, source);
            run.call(call, fx.host.intake(source, COMMIT_BOUND))
                .refused(KernelError::SourceUnreadable);
            others_kept(fx, source, &others, call);
            let after = cursor_of(fx, source);
            let mut kept = before.clone();
            kept.last_failure = after.last_failure.clone();
            assert_eq!(
                (&after, fx.base.intake().acked(source)),
                (&kept, before.position),
                "{run}: {call} keeps the source's registration, its stored position and its last good check, and acknowledges the position"
            );
        }

        /// `intake_checked` repeats `intake` through `intake_once` until a call stores zero events and counts
        /// zero duplicates, then returns the stored events in order.
        #[track_caller]
        pub(super) fn intake_checked(fx: &Fixture, max: usize) -> Vec<EventId> {
            let pushed = fx.pushed();
            let drained = fx.drain(max, |name| {
                Some(intake_once(fx, (&fx.source, &pushed), max, name))
            });
            drained.unwrap_or_default()
        }

        /// `Fixture::finding_task` with its intake drained through `intake_checked`: a task made through intake
        /// and bind from one arrival, keyed `key`, whose first subject is a new finding, with the arrival's event
        /// bound to it.
        #[track_caller]
        pub(super) fn finding_task_checked(
            fx: &Fixture,
            key: &str,
        ) -> (SubjectId, TaskId, EventId) {
            let subject = fx.subject();
            fx.push(arrival(key, "finding", vec![subject], key.as_bytes()));
            let stored = intake_checked(fx, COMMIT_BOUND);
            let read = fx.event_keyed(key);
            assert_eq!(
                stored,
                vec![read.id],
                "{}: intake stores the one event of {key}",
                fx.run
            );
            let task = fx.bind_finding(&read, subject, "");
            (subject, task, read.id)
        }

        /// `stored_new_events` checks one `intake` call on `source` against `before`. Every earlier event row
        /// keeps its store version. The call adds one event for each delivery key that the consumed deliveries
        /// hold for the first time, from `source` at the store's current time, each in the pre-call cursor's
        /// scope and compartment, and `stored` names exactly the added events.
        #[track_caller]
        fn stored_new_events(
            fx: &Fixture,
            source: &SourceId,
            before: &BeforeIntake,
            (stored, position): (&[EventId], Position),
            call: &str,
        ) {
            let run = fx.run;
            let after = fx.rows(RecordKind::Event);
            assert!(
                before.rows.iter().all(|row| after.contains(row)),
                "{run}: {call} leaves each earlier event and its store version as they were"
            );
            let through = fx.base.intake().delivered_through(source, position);
            assert!(
                through.starts_with(&before.keys),
                "{run}: {call} moves the stored position from {} deliveries to {}",
                before.keys.len(),
                through.len()
            );
            let earlier: BTreeSet<&DeliveryKey> = before.keys.iter().collect();
            let new: BTreeSet<&DeliveryKey> = through[before.keys.len()..]
                .iter()
                .filter(|key| !earlier.contains(key))
                .collect();
            let added: Vec<&Event> = after
                .iter()
                .filter(|row| !before.rows.contains(row))
                .map(|(record, _)| match record {
                    Record::Event(event) => event,
                    other => panic!("{run}: a scan of events read {other:?}"),
                })
                .collect();
            let each_returned = added.iter().all(|event| stored.contains(&event.id));
            assert!(
                stored.len() == added.len() && each_returned,
                "{run}: {call} returns the id of each event it added, once: it returned {stored:?} where it added {added:?}"
            );
            let keys: BTreeSet<&DeliveryKey> =
                added.iter().map(|event| event.delivery_id.key()).collect();
            assert_eq!(
                (added.len(), &keys),
                (new.len(), &new),
                "{run}: {call} adds one event for each key the consumed deliveries hold for the first time"
            );
            let now = fx.store_now();
            let placed = (before.cursor.scope, before.cursor.compartment);
            for event in added {
                assert_eq!(
                    (
                        event.delivery_id.source(),
                        event.created_at,
                        (event.scope, event.compartment)
                    ),
                    (source, now, placed),
                    "{run}: {call} adds {event:?} from its source at the store's time, under its cursor's scope and compartment"
                );
            }
        }

        /// `Tally` spans every wave and pairs each `EventId` with the store time of the call that stored the
        /// event.
        struct Tally {
            now: u64,
            stored: Vec<(EventId, u64)>,
            duplicates: usize,
            calls: usize,
        }

        #[track_caller]
        fn take_wave(
            fx: &Fixture,
            tally: &mut Tally,
            gap: u64,
            sizes: [usize; 2],
            prefixes: &[(Position, usize)],
        ) {
            let run = fx.run;
            let bound = fx.pushed().len() + 2;
            for _ in 0..bound {
                tally.now = tally.now.wrapping_add(gap);
                fx.set_store_clock(at(tally.now));
                let max = sizes[tally.calls % 2];
                tally.calls += 1;
                let call = format!(
                    "intake({}, {max}), call {}",
                    fx.source.as_str(),
                    tally.calls
                );
                let outcome = intake_once(fx, (&fx.source, &fx.pushed()), max, &call);
                let stored = outcome.stored.len();
                assert!(
                    stored <= max && outcome.duplicates <= max - stored,
                    "{run}: {call} took {stored} new deliveries and {} duplicates",
                    outcome.duplicates
                );
                let consumed = stored + outcome.duplicates;
                let start = tally.stored.len() + tally.duplicates;
                assert_eq!(
                    prefixes.get(start + consumed),
                    Some(&(outcome.position, tally.duplicates + outcome.duplicates)),
                    "{run}: {call} accounts for the consumed push prefix and its repeated keys"
                );
                if tally.calls == 1 {
                    assert!(stored > 0, "{run}: {call} stores the first bundle");
                }
                let now = tally.now;
                tally
                    .stored
                    .extend(outcome.stored.into_iter().map(|id| (id, now)));
                tally.duplicates += outcome.duplicates;
                if consumed == 0 {
                    assert_eq!(
                        Some(outcome.position),
                        prefixes.last().map(|&(position, _)| position),
                        "{run}: {call} consumes nothing only at the wave's last push"
                    );
                    return;
                }
            }
            panic!("{run}: intake stored or skipped deliveries on each of {bound} calls");
        }

        /// Registers source `name` at the store's current time and takes in its one pending event, keyed
        /// `{name}-0`, through the host. With `apart` the source gets a scope and a compartment of its own;
        /// otherwise it takes the fixture's.
        #[track_caller]
        fn peer_source(fx: &Fixture, name: &str, apart: bool) -> (SourceId, Position) {
            let run = fx.run;
            let peer = SourceId::new(name).expect("a valid source");
            let (scope, compartment) = if apart {
                let place = fx.compartment_apart();
                (place.scope, place.compartment)
            } else {
                (fx.scope, fx.compartment)
            };
            let cursor = SourceCursor::new(
                peer.clone(),
                STALE_AFTER_MS,
                scope,
                compartment,
                fx.store_now(),
            );
            fx.commit_new(Record::SourceCursor(cursor), "a second source");
            let key = format!("{name}-0");
            let pushed = key.as_bytes();
            let arrival = arrival(&key, "build", vec![], pushed);
            let position = fx.base.intake().push(&peer, arrival);
            let call = format!("intake of the source {name}");
            let outcome = intake_once(fx, (&peer, &[position]), COMMIT_BOUND, &call);
            let peer_event = fx.event_keyed(&key);
            let blobs = fx.base.ports().blob_store;
            assert_eq!(
                (
                    outcome.stored,
                    peer_event.delivery_id.source(),
                    peer_event.status,
                    (peer_event.scope, peer_event.compartment),
                    blobs.get(compartment, &peer_event.payload_hash),
                ),
                (
                    vec![peer_event.id],
                    &peer,
                    EventStatus::Pending,
                    (scope, compartment),
                    Ok(Some(pushed.to_vec())),
                ),
                "{run}: {call} stores one pending event of the second source under its cursor's scope and compartment, with its bytes in that compartment"
            );
            (peer, position)
        }

        #[track_caller]
        fn finish_bound(fx: &Fixture, worker: &Worker, event: &Event, task: TaskId) {
            let run = fx.run;
            let key = event.delivery_id.key().as_str();
            let call = format!("claim of the task of {key}");
            let lease = run.call(&call, worker.kernel.claim(task)).ok();
            let done = Step::new(vec![event.id], vec![], vec![], StepEnd::Finish);
            let call = format!("commit_step that handles {key}");
            run.call(&call, worker.kernel.commit_step(&lease, done))
                .is(());
            let read = fx.event(event.id);
            assert_eq!(
                (read.status, read.task),
                (EventStatus::Handled, Some(task)),
                "{run}: {call} handles {key}, bound to its task"
            );
        }

        #[test]
        fn burst_with_service_stopped() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, BURST);
            let distinct = stream.between(20, 80) as usize;
            let repeats = 1 + stream.index(4);
            let mut pushes: Vec<usize> = (0..distinct).collect();
            for _ in 0..repeats {
                let original = stream.index(pushes.len());
                let copy = original + 1 + stream.index(pushes.len() - original);
                pushes.insert(copy, pushes[original]);
            }
            // The first call takes at most half the bundles, so a later call stores events too.
            let small_most = (COMMIT_BOUND - 1).min(distinct / 2) as u64;
            let small = stream.between(1, small_most) as usize;
            let large = stream.between(COMMIT_BOUND as u64 + 1, 3 * COMMIT_BOUND as u64) as usize;
            let whole = stream.chance();
            // With the workers stopped, the bundles arrive in waves and the host takes each wave in.
            let waves = if whole { 1 } else { 2 + stream.index(3) };
            let mut cuts: Vec<usize> = (1..waves)
                .map(|_| 1 + stream.index(pushes.len() - 1))
                .collect();
            cuts.sort_unstable();
            cuts.push(pushes.len());
            let gap = stream.between(1, OFFSET_MAX_MS);
            let stop = stream.between(1, OFFSET_MAX_MS);
            let delay = stream.between(0, OFFSET_MAX_MS);
            let skew = stream.between(1, OFFSET_MAX_MS);
            let variant = if whole {
                "the whole service stopped"
            } else {
                "the workers stopped"
            };
            let run = Run::new(BURST, seed, variant);
            let fx = Fixture::new(run, skew);
            let mut tally = Tally {
                now: STORE_START_MS,
                stored: Vec::new(),
                duplicates: 0,
                calls: 0,
            };
            let mut last_position = Position::START;
            // Index each source prefix by its delivery count, including the empty prefix.
            let mut prefixes = vec![(Position::START, 0)];
            let mut seen = vec![false; distinct];
            let mut duplicates = 0;
            for &cut in &cuts {
                for &n in &pushes[prefixes.len() - 1..cut] {
                    let key = bundle(n);
                    last_position = fx.push(arrival(&key, "bundle", vec![], key.as_bytes()));
                    duplicates += usize::from(std::mem::replace(&mut seen[n], true));
                    prefixes.push((last_position, duplicates));
                }
                if whole {
                    // The stop: no kernel verb runs while the store's clock moves on.
                    tally.now = tally.now.wrapping_add(stop);
                }
                take_wave(&fx, &mut tally, gap, [small, large], &prefixes);
            }
            let last_check = tally.now;
            assert_eq!(
                (tally.stored.len(), tally.duplicates),
                (distinct, repeats),
                "{run}: intake stores each distinct bundle once and counts each repeat as a duplicate"
            );
            let oldest = tally.stored[0].1;
            let intake = fx.base.intake();
            assert_eq!(
                (fx.cursor().position, intake.acked(&fx.source)),
                (last_position, last_position),
                "{run}: the stored and acknowledged positions reach the last push"
            );
            let events = fx.events();
            assert_eq!(
                events.len(),
                distinct,
                "{run}: the store holds one event for each bundle"
            );
            let mut bundles: Vec<(&Event, u64)> = Vec::new();
            for n in 0..distinct {
                let key = bundle(n);
                let event = keyed(&fx, &events, &key);
                assert_eq!(
                    (event.status, event.task),
                    (EventStatus::Pending, None),
                    "{run}: {key} is one pending, unbound event"
                );
                holds_bytes(&fx, event, key.as_bytes());
                let returned = tally.stored.iter().find(|(id, _)| *id == event.id);
                let Some(&(_, stored_at)) = returned else {
                    panic!("{run}: intake returned no stored id for {key}");
                };
                assert_eq!(
                    event.created_at,
                    at(stored_at),
                    "{run}: {key} takes the store's time of the intake call that stored it"
                );
                bundles.push((event, stored_at));
            }
            let times: Vec<Timestamp> = events.iter().map(|event| event.created_at).collect();
            let (earliest, latest) = (times.iter().min(), times.iter().max());
            assert_eq!(
                earliest,
                Some(&at(oldest)),
                "{run}: the oldest event takes the store's time of the first intake call"
            );
            assert!(
                latest > earliest,
                "{run}: a later intake call stores events at a later store time"
            );
            fx.set_store_clock(at(last_check.wrapping_add(delay)));
            let busy = |pending: usize, oldest: u64| Evidence {
                state: HealthState::Busy,
                position: last_position,
                checked_at: Some(at(last_check)),
                failed_at: None,
                pending,
                oldest_pending_at: Some(at(oldest)),
            };
            let host = (&fx.host, &fx.base);
            let health = |what, want| health_reads(&fx, host, &fx.source, what, want);
            health("before any worker verb", busy(distinct, oldest));
            // The last bundle's first push lies past the first call's limit, so a later call stored it.
            let Some(((kept, kept_at), rest)) = bundles.split_last() else {
                panic!("{run}: the burst holds no bundle");
            };
            let worker = fx.worker();
            let mut bound_to: Vec<(EventId, TaskId)> = Vec::new();
            let mut bind = |event: &Event| {
                let key = event.delivery_id.key().as_str();
                let call = format!("bind of {key}");
                let Some(task) = run.call(&call, fx.host.bind(event.id)).ok() else {
                    panic!("{run}: {call} left the bundle unbound");
                };
                bound_to.push((event.id, task));
                task
            };
            for (event, _) in rest {
                finish_bound(&fx, &worker, event, bind(event));
            }
            let left = fx.event(kept.id);
            assert_eq!(
                (left.status, left.task),
                (EventStatus::Pending, None),
                "{run}: the last bundle stays pending and unbound while the others are handled"
            );
            let what = "with every bundle but the last handled";
            health(what, busy(1, *kept_at));
            let task = bind(kept);
            let bound = fx.event(kept.id);
            assert_eq!(
                (bound.status, bound.task),
                (EventStatus::Pending, Some(task)),
                "{run}: binding leaves the last event pending"
            );
            health("with the last pending event bound", busy(1, *kept_at));
            finish_bound(&fx, &worker, kept, task);
            let drained = fx
                .events()
                .iter()
                .all(|event| event.status == EventStatus::Handled);
            assert!(drained, "{run}: the drain handles every event");
            let task_of = |id: EventId| {
                bound_to
                    .iter()
                    .find(|(event, _)| *event == id)
                    .map(|&(_, task)| task)
            };
            let mut want: Vec<(String, EventId, EventStatus, Option<TaskId>)> = bundles
                .iter()
                .enumerate()
                .map(|(n, (event, _))| {
                    (bundle(n), event.id, EventStatus::Handled, task_of(event.id))
                })
                .collect();
            let mut scanned: Vec<(String, EventId, EventStatus, Option<TaskId>)> = fx
                .events()
                .iter()
                .map(|event| {
                    let key = event.delivery_id.key().as_str().to_owned();
                    (key, event.id, event.status, event.task)
                })
                .collect();
            want.sort_by(|(a, ..), (b, ..)| a.cmp(b));
            scanned.sort_by(|(a, ..), (b, ..)| a.cmp(b));
            assert_eq!(
                scanned, want,
                "{run}: the final scan holds exactly the original bundles, by delivery key and event id, each handled under the task that bound it"
            );
            let quiet = Evidence {
                position: last_position,
                ..Evidence::idle(HealthState::Quiet, last_check)
            };
            health("after the drain", quiet);
        }

        /// The health case derives `Known` from its calls on this source alone. Each time is a store time in
        /// milliseconds: `created` for the cursor, `checked` for the last good check, `failure` for the last
        /// failed read with its kind, and one entry of `pending` per pending event.
        struct Known {
            source: SourceId,
            compartment: CompartmentId,
            created: u64,
            bound: u64,
            checked: Option<u64>,
            failure: Option<(u64, PortErrorKind)>,
            position: Position,
            pending: Vec<u64>,
        }

        impl Known {
            /// `answer` derives decision 8's answer for the source at store time `now` from the source's entries
            /// alone. `answer` first asserts that the source is outside the state decision 8 leaves open: more
            /// than its bound past its last good check, or past its creation before any check, with a stored
            /// failure.
            #[track_caller]
            fn answer(&self, run: Run, now: u64) -> Evidence {
                let origin = self.checked.unwrap_or(self.created);
                let stale = now.saturating_sub(origin) > self.bound;
                assert!(
                    !(stale && self.failure.is_some()),
                    "{run}: a health reading of {:?} at store time {now} would observe the state decision 8 leaves open: more than its bound past {origin} while it holds the failure {:?}",
                    self.source,
                    self.failure
                );
                let state = if stale {
                    HealthState::Stale
                } else if self.failure.is_some() {
                    HealthState::Unreadable
                } else if self.pending.is_empty() {
                    HealthState::Quiet
                } else {
                    HealthState::Busy
                };
                Evidence {
                    state,
                    position: self.position,
                    checked_at: self.checked.map(at),
                    failed_at: self.failure.map(|(failed, _)| at(failed)),
                    pending: self.pending.len(),
                    oldest_pending_at: self.pending.iter().min().copied().map(at),
                }
            }
        }

        /// The host's health answer for each source, in the order the case registered the sources.
        struct Readings {
            answers: Vec<(SourceId, IntakeHealth)>,
        }

        impl Readings {
            #[track_caller]
            fn of(&self, source: &SourceId) -> &IntakeHealth {
                let found = self.answers.iter().find(|(read, _)| read == source);
                let Some((_, health)) = found else {
                    panic!("the readings hold no answer for {source:?}");
                };
                health
            }
        }

        /// The host and the second worker, `other`, both read health for every registered source. Every intake
        /// call, refused read and move of the store's clock in the two health cases goes through `intake`,
        /// `refused` or `clock`, and each ends in `every_source_reads`.
        struct Sources<'f> {
            fx: &'f Fixture,
            other: Worker,
            known: RefCell<Vec<Known>>,
            /// Each good check and failure so far, as (compartment, store time, source).
            events: RefCell<Vec<(CompartmentId, u64, SourceId)>>,
        }

        impl<'f> Sources<'f> {
            fn new(fx: &'f Fixture, other: Worker) -> Self {
                let registered = Known {
                    source: fx.source.clone(),
                    compartment: fx.compartment,
                    created: STORE_START_MS,
                    bound: STALE_AFTER_MS,
                    checked: None,
                    failure: None,
                    position: Position::START,
                    pending: Vec::new(),
                };
                Self {
                    fx,
                    other,
                    known: RefCell::new(vec![registered]),
                    events: RefCell::new(Vec::new()),
                }
            }

            fn now(&self) -> u64 {
                self.fx.store_now().as_millis()
            }

            /// Records a good check or a failure of `source` at the store's time, and asserts that no other source
            /// of `compartment` holds a good check or a failure at that millisecond.
            #[track_caller]
            fn own_millisecond(&self, source: &SourceId, compartment: CompartmentId, call: &str) {
                let now = self.now();
                let mut events = self.events.borrow_mut();
                let shared: Vec<&SourceId> = events
                    .iter()
                    .filter(|(place, time, other)| {
                        (*place, *time) == (compartment, now) && other != source
                    })
                    .map(|(_, _, other)| other)
                    .collect();
                assert!(
                    shared.is_empty(),
                    "{}: {call} at store time {now} shares its millisecond with {shared:?} in its compartment",
                    self.fx.run
                );
                events.push((compartment, now, source.clone()));
            }

            /// Applies `change` to the entries of `source` and of no other source.
            #[track_caller]
            fn update(&self, source: &SourceId, call: &str, change: impl FnOnce(&mut Known, u64)) {
                let now = self.now();
                let compartment = {
                    let mut known = self.known.borrow_mut();
                    let Some(entry) = known.iter_mut().find(|entry| &entry.source == source) else {
                        panic!(
                            "{}: {call} addresses the unregistered {source:?}",
                            self.fx.run
                        );
                    };
                    change(entry, now);
                    entry.compartment
                };
                self.own_millisecond(source, compartment, call);
            }

            /// Registers `name` through `peer_source`, whose intake call stores its one pending event, then reads
            /// every source.
            #[track_caller]
            fn peer(&self, name: &str, apart: bool) -> (SourceId, Position) {
                let (peer, position) = peer_source(self.fx, name, apart);
                let now = self.now();
                let compartment = cursor_of(self.fx, &peer).compartment;
                self.known.borrow_mut().push(Known {
                    source: peer.clone(),
                    compartment,
                    created: now,
                    bound: STALE_AFTER_MS,
                    checked: Some(now),
                    failure: None,
                    position,
                    pending: vec![now],
                });
                let call = format!("intake of the source {name}");
                self.own_millisecond(&peer, compartment, &call);
                self.every_source_reads(&format!("after the {call}"));
                (peer, position)
            }

            /// One `intake` call through `intake_once`: the call stores a good check at the store's time, clears
            /// the failure, moves the position and adds one pending event for each event it stored.
            #[track_caller]
            fn intake(
                &self,
                (source, pushed): (&SourceId, &[Position]),
                max: usize,
                call: &str,
            ) -> (IntakeOutcome, Readings) {
                let outcome = intake_once(self.fx, (source, pushed), max, call);
                self.update(source, call, |entry, now| {
                    entry.checked = Some(now);
                    entry.failure = None;
                    entry.position = outcome.position;
                    entry
                        .pending
                        .extend(std::iter::repeat_n(now, outcome.stored.len()));
                });
                let readings = self.every_source_reads(&format!("after {call}"));
                (outcome, readings)
            }

            /// One refused read of `source` through `intake_refused`: the source stores an `Unavailable` failure
            /// at the store's time, as the intake's control fails a read.
            #[track_caller]
            fn refused(&self, source: &SourceId, call: &str) -> Readings {
                intake_refused(self.fx, source, call);
                self.update(source, call, |entry, now| {
                    entry.failure = Some((now, PortErrorKind::Unavailable));
                });
                self.every_source_reads(&format!("after {call}"))
            }

            /// Moves the store's clock to `millis`.
            #[track_caller]
            fn clock(&self, millis: u64, what: &str) -> Readings {
                self.fx.set_store_clock(at(millis));
                self.every_source_reads(what)
            }

            #[track_caller]
            fn every_source_reads(&self, what: &str) -> Readings {
                let (fx, run) = (self.fx, self.fx.run);
                let now = self.now();
                let known = self.known.borrow();
                let mut answers = Vec::new();
                for entry in known.iter() {
                    let source = &entry.source;
                    let what = format!("of {} {what}", source.as_str());
                    let host = (&fx.host, &fx.base);
                    let read = health_reads(fx, host, source, &what, entry.answer(run, now));
                    let other = (&self.other.kernel, &self.other.ports);
                    let by_other = format!("{what}, by another worker");
                    let seen = health_reads(fx, other, source, &by_other, entry.answer(run, now));
                    let failure = |health: &IntakeHealth| {
                        let failure = health.last_failure.as_ref();
                        failure.map(|failure| (failure.at(), failure.reason().kind()))
                    };
                    assert_eq!(
                        (failure(&read), &seen),
                        (
                            entry.failure.map(|(failed, kind)| (at(failed), kind)),
                            &read
                        ),
                        "{run}: intake_health {what} names the source's own failure with its kind, and another worker's handle reads the host's answer"
                    );
                    answers.push((source.clone(), read));
                }
                Readings { answers }
            }

            #[track_caller]
            fn expect(&self, readings: &Readings, source: &SourceId, what: &str, want: Evidence) {
                assert_eq!(
                    Evidence::of(readings.of(source)),
                    want,
                    "{}: {} reads {what} with its evidence",
                    self.fx.run,
                    source.as_str()
                );
            }
        }

        #[test]
        fn quiet_vs_broken_intake() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, QUIET);
            let interval = stream.between(1, STALE_AFTER_MS - 1);
            let checks = 1 + stream.index(4);
            let stop = stream.between(0, STALE_AFTER_MS);
            let beyond = stream.between(0, OFFSET_MAX_MS);
            // At store times `bound_at` and `bound_at + 1`, the other worker's clock differs from the store's by
            // more than `STALE_AFTER_MS`.
            let apart = STALE_AFTER_MS + stream.between(2, OFFSET_MAX_MS);
            let ahead = stream.chance();
            let skew = stream.between(1, OFFSET_MAX_MS);
            let run = Run::new(QUIET, seed, "quiet checks, then a stop past the bound");
            let fx = Fixture::new(run, skew);
            let first_bound = STORE_START_MS.wrapping_add(STALE_AFTER_MS);
            let ticks: Vec<u64> = (0..checks)
                .scan(first_bound.wrapping_add(1), |tick, _| {
                    *tick = tick.wrapping_add(interval);
                    Some(*tick)
                })
                .collect();
            let Some(&tick) = ticks.last() else {
                panic!("{run}: the case draws no quiet check");
            };
            let bound_at = tick.wrapping_add(STALE_AFTER_MS);
            let other_clock = if ahead {
                bound_at.wrapping_add(apart)
            } else {
                tick.wrapping_sub(apart)
            };
            let sources = Sources::new(&fx, fx.worker_clocked(at(other_clock)));
            // Health reads count pending events only for the source being read, though both share a compartment.
            sources.peer("nightly", false);
            let ci = |readings: &Readings, what: &str, want: Evidence| {
                assert_eq!(
                    Evidence::of(readings.of(&fx.source)),
                    want,
                    "{run}: the fixture source reads {what} with its evidence"
                );
            };
            let unchecked = |state: HealthState| Evidence {
                state,
                position: Position::START,
                checked_at: None,
                failed_at: None,
                pending: 0,
                oldest_pending_at: None,
            };
            let what = "before any check, at the bound from the cursor's creation";
            ci(
                &sources.clock(first_bound, what),
                what,
                unchecked(HealthState::Quiet),
            );
            let what = "before any check, one millisecond past the bound";
            let past = first_bound.wrapping_add(1);
            ci(
                &sources.clock(past, what),
                what,
                unchecked(HealthState::Stale),
            );
            let empty = |call: &str| {
                let pushed = fx.pushed();
                let (outcome, readings) = sources.intake((&fx.source, &pushed), COMMIT_BOUND, call);
                assert_eq!(
                    (outcome.stored, outcome.duplicates, outcome.position),
                    (vec![], 0, Position::START),
                    "{run}: {call} finds no arrival"
                );
                readings
            };
            for (n, &tick) in (1..).zip(&ticks) {
                sources.clock(tick, &format!("at quiet check {n}"));
                let readings = empty(&format!("intake, quiet check {n}"));
                assert_eq!(
                    fx.cursor().checked_at,
                    Some(at(tick)),
                    "{run}: quiet check {n} stores its time"
                );
                let what = format!("after quiet check {n}");
                ci(&readings, &what, Evidence::idle(HealthState::Quiet, tick));
            }
            let quiet = || Evidence::idle(HealthState::Quiet, tick);
            let stale = || Evidence::idle(HealthState::Stale, tick);
            let what = "during the stop, within the bound";
            ci(&sources.clock(tick.wrapping_add(stop), what), what, quiet());
            // Both handles report `Quiet` at `bound_at` and `Stale` at `bound_at + 1` for the fixture source.
            ci(
                &sources.clock(bound_at, "at the bound"),
                "at the bound",
                quiet(),
            );
            let what = "one millisecond past the bound";
            ci(
                &sources.clock(bound_at.wrapping_add(1), what),
                what,
                stale(),
            );
            let resumed = bound_at.wrapping_add(1).wrapping_add(beyond);
            let what = "later in the stop";
            ci(&sources.clock(resumed, what), what, stale());
            let readings = empty("intake after the stop");
            let checked = Evidence::idle(HealthState::Quiet, resumed);
            ci(&readings, "after the check that ends the stop", checked);
            let failed = resumed + 1;
            sources.clock(failed, "at the failed empty read");
            fx.base.intake().fail_next_reads(&fx.source, 1);
            let call = "failed empty read";
            let rows = fx.rows(RecordKind::Event);
            let readings = sources.refused(&fx.source, call);
            assert_eq!(
                fx.rows(RecordKind::Event),
                rows,
                "{run}: {call} stores no event and leaves each stored event at its store version"
            );
            let unreadable = Evidence {
                failed_at: Some(at(failed)),
                ..Evidence::idle(HealthState::Unreadable, resumed)
            };
            ci(&readings, "after the failed empty read", unreadable);
            assert_eq!(
                readings.of(&fx.source).last_failure,
                fx.cursor().last_failure,
                "{run}: health names the failed empty read"
            );
            sources.clock(failed + 1, "at the empty read after the failure");
            let readings = empty("successful empty read after the failure");
            let recovered = Evidence::idle(HealthState::Quiet, failed + 1);
            ci(&readings, "after empty recovery", recovered);
            assert_eq!(
                fx.cursor().last_failure,
                None,
                "{run}: the empty check clears the stored failure"
            );
        }

        #[test]
        fn unreadable_source_is_named() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, UNREADABLE);
            let failures = stream.between(3, 5);
            let first = 1 + stream.index(3);
            let second = 1 + stream.index(5);
            // The `step` limit keeps `(failures + 2) * step + 5` at or below `STALE_AFTER_MS`.
            let step = stream.between(1, (STALE_AFTER_MS - 5) / (failures + 2));
            let skew = stream.between(1, OFFSET_MAX_MS);
            let run = Run::new(UNREADABLE, seed, "failed reads within the bound");
            let fx = Fixture::new(run, skew);
            let intake = fx.base.intake();
            let sources = Sources::new(&fx, fx.worker());
            // `nightly` shares the fixture's scope and compartment; `weekly` has a scope and a compartment of its
            // own.
            let (peer, peer_position) = sources.peer("nightly", false);
            let (weekly, weekly_position) = sources.peer("weekly", true);
            let key = |batch: &str, n: usize| format!("{batch}-{n}");
            let mut position = Position::START;
            for n in 0..first {
                let pushed = key("first", n);
                position = fx.push(arrival(&pushed, "build", vec![], pushed.as_bytes()));
            }
            let good = STORE_START_MS.wrapping_add(step);
            sources.clock(good, "at the good check");
            let pushed = fx.pushed();
            let taken = fx.drain(COMMIT_BOUND, |name| {
                let (outcome, _) = sources.intake((&fx.source, &pushed), COMMIT_BOUND, name);
                Some(outcome)
            });
            let taken = taken.unwrap_or_default();
            assert_eq!(
                taken.len(),
                first,
                "{run}: the good check stores the first arrivals"
            );
            assert_eq!(
                (fx.cursor().position, intake.acked(&fx.source)),
                (position, position),
                "{run}: the good check stores and acknowledges the first arrivals' position"
            );
            let first_rows = fx.rows(RecordKind::Event);
            assert_eq!(
                first_rows.len(),
                first + 2,
                "{run}: the store holds the first arrivals' events and the other two sources' events"
            );
            let held = fx.events();
            for n in 0..first {
                let pushed = key("first", n);
                let event = keyed(&fx, &held, &pushed);
                assert!(
                    taken.contains(&event.id),
                    "{run}: the good check stored {pushed}"
                );
                holds_bytes(&fx, event, pushed.as_bytes());
            }
            let mut last = position;
            for n in 0..second {
                let pushed = key("second", n);
                last = fx.push(arrival(&pushed, "build", vec![], pushed.as_bytes()));
            }
            intake.fail_next_reads(&fx.source, failures);
            let mut now = good;
            for n in 1..=failures {
                now = now.wrapping_add(step);
                sources.clock(now, &format!("at failing read {n}"));
                let call = format!("intake, failing read {n} of {failures}");
                assert!(
                    now - good <= STALE_AFTER_MS,
                    "{run}: {call} is within the last good check's bound"
                );
                let readings = sources.refused(&fx.source, &call);
                let cursor = fx.cursor();
                assert_eq!(
                    (cursor.position, cursor.checked_at, intake.acked(&fx.source)),
                    (position, Some(at(good)), position),
                    "{run}: {call} keeps the position, the last good check and the acknowledgement"
                );
                assert_eq!(
                    cursor.last_failure.as_ref().map(IntakeFailure::at),
                    Some(at(now)),
                    "{run}: {call} stores its failure with its store time"
                );
                assert_eq!(
                    fx.rows(RecordKind::Event),
                    first_rows,
                    "{run}: {call} stores no event and leaves each stored event at its store version"
                );
                let unreadable = Evidence {
                    state: HealthState::Unreadable,
                    position,
                    checked_at: Some(at(good)),
                    failed_at: Some(at(now)),
                    pending: first,
                    oldest_pending_at: Some(at(good)),
                };
                let what = format!("after failing read {n}");
                sources.expect(&readings, &fx.source, &what, unreadable);
                assert_eq!(
                    readings.of(&fx.source).last_failure,
                    cursor.last_failure,
                    "{run}: the health answer after {call} names the stored failure"
                );
            }
            // Reserved millisecond 1 of 5: nightly's good read, after the fixture source's last failure.
            let last_failed = now;
            let nightly_checked = last_failed + 1;
            sources.clock(nightly_checked, "at nightly's good read");
            let call = "intake of the source nightly, an empty good read beside the failing source";
            let (outcome, readings) = sources.intake((&peer, &[peer_position]), COMMIT_BOUND, call);
            assert_eq!(
                (outcome.stored, outcome.duplicates, outcome.position),
                (vec![], 0, peer_position),
                "{run}: {call} finds no arrival"
            );
            let behind = Evidence {
                state: HealthState::Unreadable,
                position,
                checked_at: Some(at(good)),
                failed_at: Some(at(last_failed)),
                pending: first,
                oldest_pending_at: Some(at(good)),
            };
            let what = "after a sibling's good check newer than the failure";
            sources.expect(&readings, &fx.source, what, behind);
            assert_eq!(
                readings.of(&fx.source).last_failure,
                fx.cursor().last_failure,
                "{run}: the health answer after {call} names the fixture source's own stored failure"
            );
            let recovered_at = nightly_checked + step;
            sources.clock(recovered_at, "at the good read after the failures");
            let call = "intake, the good read after the failures";
            let pushed = fx.pushed();
            let (outcome, _) = sources.intake((&fx.source, &pushed), COMMIT_BOUND, call);
            assert_eq!(
                (outcome.stored.len(), outcome.duplicates, outcome.position),
                (second, 0, last),
                "{run}: {call} stores every arrival the failures held back"
            );
            let cursor = fx.cursor();
            assert_eq!(
                (
                    cursor.position,
                    cursor.checked_at,
                    cursor.last_failure.clone(),
                    intake.acked(&fx.source)
                ),
                (last, Some(at(recovered_at)), None, last),
                "{run}: {call} stores its check, clears the failure and acknowledges"
            );
            let recovered = fx.rows(RecordKind::Event);
            let kept = first_rows.iter().all(|row| recovered.contains(row));
            assert!(
                kept && recovered.len() == first + 2 + second,
                "{run}: {call} adds the held-back events and leaves each earlier event at its store version"
            );
            let held = fx.events();
            for n in 0..second {
                let pushed = key("second", n);
                let event = keyed(&fx, &held, &pushed);
                assert!(
                    outcome.stored.contains(&event.id),
                    "{run}: {call} stored {pushed}"
                );
                holds_bytes(&fx, event, pushed.as_bytes());
            }
            // Reserved milliseconds 2 and 3 of 5: the failures of `nightly` and `weekly`, strictly after the
            // fixture source's good read.
            let (peer_failed_at, weekly_failed_at) = (recovered_at + 1, recovered_at + 2);
            assert!(
                weekly_failed_at - STORE_START_MS <= STALE_AFTER_MS,
                "{run}: the other sources' failed reads fall within their last good checks' bound"
            );
            let rows = fx.rows(RecordKind::Event);
            sources.clock(peer_failed_at, "at the failing read of nightly");
            intake.fail_next_reads(&peer, 1);
            let call = "intake of the second source, failing";
            sources.refused(&peer, call);
            assert_eq!(
                fx.rows(RecordKind::Event),
                rows,
                "{run}: {call} stores no event and leaves each stored event at its store version"
            );
            sources.clock(weekly_failed_at, "at the failing read of weekly");
            intake.fail_next_reads(&weekly, 1);
            let call = "intake of the source weekly, failing";
            let readings = sources.refused(&weekly, call);
            assert_eq!(
                fx.rows(RecordKind::Event),
                rows,
                "{run}: {call} stores no event and leaves each stored event at its store version"
            );
            let backlog = |state: HealthState| Evidence {
                state,
                position: last,
                checked_at: Some(at(recovered_at)),
                failed_at: None,
                pending: first + second,
                oldest_pending_at: Some(at(good)),
            };
            let what = "after the good read, with the other sources failing";
            sources.expect(&readings, &fx.source, what, backlog(HealthState::Busy));
            let peer_failed = Evidence {
                state: HealthState::Unreadable,
                position: peer_position,
                checked_at: Some(at(nightly_checked)),
                failed_at: Some(at(peer_failed_at)),
                pending: 1,
                oldest_pending_at: Some(at(STORE_START_MS)),
            };
            let weekly_failed = Evidence {
                position: weekly_position,
                checked_at: Some(at(STORE_START_MS)),
                failed_at: Some(at(weekly_failed_at)),
                ..peer_failed
            };
            sources.expect(&readings, &peer, "for the failing peer", peer_failed);
            let what = "for the failing source weekly";
            sources.expect(&readings, &weekly, what, weekly_failed);
            let stored = cursor_of(&fx, &weekly);
            let own = fx.event_keyed("weekly-0");
            assert_eq!(
                (
                    (stored.scope, stored.compartment),
                    &readings.of(&weekly).last_failure
                ),
                ((own.scope, own.compartment), &stored.last_failure),
                "{run}: the health answer for weekly names the failure stored under weekly's own scope and compartment"
            );
            assert_ne!(
                (stored.scope, stored.compartment),
                (fx.scope, fx.compartment),
                "{run}: weekly's cursor keeps a placement apart from the fixture's"
            );
            // Reserved milliseconds 4 and 5 of 5: the good reads of `nightly` and `weekly` after their failures,
            // before the store's clock moves to the fixture source's bound.
            let back = |source: &SourceId, source_position: Position, millis: u64| {
                let name = source.as_str();
                sources.clock(
                    millis,
                    &format!("at the good read of {name} after its failure"),
                );
                let call = format!("intake of the source {name}, the good read after its failure");
                let checked = (source, &[source_position][..]);
                let (outcome, readings) = sources.intake(checked, COMMIT_BOUND, &call);
                assert_eq!(
                    (outcome.stored, outcome.duplicates, outcome.position),
                    (vec![], 0, source_position),
                    "{run}: {call} finds no arrival"
                );
                let busy = Evidence {
                    state: HealthState::Busy,
                    position: source_position,
                    checked_at: Some(at(millis)),
                    failed_at: None,
                    pending: 1,
                    oldest_pending_at: Some(at(STORE_START_MS)),
                };
                sources.expect(&readings, source, &format!("after {call}"), busy);
            };
            let peer_back = recovered_at + 3;
            back(&peer, peer_position, peer_back);
            back(&weekly, weekly_position, recovered_at + 4);
            let bound_at = recovered_at.wrapping_add(STALE_AFTER_MS);
            let what = "at the bound from the good read";
            let readings = sources.clock(bound_at, what);
            sources.expect(&readings, &fx.source, what, backlog(HealthState::Busy));
            let what = "one millisecond past the bound, with events pending";
            let readings = sources.clock(bound_at.wrapping_add(1), what);
            sources.expect(&readings, &fx.source, what, backlog(HealthState::Stale));
            let sibling = Evidence {
                state: HealthState::Busy,
                position: peer_position,
                checked_at: Some(at(peer_back)),
                failed_at: None,
                pending: 1,
                oldest_pending_at: Some(at(STORE_START_MS)),
            };
            let what = "while the fixture source reads Stale, with a good check newer than the fixture source's";
            sources.expect(&readings, &peer, what, sibling);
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
