//! Invariant 11: each receipt and each error has a trace entry whose causal path reaches the event that started
//! its task.
//!
//! The tests use one fixed kernel schedule with `InMemoryPorts` and two tasks started by separate events. An
//! observer collects three receipts and two errors from stored operations, and one check walks the causal path of
//! each trace entry representing a collected receipt or error. `TOD_SEED` (decimal `u64`, default `0`) seeds only
//! the ports. Replay the failing test with
//! `TOD_SEED=<seed> cargo test -p tod-core --test trace_path_i11 -- <case name> --exact`.

mod invariant {
    mod i11 {
        use std::cell::Cell;
        use std::collections::BTreeSet;
        use std::fmt::{self, Debug};

        use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
        use tod_core::ports::record_store::{
            Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
        };
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::predicates::{PathFault, Root, Snapshot, causal_root};
        use tod_core::records::{
            Authority, Budget, CancelRule, Cause, CompartmentId, ContentHash, CorrelationId, Cost,
            DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, FaultClass,
            FaultCode, Key, Operation, OperationId, OperationState, Outcome, PayloadRef, RunId,
            Scope, ScopeId, SourceCursor, SourceId, Task, TaskId, Timestamp, TraceEntry, TraceId,
            TraceKind, Trigger, WorkerId,
        };
        use tod_core::verbs::{
            EffectRequest, LEASE_TERM_MS, Lease, SettleOutcome, Settlement, Step, StepEnd,
            WaitRequest,
        };
        use tod_kernel::{Kernel, KernelError};

        const MAIN: &str =
            "invariant::i11::every_new_receipt_and_error_walks_to_the_event_that_started_its_task";
        const PLANTED: &str = "invariant::i11::planted_paths_pass_the_same_check";
        const DEFECTS: &str = "invariant::i11::each_planted_defect_is_named";

        const RECEIPT: &str = "receipt";
        const FIRST_KIND: &str = "planted-step";
        const ERROR_KIND: &str = "planted-error";
        const FAULT_CODE: &str = "planted-unknown-outcome";

        const NO_ENTRY: &str = "no trace entry stands for it";
        const OTHER_TASK: &str = "its path ends at an event of another task";
        const LATER_EVENT: &str = "its path ends at a later event of its own task";
        const LEGACY: &str = "its path ends at a legacy root";
        const NO_EVENT: &str = "its path ends at a record that is no event";
        const NO_START: &str = "its path starts at an entry the snapshot lacks";
        const NO_CAUSE: &str = "its path stops at an entry with no cause";
        const DANGLING: &str = "its path stops at an entry that names a key the snapshot lacks";
        const NO_ROOT_KIND: &str = "its path stops at a cause of no root kind";
        const CYCLE: &str = "its path returns to an entry it has passed";
        const OTHER_FAULT: &str = "its path stops at a fault this file has no words for";

        const CALLS: [&str; 19] = [
            "call 1, the intake of the first event",
            "call 2, the bind of the first event",
            "call 3, the intake of the second event",
            "call 4, the bind of the second event",
            "call 5, the first worker's claim",
            "call 6, the second worker's claim",
            "call 7, the first task's step",
            "call 8, the second task's step",
            "call 9, the killed dispatch",
            "call 10, the dispatch whose response is lost",
            "call 11, the second task's park",
            "call 12, the successor's takeover",
            "call 13, the successor's reconcile",
            "call 14, the successor's request",
            "call 15, the successor's dispatch",
            "call 16, the intake of the completion",
            "call 17, the settlement of the wait",
            "call 18, the further worker's takeover",
            "call 19, the further worker's reconcile",
        ];

        fn label(call: usize) -> &'static str {
            CALLS[call - 1]
        }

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

        #[derive(Clone, Copy)]
        struct Run {
            case: &'static str,
            seed: u64,
        }

        impl Run {
            fn new(case: &'static str) -> Self {
                let seed = tod_seed();
                Self { case, seed }
            }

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
                write!(f, "{} at TOD_SEED={}, the fixed case", self.case, self.seed)
            }
        }

        #[must_use = "a verb result is asserted where the call is made"]
        struct Call<'a, T> {
            run: Run,
            call: &'a str,
            got: Result<T, KernelError>,
        }

        impl<T: Debug + PartialEq> Call<'_, T> {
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

            #[track_caller]
            fn refused(self, want: KernelError) {
                let want = Err(want);
                assert!(
                    self.got == want,
                    "{}: {} returned {:?} where it returns {want:?}",
                    self.run,
                    self.call,
                    self.got
                );
            }
        }

        const STORE_START_MS: u64 = 1_800_000_000_000;
        const WAIT_DEADLINE_MS: u64 = STORE_START_MS + 30 * 86_400_000;
        const STALE_AFTER_MS: u64 = 2 * 86_400_000;
        const DESTINATIONS: [&str; 3] = ["tracker", "mail", "board"];
        const MINTED: &str = "a fixture id minted inside the id's time range";

        fn fixture_draw(n: u64) -> u128 {
            (0xf1c5 << 64) | u128::from(n)
        }

        fn destination(index: usize) -> DestinationId {
            DestinationId::new(DESTINATIONS[index]).expect("a valid destination")
        }

        fn arrival(key: &str) -> Arrival {
            let payload = key.as_bytes().to_vec();
            let key = DeliveryKey::new(key).expect("a valid delivery key");
            let kind = EventKind::new("finding").expect("a valid event kind");
            Arrival::new(key, kind, Vec::new(), payload)
        }

        fn wait_on(correlation: CorrelationId) -> WaitRequest {
            let deadline = Timestamp::from_millis(WAIT_DEADLINE_MS);
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            WaitRequest::new(correlation, trigger, deadline, rule)
        }

        fn effect(to: usize, payload: &[u8]) -> EffectRequest {
            let kind = EffectKind::new("comment").expect("a valid effect kind");
            EffectRequest::new(kind, destination(to), payload.to_vec())
        }

        struct Fixture {
            run: Run,
            base: InMemoryPorts,
            observer: InMemoryPorts,
            host: Kernel,
            scope: ScopeId,
            compartment: CompartmentId,
            source: SourceId,
            draws: Cell<u64>,
            workers: Cell<u64>,
        }

        impl Fixture {
            fn new(run: Run) -> Self {
                let at = Timestamp::from_millis(STORE_START_MS);
                let base = InMemoryPorts::new(run.seed);
                base.record_store().set(at);
                base.clock().set(at);
                let observer = base.worker();
                let scope = ScopeId::mint(at, fixture_draw(0)).expect(MINTED);
                let compartment = CompartmentId::of(scope);
                let authority = (0..DESTINATIONS.len()).fold(
                    Authority::empty().with_read(compartment),
                    |authority, index| authority.with_publish(destination(index)),
                );
                let budget = Budget::capped_at(Cost::from_billionths(1_000_000_000));
                let source = SourceId::new("ci").expect("a valid source");
                let cursor =
                    SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, at);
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
                    draws: Cell::new(2),
                    workers: Cell::new(0),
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

            fn correlation(&self) -> CorrelationId {
                CorrelationId::mint(self.at(), self.draw()).expect(MINTED)
            }

            fn trace_id(&self) -> TraceId {
                TraceId::mint(self.at(), self.draw()).expect(MINTED)
            }

            fn worker(&self) -> Worker {
                let ordinal = self.workers.get().wrapping_add(1);
                self.workers.set(ordinal);
                let apart = ordinal.wrapping_mul(1_009);
                let clock = if ordinal % 2 == 1 {
                    STORE_START_MS.wrapping_add(apart)
                } else {
                    STORE_START_MS.wrapping_sub(apart)
                };
                let ports = self.base.worker();
                ports.clock().set(Timestamp::from_millis(clock));
                let id = WorkerId::mint(self.at(), self.draw()).expect(MINTED);
                let kernel = Kernel::new(ports.ports(), id);
                Worker { ports, kernel, id }
            }

            fn set_store_clock(&self, at: Timestamp) {
                self.observer.record_store().set(at);
            }

            fn store_now(&self) -> Timestamp {
                match self.observer.ports().record_store.now() {
                    Ok(now) => now,
                    Err(error) => panic!("{}: the store's clock failed: {error:?}", self.run),
                }
            }

            fn scan(&self, kind: RecordKind) -> Vec<Versioned> {
                match self.observer.record_store().scan(kind) {
                    Ok(rows) => rows,
                    Err(error) => panic!(
                        "{}: the observer's scan of {kind:?} failed: {error:?}",
                        self.run
                    ),
                }
            }

            fn rows(&self) -> Vec<(Record, u64)> {
                let rows = RecordKind::ALL.into_iter().flat_map(|kind| self.scan(kind));
                rows.map(|row| {
                    let version = row.version();
                    (row.into_record(), version)
                })
                .collect()
            }

            fn row(&self, key: &Key) -> Option<Record> {
                match self.observer.record_store().get(key) {
                    Ok(row) => row.map(Versioned::into_record),
                    Err(error) => panic!(
                        "{}: the observer's read of {key:?} failed: {error:?}",
                        self.run
                    ),
                }
            }

            fn snapshot(&self) -> Snapshot {
                let rows = RecordKind::ALL.into_iter().flat_map(|kind| self.scan(kind));
                Snapshot::new(self.store_now(), rows, [], [])
            }

            #[track_caller]
            fn task(&self, id: TaskId) -> Task {
                let Some(Record::Task(task)) = self.row(&Key::Task(id)) else {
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

            fn event(&self, id: EventId) -> Option<Event> {
                match self.row(&Key::Event(id)) {
                    Some(Record::Event(event)) => Some(event),
                    _ => None,
                }
            }

            fn operations(&self) -> Vec<Operation> {
                let rows = self.scan(RecordKind::Operation).into_iter();
                let picked = rows.map(|row| match row.into_record() {
                    Record::Operation(operation) => operation,
                    other => panic!("{}: a scan of operations read {other:?}", self.run),
                });
                picked.collect()
            }

            #[track_caller]
            fn operation(&self, id: OperationId) -> Operation {
                let Some(Record::Operation(operation)) = self.row(&Key::Operation(id)) else {
                    panic!("{}: the store holds no operation {id:?}", self.run);
                };
                operation
            }

            #[track_caller]
            fn operation_at(&self, task: TaskId, to: usize) -> OperationId {
                let mut found = self.operations();
                found.retain(|operation| {
                    operation.task == task && operation.destination == destination(to)
                });
                let [operation] = &found[..] else {
                    panic!(
                        "{}: task {task:?} holds {found:?} at {}",
                        self.run, DESTINATIONS[to]
                    );
                };
                operation.id
            }

            fn writes_of(&self, operation: &Operation) -> usize {
                let writes = self.base.destination().writes(&operation.destination);
                let under = writes
                    .iter()
                    .filter(|write| write.operation_id() == operation.id);
                under.count()
            }

            fn entries(&self) -> Vec<TraceEntry> {
                let rows = self.scan(RecordKind::TraceEntry).into_iter();
                let picked = rows.map(|row| match row.into_record() {
                    Record::TraceEntry(entry) => entry,
                    other => panic!("{}: a scan of trace entries read {other:?}", self.run),
                });
                picked.collect()
            }

            #[track_caller]
            fn intake(&self, call: usize, arrival: Arrival) -> EventId {
                let key = arrival.key().clone();
                self.base.intake().push(&self.source, arrival);
                let got = self.host.intake(&self.source, COMMIT_BOUND);
                let outcome = self.run.call(label(call), got).ok();
                let rows = self.scan(RecordKind::Event).into_iter();
                let keyed = rows.filter_map(|row| match row.into_record() {
                    Record::Event(event) if event.delivery_id.key() == &key => Some(event.id),
                    _ => None,
                });
                let keyed: Vec<_> = keyed.collect();
                assert_eq!(
                    outcome.stored,
                    keyed,
                    "{}: {} stores the one event of its arrival",
                    self.run,
                    label(call)
                );
                assert_eq!(keyed.len(), 1, "{}: {}", self.run, label(call));
                keyed[0]
            }

            #[track_caller]
            fn bind(&self, call: usize, event: EventId) -> TaskId {
                let got = self.host.bind(event);
                let Some(task) = self.run.call(label(call), got).ok() else {
                    panic!("{}: {} left the event unbound", self.run, label(call));
                };
                task
            }
        }

        struct Worker {
            ports: InMemoryPorts,
            kernel: Kernel,
            id: WorkerId,
        }

        #[track_caller]
        fn expiry_within_term(fx: &Fixture, call: &str, at: Timestamp, expiry: Timestamp) {
            let latest = at.as_millis().wrapping_add(LEASE_TERM_MS);
            assert!(
                expiry > at && expiry.as_millis() <= latest,
                "{}: {call} at {at:?} sets the expiry {expiry:?} within the lease term",
                fx.run
            );
        }

        #[track_caller]
        fn takeover(fx: &Fixture, worker: &Worker, task: TaskId, call: &str) -> Lease {
            let run = fx.run;
            let held = fx.task(task);
            if let (Some(_), Some(expiry)) = (held.lease_holder, held.lease_expires_at) {
                fx.set_store_clock(Timestamp::from_millis(expiry.as_millis().wrapping_add(1)));
            }
            let at = fx.store_now();
            let others = || {
                let mut rows = fx.rows();
                rows.retain(
                    |(record, _)| !matches!(record, Record::Task(stored) if stored.id == task),
                );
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
            let lease = run.call(call, worker.kernel.claim(task)).ok();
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
            expiry_within_term(fx, call, at, lease.expires_at);
            lease
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Class {
            Receipt,
            Error,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        struct Fact {
            class: Class,
            operation: OperationId,
            task: TaskId,
            call: &'static str,
        }

        impl Fact {
            fn text(&self) -> String {
                let class = match self.class {
                    Class::Receipt => "the receipt",
                    Class::Error => "the error",
                };
                let (key, task) = (Key::Operation(self.operation), self.task);
                format!("{class} on {key:?} of task {task:?} after {}", self.call)
            }
        }

        #[derive(Default)]
        struct Observer {
            receipts: Vec<OperationId>,
            errors: Vec<(OperationId, OperationState)>,
            facts: Vec<Fact>,
        }

        impl Observer {
            fn after(&mut self, fx: &Fixture, call: usize) {
                let call = label(call);
                for operation in fx.operations() {
                    let (id, task, state) = (operation.id, operation.task, operation.state);
                    if operation.receipt.is_some() && !self.receipts.contains(&id) {
                        self.receipts.push(id);
                        let class = Class::Receipt;
                        self.facts.push(Fact {
                            class,
                            operation: id,
                            task,
                            call,
                        });
                    }
                    let open = matches!(
                        state,
                        OperationState::Failed
                            | OperationState::Unknown
                            | OperationState::Dispatched
                    );
                    if open && !self.errors.contains(&(id, state)) {
                        self.errors.push((id, state));
                        let class = Class::Error;
                        self.facts.push(Fact {
                            class,
                            operation: id,
                            task,
                            call,
                        });
                    }
                }
            }
        }

        struct Played {
            fx: Fixture,
            facts: Vec<Fact>,
            started: [(TaskId, EventId); 2],
            completion: EventId,
            operations: [OperationId; 3],
        }

        impl Played {
            fn started_by(&self, task: TaskId) -> EventId {
                let Some((_, event)) = self.started.iter().find(|(made, _)| *made == task) else {
                    panic!("{}: {task:?} is no task of the script", self.fx.run);
                };
                *event
            }

            fn next_operation(&self, operation: OperationId) -> OperationId {
                let Some(at) = self.operations.iter().position(|id| *id == operation) else {
                    panic!(
                        "{}: {operation:?} is no operation of the script",
                        self.fx.run
                    );
                };
                self.operations[(at + 1) % self.operations.len()]
            }

            fn other(&self, task: TaskId) -> TaskId {
                let [(first, _), (second, _)] = self.started;
                if task == first { second } else { first }
            }
        }

        #[track_caller]
        fn play(run: Run) -> Played {
            let fx = Fixture::new(run);
            let mut seen = Observer::default();
            let first_event = fx.intake(1, arrival("first"));
            seen.after(&fx, 1);
            let first = fx.bind(2, first_event);
            seen.after(&fx, 2);
            let second_event = fx.intake(3, arrival("second"));
            seen.after(&fx, 3);
            let second = fx.bind(4, second_event);
            seen.after(&fx, 4);
            let (w1, w2) = (fx.worker(), fx.worker());
            let lease_1 = run.call(label(5), w1.kernel.claim(first)).ok();
            seen.after(&fx, 5);
            let lease_2 = run.call(label(6), w2.kernel.claim(second)).ok();
            seen.after(&fx, 6);
            let step = Step::new(
                vec![first_event],
                Vec::new(),
                vec![effect(0, b"the first task's effect")],
                StepEnd::Continue,
            );
            run.call(label(7), w1.kernel.commit_step(&lease_1, step))
                .is(());
            seen.after(&fx, 7);
            let correlation = fx.correlation();
            let step = Step::new(
                vec![second_event],
                vec![wait_on(correlation)],
                vec![effect(1, b"the second task's effect")],
                StepEnd::Continue,
            );
            run.call(label(8), w2.kernel.commit_step(&lease_2, step))
                .is(());
            seen.after(&fx, 8);
            let (killed, lost) = (fx.operation_at(first, 0), fx.operation_at(second, 1));
            let store = w1.ports.record_store();
            store.kill_after(store.commits() + 1);
            let got = w1.kernel.dispatch(&lease_1, killed);
            run.call(label(9), got).refused(KernelError::Unavailable);
            let marked = fx.operation(killed);
            assert_eq!(
                (marked.state, fx.writes_of(&marked), store.killed()),
                (OperationState::Dispatched, 1, true),
                "{run}: after {} the operation stands marked, the destination holds its write and the first worker's handle reads as killed",
                label(9)
            );
            seen.after(&fx, 9);
            fx.base.destination().lose_next_response();
            let got = w2.kernel.dispatch(&lease_2, lost);
            run.call(label(10), got).is(OperationState::Unknown);
            let unknown = fx.operation(lost);
            assert_eq!(
                (unknown.state, &unknown.receipt, fx.writes_of(&unknown)),
                (OperationState::Unknown, &None, 1),
                "{run}: after {} the operation reads unknown with no receipt while the destination holds its write",
                label(10)
            );
            seen.after(&fx, 10);
            let park = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Park);
            run.call(label(11), w2.kernel.commit_step(&lease_2, park))
                .is(());
            seen.after(&fx, 11);
            let w3 = fx.worker();
            let lease_3 = takeover(&fx, &w3, first, label(12));
            seen.after(&fx, 12);
            let got = w3.kernel.reconcile(killed);
            run.call(label(13), got).is(OperationState::Confirmed);
            seen.after(&fx, 13);
            let request = effect(2, b"the successor's effect");
            let third = run
                .call(label(14), w3.kernel.request_effect(&lease_3, request))
                .ok();
            seen.after(&fx, 14);
            let got = w3.kernel.dispatch(&lease_3, third);
            run.call(label(15), got).is(OperationState::Confirmed);
            seen.after(&fx, 15);
            let completion = fx.intake(16, arrival("completion").with_correlation_id(correlation));
            seen.after(&fx, 16);
            let w4 = fx.worker();
            let settled = w4
                .kernel
                .settle_wait(correlation, Settlement::Completion(completion));
            run.call(label(17), settled).is(SettleOutcome::Settled);
            seen.after(&fx, 17);
            takeover(&fx, &w4, second, label(18));
            seen.after(&fx, 18);
            let got = w4.kernel.reconcile(lost);
            run.call(label(19), got).is(OperationState::Confirmed);
            seen.after(&fx, 19);
            let want = [
                (Class::Error, killed, first, 9),
                (Class::Error, lost, second, 10),
                (Class::Receipt, killed, first, 13),
                (Class::Receipt, third, first, 15),
                (Class::Receipt, lost, second, 19),
            ];
            let want = want.map(|(class, operation, task, call)| Fact {
                class,
                operation,
                task,
                call: label(call),
            });
            assert_eq!(
                seen.facts, want,
                "{run}: the observer collects two errors and three receipts in call order"
            );
            let started = [(first, first_event), (second, second_event)];
            let operations = [killed, lost, third];
            Played {
                fx,
                facts: seen.facts,
                started,
                completion,
                operations,
            }
        }

        fn stands_for(entry: &TraceEntry, fact: &Fact) -> bool {
            let failed = matches!(entry.outcome, Some(Outcome::Failed { .. }));
            let fits = match fact.class {
                Class::Receipt => entry.kind.as_str() == RECEIPT && !failed,
                Class::Error => failed,
            };
            let key = Key::Operation(fact.operation);
            fits && entry.task == fact.task && entry.inputs.contains(&key)
        }

        fn fault_reason(fault: &PathFault) -> &'static str {
            if matches!(fault, PathFault::NoEntry(_)) {
                NO_START
            } else if matches!(fault, PathFault::NoCause(_)) {
                NO_CAUSE
            } else if matches!(fault, PathFault::Dangling(_)) {
                DANGLING
            } else if matches!(fault, PathFault::NoRootKind(_)) {
                NO_ROOT_KIND
            } else if matches!(fault, PathFault::Cycle(_)) {
                CYCLE
            } else {
                OTHER_FAULT
            }
        }

        fn root_reason(answer: &Result<Root, PathFault>) -> &'static str {
            match answer {
                Ok(Root::Legacy(_)) => LEGACY,
                Ok(_) => NO_EVENT,
                Err(fault) => fault_reason(fault),
            }
        }

        fn misses(
            played: &Played,
            snapshot: &Snapshot,
            entry: TraceId,
            fact: &Fact,
        ) -> Option<&'static str> {
            let answer = causal_root(snapshot, entry);
            let Ok(Root::Record(Key::Event(root))) = answer else {
                return Some(root_reason(&answer));
            };
            let stored = played.fx.event(root);
            if stored.is_none_or(|event| event.task != Some(fact.task)) {
                Some(OTHER_TASK)
            } else if root != played.started_by(fact.task) {
                Some(LATER_EVENT)
            } else {
                None
            }
        }

        fn entry_part(id: TraceId) -> String {
            format!("entry {id:?}")
        }

        fn check(played: &Played, snapshot: &Snapshot, entries: &[TraceEntry]) -> Vec<String> {
            let mut lines = Vec::new();
            let mut standing = BTreeSet::new();
            for fact in &played.facts {
                let mut any = false;
                for entry in entries.iter().filter(|entry| stands_for(entry, fact)) {
                    any = true;
                    standing.insert(entry.id);
                    if let Some(reason) = misses(played, snapshot, entry.id, fact) {
                        let id = entry.id;
                        lines.push(format!("{}: {} {reason}", fact.text(), entry_part(id)));
                    }
                }
                if !any {
                    lines.push(format!("{}: {NO_ENTRY}", fact.text()));
                }
            }
            for entry in entries.iter().filter(|entry| !standing.contains(&entry.id)) {
                let answer = causal_root(snapshot, entry.id);
                if !matches!(answer, Ok(Root::Record(Key::Event(_)))) {
                    let (id, reason) = (entry.id, root_reason(&answer));
                    let entry = entry_part(id);
                    lines.push(format!("{entry}, standing for no fact: {reason}"));
                }
            }
            lines
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Defect {
            NoEntry,
            OtherTask,
            OtherOperation,
            OtherLabel,
            FailedReceipt,
            CompletedError,
            NoOutcome,
            OtherTaskEvent,
            LaterEvent,
            LegacyFirst,
            NoCauseFirst,
            SecondWithoutCause,
            DanglingFirst,
            NoRootKindFirst,
            CycleFirst,
            Orphan,
            DanglingInput,
            FailedUnderReceiptLabel,
        }

        const ALL: &[usize] = &[0, 1, 2, 3, 4];
        const RECEIPTS: &[usize] = &[2, 3, 4];
        const ERRORS: &[usize] = &[0, 1];
        const SECOND_TASK: &[usize] = &[1, 4];

        const ROWS: [(Defect, &[usize], usize, &str); 18] = [
            (Defect::NoEntry, ALL, 1, NO_ENTRY),
            (Defect::OtherTask, ALL, 1, NO_ENTRY),
            (Defect::OtherOperation, ALL, 1, NO_ENTRY),
            (Defect::OtherLabel, RECEIPTS, 1, NO_ENTRY),
            (Defect::FailedReceipt, RECEIPTS, 1, NO_ENTRY),
            (Defect::CompletedError, ERRORS, 1, NO_ENTRY),
            (Defect::NoOutcome, ERRORS, 1, NO_ENTRY),
            (Defect::OtherTaskEvent, ALL, 1, OTHER_TASK),
            (Defect::LaterEvent, SECOND_TASK, 1, LATER_EVENT),
            (Defect::LegacyFirst, ALL, 2, LEGACY),
            (Defect::NoCauseFirst, ALL, 2, NO_CAUSE),
            (Defect::SecondWithoutCause, ALL, 1, NO_CAUSE),
            (Defect::DanglingFirst, ALL, 2, DANGLING),
            (Defect::NoRootKindFirst, ALL, 2, NO_ROOT_KIND),
            (Defect::CycleFirst, ALL, 2, CYCLE),
            (Defect::Orphan, ALL, 1, NO_CAUSE),
            (Defect::DanglingInput, ALL, 1, DANGLING),
            (Defect::FailedUnderReceiptLabel, ERRORS, 1, OTHER_TASK),
        ];

        fn failed() -> Outcome {
            let code = FaultCode::new(FAULT_CODE).expect("a valid fault code");
            Outcome::failed(FaultClass::UnknownOutcome, code)
        }

        fn planted(
            fx: &Fixture,
            id: TraceId,
            task: TaskId,
            kind: &str,
            cause: Cause,
            inputs: Vec<Key>,
        ) -> TraceEntry {
            let run = RunId::mint(fx.at(), fx.draw()).expect(MINTED);
            let kind = TraceKind::new(kind).expect("a valid kind label");
            let payload = PayloadRef::Stored(ContentHash::of(b"a planted step"));
            let cost = Cost::from_billionths(0);
            let (scope, compartment, at) = (fx.scope, fx.compartment, fx.at());
            let mut entry =
                TraceEntry::new(id, task, run, kind, payload, cost, scope, compartment, at);
            entry.cause = cause;
            entry.inputs = inputs;
            entry
        }

        #[track_caller]
        fn commit(fx: &Fixture, entry: TraceEntry) -> TraceId {
            let id = entry.id;
            let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
            let committed = fx.base.ports().record_store.commit(put);
            assert_eq!(
                committed,
                Ok(()),
                "{}: the host's handle commits a planted entry",
                fx.run
            );
            id
        }

        struct Plant {
            ids: Vec<TraceId>,
            first: Option<TraceId>,
            second: Option<TraceId>,
            orphan: Option<TraceId>,
        }

        fn plant(played: &Played, broken: Option<(usize, Defect)>) -> Plant {
            let fx = &played.fx;
            let mut plant = Plant {
                ids: Vec::new(),
                first: None,
                second: None,
                orphan: None,
            };
            for (at, fact) in played.facts.iter().enumerate() {
                let defect = broken
                    .filter(|(index, _)| *index == at)
                    .map(|(_, defect)| defect);
                let task = fact.task;
                let first = fx.trace_id();
                let mut first_cause = Cause::By(Key::Event(played.started_by(task)));
                let mut cause = Cause::By(Key::TraceEntry(first));
                let (mut owner, mut operation) = (task, fact.operation);
                let mut absent_input = None;
                let (mut kind, mut outcome) = match fact.class {
                    Class::Receipt => (RECEIPT, Some(Outcome::Completed)),
                    Class::Error => (ERROR_KIND, Some(failed())),
                };
                match defect {
                    Some(Defect::NoEntry) => continue,
                    Some(Defect::OtherTask) => owner = played.other(task),
                    Some(Defect::OtherOperation) => operation = played.next_operation(operation),
                    Some(Defect::OtherLabel) => kind = ERROR_KIND,
                    Some(Defect::FailedReceipt) => outcome = Some(failed()),
                    Some(Defect::CompletedError) => outcome = Some(Outcome::Completed),
                    Some(Defect::NoOutcome) => outcome = None,
                    Some(Defect::OtherTaskEvent) => {
                        let other = played.started_by(played.other(task));
                        cause = Cause::By(Key::Event(other));
                    }
                    Some(Defect::LaterEvent) => cause = Cause::By(Key::Event(played.completion)),
                    Some(Defect::LegacyFirst) => first_cause = Cause::Legacy,
                    Some(Defect::NoCauseFirst) => first_cause = Cause::Unrecorded,
                    Some(Defect::DanglingFirst) => {
                        let absent = EventId::mint(fx.at(), fx.draw()).expect(MINTED);
                        first_cause = Cause::By(Key::Event(absent));
                    }
                    Some(Defect::NoRootKindFirst) => first_cause = Cause::By(Key::Task(task)),
                    Some(Defect::CycleFirst) => first_cause = Cause::By(Key::TraceEntry(first)),
                    Some(Defect::DanglingInput) => {
                        let absent = EventId::mint(fx.at(), fx.draw()).expect(MINTED);
                        absent_input = Some(Key::Event(absent));
                    }
                    Some(
                        Defect::SecondWithoutCause
                        | Defect::Orphan
                        | Defect::FailedUnderReceiptLabel,
                    )
                    | None => {}
                }
                let (op, task_key) = (Key::Operation(operation), Key::Task(task));
                let mut inputs = match fact.class {
                    Class::Receipt => vec![task_key, op],
                    Class::Error => vec![op, task_key],
                };
                inputs.extend(absent_input);
                let entry = planted(fx, first, task, FIRST_KIND, first_cause, Vec::new());
                plant.ids.push(commit(fx, entry));
                if defect.is_some() {
                    plant.first = Some(first);
                }
                let ids = [fx.trace_id(), fx.trace_id()];
                let (standing, second) = if at % 2 == 0 {
                    (ids[1], ids[0])
                } else {
                    (ids[0], ids[1])
                };
                if defect == Some(Defect::SecondWithoutCause) {
                    let no_cause = Cause::Unrecorded;
                    let mut entry = planted(fx, second, owner, kind, no_cause, inputs.clone());
                    entry.outcome.clone_from(&outcome);
                    plant.ids.push(commit(fx, entry));
                    plant.second = Some(second);
                }
                let mut entry = planted(fx, standing, owner, kind, cause, inputs);
                entry.outcome = outcome;
                plant.ids.push(commit(fx, entry));
                if defect == Some(Defect::Orphan) {
                    let orphan = fx.trace_id();
                    let inputs = vec![Key::Operation(fact.operation)];
                    let entry = planted(fx, orphan, task, FIRST_KIND, Cause::Unrecorded, inputs);
                    plant.ids.push(commit(fx, entry));
                    plant.orphan = Some(orphan);
                }
                if defect == Some(Defect::FailedUnderReceiptLabel) {
                    let second = fx.trace_id();
                    let other = played.started_by(played.other(task));
                    let inputs = vec![Key::Operation(fact.operation)];
                    let cause = Cause::By(Key::Event(other));
                    let mut entry = planted(fx, second, task, RECEIPT, cause, inputs);
                    entry.outcome = Some(failed());
                    plant.ids.push(commit(fx, entry));
                    plant.second = Some(second);
                }
            }
            plant
        }

        #[track_caller]
        fn judge_planted(played: &Played, plant: &Plant) -> Vec<String> {
            let run = played.fx.run;
            let snapshot = played.fx.snapshot();
            for &id in &plant.ids {
                let answer = causal_root(&snapshot, id);
                assert!(
                    !matches!(answer, Err(PathFault::NoEntry(_))),
                    "{run}: the planted entry {id:?} reads back through the snapshot"
                );
            }
            let mut entries = played.fx.entries();
            entries.retain(|entry| plant.ids.contains(&entry.id));
            check(played, &snapshot, &entries)
        }

        #[test]
        fn every_new_receipt_and_error_walks_to_the_event_that_started_its_task() {
            let run = Run::new(MAIN);
            let played = play(run);
            let lines = check(&played, &played.fx.snapshot(), &played.fx.entries());
            assert!(
                lines.is_empty(),
                "{run}: the check gives {} lines:\n{}",
                lines.len(),
                lines.join("\n")
            );
        }

        #[test]
        fn planted_paths_pass_the_same_check() {
            let run = Run::new(PLANTED);
            let bare_receipts = RECEIPTS.iter().map(|&at| Some((at, Defect::NoOutcome)));
            for varied in std::iter::once(None).chain(bare_receipts) {
                let played = play(run);
                let plant = plant(&played, varied);
                let lines = judge_planted(&played, &plant);
                assert_eq!(
                    lines,
                    Vec::<String>::new(),
                    "{run}: the check over the planted entries, a receipt's entry varied by {varied:?}"
                );
            }
        }

        #[test]
        fn each_planted_defect_is_named() {
            let run = Run::new(DEFECTS);
            for (row, (defect, fits, count, reason)) in ROWS.into_iter().enumerate() {
                for &at in fits {
                    let played = play(run);
                    let plant = plant(&played, Some((at, defect)));
                    let lines = judge_planted(&played, &plant);
                    let named = format!(
                        "{run}: row {}, {defect:?} for fact {}: {lines:#?}",
                        row + 1,
                        at + 1
                    );
                    assert_eq!(lines.len(), count, "{named}");
                    let lead = match plant.orphan {
                        Some(orphan) => format!("{}, standing for no fact", entry_part(orphan)),
                        None => played.facts[at].text(),
                    };
                    assert!(
                        lines[0].starts_with(&lead) && lines[0].ends_with(reason),
                        "{named}"
                    );
                    if count == 2 {
                        let first = plant.first.map(|id| format!("{},", entry_part(id)));
                        let names = first.is_some_and(|first| lines[1].starts_with(&first));
                        assert!(
                            names && lines[1].ends_with(reason),
                            "{named}: the second line names the planted first entry and the reason"
                        );
                    }
                    if let Some(second) = plant.second {
                        let names = lines[0].contains(&format!(": {} ", entry_part(second)));
                        assert!(names, "{named}: the line names the second standing entry");
                    }
                }
            }
        }
    }
}
