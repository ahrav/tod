mod recovery {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use tod::recovery::{CLAIMED, Drained, ITEMS, PARKED, TASKS, drain_after_stop};
    use tod_core::port_error::PortError;
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{
        CommitError, DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary,
        Record, RecordKind, RecordStore, Transaction, Versioned,
    };
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{
        CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, DestinationId,
        EffectKind, Event, EventId, EventKind, EventStatus, FencingToken, Key, Operation,
        OperationId, Position, ScopeId, SourceCursor, SourceId, TaskId, TaskState, Timestamp,
        WaitState,
    };
    use tod_core::verbs::LEASE_TERM_MS;

    const PAUSE: Duration = Duration::from_millis(20);
    /// The allocator pauses before the first `PAUSED` allocations in each per-thread counting session.
    const PAUSED: usize = 8;

    thread_local! {
        /// While this holds `Some`, the allocator counts this thread's allocations and keeps the instant at
        /// which the latest began.
        static ALLOCATIONS: Cell<Option<(usize, Option<Instant>)>> = const { Cell::new(None) };
    }

    struct Noting;

    // SAFETY: each method forwards its caller's arguments to `System`.
    unsafe impl GlobalAlloc for Noting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if let Ok(Some((count, _))) = ALLOCATIONS.try_with(Cell::get) {
                let noted = Some((count + 1, Some(Instant::now())));
                let _ = ALLOCATIONS.try_with(|allocations| allocations.set(noted));
                if count < PAUSED {
                    thread::sleep(PAUSE);
                }
            }
            // SAFETY: the caller upholds `alloc`'s contract for `layout`.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: `ptr` came from `System.alloc` through `alloc` with this `layout`.
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Noting = Noting;

    #[test]
    fn successor_drains_the_backlog() {
        let family = InMemoryPorts::new(0);
        let calls = RefCell::new(Vec::new());
        let stopped = RefCell::new(Vec::new());
        let drained = drain_after_stop(
            &|| {
                calls.borrow_mut().push("worker".to_owned());
                family.worker().ports()
            },
            &|millis| {
                calls.borrow_mut().push(format!("advance {millis}"));
                *stopped.borrow_mut() = events(family.record_store());
                family.record_store().advance(millis);
            },
            &|source, arrival| {
                calls.borrow_mut().push("push".to_owned());
                family.intake().push(source, arrival);
            },
        );
        let drained = drained.expect("the driver's checks hold");
        assert_eq!(drained.items, 384);
        assert_eq!(drained.claims, 384);
        assert_eq!(drained.contexts, 384);
        assert_eq!(drained.steps, 384);
        assert_eq!(drained.polls, 6, "six pages of 64");
        assert!(
            tod::drained_line(&drained).is_some(),
            "a drain that passes the checks gives a line"
        );
        let mut expected = vec!["worker".to_owned()];
        expected.resize(1 + TASKS, "push".to_owned());
        expected.push(format!("advance {}", LEASE_TERM_MS + 1));
        expected.push("worker".to_owned());
        assert_eq!(
            *calls.borrow(),
            expected,
            "the first worker's ports, 512 arrivals, one clock move of the lease term and one millisecond, \
             then the successor's ports"
        );
        assert_eq!(
            family.record_store().now(),
            Ok(Timestamp::from_millis(LEASE_TERM_MS + 1)),
            "the store's clock stands one millisecond past the leases"
        );
        let (stopped, after) = (stopped.into_inner(), events(family.record_store()));
        assert_eq!((stopped.len(), after.len()), (TASKS, TASKS), "512 events");
        let mut handled = 0;
        for ((key, status, version), (found, now, moved)) in stopped.iter().zip(&after) {
            assert_eq!(key, found, "the drain keeps the store's events");
            assert_eq!(*now, EventStatus::Handled, "{key:?} stands pending");
            let step = u64::from(*status == EventStatus::Pending);
            assert_eq!(
                version + step,
                *moved,
                "{key:?} stood {status:?} at version {version} at the stop and at {moved} after the drain"
            );
            handled += step;
        }
        assert_eq!(
            handled, ITEMS,
            "each event the first worker left pending is handled in one put, and each other event keeps its \
             version"
        );
    }

    /// Key order pairs each event at the stop with the same event after the drain.
    fn events(store: &InMemoryRecordStore) -> Vec<(Key, EventStatus, u64)> {
        let rows = store.scan(RecordKind::Event).expect("scan the events");
        let mut events: Vec<_> = rows
            .into_iter()
            .map(|row| match row.record() {
                Record::Event(event) => (row.record().key(), event.status, row.version()),
                other => panic!("the event scan lists {other:?}"),
            })
            .collect();
        events.sort_by(|a, b| a.0.cmp(&b.0));
        events
    }

    #[test]
    fn first_worker_releases_its_store_before_the_clock_moves() {
        let family = InMemoryPorts::new(0);
        let first = std::cell::OnceCell::new();
        let drained = drain_after_stop(
            &|| {
                let ports = family.worker().ports();
                first.get_or_init(|| Arc::downgrade(&ports.record_store));
                ports
            },
            &|millis| {
                let handle = first.get().expect("the first worker took its ports");
                assert!(handle.upgrade().is_none(), "the first store is still held");
                family.record_store().advance(millis);
            },
            &|source, arrival| {
                family.intake().push(source, arrival);
            },
        );
        assert_eq!(
            drained.expect("the successor drains the backlog").items,
            ITEMS
        );
    }

    fn run_with(family: &InMemoryPorts, advance: &dyn Fn(u64)) -> String {
        let drained = drain_after_stop(&|| family.worker().ports(), advance, &|source, arrival| {
            family.intake().push(source, arrival);
        });
        drained.expect_err("the driver refuses the run")
    }

    /// If the store clock differs from the target of one millisecond past lease expiry, the driver rejects the
    /// run: the stop's task, wait and event rows keep their versions, and the 256 never-claimed tasks stay
    /// `Pending`.
    fn clock_refused(shift: fn(u64) -> u64) -> String {
        let family = InMemoryPorts::new(0);
        let stopped = RefCell::new(None);
        let error = run_with(&family, &|millis| {
            let store = family.record_store();
            *stopped.borrow_mut() = Some((versions(store), events(store), pending(store)));
            store.advance(shift(millis));
        });
        let (tasks, events_at_stop, pending_at_stop) =
            stopped.into_inner().expect("the driver moved the clock");
        assert_eq!(
            pending_at_stop.len(),
            TASKS - CLAIMED,
            "256 never-claimed tasks"
        );
        let store = family.record_store();
        let still = pending(store);
        let left: Vec<_> = pending_at_stop.difference(&still).collect();
        assert!(
            left.is_empty(),
            "{} never-claimed tasks left Pending behind the refusal: {error}",
            left.len()
        );
        assert_eq!(
            (versions(store), events(store)),
            (tasks, events_at_stop),
            "a row of the stop moved behind the refusal: {error}"
        );
        error
    }

    fn pending(store: &InMemoryRecordStore) -> BTreeSet<Key> {
        let rows = store.scan(RecordKind::Task).expect("scan the tasks");
        rows.iter()
            .filter(|row| matches!(row.record(), Record::Task(task) if task.state == TaskState::Pending))
            .map(|row| row.record().key())
            .collect()
    }

    #[test]
    fn a_clock_move_short_of_the_leases_is_refused() {
        let error = clock_refused(|millis| millis - 1);
        assert!(error.contains("one millisecond past the leases"), "{error}");
    }

    #[test]
    fn a_clock_move_past_the_leases_is_refused() {
        let error = clock_refused(|millis| millis + 1);
        assert!(error.contains("one millisecond past the leases"), "{error}");
    }

    /// During the driver's clock move, `changed` commits `pick`'s edits to the first record of `kind` for which
    /// `pick` returns `true`, then advances the store clock. It returns the driver's error, the bind-order
    /// index of the record's task and the record as committed.
    fn changed(kind: RecordKind, pick: fn(&mut Record) -> bool) -> (String, usize, Record) {
        let family = InMemoryPorts::new(0);
        let put = RefCell::new(None);
        let error = run_with(&family, &|millis| {
            let store = family.record_store();
            let rows = store.scan(kind).expect("scan the records");
            let row = rows.into_iter().find_map(|row| {
                let mut record = row.record().clone();
                pick(&mut record).then_some((record, row))
            });
            let (record, row) = row.expect("a record to change");
            *put.borrow_mut() = Some((bind_index_of(store, row.record()), record.clone()));
            let put = Transaction::new().put(record, Expect::Version(row.version()));
            store.commit(put).expect("commit the change");
            store.advance(millis);
        });
        let (task, record) = put.into_inner().expect("the driver moved the clock");
        (error, task, record)
    }

    /// The driver pushes arrival number `n` under the delivery key `item-<n>`.
    fn bind_index(event: &Event) -> usize {
        let key = event.delivery_id.key().as_str();
        let index = key
            .strip_prefix("item-")
            .and_then(|index| index.parse().ok());
        index.unwrap_or_else(|| panic!("{key}"))
    }

    fn bind_index_of(store: &InMemoryRecordStore, record: &Record) -> usize {
        let task = match record {
            Record::Event(event) => return bind_index(event),
            Record::Task(task) => task.id,
            Record::Wait(wait) => wait.task,
            other => panic!("{other:?} belongs to no task"),
        };
        let bound = one(
            store,
            RecordKind::Event,
            |record| matches!(record, Record::Event(event) if event.task == Some(task)),
        );
        bind_index_of(store, bound.record())
    }

    #[test]
    fn a_moved_wait_deadline_fails_the_wait_check() {
        let (error, task, wait) = changed(RecordKind::Wait, |record| match record {
            Record::Wait(wait) => {
                wait.deadline = Timestamp::from_millis(wait.deadline.as_millis() + 1);
                true
            }
            _ => false,
        });
        assert!(error.contains("holds the wait"), "{error}");
        assert_eq!(
            error,
            format!("task {task} holds the wait {wait:?} after the drain")
        );
    }

    #[test]
    fn an_unbound_event_fails_the_binding_check() {
        let (error, task, _) = changed(RecordKind::Event, |record| match record {
            Record::Event(event) if event.status == EventStatus::Handled => {
                event.task = None;
                true
            }
            _ => false,
        });
        assert!(
            error.contains("is bound to None after the drain"),
            "{error}"
        );
        assert_eq!(
            error,
            format!("the event of task {task} is bound to None after the drain")
        );
    }

    #[test]
    fn a_released_parked_lease_fails_the_holder_check() {
        let (error, task, released) = changed(RecordKind::Task, |record| match record {
            Record::Task(task) if task.state == TaskState::Waiting => {
                (task.lease_holder, task.lease_expires_at) = (None, None);
                true
            }
            _ => false,
        });
        assert!(
            error.contains("stands at") && error.contains("after the drain"),
            "{error}"
        );
        let Record::Task(released) = released else {
            unreachable!("the fault changed a task");
        };
        let row = (
            TaskState::Waiting,
            EventStatus::Handled,
            released.lease_holder,
            1_usize,
        );
        assert_eq!(
            error,
            format!("task {task} stands at {row:?} after the drain")
        );
    }

    #[test]
    fn a_successor_over_another_store_drains_nothing() {
        let (family, other) = (InMemoryPorts::new(0), InMemoryPorts::new(1));
        let calls = Cell::new(0);
        let drained = drain_after_stop(
            &|| {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    family.worker().ports()
                } else {
                    other.worker().ports()
                }
            },
            &|millis| {
                family.record_store().advance(millis);
                other.record_store().advance(millis);
            },
            &|source, arrival| {
                family.intake().push(source, arrival);
            },
        );
        let error = drained.expect_err("the driver refuses the run");
        assert_eq!(error, "the successor drained 0 items of 384");
    }

    #[test]
    fn an_event_put_back_to_pending_fails_the_check_after_the_drain() {
        let family = InMemoryPorts::new(0);
        let noted = Cell::new(None);
        let error = run_with(&family, &|millis| {
            let store = family.record_store();
            let events = store.scan(RecordKind::Event).expect("scan the events");
            let handled = events.into_iter().find_map(|row| match row.record() {
                Record::Event(event) if event.status == EventStatus::Handled => {
                    Some((event.clone(), row.version()))
                }
                _ => None,
            });
            let (mut event, version) = handled.expect("the first worker handled an event");
            let parked = event.task.expect("a handled event is bound to its task");
            let parked = store.get(&Key::Task(parked)).expect("read the task");
            let Some(Record::Task(parked)) = parked.map(Versioned::into_record) else {
                panic!("the handled event's task is stored");
            };
            noted.set(Some((bind_index(&event), parked.lease_holder)));
            event.status = EventStatus::Pending;
            let put = Transaction::new().put(Record::Event(event), Expect::Version(version));
            store.commit(put).expect("put the event back to pending");
            store.advance(millis);
        });
        assert!(error.contains("after the drain"), "{error}");
        let (task, holder) = noted.take().expect("the fault put an event back");
        let row = (TaskState::Waiting, EventStatus::Pending, holder, 1_usize);
        assert_eq!(
            error,
            format!("task {task} stands at {row:?} after the drain"),
            "the row check reads the event's status"
        );
    }

    #[test]
    fn a_clock_near_its_end_gives_an_error() {
        let family = InMemoryPorts::new(0);
        family.record_store().advance(u64::MAX - 86_400_000);
        let error = run_with(&family, &|millis| family.record_store().advance(millis));
        assert!(error.contains("deadline"), "{error}");
    }

    #[test]
    fn a_parked_lease_with_a_holder_alone_fails_the_lease_check() {
        let (error, task, _) = changed(RecordKind::Task, |record| match record {
            Record::Task(task) if task.state == TaskState::Waiting => {
                task.lease_expires_at = None;
                true
            }
            _ => false,
        });
        assert!(
            error.contains("holds a lease holder or an expiry alone after the drain"),
            "{error}"
        );
        assert_eq!(
            error,
            format!("task {task} holds a lease holder or an expiry alone after the drain")
        );
    }

    #[test]
    fn a_settled_wait_fails_the_wait_check() {
        let (error, task, wait) = changed(RecordKind::Wait, |record| match record {
            Record::Wait(wait) => {
                wait.state = WaitState::Cancelled;
                true
            }
            _ => false,
        });
        assert!(error.contains("holds the wait"), "{error}");
        assert_eq!(
            error,
            format!("task {task} holds the wait {wait:?} after the drain")
        );
    }

    /// `change` receives a one-based arrival ordinal. Returning `None` drops the arrival; returning `Some`
    /// supplies the arrival to intake.
    fn pushed(change: fn(usize, Arrival) -> Option<Arrival>) -> String {
        let family = InMemoryPorts::new(0);
        let ordinal = Cell::new(0);
        let drained = drain_after_stop(
            &|| family.worker().ports(),
            &|millis| family.record_store().advance(millis),
            &|source, arrival| {
                ordinal.set(ordinal.get() + 1);
                if let Some(arrival) = change(ordinal.get(), arrival) {
                    family.intake().push(source, arrival);
                }
            },
        );
        drained.expect_err("the driver refuses the run")
    }

    #[test]
    fn a_dropped_arrival_fails_the_intake_count() {
        let error = pushed(|ordinal, arrival| (ordinal != 8).then_some(arrival));
        assert!(error.contains("intake stored 511 events of 512"), "{error}");
    }

    #[test]
    fn an_arrival_of_another_producer_fails_the_delivery_check() {
        let error = pushed(|ordinal, arrival| {
            let key = DeliveryKey::new("another-producer").expect("name a delivery");
            let kind = EventKind::new("recovery.item").expect("name the kind");
            let other = Arrival::new(key, kind, Vec::new(), Vec::new());
            Some(if ordinal == 8 { other } else { arrival })
        });
        assert!(
            error.contains("a delivery the driver did not push"),
            "{error}"
        );
    }

    #[test]
    fn an_arrival_that_names_a_task_is_refused_after_intake() {
        fn named() -> TaskId {
            TaskId::mint(Timestamp::from_millis(1), 1).expect("mint a task id")
        }
        let family = Arc::new(InMemoryPorts::new(0));
        let reads = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&reads);
        let fault: Fault = Box::new(move |call, _, _| {
            if let Call::Asked(Key::Event(event)) = call {
                noted.lock().expect("lock the reads").push(*event);
            }
            false
        });
        let (drained, _, moves) = driven(&family, &|call| call == 1, fault, |ordinal, arrival| {
            Some(if ordinal == 8 {
                arrival.with_task(named())
            } else {
                arrival
            })
        });
        let error = drained.expect_err("the driver refuses the run");
        let bound = format!(
            " stands Pending under {:?} at version 1 after intake",
            Some(named())
        );
        assert!(error.ends_with(&bound), "{error}");
        assert!(moves.is_empty(), "the driver moved the clock by {moves:?}");

        let store = family.record_store();
        let arrived = one(
            store,
            RecordKind::Event,
            |record| matches!(record, Record::Event(event) if event.task == Some(named())),
        );
        let Record::Event(event) = arrived.record() else {
            unreachable!("`one` returned an event");
        };
        assert_eq!(
            (bind_index(event), arrived.version()),
            (7, 1),
            "the eighth arrival's event stands as intake stored it"
        );
        let reads = reads.lock().expect("lock the reads");
        let of_the_arrival = reads.iter().filter(|read| **read == event.id).count();
        assert_eq!(
            (of_the_arrival, reads.last()),
            (1, Some(&event.id)),
            "the first worker's store answered one read of the arrival's event, the driver's, and no read \
             of an event after it: {error}"
        );
        assert_eq!(
            tasks_and_bound_events(store),
            (7, 8),
            "seven binds stand ahead of the refusal, and the arrival's event names its task: {error}"
        );
    }

    fn tasks_and_bound_events(store: &InMemoryRecordStore) -> (usize, usize) {
        let tasks = store.scan(RecordKind::Task).expect("scan the tasks");
        let events = store.scan(RecordKind::Event).expect("scan the events");
        let bound = events
            .iter()
            .filter(|row| matches!(row.record(), Record::Event(event) if event.task.is_some()));
        (tasks.len(), bound.count())
    }

    /// A refusal must preserve the post-`setup` intake and clock state, keep the `recovery` acknowledgement at
    /// `Position::START`, and leave the scope count at zero.
    fn refused_before_the_run(setup: fn(&InMemoryPorts, &SourceId)) -> (InMemoryPorts, String) {
        let family = InMemoryPorts::new(0);
        let source = SourceId::new("recovery").expect("name the source");
        setup(&family, &source);
        let (pushes, moves) = (Cell::new(0), Cell::new(0));
        let drained = drain_after_stop(
            &|| family.worker().ports(),
            &|millis| {
                moves.set(moves.get() + 1);
                family.record_store().advance(millis);
            },
            &|source, arrival| {
                pushes.set(pushes.get() + 1);
                family.intake().push(source, arrival);
            },
        );
        let error = drained.expect_err("the driver refuses the run");
        assert_eq!(
            pushes.get(),
            0,
            "the driver pushed ahead of its refusal: {error}"
        );
        assert_eq!(moves.get(), 0, "the driver moved the clock: {error}");
        assert_eq!(
            family.intake().acked(&source),
            Position::START,
            "the refusal acknowledged a delivery: {error}"
        );
        let scopes = family.record_store().scan(RecordKind::Scope);
        assert_eq!(
            scopes.expect("scan the scopes").len(),
            0,
            "the refusal committed the scope: {error}"
        );
        (family, error)
    }

    fn stale(family: &InMemoryPorts, source: &SourceId) {
        let key = DeliveryKey::new("item-511").expect("name a delivery");
        let kind = EventKind::new("recovery.item").expect("name the kind");
        let stale = Arrival::new(key, kind, Vec::new(), b"another payload".to_vec());
        family.intake().push(source, stale);
    }

    fn cursor_key() -> Key {
        Key::SourceCursor(SourceId::new("recovery").expect("name the source"))
    }

    #[test]
    fn an_unread_delivery_keyed_like_an_item_is_refused_before_the_run() {
        let (_, error) = refused_before_the_run(stale);
        assert!(
            error.contains("the recovery source holds an unread delivery"),
            "{error}"
        );
    }

    #[test]
    fn a_failed_read_of_the_recovery_source_is_refused_before_the_run() {
        let (family, error) = refused_before_the_run(|family, source| {
            stale(family, source);
            family.intake().fail_next_reads(source, 1);
        });
        assert!(
            error.starts_with("read the recovery source: PortError { kind: Unavailable"),
            "{error}"
        );
        let cursor = family.record_store().get(&cursor_key());
        assert_eq!(cursor, Ok(None), "the refusal committed the cursor");
    }

    #[test]
    fn a_standing_recovery_cursor_is_refused_before_the_run() {
        let (family, error) = refused_before_the_run(|family, source| {
            let at = Timestamp::from_millis(0);
            let scope = ScopeId::mint(at, 1).expect("mint a scope id");
            let compartment = CompartmentId::of(scope);
            let cursor = SourceCursor::new(source.clone(), 60_000, scope, compartment, at);
            let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
            family.record_store().commit(put).expect("plant a cursor");
        });
        assert!(
            error.starts_with("commit the scope and the cursor: "),
            "{error}"
        );
        let cursor = family.record_store().get(&cursor_key());
        let cursor = cursor.expect("read the cursor").expect("the cursor stands");
        assert_eq!(cursor.version(), 1, "the run put the standing cursor");
    }

    #[test]
    fn a_successor_with_the_first_workers_id_is_refused() {
        let (family, twin) = (InMemoryPorts::new(0), InMemoryPorts::new(0));
        let calls = Cell::new(0);
        let drained = drain_after_stop(
            &|| {
                calls.set(calls.get() + 1);
                let mut ports = family.worker().ports();
                if calls.get() == 2 {
                    ports.entropy = twin.worker().ports().entropy;
                }
                ports
            },
            &|millis| family.record_store().advance(millis),
            &|source, arrival| {
                family.intake().push(source, arrival);
            },
        );
        let error = drained.expect_err("the driver refuses the run");
        assert!(
            error.contains("the successor minted the first worker's id"),
            "{error}"
        );
    }

    /// The fault receives `Asked(key)` before the worker reads `key` from the inner store.
    enum Call<'a> {
        Asked(&'a Key),
        Get(&'a Key),
        With(&'a IndexEntry),
        Due(DueIndex),
        Committed(&'a Transaction),
    }

    /// A fault receives the family's own store handle and the rows the call is about to return, and answers
    /// whether it changed the world.
    type Fault =
        Box<dyn Fn(&Call<'_>, &InMemoryRecordStore, &mut Vec<Versioned>) -> bool + Send + Sync>;

    /// `Faulty` passes the answers of `get`, `records_with` and `records_due` to `fault` before returning them.
    /// After each applied commit it calls `fault` with the transaction. `ran` counts the calls for which
    /// `fault` returned `true`.
    struct Faulty {
        inner: Arc<dyn RecordStore>,
        family: Arc<InMemoryPorts>,
        fault: Arc<Fault>,
        ran: Arc<AtomicUsize>,
    }

    impl Faulty {
        fn apply(&self, call: &Call<'_>, mut rows: Vec<Versioned>) -> Vec<Versioned> {
            if (self.fault)(call, self.family.record_store(), &mut rows) {
                self.ran.fetch_add(1, Ordering::Relaxed);
            }
            rows
        }

        fn uncounted<T>(&self, call: impl FnOnce(&dyn RecordStore) -> T) -> T {
            let counted = ALLOCATIONS.replace(None);
            let answer = call(&*self.inner);
            ALLOCATIONS.set(counted);
            answer
        }
    }

    impl RecordStore for Faulty {
        fn max_version(&self) -> u64 {
            self.uncounted(|store| store.max_version())
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.uncounted(|store| store.now())
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.apply(&Call::Asked(key), Vec::new());
            let row = self.uncounted(|store| store.get(key))?;
            let rows = self.apply(&Call::Get(key), row.into_iter().collect());
            Ok(rows.into_iter().next())
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.uncounted(|store| store.scan(kind))
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.uncounted(|store| store.event_by_delivery(delivery))
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.uncounted(|store| store.pending_event_summary(source))
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.uncounted(|store| store.pending_events_by_correlation(correlation, after, limit))
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.uncounted(|store| store.open_waits_of_task(task, after, limit))
        }

        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let rows = self.uncounted(|store| store.records_with(entry, after, limit))?;
            Ok(self.apply(&Call::With(entry), rows))
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let rows = self.uncounted(|store| store.records_due(index, through, after, limit))?;
            Ok(self.apply(&Call::Due(index), rows))
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.uncounted(|store| store.commit(transaction.clone()))?;
            self.apply(&Call::Committed(&transaction), Vec::new());
            Ok(())
        }
    }

    /// `at` selects the `worker` call whose record store carries `fault`: 1 is the first worker, 2 the
    /// successor. The answer holds the driver's result, the count of calls `fault` changed, and each move of the
    /// store's clock.
    fn faulty(at: usize, fault: Fault) -> (Result<Drained, String>, usize, Vec<u64>) {
        faulty_over(&Arc::new(InMemoryPorts::new(0)), at, fault)
    }

    /// `faulty_over` runs `faulty`'s drive over `family`, so the case reads the store after the run.
    fn faulty_over(
        family: &Arc<InMemoryPorts>,
        at: usize,
        fault: Fault,
    ) -> (Result<Drained, String>, usize, Vec<u64>) {
        driven(family, &|call| call == at, fault, |_, arrival| {
            Some(arrival)
        })
    }

    /// `on` receives the one-based `worker` call ordinal and answers whether that worker's record store
    /// carries `fault`. `change` receives the one-based arrival ordinal as its first argument.
    fn driven(
        family: &Arc<InMemoryPorts>,
        on: &dyn Fn(usize) -> bool,
        fault: Fault,
        change: fn(usize, Arrival) -> Option<Arrival>,
    ) -> (Result<Drained, String>, usize, Vec<u64>) {
        let (calls, pushes, fault) = (Cell::new(0), Cell::new(0), Arc::new(fault));
        let (ran, moves) = (Arc::new(AtomicUsize::new(0)), RefCell::new(Vec::new()));
        let drained = drain_after_stop(
            &|| {
                calls.set(calls.get() + 1);
                let mut ports = family.worker().ports();
                if on(calls.get()) {
                    ports.record_store = Arc::new(Faulty {
                        inner: Arc::clone(&ports.record_store),
                        family: Arc::clone(family),
                        fault: Arc::clone(&fault),
                        ran: Arc::clone(&ran),
                    });
                }
                ports
            },
            &|millis| {
                moves.borrow_mut().push(millis);
                family.record_store().advance(millis);
            },
            &|source, arrival| {
                pushes.set(pushes.get() + 1);
                if let Some(arrival) = change(pushes.get(), arrival) {
                    family.intake().push(source, arrival);
                }
            },
        );
        (drained, ran.load(Ordering::Relaxed), moves.into_inner())
    }

    fn refused(at: usize, fault: Fault) -> String {
        let (drained, ran, _) = faulty(at, fault);
        assert!(ran > 0, "the fault never ran: {drained:?}");
        drained.expect_err("the driver refuses the run")
    }

    /// Key order lets the case compare task and wait versions across two scans.
    fn versions(store: &InMemoryRecordStore) -> Vec<(Key, u64)> {
        let mut rows = Vec::new();
        for kind in [RecordKind::Task, RecordKind::Wait] {
            let scanned = store.scan(kind).expect("scan the records");
            rows.extend(
                scanned
                    .iter()
                    .map(|row| (row.record().key(), row.version())),
            );
        }
        rows.sort();
        rows
    }

    /// `refused_before_work` runs `fault` on the successor's store and requires the driver to refuse the run.
    /// When `fault` first returns `true`, `watched` notes each task's and wait's version and then counts each
    /// later `Call::Committed`; the refusal leaves zero commits and the noted versions.
    fn refused_before_work(fault: Fault) -> String {
        let family = Arc::new(InMemoryPorts::new(0));
        let noted = Arc::new(Mutex::new((None, 0_usize)));
        let notes = Arc::clone(&noted);
        let watched: Fault = Box::new(move |call, store, rows| {
            let mut notes = notes.lock().expect("lock the notes");
            if notes.0.is_some() && matches!(call, Call::Committed(_)) {
                notes.1 += 1;
            }
            let ran = fault(call, store, rows);
            if ran && notes.0.is_none() {
                notes.0 = Some(versions(store));
            }
            ran
        });
        let (drained, ran, _) = faulty_over(&family, 2, watched);
        assert!(ran > 0, "the fault never ran: {drained:?}");
        let error = drained.expect_err("the driver refuses the run");
        let (before, commits) = noted.lock().expect("lock the notes").clone();
        assert_eq!(
            commits, 0,
            "a commit applied behind the refused answer: {error}"
        );
        assert_eq!(
            Some(versions(family.record_store())),
            before,
            "a task or a wait moved behind the refused answer: {error}"
        );
        error
    }

    #[test]
    fn an_event_handled_between_context_and_park_is_not_a_drained_item() {
        let once = AtomicUsize::new(0);
        let handled = Arc::new(Mutex::new(None));
        let noted = Arc::clone(&handled);
        let (drained, ran, _) = faulty(
            2,
            Box::new(move |call, store, rows| {
                if !matches!(call, Call::With(IndexEntry::PendingEventTask(_)))
                    || once.fetch_add(1, Ordering::Relaxed) != 0
                {
                    return false;
                }
                let [row] = rows.as_slice() else {
                    panic!("one pending event in the context");
                };
                let Record::Event(mut event) = row.record().clone() else {
                    panic!("the pending-event index lists events");
                };
                assert_eq!(event.status, EventStatus::Pending);
                *noted.lock().expect("lock the note") = Some(bind_index(&event));
                event.status = EventStatus::Handled;
                let put =
                    Transaction::new().put(Record::Event(event), Expect::Version(row.version()));
                store
                    .commit(put)
                    .expect("handle the event before returning the pending page");
                true
            }),
        );
        assert_eq!(ran, 1);
        let error = drained.expect_err("handling and parking must share one commit");
        assert!(error.contains("event version"), "{error}");
        let task = handled.lock().expect("lock the note");
        let task = task.expect("the fault handled an event");
        assert_eq!(
            error,
            format!(
                "task {task} holds event version 4 after the drain, where the kernel's puts give 3"
            ),
            "intake, bind, the fault's put and the park"
        );
    }

    #[test]
    fn a_first_worker_event_put_again_during_the_drain_fails_the_version_check() {
        let stood = Arc::new(Mutex::new(None));
        let noted = Arc::clone(&stood);
        let (drained, ran, _) = faulty(
            2,
            Box::new(move |call, store, _| {
                let mut noted = noted.lock().expect("lock the note");
                if !matches!(call, Call::Committed(_)) || noted.is_some() {
                    return false;
                }
                let events = store.scan(RecordKind::Event).expect("scan the events");
                let mut handled = events.into_iter().filter(|row| {
                    matches!(row.record(), Record::Event(event) if event.status == EventStatus::Handled)
                });
                let row = handled.next().expect("the first worker handled an event");
                assert_eq!(
                    handled.count(),
                    PARKED - 1,
                    "at the successor's first applied commit the first worker's events alone stand handled"
                );
                let again =
                    Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
                store.commit(again).expect("put the handled event again");
                *noted = Some((row.version(), bind_index_of(store, row.record())));
                true
            }),
        );
        assert_eq!(ran, 1, "one put, at the successor's first applied commit");
        let stood = stood.lock().expect("lock the note");
        let (stood, put_again) = stood.expect("the fault put a handled event again");
        let error = drained.expect_err("the driver refuses the run");
        let task = task_named(&error);
        assert!(task < PARKED, "a task the successor parked: {error}");
        assert_eq!(
            task, put_again,
            "the error names the task of the event the fault put again: {error}"
        );
        assert_eq!(
            error,
            format!(
                "task {task} holds event version {} after the drain, where the kernel's puts give {stood}",
                stood + 1
            ),
            "the first worker's event stood at version {stood} before the fault put it again"
        );
    }

    /// The bind-order index that opens an error of the form `task <index> ...`.
    fn task_named(error: &str) -> usize {
        let index = error
            .strip_prefix("task ")
            .and_then(|rest| rest.split_once(' '));
        index
            .and_then(|(index, _)| index.parse().ok())
            .unwrap_or_else(|| panic!("{error}"))
    }

    #[test]
    fn each_successor_park_commits_its_handled_event_and_new_wait_together() {
        let (drained, parks, _) = faulty(
            2,
            Box::new(|call, _, _| {
                let Call::Committed(tx) = call else {
                    return false;
                };
                let puts = tx.puts();
                let parked = puts.iter().find_map(|put| match put.record() {
                    Record::Task(task) if task.state == TaskState::Waiting => Some(task.id),
                    _ => None,
                });
                let events: Vec<_> = puts
                    .iter()
                    .filter_map(|put| match put.record() {
                        Record::Event(event) => Some(event),
                        _ => None,
                    })
                    .collect();
                for event in &events {
                    assert!(
                        parked.is_some()
                            && event.task == parked
                            && event.status == EventStatus::Handled,
                        "a commit puts {event:?}, which it does not handle"
                    );
                }
                let Some(task) = parked else {
                    return false;
                };
                assert_eq!(events.len(), 1, "a park puts its task's one event");
                assert!(puts.iter().any(|p| matches!(p.record(), Record::Event(e)
                if e.task == Some(task) && e.status == EventStatus::Handled)));
                assert!(puts.iter().any(|p| matches!(p.record(), Record::Wait(w)
                if w.task == task && w.state == WaitState::Open && p.expect() == Expect::Absent)));
                true
            }),
        );
        assert_eq!(drained.expect("all items drained").items, ITEMS);
        assert_eq!(parks as u64, ITEMS);
    }

    #[test]
    fn each_park_of_both_workers_commits_its_event_its_wait_and_its_task_together() {
        let family = Arc::new(InMemoryPorts::new(0));
        let binds = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&binds);
        let fault: Fault = Box::new(move |call, _, _| {
            let Call::Committed(transaction) = call else {
                return false;
            };
            let (mut made, mut parked) = (None, None);
            let (mut events, mut waits) = (Vec::new(), Vec::new());
            for put in transaction.puts() {
                match put.record() {
                    Record::Task(task) if put.expect() == Expect::Absent => made = Some(task.id),
                    Record::Task(task) if task.state == TaskState::Waiting => {
                        parked = Some(task.id);
                    }
                    Record::Event(event) => events.push(event),
                    Record::Wait(wait) => waits.push((wait, put.expect())),
                    _ => {}
                }
            }
            if let Some(task) = made {
                assert!(
                    matches!(events[..], [event] if event.task == Some(task)),
                    "the bind of {task:?} puts {events:?}"
                );
                let mut noted = noted.lock().expect("lock the binds");
                noted.push(bind_index(events[0]));
            }
            let handled = events
                .iter()
                .any(|event| event.status == EventStatus::Handled);
            if parked.is_none() && !handled && waits.is_empty() {
                return false;
            }
            let Some(task) = parked else {
                panic!(
                    "a commit that parks no task puts the events {events:?} and the waits {waits:?}"
                );
            };
            assert!(
                matches!(events[..], [event]
                    if event.task == Some(task) && event.status == EventStatus::Handled),
                "the park of {task:?} puts the events {events:?}"
            );
            assert!(
                matches!(waits[..], [(wait, Expect::Absent)]
                    if wait.task == task && wait.state == WaitState::Open),
                "the park of {task:?} puts the waits {waits:?}"
            );
            assert_eq!(
                transaction.puts().len(),
                3,
                "a park puts its task, its task's event and one new wait"
            );
            true
        });
        let (drained, parks, _) = driven(&family, &|_| true, fault, |_, arrival| Some(arrival));
        assert_eq!(drained.expect("all items drained").items, ITEMS);
        assert_eq!(
            parks, TASKS,
            "128 parks of the first worker and 384 of the successor"
        );
        assert_eq!(
            *binds.lock().expect("lock the binds"),
            (0..TASKS).collect::<Vec<_>>(),
            "bind number n binds the event of the delivery `item-<n>`"
        );
    }

    fn one(
        store: &InMemoryRecordStore,
        kind: RecordKind,
        pick: impl Fn(&Record) -> bool,
    ) -> Versioned {
        let rows = store.scan(kind).expect("scan the records");
        let row = rows.into_iter().find(|row| pick(row.record()));
        row.expect("a record of the kind the fault asks for")
    }

    fn parked(record: &Record) -> bool {
        matches!(record, Record::Task(task) if task.state == TaskState::Waiting)
    }

    /// A pending event other than the one `rows` lists first.
    fn another_pending(store: &InMemoryRecordStore, rows: &[Versioned]) -> Versioned {
        one(store, RecordKind::Event, |record| match record {
            Record::Event(event) => {
                event.status == EventStatus::Pending && rows[0].record() != record
            }
            _ => false,
        })
    }

    #[test]
    fn a_listed_parked_task_fails_the_page_check() {
        let error = page_refused(|store, rows| {
            rows[1] = one(store, RecordKind::Task, parked);
        });
        assert!(
            error.contains("outside the backlog or listed twice"),
            "{error}"
        );
    }

    #[test]
    fn a_listed_task_this_run_did_not_bind_fails_the_page_check() {
        let error = page_refused(|store, rows| {
            rows[1] = unbound(store, &rows[1]);
        });
        assert!(
            error.contains("outside the backlog or listed twice"),
            "{error}"
        );
    }

    /// The task falls outside this run's backlog.
    fn unbound(store: &InMemoryRecordStore, row: &Versioned) -> Versioned {
        let Record::Task(mut task) = row.record().clone() else {
            panic!("the claimable index lists tasks");
        };
        task.id = TaskId::mint(Timestamp::from_millis(1), 1).expect("mint a task id");
        (task.state, task.lease_holder, task.lease_expires_at) = (TaskState::Pending, None, None);
        task.fencing_token = FencingToken::INITIAL;
        let key = Key::Task(task.id);
        let put = Transaction::new().put(Record::Task(task), Expect::Absent);
        store
            .commit(put)
            .expect("store a task this run did not bind");
        let row = store.get(&key).expect("read the task");
        row.expect("the task is stored")
    }

    #[test]
    fn a_task_listed_twice_fails_the_page_check() {
        let error = page_refused(|_, rows| {
            rows[2] = rows[0].clone();
        });
        assert!(
            error.contains("outside the backlog or listed twice"),
            "{error}"
        );
    }

    #[test]
    fn a_page_of_65_tasks_fails_the_page_bound() {
        let error = page_refused(|store, rows| {
            let outside = one(store, RecordKind::Task, |record| {
                let pending =
                    matches!(record, Record::Task(task) if task.state == TaskState::Pending);
                pending && rows.iter().all(|row| row.record() != record)
            });
            rows.push(outside);
        });
        assert!(error.contains("listed 65 tasks in a page of 64"), "{error}");
    }

    /// `change` edits the successor's first `next_work` page, which contains 64 eligible tasks. The driver must
    /// reject the malformed page before applying any commit.
    fn page_refused(change: fn(&InMemoryRecordStore, &mut Vec<Versioned>)) -> String {
        let (paged, claims) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
        );
        let (seen, counted) = (Arc::clone(&paged), Arc::clone(&claims));
        let error = refused_before_work(Box::new(move |call, store, rows| {
            if seen.load(Ordering::Relaxed) && claimed(call).is_some() {
                counted.fetch_add(1, Ordering::Relaxed);
            }
            let first = matches!(call, Call::Due(DueIndex::ClaimableFrom))
                && !seen.swap(true, Ordering::Relaxed);
            if first {
                assert_eq!(rows.len(), 64, "the successor's first page lists 64 tasks");
                change(store, rows);
            }
            first
        }));
        assert!(paged.load(Ordering::Relaxed), "the fault saw no page");
        assert_eq!(
            claims.load(Ordering::Relaxed),
            0,
            "a claim from the refused page committed: {error}"
        );
        error
    }

    #[test]
    fn a_due_wait_fails_the_drain() {
        let error = refused_before_work(Box::new(|call, store, rows| {
            let listed = matches!(call, Call::Due(DueIndex::OpenWaitDeadline));
            if listed {
                rows.push(due(store));
            }
            listed
        }));
        assert!(error.contains("next_work offered 1 due waits"), "{error}");
    }

    fn due(store: &InMemoryRecordStore) -> Versioned {
        let row = one(store, RecordKind::Wait, |_| true);
        let Record::Wait(mut wait) = row.record().clone() else {
            unreachable!("`one` returned a wait");
        };
        wait.deadline = store.now().expect("read the store's clock");
        let key = Key::Wait(wait.correlation_id);
        let put = Transaction::new().put(Record::Wait(wait), Expect::Version(row.version()));
        store.commit(put).expect("move the deadline to the clock");
        let row = store.get(&key).expect("read the wait");
        row.expect("the wait is stored")
    }

    #[test]
    fn a_context_with_two_pending_events_fails_the_drain() {
        let error = refused(
            2,
            Box::new(|call, store, rows| {
                let context = matches!(call, Call::With(IndexEntry::PendingEventTask(_)));
                if context {
                    rows.push(another_pending(store, rows));
                    rows.sort_by_key(|row| row.record().key());
                }
                context
            }),
        );
        assert!(error.contains("woke with [EventId"), "{error}");
    }

    #[test]
    fn a_context_with_another_tasks_event_fails_the_drain() {
        let error = refused(
            2,
            Box::new(|call, store, rows| {
                let context = matches!(call, Call::With(IndexEntry::PendingEventTask(_)));
                if context {
                    rows[0] = another_pending(store, rows);
                }
                context
            }),
        );
        assert!(error.contains("an event of another task"), "{error}");
    }

    #[test]
    fn a_context_with_a_wait_fails_the_drain() {
        let error = refused(
            2,
            Box::new(|call, store, rows| {
                let context = matches!(call, Call::With(IndexEntry::WaitTask(_)));
                if context {
                    rows.push(one(store, RecordKind::Wait, |_| true));
                }
                context
            }),
        );
        assert!(error.contains("woke with operations or waits"), "{error}");
    }

    /// The fault puts the scope again, with its record unchanged, during each of the first `times` reads of a
    /// task's pending events, so `wake_context` finds a scope version moved and answers `Contended`. The driver
    /// calls `wake_context` again only after `Contended`, and each call reads its task's pending events once, so
    /// `k` reads of one task's pending events are `k - 1` answers of `Contended` and one context, or `k` answers
    /// of `Contended` if the driver exhausts its retry limit for that task. `contended` returns task IDs in
    /// pending-event read order.
    fn contended(times: usize) -> (Result<Drained, String>, usize, Vec<TaskId>) {
        let reads = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&reads);
        let fault: Fault = Box::new(move |call, store, _| {
            let Call::With(IndexEntry::PendingEventTask(task)) = call else {
                return false;
            };
            let mut noted = noted.lock().expect("lock the reads");
            noted.push(*task);
            if noted.len() > times {
                return false;
            }
            let scope = one(store, RecordKind::Scope, |_| true);
            let put =
                Transaction::new().put(scope.record().clone(), Expect::Version(scope.version()));
            store.commit(put).expect("put the scope again");
            true
        });
        let (drained, ran, _) = faulty(2, fault);
        let reads = reads.lock().expect("lock the reads").clone();
        (drained, ran, reads)
    }

    #[test]
    fn a_contended_context_is_asked_again_and_counts_once() {
        let (drained, ran, reads) = contended(7);
        assert_eq!(ran, 7, "seven answers of Contended for the first item");
        let first = reads[0];
        assert_eq!(
            reads[..8],
            [first; 8],
            "seven answers of Contended for the first task, then its context"
        );
        let later: BTreeSet<_> = reads[8..].iter().collect();
        assert_eq!(
            (reads.len(), later.len()),
            (391, 383),
            "one read for each later task"
        );
        assert!(!later.contains(&first), "the first task woke again");
        let drained = drained.expect("the eighth call answers");
        assert_eq!(
            drained.contexts, 384,
            "a Contended answer counts no context"
        );
        assert_eq!(
            (drained.claims, drained.steps, drained.items),
            (384, 384, 384)
        );
    }

    #[test]
    fn a_context_contended_eight_times_fails_the_drain() {
        let (drained, ran, reads) = contended(8);
        assert_eq!(ran, 8);
        assert_eq!(
            reads, [reads[0]; 8],
            "eight answers of Contended for one task"
        );
        let error = drained.expect_err("the driver refuses the run");
        assert!(
            error.contains("wake_context answered Contended 8 times"),
            "{error}"
        );
    }

    #[test]
    fn a_context_with_an_operation_fails_the_drain() {
        let error = refused(
            2,
            Box::new(|call, store, rows| {
                let Call::With(IndexEntry::OperationTask(task)) = call else {
                    return false;
                };
                let row = store.get(&Key::Task(*task)).expect("read the task");
                let Some(Record::Task(held)) = row.map(Versioned::into_record) else {
                    unreachable!("the claimed task is stored");
                };
                let to = DestinationId::new("tracker").expect("name a destination");
                let effect = EffectKind::new("comment").expect("name an effect");
                let id = OperationId::derive(held.compartment, held.id, held.serves, &effect, &to);
                let hash = ContentHash::of(b"body");
                let (scope, compartment) = (held.scope, held.compartment);
                let operation =
                    Operation::new(id, held.id, hash, to, scope, compartment, held.created_at);
                rows.push(Versioned::new(Record::Operation(operation), 1));
                true
            }),
        );
        assert!(error.contains("woke with operations or waits"), "{error}");
    }

    /// The fault answers the second of two successive reads of one event, which is `bind`'s, with the event
    /// that an earlier commit bound, so `bind` returns that event's task.
    #[test]
    fn a_bind_that_answers_an_earlier_task_fails_the_bind_check() {
        let seen = Mutex::new((None::<Key>, None::<Key>));
        let error = refused(
            1,
            Box::new(move |call, store, rows| {
                let (bound, last) = &mut *seen.lock().expect("lock the notes");
                match call {
                    Call::Committed(transaction) if bound.is_none() => {
                        *bound = transaction
                            .puts()
                            .iter()
                            .find_map(|put| match put.record() {
                                Record::Event(event) if event.task.is_some() => Some(put.key()),
                                _ => None,
                            });
                        false
                    }
                    Call::Get(key @ Key::Event(_)) => {
                        let again = last.as_ref() == Some(*key);
                        *last = Some((*key).clone());
                        match bound.as_ref().filter(|bound| again && bound != key) {
                            Some(bound) => {
                                let earlier = store.get(bound).expect("read the bound event");
                                rows[0] = earlier.expect("the bound event is stored");
                                true
                            }
                            None => false,
                        }
                    }
                    _ => false,
                }
            }),
        );
        assert!(error.contains("to two events"), "{error}");
    }

    /// The fault answers the successor's read of a task under the first worker's lease with the initial token,
    /// so the claim stores and grants the token of the first worker's grant.
    #[test]
    fn a_takeover_that_keeps_the_token_fails_the_drain() {
        let error = refused(
            2,
            Box::new(|call, _, rows| {
                let (Call::Get(Key::Task(_)), Some(row)) = (call, rows.first()) else {
                    return false;
                };
                let Record::Task(mut task) = row.record().clone() else {
                    return false;
                };
                let first = Some(Timestamp::from_millis(LEASE_TERM_MS));
                if task.state != TaskState::Running || task.lease_expires_at != first {
                    return false;
                }
                task.fencing_token = FencingToken::INITIAL;
                rows[0] = Versioned::new(Record::Task(task), row.version());
                true
            }),
        );
        assert!(error.contains("moved the fencing token from"), "{error}");
    }

    /// The task that `call` claims: an applied commit that puts a task `Running`.
    fn claimed(call: &Call<'_>) -> Option<TaskId> {
        let Call::Committed(transaction) = call else {
            return None;
        };
        transaction
            .puts()
            .iter()
            .find_map(|put| match put.record() {
                Record::Task(task) if task.state == TaskState::Running => Some(task.id),
                _ => None,
            })
    }

    #[test]
    fn an_event_unbound_after_its_claim_fails_the_check_before_its_park() {
        let error = refused(
            1,
            Box::new(|call, store, _| {
                let Some(task) = claimed(call) else {
                    return false;
                };
                let bound = one(
                    store,
                    RecordKind::Event,
                    |record| matches!(record, Record::Event(event) if event.task == Some(task)),
                );
                let Record::Event(mut event) = bound.record().clone() else {
                    unreachable!("`one` returned an event");
                };
                event.task = None;
                let put =
                    Transaction::new().put(Record::Event(event), Expect::Version(bound.version()));
                store.commit(put).expect("unbind the event");
                true
            }),
        );
        assert!(
            error.contains("the event of task 0 stands Pending under None before its park"),
            "{error}"
        );
    }

    /// The fault calls `act` once, with the task of the first worker's claim number `ordinal`, counted from 1,
    /// after that claim applied.
    fn after_the_claim(
        ordinal: usize,
        act: impl Fn(&InMemoryRecordStore, TaskId) + Send + Sync + 'static,
    ) -> Fault {
        let claims = AtomicUsize::new(0);
        Box::new(move |call, store, _| {
            let Some(task) = claimed(call) else {
                return false;
            };
            let chosen = claims.fetch_add(1, Ordering::Relaxed) + 1 == ordinal;
            if chosen {
                act(store, task);
            }
            chosen
        })
    }

    /// The fault calls `act` once, with the task of the first worker's last claim, after that claim applied.
    fn after_the_last_claim(
        act: impl Fn(&InMemoryRecordStore, TaskId) + Send + Sync + 'static,
    ) -> Fault {
        after_the_claim(CLAIMED, act)
    }

    /// The driver refuses a bad lease at the stop before it calls `advance`.
    fn refused_at_the_stop(fault: Fault) -> String {
        let (drained, ran, moves) = faulty(1, fault);
        assert!(ran > 0, "the fault never ran: {drained:?}");
        assert!(
            moves.is_empty(),
            "the driver moved the clock by {moves:?} ahead of its refusal: {drained:?}"
        );
        drained.expect_err("the driver refuses the run")
    }

    /// Intake's first commit is the first worker's first applied commit that puts an event. The fault puts
    /// that commit's first event again, unchanged, so the event stands at version 2 before its bind.
    #[test]
    fn an_event_put_again_before_its_bind_is_refused_after_intake() {
        let put = Arc::new(Mutex::new(None));
        let noted = Arc::clone(&put);
        let fault: Fault = Box::new(move |call, store, _| {
            let Call::Committed(transaction) = call else {
                return false;
            };
            let mut noted = noted.lock().expect("lock the note");
            let stored = transaction
                .puts()
                .iter()
                .find_map(|put| match put.record() {
                    Record::Event(event) => Some(event.id),
                    _ => None,
                });
            let (Some(event), None) = (stored, *noted) else {
                return false;
            };
            let row = store.get(&Key::Event(event)).expect("read the event");
            let row = row.expect("intake stored the event");
            let again =
                Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
            store.commit(again).expect("put the event again");
            *noted = Some(event);
            true
        });
        let family = Arc::new(InMemoryPorts::new(0));
        let (drained, ran, moves) = faulty_over(&family, 1, fault);
        assert_eq!(ran, 1, "one put, behind intake's first commit");
        assert!(moves.is_empty(), "the driver moved the clock by {moves:?}");
        let event = put.lock().expect("lock the note");
        let event = event.expect("the fault put an event again");
        let error = drained.expect_err("the driver refuses the run");
        assert_eq!(
            error,
            format!("{event:?} stands Pending under None at version 2 after intake")
        );
        let store = family.record_store();
        assert_eq!(
            tasks_and_bound_events(store),
            (0, 0),
            "a bind committed ahead of the refusal: {error}"
        );
        let row = store.get(&Key::Event(event)).expect("read the event");
        let row = row.expect("intake stored the event");
        assert_eq!(row.version(), 2, "intake's put and the fault's: {error}");
    }

    /// The first worker's first read of an event is the driver's read after intake. The driver sees `Handled`
    /// at version 1 while the stored event remains `Pending`.
    #[test]
    fn an_event_read_handled_before_its_bind_is_refused_after_intake() {
        let answered = AtomicBool::new(false);
        let fault: Fault = Box::new(move |call, _, rows| {
            let (Call::Get(Key::Event(_)), Some(row)) = (call, rows.first()) else {
                return false;
            };
            let Record::Event(mut event) = row.record().clone() else {
                return false;
            };
            if answered.swap(true, Ordering::Relaxed) {
                return false;
            }
            event.status = EventStatus::Handled;
            rows[0] = Versioned::new(Record::Event(event), row.version());
            true
        });
        let family = Arc::new(InMemoryPorts::new(0));
        let (drained, ran, moves) = faulty_over(&family, 1, fault);
        assert_eq!(ran, 1, "one answered read");
        assert!(moves.is_empty(), "the driver moved the clock by {moves:?}");
        let error = drained.expect_err("the driver refuses the run");
        assert!(
            error.ends_with(" stands Handled under None at version 1 after intake"),
            "{error}"
        );
        let store = family.record_store();
        assert_eq!(
            tasks_and_bound_events(store),
            (0, 0),
            "a bind committed ahead of the refusal: {error}"
        );
        let events = store.scan(RecordKind::Event).expect("scan the events");
        let moved = events.iter().filter(|row| row.version() != 1).count();
        assert_eq!(
            (events.len(), moved),
            (TASKS, 0),
            "each event stands at intake's put: {error}"
        );
    }

    #[test]
    fn a_stored_expiry_apart_from_its_grant_fails_the_takeover() {
        let error = refused_at_the_stop(after_the_last_claim(|store, task| {
            let row = store.get(&Key::Task(task)).expect("read the task");
            let row = row.expect("the claimed task is stored");
            let Record::Task(mut task) = row.record().clone() else {
                unreachable!("a task key holds a task");
            };
            let expiry = task.lease_expires_at.expect("a claimed task has an expiry");
            task.lease_expires_at = Some(Timestamp::from_millis(expiry.as_millis() + 1));
            let put = Transaction::new().put(Record::Task(task), Expect::Version(row.version()));
            store.commit(put).expect("move the stored expiry");
        }));
        assert!(error.contains("apart from its grant"), "{error}");
    }

    #[test]
    fn a_lease_expired_before_the_stop_fails_the_takeover() {
        let error = refused_at_the_stop(after_the_last_claim(|store, _| {
            store.advance(LEASE_TERM_MS + 1)
        }));
        assert!(error.contains("before the stop at"), "{error}");
    }

    #[test]
    fn a_parked_event_put_again_before_the_stop_is_refused_at_the_stop() {
        let stood = Arc::new(Mutex::new(None));
        let noted = Arc::clone(&stood);
        let error = refused_at_the_stop(Box::new(move |call, store, _| {
            let Call::Committed(transaction) = call else {
                return false;
            };
            let mut noted = noted.lock().expect("lock the note");
            let handled = transaction.puts().iter().find(|put| {
                matches!(put.record(), Record::Event(event) if event.status == EventStatus::Handled)
            });
            let (Some(handled), None) = (handled, *noted) else {
                return false;
            };
            let row = store.get(&handled.key()).expect("read the parked event");
            let row = row.expect("the parked event is stored");
            assert_eq!(row.record(), handled.record(), "the park's event");
            let again =
                Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
            store.commit(again).expect("put the parked event again");
            *noted = Some(row.version());
            true
        }));
        let parked = stood.lock().expect("lock the note");
        let parked = parked.expect("the fault put a parked event again");
        assert_eq!(
            error,
            format!(
                "task 0 holds event version {} after the stop, where the kernel's puts give {parked}",
                parked + 1
            ),
            "the first park's event stood at version {parked} behind its park"
        );
    }

    /// The event bound to `task` passes through `Handled` and returns to `Pending` with the same binding and a
    /// version two higher.
    fn handled_and_put_back(store: &InMemoryRecordStore, task: TaskId) {
        let bound = one(
            store,
            RecordKind::Event,
            |record| matches!(record, Record::Event(event) if event.task == Some(task)),
        );
        let Record::Event(mut event) = bound.record().clone() else {
            unreachable!("`one` returned an event");
        };
        assert_eq!(
            event.status,
            EventStatus::Pending,
            "the task's event stands pending ahead of the fault's puts"
        );
        event.status = EventStatus::Handled;
        let version = bound.version();
        let handled = Transaction::new().put(Record::Event(event), Expect::Version(version));
        store.commit(handled).expect("put the event to Handled");
        let back = Transaction::new().put(bound.record().clone(), Expect::Version(version + 1));
        store.commit(back).expect("put the event back to Pending");
    }

    #[test]
    fn a_parked_event_handled_and_put_back_after_its_claim_is_refused_at_the_stop() {
        let error = refused_at_the_stop(after_the_claim(1, handled_and_put_back));
        assert_eq!(
            error, "task 0 holds event version 5 after the stop, where the kernel's puts give 3",
            "intake, bind, the two puts of the fault and the park"
        );
    }

    #[test]
    fn a_running_event_handled_and_put_back_after_its_claim_is_refused_at_the_stop() {
        let error = refused_at_the_stop(after_the_last_claim(handled_and_put_back));
        assert_eq!(
            error,
            format!(
                "task {} holds event version 4 after the stop, where the kernel's puts give 2",
                CLAIMED - 1
            ),
            "intake, bind and the two puts of the fault"
        );
    }

    #[test]
    fn a_never_claimed_event_handled_and_put_back_is_refused_at_the_stop() {
        let changed = Arc::new(Mutex::new(None));
        let noted = Arc::clone(&changed);
        let error = refused_at_the_stop(after_the_last_claim(move |store, _| {
            let unclaimed = one(
                store,
                RecordKind::Task,
                |record| matches!(record, Record::Task(task) if task.state == TaskState::Pending),
            );
            let Record::Task(task) = unclaimed.record() else {
                unreachable!("`one` returned a task");
            };
            let index = bind_index_of(store, unclaimed.record());
            *noted.lock().expect("lock the note") = Some(index);
            handled_and_put_back(store, task.id);
        }));
        let task = task_named(&error);
        assert!(
            (CLAIMED..TASKS).contains(&task),
            "a task the first worker claimed: {error}"
        );
        let changed = changed.lock().expect("lock the note");
        assert_eq!(
            Some(task),
            *changed,
            "the error names the task whose event the fault put twice: {error}"
        );
        assert_eq!(
            error,
            format!(
                "task {task} holds event version 4 after the stop, where the kernel's puts give 2"
            ),
            "intake, bind and the two puts of the fault"
        );
    }

    #[test]
    fn a_stop_at_the_leases_last_millisecond_still_drains() {
        let fault = after_the_last_claim(|store, _| store.advance(LEASE_TERM_MS));
        let (drained, ran, moves) = faulty(1, fault);
        assert_eq!(ran, 1, "the clock moved once under the first worker");
        let drained = drained.expect("a lease is live at its expiry");
        assert_eq!(drained.items, 384);
        assert_eq!(
            moves,
            [1],
            "one millisecond takes the clock past the leases"
        );
    }

    #[test]
    fn the_timed_span_runs_from_the_successors_ports_to_its_last_step() {
        let family = Arc::new(InMemoryPorts::new(0));
        let seen = Arc::new(Mutex::new((0_u64, None::<Instant>, None::<Instant>, None)));
        let notes = Arc::clone(&seen);
        let fault: Fault = Box::new(move |call, _, _| {
            let mut seen = notes.lock().expect("lock the notes");
            match call {
                Call::Committed(_) => {
                    seen.0 += 1;
                    let last = seen.0 == 2 * ITEMS;
                    if last {
                        thread::sleep(PAUSE);
                    }
                    seen.1 = Some(Instant::now());
                    if last {
                        ALLOCATIONS.set(Some((0, None)));
                    }
                }
                Call::Asked(_) if seen.0 == 2 * ITEMS && seen.2.is_none() => {
                    seen.3 = ALLOCATIONS.replace(None);
                    seen.2 = Some(Instant::now());
                    thread::sleep(PAUSE);
                }
                _ => {}
            }
            false
        });
        let (calls, fault) = (Cell::new(0), Arc::new(fault));
        let (moved, entered) = (Cell::new(None), Cell::new(None));
        let drained = drain_after_stop(
            &|| {
                calls.set(calls.get() + 1);
                if calls.get() == 2 {
                    entered.set(Some(Instant::now()));
                    thread::sleep(PAUSE);
                }
                let mut ports = family.worker().ports();
                if calls.get() == 2 {
                    ports.record_store = Arc::new(Faulty {
                        inner: Arc::clone(&ports.record_store),
                        family: Arc::clone(&family),
                        fault: Arc::clone(&fault),
                        ran: Arc::new(AtomicUsize::new(0)),
                    });
                }
                ports
            },
            &|millis| {
                family.record_store().advance(millis);
                thread::sleep(PAUSE);
                moved.set(Some(Instant::now()));
            },
            &|source, arrival| {
                family.intake().push(source, arrival);
            },
        );
        ALLOCATIONS.set(None);
        let drained = drained.expect("the driver's checks hold");
        let (commits, last, read, allocations) = *seen.lock().expect("lock the notes");
        assert_eq!(
            commits,
            2 * ITEMS,
            "one claim and one parking step for each item, and no other commit"
        );
        let (last, read) = (
            last.expect("a commit"),
            read.expect("a read after the drain"),
        );
        let (moved, entered) = (
            moved.get().expect("a clock move"),
            entered.get().expect("a successor"),
        );
        assert!(
            drained.elapsed >= last.duration_since(entered),
            "the span leaves out the successor's call for its ports or its last step: {drained:?}"
        );
        assert!(
            drained.elapsed <= read.duration_since(moved),
            "the span holds the clock move or the checks after the drain: {drained:?}"
        );
        let (allocations, reserved) = allocations.expect("the last commit starts the count");
        let reserved =
            reserved.expect("an allocation between the last commit and the read after it");
        assert!(
            allocations <= PAUSED,
            "{allocations} allocations between the last commit and the read after it, {PAUSED} of them \
             paused"
        );
        assert!(
            drained.elapsed <= reserved.duration_since(moved),
            "the span holds the last allocation ahead of the first read after the drain: {drained:?}"
        );
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    mod on_disk {
        use std::fs::{self, DirBuilder, Permissions};
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
        use std::path::{Path, PathBuf};
        use std::process::{Command, Stdio};
        use std::thread;
        use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

        use tod::recovery::{ITEMS, on_disk};

        mod bench_target {
            include!("../benches/recovery_throughput.rs");

            pub(super) fn run() -> ExitCode {
                main()
            }
        }

        /// `case` makes a new directory of mode 0700 under the build's scratch root.
        fn case(name: &str) -> PathBuf {
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            let since = since.map_or(0, |since| since.as_nanos());
            let name = format!("recovery-{name}-{}-{since}", std::process::id());
            let case = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
            made(&case);
            case
        }

        fn made(dir: &Path) {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("make a new directory");
            fs::set_permissions(dir, Permissions::from_mode(0o700)).expect("set the mode 0700");
        }

        fn entries(dir: &Path) -> usize {
            fs::read_dir(dir).expect("read the directory").count()
        }

        fn mode(path: &Path) -> u32 {
            let found = fs::symlink_metadata(path).expect("read the path");
            found.permissions().mode() & 0o777
        }

        /// `measured` checks the driver's `recovery_throughput` record against the expected wire format.
        fn measured(line: &str) -> Option<f64> {
            let start = r#"tod-measure {"measure": "recovery_throughput", "value": "#;
            let number = line.strip_prefix(start)?.strip_suffix('}')?;
            json_number(number).then(|| number.parse().ok())?
        }

        fn json_number(text: &str) -> bool {
            let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
            let rest = text.strip_prefix('-').unwrap_or(text);
            let whole = digits(rest);
            if whole == 0 || (whole > 1 && rest.starts_with('0')) {
                return false;
            }
            let mut rest = &rest[whole..];
            if let Some(fraction) = rest.strip_prefix('.') {
                let places = digits(fraction);
                if places == 0 {
                    return false;
                }
                rest = &fraction[places..];
            }
            if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
                let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
                let places = digits(exponent);
                if places == 0 {
                    return false;
                }
                rest = &exponent[places..];
            }
            rest.is_empty()
        }

        #[test]
        fn a_line_holds_its_value_as_a_json_number() {
            for number in ["358.43", "32", "0.5", "-1", "1e3", "2.5E-2"] {
                assert!(json_number(number), "{number}");
            }
            for number in ["+32", "032", ".5", "5.", "1e", "NaN", "inf", "3 2", ""] {
                assert!(!json_number(number), "{number}");
            }
            let line = r#"tod-measure {"measure": "recovery_throughput", "value": +32}"#;
            assert_eq!(measured(line), None);
        }

        #[test]
        fn a_run_on_disk_gives_its_line_and_leaves_no_directory() {
            let case = case("fresh");
            let before = Instant::now();
            let line = on_disk(&case).expect("the run on disk passes its checks");
            let call = before.elapsed();
            let value = measured(&line).expect(&line);
            assert!(value.is_finite() && value > 0.0, "{line}");
            let floor = ITEMS as f64 / call.as_secs_f64();
            assert!(
                value >= floor,
                "{line}: the call took {call:?}, and a span inside it gives {floor} or more"
            );
            fs::remove_dir(&case).expect("the run left its case's directory empty");
        }

        #[test]
        fn the_bench_targets_main_prints_one_line_that_its_own_run_bounds() {
            const CHILD: &str = "TOD_RECOVERY_BENCH_CHILD";
            const NAME: &str =
                "recovery::on_disk::the_bench_targets_main_prints_one_line_that_its_own_run_bounds";
            let spawned = format!("spawned by {}", std::os::unix::process::parent_id());
            match std::env::var_os(CHILD) {
                Some(role) if role == spawned.as_str() => {
                    println!();
                    assert_eq!(bench_target::run(), std::process::ExitCode::SUCCESS);
                    return;
                }
                Some(role) => panic!(
                    "{CHILD}={role:?} stands in the parent's environment; the case runs with it unset"
                ),
                None => {}
            }

            let before = Instant::now();
            let child = Command::new(std::env::current_exe().expect("the test's own path"))
                .args(["--exact", NAME, "--nocapture"])
                .env(CHILD, format!("spawned by {}", std::process::id()))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("start the bench target's main");
            let id = child.id();
            let output = child.wait_with_output().expect("wait for the child");
            let run = before.elapsed();
            let out = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "{out}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let lines: Vec<_> = out
                .lines()
                .filter(|line| line.contains("tod-measure"))
                .collect();
            let [line] = lines[..] else {
                panic!("the child's standard output holds {lines:?}");
            };
            let value = measured(line).expect(line);
            let floor = ITEMS as f64 / run.as_secs_f64();
            assert!(
                value.is_finite() && value >= floor,
                "{line}: the child ran for {run:?}, and a span inside it gives {floor} or more"
            );
            let made = format!("recovery_throughput-{id}-");
            let left = fs::read_dir(env!("CARGO_TARGET_TMPDIR")).expect("read the scratch root");
            let left: Vec<_> = left
                .map(|entry| entry.expect("read an entry").file_name())
                .filter(|name| name.to_string_lossy().starts_with(&made))
                .collect();
            assert!(left.is_empty(), "the child left {left:?}");
        }

        fn stamps(dir: &Path) -> [i64; 4] {
            let found = fs::symlink_metadata(dir).expect("read the directory");
            [
                found.ctime(),
                found.ctime_nsec(),
                found.mtime(),
                found.mtime_nsec(),
            ]
        }

        /// `settled` returns `dir`'s stamps when the change time of the directory created at `probe` exceeds
        /// `dir`'s change time.
        fn settled(dir: &Path, probe: &Path) -> [i64; 4] {
            let stood = stamps(dir);
            for _ in 0..10_000 {
                made(probe);
                let now = stamps(probe);
                fs::remove_dir(probe).expect("remove the probe");
                if now[..2] > stood[..2] {
                    return stood;
                }
                thread::sleep(Duration::from_millis(1));
            }
            panic!("the file system's clock stands at or before {stood:?}");
        }

        #[test]
        fn a_scratch_root_a_group_can_write_gets_no_run() {
            let case = case("group-root");
            let root = case.join("root");
            made(&root);
            fs::set_permissions(&root, Permissions::from_mode(0o570))
                .expect("open the root to its group");

            let error = on_disk(&root).expect_err("a root that a group can write");
            assert!(error.contains(&format!("{root:?}")), "{error}");
            assert_eq!(
                error,
                format!("the scratch root {root:?}: permission denied"),
                "the root check refuses the run"
            );
            assert_eq!(entries(&root), 0, "the run made an entry under the root");
            assert_eq!(mode(&root), 0o570, "the run changed the root's mode");

            fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("close the root");
            fs::remove_dir(&root).expect("remove the root");
            fs::remove_dir(&case).expect("remove the case's directory");
        }

        #[test]
        fn a_scratch_root_that_is_a_link_gets_no_run() {
            let case = case("linked-root");
            let (target, link) = (case.join("target"), case.join("link"));
            made(&target);
            fs::set_permissions(&target, Permissions::from_mode(0o500)).expect("close the target");
            symlink(&target, &link).expect("make the link");

            let error = on_disk(&link).expect_err("a root that is a link");
            assert!(error.contains(&format!("{link:?}")), "{error}");
            assert_eq!(
                error,
                format!("the scratch root {link:?}: not a directory"),
                "the root check refuses the run"
            );
            let found = fs::symlink_metadata(&link).expect("read the link");
            assert!(
                found.file_type().is_symlink(),
                "the link's name holds {found:?}"
            );
            assert_eq!(
                fs::read_link(&link).expect("read the link's target"),
                target
            );
            assert!(
                fs::symlink_metadata(&target)
                    .expect("read the target")
                    .is_dir()
            );
            assert_eq!(entries(&target), 0, "the run made an entry behind the link");
            assert_eq!(mode(&target), 0o500, "the run changed the target's mode");

            fs::remove_file(&link).expect("remove the link");
            fs::set_permissions(&target, Permissions::from_mode(0o700)).expect("open the target");
            fs::remove_dir(&target).expect("remove the link's target");
            fs::remove_dir(&case).expect("remove the case's directory");
        }

        #[test]
        fn a_scratch_root_its_owner_and_a_group_can_write_gets_no_run() {
            let case = case("owner-group-root");
            let root = case.join("root");
            made(&root);
            fs::set_permissions(&root, Permissions::from_mode(0o770))
                .expect("open the root to its group");
            let stood = settled(&root, &case.join("probe"));

            let error = on_disk(&root).expect_err("a root that a group can write");
            assert_eq!(
                error,
                format!("the scratch root {root:?}: permission denied"),
                "the root check refuses the run"
            );
            assert_eq!(entries(&root), 0, "the run made an entry under the root");
            assert_eq!(mode(&root), 0o770, "the run changed the root's mode");
            assert_eq!(
                stamps(&root),
                stood,
                "an entry was made or removed under the root, or its mode was set"
            );

            fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("close the root");
            fs::remove_dir(&root).expect("remove the root");
            fs::remove_dir(&case).expect("remove the case's directory");
        }

        #[test]
        fn a_link_to_a_directory_its_owner_can_write_gets_no_run() {
            let case = case("linked-open-root");
            let (target, link) = (case.join("target"), case.join("link"));
            made(&target);
            symlink(&target, &link).expect("make the link");
            let stood = settled(&target, &case.join("probe"));

            let error = on_disk(&link).expect_err("a root that is a link");
            assert_eq!(
                error,
                format!("the scratch root {link:?}: not a directory"),
                "the root check refuses the run"
            );
            let found = fs::symlink_metadata(&link).expect("read the link");
            assert!(
                found.file_type().is_symlink(),
                "the link's name holds {found:?}"
            );
            assert_eq!(
                fs::read_link(&link).expect("read the link's target"),
                target
            );
            assert_eq!(entries(&target), 0, "the run made an entry behind the link");
            assert_eq!(mode(&target), 0o700, "the run changed the target's mode");
            assert_eq!(
                stamps(&target),
                stood,
                "an entry was made or removed behind the link, or the target's mode was set"
            );

            fs::remove_file(&link).expect("remove the link");
            fs::remove_dir(&target).expect("remove the link's target");
            fs::remove_dir(&case).expect("remove the case's directory");
        }
    }
}
